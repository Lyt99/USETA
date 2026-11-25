//! OpenAI-compatible model access. Endpoints are full Chat Completions URLs.
//! Configuration contains no API key; Windows Credential Manager holds the key.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, io::Write, net::IpAddr, path::Path, time::Duration};
use url::{Host, Url};

const SETTINGS_FILE: &str = "model-settings.json";
const CREDENTIAL_SERVICE: &str = "unnamed-self-envolved-todo-app.model-agent";
const CREDENTIAL_USER: &str = "api-key";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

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

/// Send only the supplied prompts to the configured endpoint, and parse its JSON answer.
/// This function is the only operation that initiates network access.
pub async fn propose(dir: impl AsRef<Path>, system_prompt: &str, user_request: &str) -> Result<Value, String> {
    let settings = load_settings(dir)?;
    if settings.endpoint.trim().is_empty() || settings.model.trim().is_empty() {
        return Err("Configure a model endpoint and model name before submitting a request.".into());
    }
    let endpoint = validate_endpoint(&settings.endpoint)?;
    validate_model(&settings.model)?;
    let key = read_key()?.ok_or_else(|| "Save an API key in model settings before submitting a request.".to_string())?;
    validate_key(&key)?;
    request(endpoint, &settings.model, &key, system_prompt, user_request).await
}

async fn request(endpoint: Url, model: &str, key: &str, system_prompt: &str, user_request: &str) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(10))
        .build().map_err(|_| "Cannot initialize the model HTTP client.".to_string())?;
    let mut response = client.post(endpoint)
        .bearer_auth(key)
        .json(&json!({"model": model, "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": user_request}
        ], "response_format": {"type": "json_object"}}))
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
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Cannot read the model response; try again.".to_string())? {
        if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
            return Err("Model response is too large; reduce the requested output.".into());
        }
        body.extend_from_slice(&chunk);
    }
    let envelope: Value = serde_json::from_slice(&body).map_err(|_| "Model endpoint returned an invalid JSON response.".to_string())?;
    let content = envelope.get("choices").and_then(Value::as_array).and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message")).and_then(|message| message.get("content")).and_then(Value::as_str)
        .ok_or_else(|| "Model response has no text content; check that the endpoint supports Chat Completions.".to_string())?;
    serde_json::from_str(content).map_err(|_| "Model output is not valid JSON; revise the request or use a JSON-capable model.".into())
}

#[cfg(test)]
mod tests;
