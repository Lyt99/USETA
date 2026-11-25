use std::{io::{Read, Write}, net::TcpListener, sync::{atomic::{AtomicUsize, Ordering}, Arc}, thread, time::Duration};
use tauri::State;

struct Probe { port: u16, requests: Arc<AtomicUsize>, native_calls: AtomicUsize }

#[tauri::command]
fn probe_config(state: State<'_, Probe>) -> u16 { state.port }

#[tauri::command]
fn request_count(state: State<'_, Probe>) -> usize { state.requests.load(Ordering::SeqCst) }

#[tauri::command]
fn native_probe(state: State<'_, Probe>) -> &'static str {
    state.native_calls.fetch_add(1, Ordering::SeqCst);
    "native-command-reached"
}

#[tauri::command]
fn native_count(state: State<'_, Probe>) -> usize { state.native_calls.load(Ordering::SeqCst) }

#[tauri::command]
fn finish(report: serde_json::Value) {
    println!("WEBVIEW_REPORT {}", report);
    std::io::stdout().flush().ok();
    // The report has been flushed; terminate the window and loopback listener together.
    std::process::exit(if report.get("passed").and_then(|v| v.as_bool()) == Some(true) { 0 } else { 1 });
}

fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local probe");
    listener.set_nonblocking(true).expect("nonblocking listener");
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&requests);
    thread::spawn(move || loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                count.fetch_add(1, Ordering::SeqCst);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buffer = [0; 4096];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    });
    thread::spawn(|| { thread::sleep(Duration::from_secs(25)); eprintln!("WATCHDOG: no completed report"); std::process::exit(2); });
    tauri::Builder::default()
        .manage(Probe { port, requests, native_calls: AtomicUsize::new(0) })
        .invoke_handler(tauri::generate_handler![probe_config, request_count, native_probe, native_count, finish])
        .run(tauri::generate_context!())
        .expect("run Tauri WebView");
}
