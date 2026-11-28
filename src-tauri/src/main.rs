mod agent_commands;
mod builtin_plugins;
mod calendar_store;
mod evolution_commands;
mod plugin_view;

use builtin_plugins::{BuiltinPluginState, BuiltinPlugins};
use calendar_store::{CalendarStore, ImportSummary};
use chrono::Utc;
use std::{fs, path::PathBuf, sync::{atomic::AtomicBool, Mutex}, thread, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State};
use todo_core::{NewTask, Store, Task, TaskList, UpdateTask};
use tauri_plugin_notification::NotificationExt;

struct AppState {
    store: Mutex<Store>,
    builtin_plugins: Mutex<BuiltinPlugins>,
    calendar: Mutex<CalendarStore>,
    evolution: Mutex<evolution_store::Store>,
    chat: Mutex<evolution_store::chat::ChatStore>,
    agent_busy: AtomicBool,
    reminders: Mutex<reminder_service::Store>,
    directory: PathBuf,
}

fn with_store<T>(state: &State<'_, AppState>, action: impl FnOnce(&mut Store) -> todo_core::Result<T>) -> Result<T, String> {
    let mut store = state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?;
    action(&mut store).map_err(|error| match error {
        todo_core::Error::ListNotFound(_) => "清单不存在或已被删除。".to_string(),
        todo_core::Error::InvalidListName => "清单名称不能为空且不能超过 100 个字符。".to_string(),
        todo_core::Error::DuplicateListName(name) => format!("清单“{name}”已存在。"),
        other => other.to_string(),
    })
}

#[tauri::command]
fn list_tasks(state: State<'_, AppState>) -> Result<Vec<Task>, String> {
    with_store(&state, |store| store.list_tasks())
}

#[tauri::command]
fn list_task_lists(state: State<'_, AppState>) -> Result<Vec<TaskList>, String> {
    with_store(&state, |store| store.list_task_lists())
}

#[tauri::command]
fn create_task_list(state: State<'_, AppState>, name: String) -> Result<TaskList, String> {
    with_store(&state, |store| store.create_task_list(&name))
}

#[tauri::command]
fn rename_task_list(state: State<'_, AppState>, id: String, name: String) -> Result<TaskList, String> {
    with_store(&state, |store| store.rename_task_list(&id, &name))
}

#[tauri::command]
fn delete_task_list(state: State<'_, AppState>, id: String) -> Result<(), String> {
    with_store(&state, |store| store.delete_task_list(&id))
}

#[tauri::command]
fn create_task(state: State<'_, AppState>, input: NewTask) -> Result<Task, String> {
    with_store(&state, |store| store.create_task(input))
}

#[tauri::command]
fn update_task(state: State<'_, AppState>, id: String, input: UpdateTask) -> Result<Task, String> {
    with_store(&state, |store| store.update_task(&id, input))
}

#[tauri::command]
fn set_task_completed(app: AppHandle, state: State<'_, AppState>, id: String, completed: bool) -> Result<Task, String> {
    let task = with_store(&state, |store| store.set_task_completed(&id, completed))?;
    let report = state.evolution.lock().map_err(|_| "任务已保存，但工作流数据库暂时不可用".to_string())?
        .process_events().map_err(|error| format!("任务已保存，但工作流执行失败：{error}"))?;
    if report.created > 0 {
        if let Err(error) = app.emit("tasks-changed", ()) { eprintln!("通知任务界面刷新失败：{error}"); }
    }
    Ok(task)
}

#[tauri::command]
fn delete_task(state: State<'_, AppState>, id: String) -> Result<(), String> {
    with_store(&state, |store| store.delete_task(&id))
}

#[tauri::command]
fn list_builtin_plugins(state: State<'_, AppState>) -> Result<Vec<BuiltinPluginState>, String> {
    state.builtin_plugins.lock().map_err(|_| "内置插件状态暂时不可用".to_string())?.list()
}

#[tauri::command]
fn set_builtin_plugin_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> Result<BuiltinPluginState, String> {
    state.builtin_plugins.lock().map_err(|_| "内置插件状态暂时不可用".to_string())?.set_enabled(&id, enabled)
}

#[tauri::command]
fn import_calendar(
    state: State<'_, AppState>,
    source: String,
    content: String,
    timezone: String,
    window_start: String,
    window_end: String,
) -> Result<ImportSummary, String> {
    builtin_plugins::with_calendar(&state.builtin_plugins, &state.calendar, |calendar| {
        let report = calendar_import::parse_ics(&content, &window_start, &window_end, &timezone)?;
        calendar.import(&source, report, Utc::now())
    })?.ok_or_else(|| "日历插件已停用".to_string())
}

