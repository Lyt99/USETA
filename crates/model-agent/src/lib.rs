//! OpenAI-compatible model access. Endpoints are full Chat Completions URLs.
//! Configuration contains no API key; Windows Credential Manager holds the key.

pub mod fetch;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, io::Write, net::IpAddr, path::Path, time::Duration};
use url::{Host, Url};

const SETTINGS_FILE: &str = "model-settings.json";
const CREDENTIAL_SERVICE: &str = "unnamed-self-envolved-todo-app.model-agent";
const CREDENTIAL_USER: &str = "api-key";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
const MAX_MESSAGES: usize = 1024;
const MAX_TOOLS: usize = 128;
const MAX_TOOL_IDENTIFIER_BYTES: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettings {
    pub endpoint: String,
    pub model: String,
    pub has_api_key: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSettings {
    endpoint: String,
    model: String,
}

fn validate_endpoint(endpoint: &str) -> Result<Url, String> {
    let url = Url::parse(endpoint).map_err(|_| "Invalid model endpoint URL; enter a full HTTPS Chat Completions URL.".to_string())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Model endpoint must not contain a username or password.".into());
    }
    if url.fragment().is_some() {
        return Err("Model endpoint must not contain a URL fragment.".into());
    }
    let loopback = match url.host() {
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
        None => false,
    };
    if url.host().is_none() || !(url.scheme() == "https" || url.scheme() == "http" && loopback) {
        return Err("Model endpoint must use HTTPS; HTTP is allowed only for a loopback address.".into());
    }
    Ok(url)
}

fn validate_model(model: &str) -> Result<(), String> {
    if model.trim().is_empty() || model.chars().any(char::is_control) {
        return Err("Enter a valid model name in model settings.".into());
    }
    Ok(())
}

fn validate_key(key: &str) -> Result<(), String> {
    if key.trim().is_empty() || reqwest::header::HeaderValue::from_str(&format!("Bearer {key}")).is_err() {
        return Err("Enter a nonempty API key without invalid header characters, or leave it unchanged.".into());
    }
    Ok(())
}

// Never fall back to keyring's in-memory mock on unsupported platforms.
#[cfg(target_os = "windows")]
fn credential() -> Result<keyring::Entry, String> {
    keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_USER)
        .map_err(|_| "Cannot open Windows Credential Manager; check your Windows account.".into())
}

#[cfg(not(target_os = "windows"))]
fn credential() -> Result<keyring::Entry, String> {
    Err("Secure API key storage is available only on Windows.".into())
}

