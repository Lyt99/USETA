use super::*;
use serde_json::json;
use std::{io::{Read, Write}, net::TcpListener, sync::mpsc, thread, time::Duration};

#[test]
fn validates_endpoints_models_and_keys() {
    for valid in ["https://example.com/v1/chat/completions", "http://localhost:8080/v1/chat/completions", "http://127.0.0.1:8080/", "http://[::1]:8080/"] {
        assert!(validate_endpoint(valid).is_ok());
    }
    for invalid in ["http://example.com/", "http://localhost.example.com/", "ftp://localhost/", "https://user:password@example.com/", "https://example.com/#fragment", "not a url"] {
        assert!(validate_endpoint(invalid).is_err());
    }
    assert!(validate_model("  ").is_err());
    assert!(validate_model("model\nname").is_err());
    assert!(validate_key("").is_err());
    assert!(validate_key("secret\r\ninjected: value").is_err());
}

fn serve_once(status: &str, body: String) -> (Url, mpsc::Receiver<String>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Url::parse(&format!("http://{}/v1/chat/completions", listener.local_addr().unwrap())).unwrap();
    let status = status.to_owned();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        let header_end = loop {
            let n = stream.read(&mut buffer).unwrap();
            assert_ne!(n, 0);
            bytes.extend_from_slice(&buffer[..n]);
            if let Some(pos) = bytes.windows(4).position(|b| b == b"\r\n\r\n") { break pos + 4; }
        };
        let headers = String::from_utf8_lossy(&bytes[..header_end]);
        let length: usize = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
        }).unwrap();
        while bytes.len() < header_end + length {
            let n = stream.read(&mut buffer).unwrap();
            assert_ne!(n, 0);
            bytes.extend_from_slice(&buffer[..n]);
        }
        let _ = tx.send(String::from_utf8(bytes).unwrap());
        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nLocation: http://127.0.0.1:9/redirected\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
    });
    (endpoint, rx, handle)
}

#[tokio::test]
async fn sends_complete_conversation_and_tools_and_parses_tool_call() {
    let message = json!({"role":"assistant","content":null,"tool_calls":[
        {"id":"call_1","type":"function","function":{"name":"fetch","arguments":"{\"url\":\"https://example.com/\"}"}}
    ]});
    let (endpoint, rx, server) = serve_once("200 OK", json!({"choices":[{"message":message}]}).to_string());
    let messages = vec![
        json!({"role":"system","content":"system text"}),
        json!({"role":"user","content":"first"}),
        json!({"role":"assistant","content":null,"tool_calls":[{"id":"old","type":"function","function":{"name":"inspect_app","arguments":"{}"}}]}),
        json!({"role":"tool","tool_call_id":"old","content":"{\"ok\":true}"}),
        json!({"role":"user","content":"next"}),
    ];
    let tools = vec![json!({"type":"function","function":{"name":"fetch","parameters":{"type":"object"}}})];
    let result = request(endpoint, "test-model", "test-secret", &messages, &tools, |_| {}).await.unwrap();
    assert_eq!(result, message);
    let request = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (headers, body) = request.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1"));
    assert!(headers.to_ascii_lowercase().contains("authorization: bearer test-secret"));
    let payload: Value = serde_json::from_str(body).unwrap();
    assert_eq!(payload["model"], "test-model");
    assert_eq!(payload["messages"], json!(messages));
    assert_eq!(payload["tools"], json!(tools));
    assert_eq!(payload["stream"], true);
    assert!(payload.get("parallel_tool_calls").is_none());
    assert!(payload.get("response_format").is_none());
    server.join().unwrap();
}