#[tauri::command]
fn reminder_attempts(state: State<'_, AppState>) -> Result<Vec<reminder_service::Attempt>, String> {
    state.reminders.lock().map_err(|_| "提醒记录暂时不可用".to_string())?.list_attempts()
}

fn check_schedules(app: &AppHandle) {
    let state = app.state::<AppState>();
    match builtin_plugins::with_calendar(&state.builtin_plugins, &state.calendar, |calendar| calendar.create_due(Utc::now())) {
        Ok(Some(count)) if count > 0 => {
            if let Err(error) = app.emit("tasks-changed", ()) { eprintln!("通知任务界面刷新失败：{error}"); }
        }
        Err(error) => eprintln!("日历准备任务处理失败：{error}"),
        _ => {}
    };
    let rules = match state.evolution.lock() {
        Ok(mut evolution) => {
            match evolution.process_events() {
                Ok(report) if report.created > 0 => {
                    if let Err(error) = app.emit("tasks-changed", ()) { eprintln!("通知任务界面刷新失败：{error}"); }
                }
                Err(error) => eprintln!("处理待重试的工作流失败：{error}"),
                _ => {}
            }
            match evolution.active() {
                Ok(version) => version.config.reminders,
                Err(error) => { eprintln!("读取提醒规则失败：{error}"); return; }
            }
        }
        Err(_) => { eprintln!("版本数据库暂时不可用"); return; }
    };
    let notices = match state.reminders.lock() {
        Ok(mut reminders) => match reminders.claim_due(&rules, Utc::now()) {
            Ok(notices) => notices,
            Err(error) => { eprintln!("处理提醒失败：{error}"); return; }
        },
        Err(_) => { eprintln!("提醒数据库暂时不可用"); return; }
    };
    for notice in notices {
        let result = app.notification().builder().title(&notice.label)
            .body(format!("你有 {} 项逾期待办。", notice.overdue_count)).show();
        match state.reminders.lock() {
            Ok(mut reminders) => {
                let recorded = match result {
                    Ok(()) => reminders.mark_sent(&notice.reminder_id, notice.date),
                    Err(error) => reminders.mark_failed(&notice.reminder_id, notice.date, &error.to_string()),
                };
                if let Err(error) = recorded { eprintln!("保存提醒结果失败：{error}"); }
            }
            Err(_) => eprintln!("提醒记录暂时不可用，投递结果未知"),
        }
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let directory = app.path().app_data_dir()?;
            fs::create_dir_all(&directory)?;
            let database = directory.join("tasks.sqlite3");
            let store = Store::open(&database)?;
            let builtin_plugins = Mutex::new(BuiltinPlugins::open(&database).map_err(std::io::Error::other)?);
            let calendar = Mutex::new(CalendarStore::open(&database).map_err(std::io::Error::other)?);
            builtin_plugins::with_calendar(&builtin_plugins, &calendar, |calendar| calendar.create_due(Utc::now()))
                .map_err(std::io::Error::other)?;
            let mut evolution = evolution_store::Store::open(&database)?;
            evolution.process_events()?;
            let reminders = reminder_service::Store::open(&database).map_err(std::io::Error::other)?;
            let chat = evolution_store::chat::ChatStore::open(&database).map_err(std::io::Error::other)?;
            app.manage(AppState {
                store: Mutex::new(store),
                builtin_plugins,
                calendar,
                evolution: Mutex::new(evolution),
                chat: Mutex::new(chat),
                agent_busy: AtomicBool::new(false),
                reminders: Mutex::new(reminders),
                directory,
            });
            let handle = app.handle().clone();
            thread::spawn(move || {
                check_schedules(&handle);
                loop {
                    thread::sleep(Duration::from_secs(30));
                    check_schedules(&handle);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_tasks,
            list_task_lists,
            create_task_list,
            rename_task_list,
            delete_task_list,
            create_task,
            update_task,
            set_task_completed,
            delete_task,
            list_builtin_plugins,
            set_builtin_plugin_enabled,
            import_calendar,
            reminder_attempts,
            evolution_commands::get_evolution,
            evolution_commands::list_versions,
            evolution_commands::list_drafts,
            evolution_commands::load_model_settings,
            evolution_commands::save_model_settings,
            evolution_commands::clear_model_key,
            agent_commands::get_agent_chat,
            agent_commands::send_agent_message,
            agent_commands::resolve_agent_tool,
            agent_commands::retry_agent_chat,
            agent_commands::clear_agent_chat,
            evolution_commands::activate_draft,
            evolution_commands::rollback_version,
            evolution_commands::display_tasks,
            evolution_commands::create_plugin_task
        ])
        .run(tauri::generate_context!())
        .expect("无法启动自进化待办");
}
