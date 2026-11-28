use crate::{AppState, plugin_view::{PluginOutput, PluginView, TaskForm}};
use chrono::{Local, LocalResult, NaiveDate, SecondsFormat, TimeZone, Timelike, Utc};
use evolution_store::{Draft, FieldType, Plugin, Version};
#[cfg(test)]
use evolution_store::Change;
use serde::Serialize;
use serde_json::json;
use std::{collections::{HashMap, HashSet, VecDeque}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};
use tauri::State;
use todo_core::{NewTask, Task};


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

struct PluginRunResult {
    tasks: Vec<Task>,
    views: Vec<PluginView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayResult {
    tasks: Vec<Task>,
    views: Vec<PluginView>,
    version_id: i64,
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


fn plugin_can_create(plugin: &Plugin) -> Result<bool, String> {
    let mut read = false;
    let mut create = false;
    for permission in &plugin.permissions {
        match permission.as_str() {
            "tasks.read" if !read => read = true,
            "tasks.create" if !create => create = true,
            _ => return Err(format!("插件 {} 的权限无效：仅支持不重复的 tasks.read 和 tasks.create", plugin.id)),
        }
    }
    if !read { return Err(format!("插件 {} 必须声明 tasks.read 权限", plugin.id)); }
    Ok(create)
}

fn run_plugins(plugins: &[evolution_store::Plugin], mut tasks: Vec<Task>, hour: u32) -> Result<PluginRunResult, String> {
    let mut views = Vec::new();
    for plugin in plugins {
        let can_create = plugin_can_create(plugin)?;
        let input = json!({"tasks":tasks,"hour":hour}).to_string();
        let output = run_plugin(&plugin.source, &input).map_err(|error| format!("插件 {} 运行失败：{error}", plugin.id))?;
        let (order, view) = decode_plugin_output(&plugin.id, &output, &tasks)?;
        if let Some(view) = view {
            if view.root.has_form() && !can_create {
                return Err(format!("插件 {} 未获 tasks.create 权限，不能显示任务创建表单", plugin.id));
            }
            views.push(view);
        }
        let mut indexed: HashMap<String, Task> = tasks.into_iter().map(|task| (task.id.clone(), task)).collect();
        let mut sorted = Vec::with_capacity(order.len());
        for id in order { sorted.push(indexed.remove(&id).expect("plugin IDs were validated")); }
        tasks = sorted;
    }
    Ok(PluginRunResult { tasks, views })
}

fn validate_plugins(plugins: &[evolution_store::Plugin], tasks: Vec<Task>, hour: u32) -> Result<(), String> {
    if plugins.is_empty() { return Ok(()); }
    run_plugins(plugins, Vec::new(), hour)?;
    if !tasks.is_empty() { run_plugins(plugins, tasks, hour)?; }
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
    if !plugins.is_empty() {
        let tasks = state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?.list_tasks().map_err(store_error)?;
        let hour = Local::now().hour();
        tauri::async_runtime::spawn_blocking(move || validate_plugins(&plugins, tasks, hour)).await
            .map_err(|error| format!("插件验证进程失败：{error}"))??;
    }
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
    if !plugins.is_empty() {
        let tasks = state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?.list_tasks().map_err(store_error)?;
        let hour = Local::now().hour();
        tauri::async_runtime::spawn_blocking(move || validate_plugins(&plugins, tasks, hour)).await
            .map_err(|error| format!("插件验证进程失败：{error}"))??;
    }
    state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?
        .rollback(version_id, expected_version).map_err(store_error)
}

fn end_of_day<T: TimeZone>(timezone: &T, date: NaiveDate) -> Result<String, String> {
    let local = date.and_hms_opt(23, 59, 59).ok_or_else(|| "无法计算今日结束时间".to_string())?;
    let instant = match timezone.from_local_datetime(&local) {
        LocalResult::Single(instant) => instant,
        LocalResult::Ambiguous(a, b) => if a > b { a } else { b },
        LocalResult::None => return Err("本地时区不存在今日结束时间，请调整任务日期".into()),
    };
    Ok(instant.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn prepare_plugin_task(active: &Version, expected_version: i64, tasks: Vec<Task>, plugin_id: &str, expected_form: &TaskForm, title: String, hour: u32) -> Result<NewTask, String> {
    if active.id != expected_version { return Err("应用版本已变化，请重新加载页面".into()); }
    if title.trim().is_empty() || title.chars().count() > 500 {
        return Err("任务标题不能为空或超过 500 个字符".into());
    }
    let plugin = active.config.plugins.iter().find(|plugin| plugin.id == plugin_id)
        .ok_or_else(|| "插件已移除，请重新加载页面".to_string())?;
    if !plugin_can_create(plugin)? {
        return Err("插件没有创建任务的权限，请重新加载页面".into());
    }
    let result = run_plugins(&active.config.plugins, tasks, hour)?;
    let form = result.views.iter().find(|view| view.plugin_id == plugin_id)
        .and_then(|view| view.root.find_form(&expected_form.id))
        .ok_or_else(|| "插件表单已不存在，请重新加载页面".to_string())?;
    if form != expected_form {
        return Err("插件表单已变化，请重新加载页面".into());
    }
    for (key, value) in &form.defaults.custom_fields {
        let field = active.config.fields.iter().find(|field| field.key == *key)
            .ok_or_else(|| format!("自定义字段“{key}”未配置"))?;
        let valid = value.is_null() || match field.field_type {
            FieldType::Text => value.is_string(),
            FieldType::Number => value.is_number(),
            FieldType::Boolean => value.is_boolean(),
        };
        if !valid { return Err(format!("自定义字段“{key}”的值类型不正确")); }
    }
    Ok(NewTask {
        title,
        description: form.defaults.description.clone(),
        project: form.defaults.project.clone(),
        list_id: form.defaults.list_id.clone(),
        due_at: if form.defaults.due_at.as_deref() == Some("today") {
            Some(end_of_day(&Local, Local::now().date_naive())?)
        } else { form.defaults.due_at.clone() },
        custom_fields: form.defaults.custom_fields.clone(),
    })
}

#[tauri::command]
pub async fn create_plugin_task(state: State<'_, AppState>, plugin_id: String, expected_form: TaskForm, expected_version: i64, title: String) -> Result<Task, String> {
    let active = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)?;
    if active.id != expected_version { return Err("应用版本已变化，请重新加载页面".into()); }
    let tasks = state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?.list_tasks().map_err(store_error)?;
    let input = tauri::async_runtime::spawn_blocking(move || prepare_plugin_task(&active, expected_version, tasks, &plugin_id, &expected_form, title, Local::now().hour()))
        .await.map_err(|error| format!("插件进程失败：{error}"))??;
    let current_id = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)?.id;
    if current_id != expected_version { return Err("插件执行期间应用版本发生变化，请重新加载页面".into()); }
    state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?
        .create_task_if_version(input, expected_version)
        .map_err(|error| format!("无法创建任务，版本或任务数据可能已变化：{error}"))
}

#[tauri::command]
pub async fn display_tasks(state: State<'_, AppState>) -> Result<DisplayResult, String> {
    let tasks = state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?.list_tasks().map_err(store_error)?;
    let active = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)?;
    let version_id = active.id;
    let plugins = active.config.plugins;
    if plugins.is_empty() { return Ok(DisplayResult { tasks, views: Vec::new(), version_id }); }
    let result = tauri::async_runtime::spawn_blocking(move || run_plugins(&plugins, tasks, Local::now().hour()))
        .await.map_err(|error| format!("插件进程失败：{error}"))??;
    let current_id = state.evolution.lock().map_err(|_| "版本数据库暂时不可用".to_string())?.active().map_err(store_error)?.id;
    if current_id != version_id { return Err("插件执行期间应用版本发生变化，请重新加载".into()); }
    Ok(DisplayResult { tasks: result.tasks, views: result.views, version_id })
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
    fn end_of_day_converts_fixed_local_dates_to_utc() {
        let date = NaiveDate::from_ymd_opt(2030, 1, 1).unwrap();
        assert_eq!(end_of_day(&chrono::FixedOffset::east_opt(8 * 3600).unwrap(), date).unwrap(), "2030-01-01T15:59:59Z");
        assert_eq!(end_of_day(&chrono::FixedOffset::west_opt(5 * 3600).unwrap(), date).unwrap(), "2030-01-02T04:59:59Z");
    }

    #[test]
    fn plugin_permissions_require_unique_read_and_only_optional_create() {
        let mut plugin = Plugin { id: "p".into(), source: String::new(), permissions: vec!["tasks.read".into()] };
        assert!(!plugin_can_create(&plugin).unwrap());
        plugin.permissions = vec!["tasks.create".into(), "tasks.read".into()];
        assert!(plugin_can_create(&plugin).unwrap());
        for permissions in [vec![], vec!["tasks.create"], vec!["tasks.read", "tasks.read"],
            vec!["tasks.read", "tasks.create", "tasks.create"], vec!["tasks.read", "network"]] {
            plugin.permissions = permissions.into_iter().map(str::to_string).collect();
            assert!(plugin_can_create(&plugin).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn plugin_task_creation_checks_live_form_permissions_fields_and_version() {
        use evolution_store::{Field, Plugin};
        use todo_core::Store;

        prepare_worker();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite3");
        let mut tasks = Store::open(&path).unwrap();
        let list = tasks.create_task_list("Inbox").unwrap();
        let mut evolution = evolution_store::Store::open(&path).unwrap();
        let initial = evolution.active().unwrap();
        let node = json!({
            "type":"taskForm", "id":"quick-add", "placeholder":"Title", "submitLabel":"Add",
            "defaults":{"description":"details", "project":"work", "listId":list.id,
                "dueAt":"2030-01-01T12:00:00Z",
                "customFields":{"category":"temporary", "energy":2, "urgent":true, "optional":null}}
        });
        let parse_form = |node: &serde_json::Value| {
            let mut object = node.as_object().unwrap().clone();
            object.remove("type");
            serde_json::from_value::<TaskForm>(object.into()).unwrap()
        };
        let form = parse_form(&node);
        let source = |node: &serde_json::Value| format!(
            "function run(input) {{ return {{order:input.tasks.map(t=>t.id),view:{{label:'Quick',root:{node}}}}}; }}"
        );
        let plugin = Plugin { id:"quick".into(), permissions:vec!["tasks.create".into(), "tasks.read".into()], source:source(&node) };
        let field = |key: &str, field_type| Change::UpsertField { field: Field { key:key.into(), label:key.into(), field_type, default:None } };
        let draft = evolution.draft("add quick form".into(), initial.id, vec![
            field("category", FieldType::Text), field("energy", FieldType::Number),
            field("urgent", FieldType::Boolean), field("optional", FieldType::Text),
            Change::UpsertPlugin { plugin:plugin.clone() },
        ]).unwrap();
        validate_plugins(&draft.config.plugins, tasks.list_tasks().unwrap(), 12).unwrap();
        let active = evolution.activate(&draft.id, initial.id).unwrap();
        let prepare = |active: &Version, version, form: &TaskForm, title: &str, tasks: &Store| {
            prepare_plugin_task(active, version, tasks.list_tasks().unwrap(), "quick", form, title.into(), 12)
        };
        assert!(prepare(&active, active.id, &form, "  ", &tasks).is_err());
        assert!(prepare(&active, active.id, &form, &"x".repeat(501), &tasks).is_err());
        assert!(prepare(&active, active.id, &form, &"x".repeat(500), &tasks).is_ok());
        let mut altered = form.clone();
        altered.defaults.description = "forged".into();
        assert!(prepare(&active, active.id, &altered, "Task", &tasks).is_err());
        altered = form.clone();
        altered.id = "missing".into();
        assert!(prepare(&active, active.id, &altered, "Task", &tasks).is_err());
        assert!(prepare(&active, initial.id, &form, "Task", &tasks).is_err());
        let mut no_permission = plugin.clone();
        no_permission.permissions = vec!["tasks.read".into()];
        assert!(validate_plugins(&[no_permission.clone()], vec![], 12).is_err());
        let mut no_form = plugin.clone();
        no_form.source = "function run(input) { return {order:input.tasks.map(t=>t.id)}; }".into();
        let draft = evolution.draft("remove form".into(), active.id, vec![Change::UpsertPlugin { plugin:no_form }]).unwrap();
        let without_form = evolution.activate(&draft.id, active.id).unwrap();
        assert!(prepare(&without_form, without_form.id, &form, "Task", &tasks).is_err());
        assert!(prepare(&without_form, active.id, &form, "Task", &tasks).is_err());
        let draft = evolution.draft("remove permission".into(), without_form.id, vec![Change::UpsertPlugin { plugin:no_permission }]).unwrap();
        let revoked = evolution.activate(&draft.id, without_form.id).unwrap();
        assert!(prepare(&revoked, revoked.id, &form, "Task", &tasks).is_err());
        for bad_fields in [json!({"unknown":"value"}), json!({"energy":"wrong"})] {
            let mut bad_node = node.clone();
            bad_node["defaults"]["customFields"] = bad_fields;
            let mut bad_plugin = plugin.clone();
            bad_plugin.source = source(&bad_node);
            let bad_form = parse_form(&bad_node);
            let current = evolution.active().unwrap();
            let draft = evolution.draft("invalid field".into(), current.id, vec![Change::UpsertPlugin { plugin:bad_plugin }]).unwrap();
            let bad_version = evolution.activate(&draft.id, current.id).unwrap();
            assert!(prepare(&bad_version, bad_version.id, &bad_form, "Task", &tasks).is_err());
        }
        assert!(tasks.list_tasks().unwrap().is_empty());
        let current = evolution.active().unwrap();
        let draft = evolution.draft("restore form".into(), current.id, vec![Change::UpsertPlugin { plugin }]).unwrap();
        let restored = evolution.activate(&draft.id, current.id).unwrap();
        let input = prepare(&restored, restored.id, &form, "Task", &tasks).unwrap();
        let created = tasks.create_task_if_version(input, restored.id).unwrap();
        assert_eq!(created.title, "Task");
        assert_eq!(created.description, "details");
        assert_eq!(created.project, "work");
        assert_eq!(created.list_id.as_deref(), Some(list.id.as_str()));
        assert_eq!(created.due_at.as_deref(), Some("2030-01-01T12:00:00Z"));
        assert_eq!(created.custom_fields, form.defaults.custom_fields);
        let input = prepare(&restored, restored.id, &form, "stale", &tasks).unwrap();
        let draft = evolution.draft("revoke".into(), restored.id, vec![Change::RemovePlugin { id:"quick".into() }]).unwrap();
        let removed = evolution.activate(&draft.id, restored.id).unwrap();
        assert!(prepare(&removed, removed.id, &form, "stale", &tasks).is_err());
        assert!(prepare(&removed, restored.id, &form, "stale", &tasks).is_err());
        assert!(tasks.create_task_if_version(input, restored.id).is_err());
        assert_eq!(tasks.list_tasks().unwrap().len(), 1);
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
    fn plugin_update_validates_real_tasks_and_preserves_pipeline_and_rollback() {
        use evolution_store::Plugin;
        use todo_core::{NewTask, Store};

        prepare_worker();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite3");
        let mut tasks = Store::open(&path).unwrap();
        let first_task = tasks.create_task(NewTask { title: "Alpha".into(), description: "preserved".into(), project: "work".into(), list_id: None, due_at: None, custom_fields: json!({"legacy":42}).as_object().unwrap().clone() }).unwrap();
        let second_task = tasks.create_task(NewTask { title: "Zulu".into(), description: String::new(), project: "work".into(), list_id: None, due_at: None, custom_fields: Default::default() }).unwrap();
        let snapshot = tasks.list_tasks().unwrap();
        let mut evolution = evolution_store::Store::open(&path).unwrap();
        let initial = evolution.active().unwrap();
        let first = Plugin { id: "sort".into(), permissions: vec!["tasks.read".into()], source: "function run(input) { return {order: input.tasks.slice().sort((a,b) => a.title < b.title ? -1 : a.title > b.title ? 1 : 0).map(t => t.id)}; }".into() };
        let second = Plugin { id: "require-sorted".into(), permissions: vec!["tasks.read".into()], source: "function run(input) { if (input.tasks.length && input.tasks[0].title !== 'Alpha') throw new Error('wrong order'); return {order: input.tasks.map(t => t.id)}; }".into() };
        let draft = evolution.draft("add pipeline".into(), initial.id, vec![Change::UpsertPlugin { plugin: first.clone() }, Change::UpsertPlugin { plugin: second.clone() }]).unwrap();
        validate_plugins(&draft.config.plugins, snapshot.clone(), 12).unwrap();
        let before = evolution.activate(&draft.id, initial.id).unwrap();
        let mut updated = first.clone();
        updated.source = "function run(input) { const sorted = input.tasks.slice().sort((a,b) => a.title < b.title ? -1 : a.title > b.title ? 1 : 0); return {order: sorted.map(t => t.id)}; }".into();
        let draft = evolution.draft("update sort".into(), before.id, vec![Change::UpsertPlugin { plugin: updated.clone() }]).unwrap();
        assert_eq!(draft.config.plugins, vec![updated.clone(), second.clone()]);
        validate_plugins(&draft.config.plugins, snapshot.clone(), 12).unwrap();
        let after = evolution.activate(&draft.id, before.id).unwrap();
        assert_eq!(after.config.plugins, vec![updated.clone(), second.clone()]);
        let displayed = run_plugins(&after.config.plugins, snapshot.clone(), 12).unwrap();
        assert_eq!(displayed.tasks.iter().map(|task| &task.id).collect::<Vec<_>>(), vec![&first_task.id, &second_task.id]);
        let mut broken = updated;
        broken.source = "function run(input) { if (input.tasks.length) throw new Error('nonempty'); return {order: []}; }".into();
        let draft = evolution.draft("broken update".into(), after.id, vec![Change::UpsertPlugin { plugin: broken }]).unwrap();
        let error = validate_plugins(&draft.config.plugins, snapshot.clone(), 12).err().unwrap();
        assert!(error.contains("sort"), "{error}");
        assert_eq!(evolution.active().unwrap(), after);
        run_plugins(&evolution.active().unwrap().config.plugins, snapshot.clone(), 12).unwrap();
        validate_plugins(&before.config.plugins, snapshot.clone(), 12).unwrap();
        let restored = evolution.rollback(before.id, after.id).unwrap();
        assert_eq!(restored.config.plugins, vec![first, second]);
        run_plugins(&restored.config.plugins, snapshot, 12).unwrap();
        let retained = tasks.list_tasks().unwrap();
        let retained_first = retained.iter().find(|task| task.id == first_task.id).unwrap();
        assert_eq!(retained_first.description, "preserved");
        assert_eq!(retained_first.custom_fields["legacy"], 42);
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
        let read = tasks.create_task(NewTask { title: "read advanced".into(), description: String::new(), project: "books".into(), list_id: None, due_at: None, custom_fields: json!({"energy":2}).as_object().unwrap().clone() }).unwrap();
        let short = tasks.create_task(NewTask { title: "x".into(), description: String::new(), project: "work".into(), list_id: None, due_at: None, custom_fields: json!({"energy":1}).as_object().unwrap().clone() }).unwrap();
        let mut evolution = evolution_store::Store::open(&path).unwrap();
        let initial = evolution.active().unwrap();
        let plugin = Plugin { id: "title-length".into(), permissions: vec!["tasks.read".into()], source: "function run(input) { const sorted = input.tasks.slice().sort((a,b) => b.title.length-a.title.length); return { order: sorted.map(t => t.id), view: {label:'Title length',root:{type:'group',title:'Longest first',children:sorted.map(t => ({type:'task',taskId:t.id}))}} }; }".into() };
        let mut forbidden = plugin.clone();
        forbidden.permissions.push("network".into());
        assert!(validate_plugins(&[forbidden], tasks.list_tasks().unwrap(), 12).is_err());
        let changes = vec![
            Change::SetView { view: View { kind: ViewKind::Board, group_by: "project".into(), sort_field: None, sort_ascending: None, sort_after_hour: None } },
            Change::UpsertField { field: Field { key: "energy".into(), label: "Energy".into(), field_type: FieldType::Number, default: Some(json!(0)) } },
            Change::UpsertWorkflow { workflow: Workflow { id: "reading-notes".into(), event: WorkflowEvent::TaskCompleted, title_contains: Some("read".into()), project: None, create_title: "Notes: {{title}}".into() } },
            Change::UpsertPlugin { plugin },
        ];
        let draft = evolution.draft("board, energy, notes and title length".into(), initial.id, changes).unwrap();
        validate_plugins(&draft.config.plugins, tasks.list_tasks().unwrap(), 12).unwrap();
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
                let task = tasks.create_task(NewTask { title: "read a book".into(), description: String::new(), project: "books".into(), list_id: None, due_at: None, custom_fields: json!({"energy":1}).as_object().unwrap().clone() }).unwrap();
                let initial = evolution.active().unwrap();
                let plugin = Plugin { id: "custom-view".into(), permissions: vec!["tasks.read".into()], source: "function run(input) { return {order: input.tasks.map(t => t.id), view: {label:'Custom',root:{type:'group',title:'Tasks',children:input.tasks.map(t => ({type:'task',taskId:t.id}))}}}; }".into() };
                let draft = evolution.draft("change view, field, workflow and plugin".into(), initial.id, vec![
                    Change::SetView { view: View { kind: ViewKind::Board, group_by: "project".into(), sort_field: Some("energy".into()), sort_ascending: Some(true), sort_after_hour: Some(20) } },
                    Change::UpsertField { field: Field { key: "energy".into(), label: "Energy".into(), field_type: FieldType::Number, default: None } },
                    Change::UpsertWorkflow { workflow: Workflow { id: "notes".into(), event: WorkflowEvent::TaskCompleted, title_contains: Some("read".into()), project: None, create_title: "Notes: {{title}}".into() } },
                    Change::UpsertPlugin { plugin },
                ]).unwrap();
                validate_plugins(&draft.config.plugins, tasks.list_tasks().unwrap(), 12).unwrap();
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
                assert!(validate_plugins(&broken.config.plugins, all.clone(), 12).is_err());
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