#[tokio::test]
async fn accepts_plain_text_and_hides_server_errors() {
    let message = json!({"role":"assistant","content":"What would you like to change?"});
    let (endpoint, _, server) = serve_once("200 OK", json!({"choices":[{"message":message}]}).to_string());
    let mut deltas = Vec::new();
    assert_eq!(request(endpoint, "m", "secret", &[], &[], |text| deltas.push(text.to_owned())).await.unwrap(), message);
    assert_eq!(deltas, vec!["What would you like to change?"]);
    server.join().unwrap();
    let (endpoint, _, server) = serve_once("401 Unauthorized", "secret".to_string());
    let error = request(endpoint, "m", "secret", &[], &[], |_| {}).await.unwrap_err();
    assert!(error.contains("401"));
    assert!(!error.contains("secret"));
    server.join().unwrap();
}

#[tokio::test]
async fn normalizes_empty_tool_calls_and_missing_tool_content() {
    let text = json!({"role":"assistant","content":"Hello","tool_calls":[]});
    let (endpoint, _, server) = serve_once("200 OK", json!({"choices":[{"message":text}]}).to_string());
    assert_eq!(request(endpoint, "m", "secret", &[], &[], |_| {}).await.unwrap(),
        json!({"role":"assistant","content":"Hello"}));
    server.join().unwrap();
    let tool = json!({"role":"assistant","tool_calls":[
        {"id":"call_1","type":"function","function":{"name":"fetch","arguments":"{}"}}
    ]});
    let (endpoint, _, server) = serve_once("200 OK", json!({"choices":[{"message":tool}]}).to_string());
    assert_eq!(request(endpoint, "m", "secret", &[], &[], |_| {}).await.unwrap(),
        json!({"role":"assistant","content":null,"tool_calls":[
            {"id":"call_1","type":"function","function":{"name":"fetch","arguments":"{}"}}
        ]}));
    server.join().unwrap();
}

