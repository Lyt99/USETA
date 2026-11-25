use plugin_sandbox::{run, MAX_INPUT, MAX_SOURCE};

#[test]
fn rejects_invalid_and_oversized_input_before_launch() {
    assert!(run("function run(x) { return x; }", "{").unwrap_err().contains("invalid input"));
    assert!(run(&" ".repeat(MAX_SOURCE + 1), "null").unwrap_err().contains("source"));
    assert!(run("function run(x) { return x; }", &" ".repeat(MAX_INPUT + 1)).unwrap_err().contains("input"));
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::sync::Once;

    fn execute(source: &str, input: &str) -> Result<String, String> {
        static WORKER: Once = Once::new();
        WORKER.call_once(|| {
            let worker = std::path::Path::new(env!("CARGO_BIN_EXE_plugin-sandbox-worker"));
            let destination = std::env::current_exe().unwrap().parent().unwrap().join("plugin-sandbox-worker.exe");
            if worker != destination { std::fs::copy(worker, destination).expect("copy sandbox worker for tests"); }
        });
        run(source, input)
    }
    #[test]
    fn executes_and_serializes() {
        let out = execute("function run(x) { return {sum: x.a + x.b}; }", "{\"a\":2,\"b\":3}").unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap(), serde_json::json!({"sum": 5}));
    }
    #[test]
    fn host_apis_are_absent() {
        let out = execute("function run() { return ['process','require','fetch','os','std'].map(x => typeof globalThis[x]); }", "null").unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap(), serde_json::json!(["undefined", "undefined", "undefined", "undefined", "undefined"]));
    }
    #[test]
    fn rejects_unserializable_and_large_output() {
        assert!(execute("function run() { return undefined; }", "null").is_err());
        assert!(execute("function run() { return 'x'.repeat(300000); }", "null").is_err());
    }
    #[test]
    fn interrupts_infinite_loop_and_limits_memory() {
        assert!(execute("function run() { while (true) {} }", "null").is_err());
        assert!(execute("function run() { return new ArrayBuffer(100 * 1024 * 1024); }", "null").is_err());
    }
    #[test]
    fn rejects_exception_and_cyclic_value() {
        assert!(execute("function run() { throw new Error('bad'); }", "null").is_err());
        assert!(execute("function run() { let a = {}; a.a = a; return a; }", "null").is_err());
    }
}
