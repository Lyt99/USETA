use super::*;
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
async fn sends_only_supplied_messages_and_parses_json_content() {
    let response = json!({"choices": [{"message": {"content": "{\"change\":42}"}}]}).to_string();
    let (endpoint, rx, server) = serve_once("200 OK", response);
    let result = request(endpoint, "test-model", "test-secret", "system text", "user text").await.unwrap();
    assert_eq!(result, json!({"change": 42}));
    let request = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (headers, body) = request.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1"));
    assert!(headers.to_ascii_lowercase().contains("authorization: bearer test-secret"));
    let payload: Value = serde_json::from_str(body).unwrap();
    assert_eq!(payload["model"], "test-model");
    assert_eq!(payload["messages"], json!([{ "role": "system", "content": "system text" }, { "role": "user", "content": "user text" }]));
    server.join().unwrap();
}

#[tokio::test]
async fn rejects_invalid_output_and_does_not_echo_server_errors() {
    let (endpoint, _, server) = serve_once("200 OK", json!({"choices": [{"message": {"content": "{} trailing"}}]}).to_string());
    assert!(request(endpoint, "m", "secret", "s", "u").await.unwrap_err().contains("not valid JSON"));
    server.join().unwrap();
    let (endpoint, _, server) = serve_once("401 Unauthorized", "secret".to_string());
    let error = request(endpoint, "m", "secret", "s", "u").await.unwrap_err();
    assert!(error.contains("401"));
    assert!(!error.contains("secret"));
    server.join().unwrap();
}

#[tokio::test]
async fn rejects_redirects_and_oversized_responses() {
    let (endpoint, _rx, server) = serve_once("302 Found", String::new());
    let error = request(endpoint, "m", "secret", "s", "u").await.unwrap_err();
    assert!(error.contains("302"));
    server.join().unwrap();
    let (endpoint, _rx, server) = serve_once("200 OK", "x".repeat(MAX_RESPONSE_BYTES + 1));
    assert!(request(endpoint, "m", "secret", "s", "u").await.unwrap_err().contains("too large"));
    // The client may close the connection after seeing the oversized Content-Length.
    server.join().unwrap();
}
