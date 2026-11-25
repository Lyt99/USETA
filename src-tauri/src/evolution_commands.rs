use crate::{AppState, plugin_view::{PluginOutput, PluginView}};
use chrono::{Local, Timelike};
use evolution_store::{Change, Draft, Version};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet, VecDeque}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};
use tauri::State;
use todo_core::Task;

const SYSTEM_PROMPT: &str = r#"You configure a local personal todo app. Return one JSON object with a changes array. Never output Markdown. Use only these operations:
{"type":"setView","view":{"kind":"list|board","groupBy":"project or an existing field key","sortField":"optional field key","sortAscending":true,"sortAfterHour":20}}
{"type":"upsertField","field":{"key":"ascii_identifier","label":"human label","type":"text|number|boolean","default":0}}
{"type":"upsertWorkflow","workflow":{"id":"ascii_identifier","event":"task.completed","titleContains":"optional text","project":"optional project","createTitle":"text with optional {{title}}"}}
{"type":"upsertReminder","reminder":{"id":"ascii_identifier","label":"human label","hour":20,"minute":0,"daysOfWeek":[1,2,3,4,5],"timezone":"IANA timezone","enabled":true}}
{"type":"upsertPlugin","plugin":{"id":"ascii_identifier","permissions":["tasks.read"],"source":"function run(input) { return {order: input.tasks.map(t => t.id)}; }"}}
To disable an existing item use {"type":"removeField","key":"field_key"}, {"type":"removeWorkflow","id":"workflow_id"}, {"type":"removeReminder","id":"reminder_id"}, or {"type":"removePlugin","id":"plugin_id"}. Removing a field hides its stored values without deleting them. Do not remove a field while the view still refers to it.
A plugin may implement a new sorting algorithm and/or register one custom view using only standard synchronous JavaScript. Its input is {tasks:[{id,title,description,project,dueAt,completed,customFields}],hour:0..23}; it must return {order:[every task id exactly once],view?:{label:"tab name",root:NODE}}. NODE is one of {"type":"text","text":"plain text"}, {"type":"group","title":"heading","children":[NODE]}, {"type":"row","children":[NODE]}, {"type":"grid","columns":1,"children":[NODE]}, or {"type":"task","taskId":"existing task id"}. A grid has 1 to 4 columns; use at most 500 nodes and 12 levels. This is declarative data rendered by the host, not HTML, JS, CSS or arbitrary UI code. It has no filesystem, network, Node, host APIs, dependencies or access to secrets. Use plugins only for requests requiring new logic beyond configuration. The user will review and authorize changes before activation. Do not add unrelated changes. If the request is ambiguous return {"error":"a clear question"}."#;

fn store_error(error: impl std::fmt::Display) -> String { error.to_string() }

struct SandboxBudget { recent: VecDeque<Instant>, running: usize }
impl SandboxBudget {
    fn acquire(&mut self, now: Instant) -> Result<(), &'static str> {
        while self.recent.front().is_some_and(|started| now.duration_since(*started) >= Duration::from_secs(60)) {
            self.recent.pop_front();
        }
        if self.running >= 4 || self.recent.len() >= 120 { return Err("插件调用过于频繁，请稍后重试"); }
        self.running += 1;
        self.recent.push_back(now);
        Ok(())
    }
}
struct SandboxPermit(&'static Mutex<SandboxBudget>);
impl Drop for SandboxPermit {
    fn drop(&mut self) {
        if let Ok(mut budget) = self.0.lock() { budget.running -= 1; }
    }
}

fn run_plugin(source: &str, input: &str) -> Result<String, String> {
    static BUDGET: LazyLock<Mutex<SandboxBudget>> = LazyLock::new(|| Mutex::new(SandboxBudget { recent: VecDeque::new(), running: 0 }));
    {
        BUDGET.lock().map_err(|_| "插件调用配额暂时不可用")?.acquire(Instant::now())?;
    }
    let _permit = SandboxPermit(&BUDGET);
    plugin_sandbox::run(source, input)
}

#[derive(Serialize)]
pub struct DisplayResult {
    tasks: Vec<Task>,
    views: Vec<PluginView>,
}

fn decode_plugin_output(id: &str, output: &str, tasks: &[Task]) -> Result<(Vec<String>, Option<PluginView>), String> {
    let result: PluginOutput = serde_json::from_str(output).map_err(|error| format!("插件 {id} 输出无效：{error}"))?;
    if result.order.len() != tasks.len() { return Err(format!("插件 {id} 返回的任务数量不匹配")); }
    let ids: HashSet<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
    let mut seen = HashSet::with_capacity(result.order.len());
    for task_id in &result.order {
        if !ids.contains(task_id.as_str()) || !seen.insert(task_id.as_str()) {
            return Err(format!("插件 {id} 返回了未知或重复任务 ID"));
        }
    }
    let view = result.view.map(|view| view.validate(id.to_owned(), &ids)).transpose()
        .map_err(|error| format!("插件 {id} 的视图无效：{error}"))?;
    Ok((result.order, view))
}

#[tauri::command]
pub fn get_evolution(state: State<'_, AppState>) -> Result<Version, String> {
    state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)
}

