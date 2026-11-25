//! Untrusted JavaScript execution in a Windows AppContainer worker.
//!
//! The caller must authorize the input and validate the returned JSON against its
//! business schema. Install `plugin-sandbox-worker.exe` beside the host executable
//! in a directory that untrusted users cannot modify.

pub const MAX_SOURCE: usize = 128 * 1024;
pub const MAX_INPUT: usize = 128 * 1024;
pub const MAX_OUTPUT: usize = 256 * 1024;
pub const MAX_REQUEST: usize = 1024 * 1024;
pub const MAX_RESPONSE: usize = MAX_OUTPUT * 6 + 4096;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Request {
    pub source: String,
    pub input: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Response {
    pub result: Option<String>,
    pub error: Option<String>,
}

/// Execute a synchronous `function run(input)` and return its JSON value.
/// No filesystem, network, process, or host APIs are supplied to JavaScript.
pub fn run(source: &str, input: &str) -> Result<String, String> {
    if source.len() > MAX_SOURCE { return Err("source exceeds limit".into()); }
    if input.len() > MAX_INPUT { return Err("input exceeds limit".into()); }
    serde_json::from_str::<serde_json::Value>(input).map_err(|e| format!("invalid input JSON: {e}"))?;
    #[cfg(windows)]
    {
        let request = serde_json::to_vec(&Request { source: source.into(), input: input.into() })
            .map_err(|e| format!("request encoding: {e}"))?;
        if request.len() > MAX_REQUEST { return Err("encoded request exceeds limit".into()); }
        let bytes = windows::execute(request)?;
        let response: Response = serde_json::from_slice(&bytes).map_err(|e| format!("invalid worker response: {e}"))?;
        match (response.result, response.error) {
            (Some(result), None) => {
                if result.len() > MAX_OUTPUT { return Err("output exceeds limit".into()); }
                serde_json::from_str::<serde_json::Value>(&result).map_err(|e| format!("invalid output JSON: {e}"))?;
                Ok(result)
            }
            (None, Some(error)) => Err(format!("worker: {error}")),
            _ => Err("invalid worker response envelope".into()),
        }
    }
    #[cfg(not(windows))]
    { let _ = (source, input); Err("sandbox requires Windows AppContainer and Job Object".into()) }
}

#[cfg(windows)]
mod windows;