fn read_key() -> Result<Option<String>, String> {
    match credential()?.get_password() {
        Ok(key) => Ok(Some(key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err("Cannot read the model API key from Windows Credential Manager; check your Windows account.".into()),
    }
}

/// Read model configuration and whether a credential exists, never the credential itself.
pub fn load_settings(dir: impl AsRef<Path>) -> Result<ModelSettings, String> {
    let path = dir.as_ref().join(SETTINGS_FILE);
    let stored = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<StoredSettings>(&bytes)
            .map_err(|_| "Model settings are invalid; save the endpoint and model again.".to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => StoredSettings { endpoint: String::new(), model: String::new() },
        Err(_) => return Err("Cannot read model settings; check the application data directory.".into()),
    };
    Ok(ModelSettings { endpoint: stored.endpoint, model: stored.model, has_api_key: read_key()?.is_some() })
}

/// Save endpoint and model atomically where supported. `None` preserves the existing key.
/// A credential update is committed before the settings file; if the file write fails,
/// the new key remains in Credential Manager and the caller receives an error.
pub fn save_settings(dir: impl AsRef<Path>, endpoint: &str, model: &str, api_key: Option<&str>) -> Result<ModelSettings, String> {
    validate_endpoint(endpoint)?;
    validate_model(model)?;
    if let Some(key) = api_key { validate_key(key)?; }
    let dir = dir.as_ref();
    fs::create_dir_all(dir).map_err(|_| "Cannot create the model settings directory; check its permissions.".to_string())?;
    let stored = StoredSettings { endpoint: endpoint.to_owned(), model: model.to_owned() };
    let bytes = serde_json::to_vec_pretty(&stored).map_err(|_| "Cannot encode model settings.".to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| "Cannot create a temporary model settings file; check directory permissions.".to_string())?;
    temp.write_all(&bytes).and_then(|_| temp.as_file().sync_all())
        .map_err(|_| "Cannot write model settings; check available space and permissions.".to_string())?;
    if let Some(key) = api_key {
        credential()?.set_password(key).map_err(|_| "Cannot save the API key in Windows Credential Manager; check your Windows account.".to_string())?;
    }
    let has_api_key = if api_key.is_some() { true } else { read_key()?.is_some() };
    temp.persist(dir.join(SETTINGS_FILE)).map_err(|_| "Cannot replace model settings; check directory permissions.".to_string())?;
    Ok(ModelSettings { endpoint: stored.endpoint, model: stored.model, has_api_key })
}

/// Remove the saved key. Removing an already absent key succeeds.
pub fn clear_api_key() -> Result<(), String> {
    match credential()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("Cannot remove the API key from Windows Credential Manager; check your Windows account.".into()),
    }
}

/// Send the complete supplied conversation and tools to the configured model.
/// Oversized conversations are rejected rather than silently truncated.
pub async fn chat<F>(dir: impl AsRef<Path>, messages: &[Value], tools: &[Value], on_delta: F) -> Result<Value, String>
where F: FnMut(&str) + Send {
    let settings = load_settings(dir)?;
    if settings.endpoint.trim().is_empty() || settings.model.trim().is_empty() {
        return Err("Configure a model endpoint and model name before submitting a request.".into());
    }
    let endpoint = validate_endpoint(&settings.endpoint)?;
    validate_model(&settings.model)?;
    let key = read_key()?.ok_or_else(|| "Save an API key in model settings before submitting a request.".to_string())?;
    validate_key(&key)?;
    request(endpoint, &settings.model, &key, messages, tools, on_delta).await
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [Value],
    tools: &'a [Value],
    stream: bool,
}

struct BoundedRequest(Vec<u8>);

impl Write for BoundedRequest {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_REQUEST_BYTES - self.0.len() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "request too large"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

fn encode_request(model: &str, messages: &[Value], tools: &[Value]) -> Result<Vec<u8>, String> {
    if messages.len() > MAX_MESSAGES || tools.len() > MAX_TOOLS {
        return Err("Model request has too many messages or tools; clear the conversation and try again.".into());
    }
    let mut body = BoundedRequest(Vec::new());
    serde_json::to_writer(&mut body, &ChatRequest { model, messages, tools, stream: true })
        .map_err(|_| "Model request is too large; clear the conversation and try again.".to_string())?;
    Ok(body.0)
}

fn parse_message(body: &[u8]) -> Result<Value, String> {
    let invalid = || "Model endpoint returned an invalid Chat Completions response.".to_string();
    let envelope: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let choices = envelope.get("choices").and_then(Value::as_array).ok_or_else(invalid)?;
    if choices.len() != 1 { return Err(invalid()); }
    let message = choices[0].get("message").and_then(Value::as_object).ok_or_else(invalid)?;
    if message.get("role").and_then(Value::as_str) != Some("assistant") {
        return Err(invalid());
    }
    let calls = match message.get("tool_calls") {
        None | Some(Value::Null) => None,
        Some(Value::Array(calls)) if calls.is_empty() => None,
        Some(Value::Array(calls)) if calls.len() == 1 => Some(calls),
        Some(Value::Array(_)) => return Err("Model requested multiple tools at once; retry with a model that calls one tool at a time.".into()),
        _ => return Err(invalid()),
    };
    let content = message.get("content").unwrap_or(&Value::Null);
    if !content.is_null() && !content.is_string() { return Err(invalid()); }
    if let Some(calls) = calls {
        let call = calls[0].as_object().ok_or_else(invalid)?;
        let identifier = |v: Option<&Value>| v.and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty() && s.len() <= MAX_TOOL_IDENTIFIER_BYTES && !s.chars().any(char::is_control));
        let function = call.get("function").and_then(Value::as_object).ok_or_else(invalid)?;
        if call.get("type").and_then(Value::as_str) != Some("function")
            || !identifier(call.get("id"))
            || !identifier(function.get("name"))
        {
            return Err(invalid());
        }
        let arguments = function.get("arguments").and_then(Value::as_str).ok_or_else(invalid)?;
        if !serde_json::from_str::<Value>(arguments).is_ok_and(|v| v.is_object()) {
            return Err(invalid());
        }
    } else if content.is_null() {
        return Err(invalid());
    }
    let mut result = message.clone();
    if calls.is_none() {
        result.remove("tool_calls");
    } else {
        result.entry("content").or_insert(Value::Null);
    }
    Ok(Value::Object(result))
}

fn invalid_stream() -> String {
    "Model endpoint returned an invalid or incomplete streaming response.".into()
}

#[derive(Default)]
struct StreamMessage {
    content: Option<String>,
    call: Option<StreamCall>,
    finished: bool,
    done: bool,
}

#[derive(Default)]
struct StreamCall {
    id: String,
    kind: String,
    name: String,
    arguments: String,
}

fn append_fragment(object: &serde_json::Map<String, Value>, key: &str, target: &mut String) -> Result<(), String> {
    if let Some(value) = object.get(key) {
        if !value.is_null() { target.push_str(value.as_str().ok_or_else(invalid_stream)?); }
    }
    Ok(())
}

impl StreamMessage {
    fn event<F: FnMut(&str)>(&mut self, data: &str, on_delta: &mut F) -> Result<(), String> {
        if self.done { return Err(invalid_stream()); }
        if data == "[DONE]" {
            if !self.finished { return Err(invalid_stream()); }
            self.done = true;
            return Ok(());
        }
        let value: Value = serde_json::from_str(data).map_err(|_| invalid_stream())?;
        let choices = value.get("choices").and_then(Value::as_array).ok_or_else(invalid_stream)?;
        if choices.is_empty() { return Ok(()); }
        if choices.len() != 1 { return Err("Model requested multiple choices or tools at once; retry with a model that calls one tool at a time.".into()); }
        if self.finished { return Err(invalid_stream()); }
        let choice = choices[0].as_object().ok_or_else(invalid_stream)?;
        if choice.get("index").and_then(Value::as_u64) != Some(0) { return Err(invalid_stream()); }
        let delta = choice.get("delta").and_then(Value::as_object).ok_or_else(invalid_stream)?;
        if let Some(role) = delta.get("role") {
            if !role.is_null() && role.as_str() != Some("assistant") { return Err(invalid_stream()); }
        }
        if let Some(content) = delta.get("content") {
            if !content.is_null() {
                let text = content.as_str().ok_or_else(invalid_stream)?;
                self.content.get_or_insert_with(String::new).push_str(text);
                if !text.is_empty() { on_delta(text); }
            }
        }
        if let Some(calls) = delta.get("tool_calls") {
            if !calls.is_null() {
                let calls = calls.as_array().ok_or_else(invalid_stream)?;
                if calls.len() > 1 { return Err("Model requested multiple tools at once; retry with a model that calls one tool at a time.".into()); }
                for call in calls {
                    let call = call.as_object().ok_or_else(invalid_stream)?;
                    if call.get("index").and_then(Value::as_u64) != Some(0) {
                        return Err("Model requested multiple tools at once; retry with a model that calls one tool at a time.".into());
                    }
                    let accumulated = self.call.get_or_insert_with(StreamCall::default);
                    append_fragment(call, "id", &mut accumulated.id)?;
                    append_fragment(call, "type", &mut accumulated.kind)?;
                    if let Some(function) = call.get("function") {
                        if !function.is_null() {
                            let function = function.as_object().ok_or_else(invalid_stream)?;
                            append_fragment(function, "name", &mut accumulated.name)?;
                            append_fragment(function, "arguments", &mut accumulated.arguments)?;
                        }
                    }
                }
            }
        }
        if let Some(reason) = choice.get("finish_reason") {
            if !reason.is_null() {
                let reason = reason.as_str().ok_or_else(invalid_stream)?;
                if (reason == "stop" && self.call.is_none()) || (reason == "tool_calls" && self.call.is_some()) {
                    self.finished = true;
                } else {
                    return Err(invalid_stream());
                }
            }
        }
        Ok(())
    }

    fn message(self) -> Result<Value, String> {
        if !self.done || !self.finished { return Err(invalid_stream()); }
        let mut message = serde_json::json!({"role":"assistant", "content":self.content});
        if let Some(call) = self.call {
            message["tool_calls"] = serde_json::json!([{"id":call.id,"type":call.kind,"function":{"name":call.name,"arguments":call.arguments}}]);
        }
        let envelope = serde_json::json!({"choices":[{"message":message}]});
        parse_message(&serde_json::to_vec(&envelope).map_err(|_| invalid_stream())?)
    }
}

#[derive(Default)]
struct SseDecoder {
    line: Vec<u8>,
    data: String,
    has_data: bool,
}

impl SseDecoder {
    fn feed<F: FnMut(&str)>(&mut self, bytes: &[u8], message: &mut StreamMessage, on_delta: &mut F) -> Result<(), String> {
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            if self.line.last() == Some(&b'\r') { self.line.pop(); }
            let line = std::str::from_utf8(&self.line).map_err(|_| invalid_stream())?;
            if line.contains('\r') { return Err(invalid_stream()); }
            if line.is_empty() {
                if self.has_data {
                    message.event(&self.data, on_delta)?;
                    self.data.clear();
                    self.has_data = false;
                }
            } else if !line.starts_with(':') {
                let (field, value) = line.split_once(':').unwrap_or((line, ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                if field == "data" {
                    if self.has_data { self.data.push('\n'); }
                    self.data.push_str(value);
                    self.has_data = true;
                }
            }
            self.line.clear();
        }
        Ok(())
    }
}

async fn request<F>(endpoint: Url, model: &str, key: &str, messages: &[Value], tools: &[Value], mut on_delta: F) -> Result<Value, String>
where F: FnMut(&str) + Send {
    let body = encode_request(model, messages, tools)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(10))
        .build().map_err(|_| "Cannot initialize the model HTTP client.".to_string())?;
    let mut response = client.post(endpoint)
        .bearer_auth(key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send().await.map_err(|e| if e.is_timeout() {
            "Model request timed out; check the endpoint and try again.".to_string()
        } else {
            "Cannot reach the model endpoint; check the URL and network connection.".to_string()
        })?;
    if !response.status().is_success() {
        return Err(format!("Model endpoint returned HTTP {}; check the endpoint, model, and API key.", response.status().as_u16()));
    }
    if response.content_length().is_some_and(|length| length > MAX_RESPONSE_BYTES as u64) {
        return Err("Model response is too large; reduce the requested output.".into());
    }
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok()).unwrap_or("")
        .split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let is_json = content_type == "application/json";
    if !is_json && content_type != "text/event-stream" { return Err(invalid_stream()); }
    let mut body = Vec::new();
    let mut total = 0usize;
    let mut decoder = SseDecoder::default();
    let mut message = StreamMessage::default();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Cannot read the model response; try again.".to_string())? {
        if chunk.len() > MAX_RESPONSE_BYTES - total {
            return Err("Model response is too large; reduce the requested output.".into());
        }
        total += chunk.len();
        if is_json { body.extend_from_slice(&chunk); }
        else { decoder.feed(&chunk, &mut message, &mut on_delta)?; }
    }
    if is_json {
        let message = parse_message(&body)?;
        if let Some(content) = message.get("content").and_then(Value::as_str) {
            if !content.is_empty() { on_delta(content); }
        }
        Ok(message)
    } else {
        if !decoder.line.is_empty() || decoder.has_data { return Err(invalid_stream()); }
        message.message()
    }
}

#[cfg(test)]
mod tests;
