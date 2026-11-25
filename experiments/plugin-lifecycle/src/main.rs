use rquickjs::{Context, Function, Runtime};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::{atomic::{AtomicUsize, Ordering}, Arc}, time::{SystemTime, UNIX_EPOCH}};

const LIST: &str = r#"
  globalThis.activate = () => JSON.stringify({tabs:['list'], events:['completed']});
  globalThis.render = input => JSON.stringify({view:'list', count:JSON.parse(input).length});
  globalThis.completed = input => JSON.stringify([]);
"#;
const BOARD: &str = r#"
  globalThis.activate = () => JSON.stringify({tabs:['board'], events:['completed']});
  globalThis.render = input => {
    const groups = Object.create(null);
    for (const task of JSON.parse(input)) (groups[task.project] ||= []).push(task.title);
    return JSON.stringify({view:'board', groups});
  };
  globalThis.completed = input => {
    const task = JSON.parse(input);
    return JSON.stringify(task.title.includes('阅读') ? [{title:'整理读书笔记：' + task.title, project:task.project}] : []);
  };
"#;

struct Plugin {
    context: Context,
    _runtime: Runtime,
    live: Arc<AtomicUsize>,
}
impl Plugin {
    fn load(source: &str, live: Arc<AtomicUsize>) -> Result<Self, String> {
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        runtime.set_memory_limit(4 * 1024 * 1024);
        let context = Context::full(&runtime).map_err(|e| e.to_string())?;
        context.with(|ctx| ctx.eval::<(), _>(source)).map_err(|e| e.to_string())?;
        for name in ["activate", "render", "completed"] {
            context.with(|ctx| ctx.globals().get::<_, Function>(name).map(|_| ())).map_err(|e| format!("{name}: {e}"))?;
        }
        live.fetch_add(1, Ordering::SeqCst);
        Ok(Self { context, _runtime: runtime, live })
    }
    fn call(&self, name: &str, input: &Value) -> Result<Value, String> {
        let data = input.to_string();
        let output: String = self.context.with(|ctx| {
            let fun: Function = ctx.globals().get(name)?;
            fun.call((data,))
        }).map_err(|e| e.to_string())?;
        serde_json::from_str(&output).map_err(|e| e.to_string())
    }
}
impl Drop for Plugin {
    fn drop(&mut self) { self.live.fetch_sub(1, Ordering::SeqCst); }
}

struct Host {
    current: Option<Plugin>,
    registrations: Value,
    live: Arc<AtomicUsize>,
    version: String,
}
impl Host {
    fn new() -> Self { Self { current: None, registrations: json!({}), live: Arc::new(AtomicUsize::new(0)), version: String::new() } }
    fn activate(&mut self, version: &str, source: &str) -> Result<(), String> {
        let candidate = Plugin::load(source, self.live.clone())?;
        let registrations = candidate.call("activate", &json!({}))?;
        if !registrations["tabs"].is_array() || !registrations["events"].is_array() { return Err("invalid registrations".into()); }
        let old = self.current.replace(candidate);
        self.registrations = registrations;
        self.version = version.into();
        drop(old);
        Ok(())
    }
    fn call(&self, name: &str, input: &Value) -> Result<Value, String> {
        self.current.as_ref().ok_or("no active plugin")?.call(name, input)
    }
}
struct TempDir(PathBuf);
impl Drop for TempDir { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = TempDir(std::env::temp_dir().join(format!("todo-lifecycle-{}-{nonce}", std::process::id())));
    fs::create_dir(&dir.0)?;
    let path = dir.0.join("state.json");
    let mut tasks = json!([{ "title":"阅读一本书", "project":"学习" }]);
    let mut host = Host::new();
    host.activate("list", LIST)?;
    assert_eq!(host.call("render", &tasks)?["view"], "list");
    assert_eq!(host.live.load(Ordering::SeqCst), 1);
    host.activate("board", BOARD)?;
    assert_eq!(host.registrations["tabs"], json!(["board"]));
    assert_eq!(host.live.load(Ordering::SeqCst), 1);
    assert_eq!(host.call("render", &tasks)?["groups"]["学习"][0], "阅读一本书");
    let actions = host.call("completed", &tasks[0])?;
    assert_eq!(actions[0]["title"], "整理读书笔记：阅读一本书");
    tasks.as_array_mut().unwrap().push(actions[0].clone());
    fs::write(&path, json!({"version":host.version, "tasks":tasks}).to_string())?;
    assert!(host.activate("broken", "globalThis.render = function {").is_err());
    assert_eq!(host.version, "board");
    assert_eq!(host.live.load(Ordering::SeqCst), 1);
    assert_eq!(host.call("render", &tasks)?["groups"]["学习"].as_array().unwrap().len(), 2);
    drop(host);
    let saved: Value = serde_json::from_slice(&fs::read(&path)?)?;
    let mut restarted = Host::new();
    restarted.activate(saved["version"].as_str().unwrap(), BOARD)?;
    assert_eq!(restarted.call("render", &saved["tasks"])?["groups"]["学习"].as_array().unwrap().len(), 2);
    let live = restarted.live.clone();
    drop(restarted);
    assert_eq!(live.load(Ordering::SeqCst), 0);
    println!("PASS: changed view and event behavior while process remained running");
    println!("PASS: host-owned registrations replaced and prior JS context dropped");
    println!("PASS: invalid candidate left active version and tasks intact");
    println!("PASS: persisted tasks and active version were restored in a fresh host");
    println!("LIMIT: this proves JS lifecycle only, not a sandbox, real UI, or cross-process restart");
    Ok(())
}