#[tokio::test]
async fn rejects_malformed_and_parallel_tool_responses() {
    let call = json!({"id":"call_1","type":"function","function":{"name":"fetch","arguments":"{}"}});
    let responses = vec![
        json!({"choices":[]}),
        json!({"choices":[{"message":{"role":"user","content":"text"}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":42}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[]}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[call,call]}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"","type":"function","function":{"name":"fetch","arguments":"{}"}}]}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"x","type":"other","function":{"name":"fetch","arguments":"{}"}}]}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"x","type":"function","function":{"name":"","arguments":"{}"}}]}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"x","type":"function","function":{"name":"fetch","arguments":{}}}]}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"x","type":"function","function":{"name":"fetch","arguments":"not json"}}]}}]}),
        json!({"choices":[{"message":{"role":"assistant","content":"a"}},{"message":{"role":"assistant","content":"b"}}]}),
    ];
    for response in responses {
        let (endpoint, _, server) = serve_once("200 OK", response.to_string());
        assert!(request(endpoint, "m", "secret", &[], &[], |_| {}).await.is_err());
        server.join().unwrap();
    }
    let (endpoint, _, server) = serve_once("200 OK", "not json".to_string());
    assert!(request(endpoint, "m", "secret", &[], &[], |_| {}).await.is_err());
    server.join().unwrap();
}

#[test]
fn rejects_oversized_requests_without_truncating_history() {
    let messages = vec![json!({"role":"user","content":"x".repeat(MAX_REQUEST_BYTES)})];
    assert!(encode_request("m", &messages, &[]).unwrap_err().contains("too large"));
    let messages = vec![json!({"role":"user","content":"x"}); MAX_MESSAGES + 1];
    assert!(encode_request("m", &messages, &[]).unwrap_err().contains("too many"));
    let tools = vec![json!({}); MAX_TOOLS + 1];
    assert!(encode_request("m", &[], &tools).unwrap_err().contains("too many"));
}

#[tokio::test]
async fn rejects_redirects_and_oversized_responses() {
    let (endpoint, _rx, server) = serve_once("302 Found", String::new());
    let error = request(endpoint, "m", "secret", &[], &[], |_| {}).await.unwrap_err();
    assert!(error.contains("302"));
    server.join().unwrap();
    let (endpoint, _rx, server) = serve_once("200 OK", "x".repeat(MAX_RESPONSE_BYTES + 1));
    assert!(request(endpoint, "m", "secret", &[], &[], |_| {}).await.unwrap_err().contains("too large"));
    // The client may close the connection after seeing the oversized Content-Length.
    server.join().unwrap();
}

fn serve_stream(first: Vec<u8>, rest: Vec<u8>, observed: Option<mpsc::Receiver<()>>) -> (Url, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Url::parse(&format!("http://{}/v1/chat/completions", listener.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        let header_end = loop {
            let n = stream.read(&mut buffer).unwrap();
            assert_ne!(n, 0);
            bytes.extend_from_slice(&buffer[..n]);
            if let Some(pos) = bytes.windows(4).position(|b| b == b"\r\n\r\n") { break pos + 4; }
        };
        let headers = String::from_utf8_lossy(&bytes[..header_end]);
        let length: usize = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().unwrap())
        }).unwrap();
        while bytes.len() < header_end + length {
            let n = stream.read(&mut buffer).unwrap();
            assert_ne!(n, 0);
            bytes.extend_from_slice(&buffer[..n]);
        }
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nConnection: close\r\n\r\n").unwrap();
        stream.write_all(&first).unwrap();
        stream.flush().unwrap();
        if let Some(observed) = observed { observed.recv_timeout(Duration::from_secs(5)).unwrap(); }
        stream.write_all(&rest).unwrap();
    });
    (endpoint, server)
}

#[tokio::test]
async fn streams_before_response_finishes_and_reassembles_utf8_and_tool_fragments() {
    let (tx, rx) = mpsc::channel();
    let first = "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"先\"},\"finish_reason\":null}]}\r\n\r\n";
    let prefix = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"好";
    let mut first_bytes = first.as_bytes().to_vec();
    let prefix_bytes = prefix.as_bytes();
    first_bytes.extend_from_slice(&prefix_bytes[..prefix_bytes.len() - 2]);
    let mut rest = prefix_bytes[prefix_bytes.len() - 2..].to_vec();
    rest.extend_from_slice(concat!(
        "\"},\"finish_reason\":null}]}\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_\",\"type\":\"fun\",\"function\":{\"name\":\"fet\",\"arguments\":\"{\\\"url\\\":\"}}]},\"finish_reason\":null}]}\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"1\",\"type\":\"ction\",\"function\":{\"name\":\"ch\",\"arguments\":\"\\\"https://example.com/\\\"}\"}}]},\"finish_reason\":null}]}\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\r\n\r\n",
        "data: {\"choices\":[],\"usage\":{}}\r\n\r\n",
        "data: [DONE]\r\n\r\n"
    ).as_bytes());
    let (endpoint, server) = serve_stream(first_bytes, rest, Some(rx));
    let mut deltas = Vec::new();
    let message = request(endpoint, "m", "secret", &[], &[], |text| {
        deltas.push(text.to_owned());
        if text == "先" { tx.send(()).unwrap(); }
    }).await.unwrap();
    assert_eq!(deltas, vec!["先", "好"]);
    assert_eq!(message, json!({"role":"assistant","content":"先好","tool_calls":[
        {"id":"call_1","type":"function","function":{"name":"fetch","arguments":"{\"url\":\"https://example.com/\"}"}}
    ]}));
    server.join().unwrap();
}

#[tokio::test]
async fn rejects_truncated_malformed_and_parallel_streams() {
    let cases = [
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
        "data: {invalid}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0},{\"index\":1}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"text\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]",
    ];
    for body in cases {
        let (endpoint, server) = serve_stream(body.as_bytes().to_vec(), Vec::new(), None);
        assert!(request(endpoint, "m", "secret", &[], &[], |_| {}).await.is_err());
        server.join().unwrap();
    }
}
