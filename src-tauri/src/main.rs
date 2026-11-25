mod calendar_store;
mod evolution_commands;
mod plugin_view;

use calendar_store::{CalendarStore, ImportSummary};
use chrono::Utc;
use std::{fs, path::PathBuf, sync::Mutex, thread, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State};
use todo_core::{NewTask, Store, Task, UpdateTask};
use tauri_plugin_notification::NotificationExt;

struct AppState {
    store: Mutex<Store>,
    calendar: Mutex<CalendarStore>,
    evolution: Mutex<evolution_store::Store>,
    reminders: Mutex<reminder_service::Store>,
    directory: PathBuf,
}

fn with_store<T>(state: &State<'_, AppState>, action: impl FnOnce(&mut Store) -> todo_core::Result<T>) -> Result<T, String> {
    let mut store = state.store.lock().map_err(|_| "任务数据库暂时不可用".to_string())?;
    action(&mut store).map_err(|error| error.to_string())
}

#[tauri::command]
fn list_tasks(state: State<'_, AppState>) -> Result<Vec<Task>, String> {
    with_store(&state, |store| store.list_tasks())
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
fn import_calendar(
    state: State<'_, AppState>,
    source: String,
    content: String,
    timezone: String,
    window_start: String,
    window_end: String,
) -> Result<ImportSummary, String> {
    let report = calendar_import::parse_ics(&content, &window_start, &window_end, &timezone)?;
    let mut calendar = state.calendar.lock().map_err(|_| "日历数据库暂时不可用".to_string())?;
    calendar.import(&source, report, Utc::now())
}

#[tauri::command]
fn reminder_attempts(state: State<'_, AppState>) -> Result<Vec<reminder_service::Attempt>, String> {
    state.reminders.lock().map_err(|_| "提醒记录暂时不可用".to_string())?.list_attempts()
}

fn check_schedules(app: &AppHandle) {
    let state = app.state::<AppState>();
    match state.calendar.lock() {
        Ok(mut calendar) => match calendar.create_due(Utc::now()) {
            Ok(count) if count > 0 => {
                if let Err(error) = app.emit("tasks-changed", ()) { eprintln!("通知任务界面刷新失败：{error}"); }
            }
            Err(error) => eprintln!("日历准备任务处理失败：{error}"),
            _ => {}
        },
        Err(_) => eprintln!("日历数据库暂时不可用"),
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
            let mut calendar = CalendarStore::open(&database).map_err(std::io::Error::other)?;
            calendar.create_due(Utc::now()).map_err(std::io::Error::other)?;
            let mut evolution = evolution_store::Store::open(&database)?;
            evolution.process_events()?;
            let reminders = reminder_service::Store::open(&database).map_err(std::io::Error::other)?;
            app.manage(AppState {
                store: Mutex::new(store),
                calendar: Mutex::new(calendar),
                evolution: Mutex::new(evolution),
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
            create_task,
            update_task,
            set_task_completed,
            delete_task,
            import_calendar,
            reminder_attempts,
            evolution_commands::get_evolution,
            evolution_commands::list_versions,
            evolution_commands::list_drafts,
            evolution_commands::load_model_settings,
            evolution_commands::save_model_settings,
            evolution_commands::clear_model_key,
            evolution_commands::propose_evolution,
            evolution_commands::activate_draft,
            evolution_commands::rollback_version,
            evolution_commands::display_tasks
        ])
        .run(tauri::generate_context!())
        .expect("无法启动自进化待办");
}
