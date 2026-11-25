#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::{Read, Write};
use std::time::{Duration, Instant};
use plugin_sandbox::{Request, Response, MAX_INPUT, MAX_OUTPUT, MAX_REQUEST, MAX_SOURCE};
use rquickjs::{Context, Runtime};

fn evaluate(request: Request) -> Result<String, String> {
    if request.source.len() > MAX_SOURCE || request.input.len() > MAX_INPUT { return Err("request exceeds limit".into()); }
    serde_json::from_str::<serde_json::Value>(&request.input).map_err(|_| "invalid input JSON")?;
    let runtime = Runtime::new().map_err(|e| format!("QuickJS runtime: {e}"))?;
    runtime.set_memory_limit(16 * 1024 * 1024);
    runtime.set_max_stack_size(256 * 1024);
    let deadline = Instant::now() + Duration::from_millis(1000);
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = Context::full(&runtime).map_err(|e| format!("QuickJS context: {e}"))?;
    let input = serde_json::to_string(&request.input).map_err(|e| e.to_string())?;
    // Capture the builtins before evaluating untrusted source. The JSON string is
    // encoded as a JS string literal, not interpolated as executable input.
    let code = format!("(function() {{ 'use strict'; const __parse = JSON.parse; const __stringify = JSON.stringify;\n{}\n; return __stringify(run(__parse({}))); }})()", request.source, input);
    let output: String = context.with(|ctx| ctx.eval(code)).map_err(|e| {
        if Instant::now() >= deadline { "script timeout".to_owned() } else { format!("script error or non-JSON result: {e}") }
    })?;
    if output.len() > MAX_OUTPUT { return Err("output exceeds limit".into()); }
    serde_json::from_str::<serde_json::Value>(&output).map_err(|_| "invalid JSON output")?;
    Ok(output)
}

fn main() {
    let response = (|| -> Result<String, String> {
        let mut bytes = Vec::new();
        std::io::stdin().take((MAX_REQUEST + 1) as u64).read_to_end(&mut bytes).map_err(|e| format!("reading request: {e}"))?;
        if bytes.len() > MAX_REQUEST { return Err("request exceeds limit".into()); }
        let request = serde_json::from_slice(&bytes).map_err(|e| format!("invalid request: {e}"))?;
        evaluate(request)
    })();
    let response = match response { Ok(result) => Response { result: Some(result), error: None }, Err(error) => Response { result: None, error: Some(error) } };
    if let Ok(bytes) = serde_json::to_vec(&response) { let _ = std::io::stdout().write_all(&bytes); }
}