#[tauri::command]
pub fn list_versions(state: State<'_, AppState>) -> Result<Vec<Version>, String> {
    state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.list_versions().map_err(store_error)
}

#[tauri::command]
pub fn list_drafts(state: State<'_, AppState>) -> Result<Vec<Draft>, String> {
    state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.list_drafts().map_err(store_error)
}

#[tauri::command]
pub fn load_model_settings(state: State<'_, AppState>) -> Result<model_agent::ModelSettings, String> {
    model_agent::load_settings(&state.directory)
}

#[tauri::command]
pub fn save_model_settings(state: State<'_, AppState>, endpoint: String, model: String, api_key: Option<String>) -> Result<model_agent::ModelSettings, String> {
    model_agent::save_settings(&state.directory, endpoint.trim(), model.trim(), api_key.as_deref())
}

#[tauri::command]
pub fn clear_model_key() -> Result<(), String> { model_agent::clear_api_key() }

#[tauri::command]
pub async fn propose_evolution(state: State<'_, AppState>, request: String) -> Result<Draft, String> {
    let request = request.trim().to_owned();
    if request.is_empty() || request.len() > 16 * 1024 { return Err("请输入不超过 16 KiB 的改造需求".into()); }
    let active = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)?;
    let metadata = json!({"view":active.config.view,"fields":active.config.fields,"workflows":active.config.workflows,
        "reminders":active.config.reminders,"pluginIds":active.config.plugins.iter().map(|p| &p.id).collect::<Vec<_>>()});
    let timezone = iana_time_zone::get_timezone().map_err(|error| format!("无法读取设备时区：{error}"))?;
    let prompt = format!("{SYSTEM_PROMPT}\nCurrent configuration (not task data): {metadata}\nDevice timezone: {timezone}");
    let response = model_agent::propose(&state.directory, &prompt, &request).await?;
    if let Some(error) = response.get("error").and_then(Value::as_str) { return Err(error.to_owned()); }
    let changes: Vec<Change> = serde_json::from_value(response.get("changes").cloned().ok_or("模型没有返回 changes")?)
        .map_err(|error| format!("模型返回的变更格式无效：{error}"))?;
    if changes.is_empty() || changes.len() > 32 { return Err("模型必须返回 1 至 32 项变更".into()); }
    state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?
        .draft(request, active.id, changes).map_err(store_error)
}

fn validate_plugins(plugins: &[evolution_store::Plugin]) -> Result<(), String> {
    for plugin in plugins {
        if plugin.permissions != ["tasks.read"] {
            return Err(format!("插件 {} 申请了当前不可用的能力；目前仅支持 tasks.read", plugin.id));
        }
        let sample = json!({"tasks":[], "hour":12}).to_string();
        let output = run_plugin(&plugin.source, &sample).map_err(|error| format!("插件 {} 验证失败：{error}", plugin.id))?;
        decode_plugin_output(&plugin.id, &output, &[])?;
    }
    Ok(())
}

#[tauri::command]
pub async fn activate_draft(state: State<'_, AppState>, draft_id: String, expected_version: i64) -> Result<Version, String> {
    let plugins = {
        let evolution = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?;
        let draft = evolution.get_draft(&draft_id).map_err(store_error)?;
        if let Some(error) = &draft.error { return Err(format!("候选变更无效：{error}")); }
        draft.config.plugins
    };
    tauri::async_runtime::spawn_blocking(move || validate_plugins(&plugins)).await
        .map_err(|error| format!("插件验证进程失败：{error}"))??;
    state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?
        .activate(&draft_id, expected_version).map_err(store_error)
}

#[tauri::command]
pub async fn rollback_version(state: State<'_, AppState>, version_id: i64, expected_version: i64) -> Result<Version, String> {
    let plugins = {
        let evolution = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?;
        evolution.list_versions().map_err(store_error)?.into_iter().find(|version| version.id == version_id)
            .ok_or_else(|| "找不到要恢复的版本".to_string())?.config.plugins
    };
    tauri::async_runtime::spawn_blocking(move || validate_plugins(&plugins)).await
        .map_err(|error| format!("插件验证进程失败：{error}"))??;
    state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?
        .rollback(version_id, expected_version).map_err(store_error)
}

#[tauri::command]
pub async fn display_tasks(state: State<'_, AppState>) -> Result<DisplayResult, String> {
    let mut tasks = state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?.list_tasks().map_err(store_error)?;
    let active = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)?;
    let version_id = active.id;
    let plugins = active.config.plugins;
    if plugins.is_empty() { return Ok(DisplayResult { tasks, views: Vec::new() }); }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut views = Vec::new();
        for plugin in plugins {
            if plugin.permissions != ["tasks.read"] { return Err(format!("插件 {} 未获得任务读取权限", plugin.id)); }
            let input = json!({"tasks":tasks,"hour":Local::now().hour()}).to_string();
            let output = run_plugin(&plugin.source, &input).map_err(|error| format!("插件 {} 运行失败：{error}", plugin.id))?;
            let (order, view) = decode_plugin_output(&plugin.id, &output, &tasks)?;
            if let Some(view) = view { views.push(view); }
            let mut indexed: HashMap<String, Task> = tasks.into_iter().map(|task| (task.id.clone(), task)).collect();
            let mut sorted = Vec::with_capacity(order.len());
            for id in order { sorted.push(indexed.remove(&id).expect("plugin IDs were validated")); }
            tasks = sorted;
        }
        Ok::<_, String>(DisplayResult { tasks, views })
    }).await.map_err(|error| format!("插件进程失败：{error}"))??;
    let current_id = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)?.id;
    if current_id != version_id { return Err("插件执行期间应用版本发生变化，请重新加载".into()); }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    fn prepare_worker() {
        static PREPARE: std::sync::Once = std::sync::Once::new();
        PREPARE.call_once(|| {
            let executable = std::env::current_exe().unwrap();
            let profile = executable.parent().unwrap().parent().unwrap();
            let worker = profile.join("plugin-sandbox-worker.exe");
            assert!(worker.is_file(), "run npm run prepare:worker:dev before tests");
            std::fs::copy(worker, executable.parent().unwrap().join("plugin-sandbox-worker.exe")).unwrap();
        });
    }


    #[test]
    fn sandbox_budget_limits_concurrency_and_rate() {
        let mut budget = SandboxBudget { recent: VecDeque::new(), running: 0 };
        let now = Instant::now();
        for _ in 0..4 { budget.acquire(now).unwrap(); }
        assert!(budget.acquire(now).is_err());
        budget.running = 0;
        for _ in 4..120 { budget.acquire(now).unwrap(); budget.running -= 1; }
        assert!(budget.acquire(now).is_err());
        budget.acquire(now + Duration::from_secs(60)).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn versioned_workflow_and_new_code_survive_reopen() {
        use evolution_store::{Field, FieldType, Plugin, View, ViewKind, Workflow, WorkflowEvent};
        use todo_core::{NewTask, Store};

        prepare_worker();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite3");
        let mut tasks = Store::open(&path).unwrap();
        let read = tasks.create_task(NewTask { title: "read advanced".into(), description: String::new(), project: "books".into(), due_at: None, custom_fields: json!({"energy":2}).as_object().unwrap().clone() }).unwrap();
        let short = tasks.create_task(NewTask { title: "x".into(), description: String::new(), project: "work".into(), due_at: None, custom_fields: json!({"energy":1}).as_object().unwrap().clone() }).unwrap();
        let mut evolution = evolution_store::Store::open(&path).unwrap();
        let initial = evolution.active().unwrap();
        let plugin = Plugin { id: "title-length".into(), permissions: vec!["tasks.read".into()], source: "function run(input) { const sorted = input.tasks.slice().sort((a,b) => b.title.length-a.title.length); return { order: sorted.map(t => t.id), view: {label:'Title length',root:{type:'group',title:'Longest first',children:sorted.map(t => ({type:'task',taskId:t.id}))}} }; }".into() };
        let mut forbidden = plugin.clone();
        forbidden.permissions.push("network".into());
        assert!(validate_plugins(&[forbidden]).is_err());
        let changes = vec![
            Change::SetView { view: View { kind: ViewKind::Board, group_by: "project".into(), sort_field: None, sort_ascending: None, sort_after_hour: None } },
            Change::UpsertField { field: Field { key: "energy".into(), label: "Energy".into(), field_type: FieldType::Number, default: Some(json!(0)) } },
            Change::UpsertWorkflow { workflow: Workflow { id: "reading-notes".into(), event: WorkflowEvent::TaskCompleted, title_contains: Some("read".into()), project: None, create_title: "Notes: {{title}}".into() } },
            Change::UpsertPlugin { plugin },
        ];
        let draft = evolution.draft("board, energy, notes and title length".into(), initial.id, changes).unwrap();
        validate_plugins(&draft.config.plugins).unwrap();
        let activated = evolution.activate(&draft.id, initial.id).unwrap();
        tasks.set_task_completed(&read.id, true).unwrap();
        assert_eq!(evolution.process_events().unwrap().created, 1);
        assert_eq!(evolution.process_events().unwrap().created, 0);
        drop(evolution);
        drop(tasks);
        let tasks = Store::open(&path).unwrap().list_tasks().unwrap();
        let reopened = evolution_store::Store::open(&path).unwrap().active().unwrap();
        assert_eq!(reopened.id, activated.id);
        assert_eq!(reopened.config.view.kind, ViewKind::Board);
        assert_eq!(tasks.iter().find(|task| task.id == read.id).unwrap().custom_fields["energy"], 2);
        let notes = tasks.iter().find(|task| task.title == "Notes: read advanced").unwrap();
        let input = json!({"tasks":tasks, "hour":21}).to_string();
        let output = run_plugin(&reopened.config.plugins[0].source, &input).unwrap();
        let (order, view) = decode_plugin_output("title-length", &output, &tasks).unwrap();
        assert_eq!(order, vec![notes.id.clone(), read.id, short.id]);
        let view = serde_json::to_value(view.unwrap()).unwrap();
        assert_eq!(view["label"], "Title length");
        assert_eq!(view["root"]["children"][0]["taskId"], notes.id);
    }
    #[cfg(windows)]
    #[test]
    fn version_and_data_survive_separate_processes() {
        prepare_worker();
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("tasks.sqlite3");
        let executable = std::env::current_exe().unwrap();
        for phase in ["create", "verify-and-rollback", "verify-rollback"] {
            let output = std::process::Command::new(&executable)
                .args(["--ignored", "--exact", "evolution_commands::tests::cross_process_child", "--nocapture"])
                .env("EVOLVING_TODO_TEST_DATABASE", &database)
                .env("EVOLVING_TODO_TEST_PHASE", phase)
                .output().unwrap();
            assert!(output.status.success(), "{phase}: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"), "child fixture did not run: {phase}");
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "fixture invoked by version_and_data_survive_separate_processes"]
    fn cross_process_child() {
        use evolution_store::{Field, FieldType, Plugin, View, ViewKind, Workflow, WorkflowEvent};
        use todo_core::{NewTask, Store};

        let Some(path) = std::env::var_os("EVOLVING_TODO_TEST_DATABASE") else { return; };
        let phase = std::env::var("EVOLVING_TODO_TEST_PHASE").unwrap();
        let mut tasks = Store::open(&path).unwrap();
        let mut evolution = evolution_store::Store::open(&path).unwrap();
        match phase.as_str() {
            "create" => {
                let task = tasks.create_task(NewTask { title: "read a book".into(), description: String::new(), project: "books".into(), due_at: None, custom_fields: json!({"energy":1}).as_object().unwrap().clone() }).unwrap();
                let initial = evolution.active().unwrap();
                let plugin = Plugin { id: "custom-view".into(), permissions: vec!["tasks.read".into()], source: "function run(input) { return {order: input.tasks.map(t => t.id), view: {label:'Custom',root:{type:'group',title:'Tasks',children:input.tasks.map(t => ({type:'task',taskId:t.id}))}}}; }".into() };
                let draft = evolution.draft("change view, field, workflow and plugin".into(), initial.id, vec![
                    Change::SetView { view: View { kind: ViewKind::Board, group_by: "project".into(), sort_field: Some("energy".into()), sort_ascending: Some(true), sort_after_hour: Some(20) } },
                    Change::UpsertField { field: Field { key: "energy".into(), label: "Energy".into(), field_type: FieldType::Number, default: None } },
                    Change::UpsertWorkflow { workflow: Workflow { id: "notes".into(), event: WorkflowEvent::TaskCompleted, title_contains: Some("read".into()), project: None, create_title: "Notes: {{title}}".into() } },
                    Change::UpsertPlugin { plugin },
                ]).unwrap();
                validate_plugins(&draft.config.plugins).unwrap();
                evolution.activate(&draft.id, initial.id).unwrap();
                tasks.set_task_completed(&task.id, true).unwrap();
                assert_eq!(evolution.process_events().unwrap().created, 1);
            }
            "verify-and-rollback" => {
                let all = tasks.list_tasks().unwrap();
                let reading = all.iter().find(|task| task.title == "read a book").unwrap();
                assert!(reading.completed);
                assert_eq!(reading.custom_fields["energy"], 1);
                assert_eq!(all.iter().filter(|task| task.title == "Notes: read a book").count(), 1);
                assert_eq!(evolution.process_events().unwrap().created, 0);
                let active = evolution.active().unwrap();
                assert_eq!(active.config.view.kind, ViewKind::Board);
                assert_eq!(active.config.view.sort_field.as_deref(), Some("energy"));
                let output = run_plugin(&active.config.plugins[0].source, &json!({"tasks":all,"hour":21}).to_string()).unwrap();
                let (_, view) = decode_plugin_output("custom-view", &output, &all).unwrap();
                assert_eq!(view.unwrap().label, "Custom");
                let mut invalid = active.config.plugins[0].clone();
                invalid.source = "function run(input) {".into();
                let broken = evolution.draft("bad plugin".into(), active.id, vec![Change::UpsertPlugin { plugin: invalid }]).unwrap();
                assert!(validate_plugins(&broken.config.plugins).is_err());
                assert_eq!(evolution.active().unwrap().id, active.id);
                let first = evolution.list_versions().unwrap()[0].id;
                evolution.rollback(first, active.id).unwrap();
            }
            "verify-rollback" => {
                let active = evolution.active().unwrap();
                assert_eq!(active.config.view.kind, ViewKind::List);
                assert!(active.config.plugins.is_empty());
                let all = tasks.list_tasks().unwrap();
                assert_eq!(all.iter().find(|task| task.title == "read a book").unwrap().custom_fields["energy"], 1);
                assert_eq!(all.iter().filter(|task| task.title == "Notes: read a book").count(), 1);
            }
            _ => panic!("unknown test phase"),
        }
    }
}
