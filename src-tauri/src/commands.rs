use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use serde::Deserialize;
use serde_json::{json, Value};
use chrono::{Local, NaiveDate};

use crate::model::*;
use crate::store::DataStore;

pub type AppState = Arc<Mutex<DataStore>>;

pub fn broadcast(app: &AppHandle, patch: Value) {
    let payload = json!({
        "source": "peer",
        "patch": patch
    });
    let _ = app.emit("data-changed", payload);
}

// The initiating window reloads after invoke resolves. Only peers receive the event.
fn broadcast_from(app: &AppHandle, sender: &tauri::Window, mut patch: Value) {
    // Task writes can change descendants and auto-planned ancestors as well as the target.
    if patch["action"].as_str().is_some_and(|action| action.starts_with("TASK")) {
        patch["reloadTasks"] = json!(true);
    }
    let payload = json!({ "source": "peer", "patch": patch });
    for (label, _) in app.webview_windows() {
        if label != sender.label() { let _ = app.emit_to(label, "data-changed", payload.clone()); }
    }
}

#[tauri::command]
pub fn window_hide(window: tauri::Window) -> Result<(), String> {
    if window.label() == "widget" {
        flush_widget_bounds_for_window(&window);
    }
    window.hide().map_err(|e| e.to_string())
}

// ==================== Tasks ====================
#[tauri::command]
pub fn tasks_get_all(state: State<AppState>) -> Result<Vec<Task>, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.get_all_tasks())
}

#[tauri::command]
pub fn tasks_get_active(state: State<AppState>) -> Result<Vec<Task>, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.get_active_tasks())
}

#[tauri::command]
pub fn tasks_get_completed(state: State<AppState>) -> Result<Vec<Task>, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.get_completed_tasks())
}

#[tauri::command]
pub fn tasks_create(app: AppHandle, window: tauri::Window, state: State<AppState>, task: Task) -> Result<Task, String> {
    let res = {
        let mut store = state.lock().unwrap();
        store.create_task(task)?
    };
    broadcast_from(&app, &window, json!({ "action": "TASK_CREATED", "payload": res }));
    Ok(res)
}

#[tauri::command]
pub fn tasks_batch_create(app: AppHandle, window: tauri::Window, state: State<AppState>, tasks: Vec<Task>) -> Result<Vec<Task>, String> {
    let res = {
        let mut store = state.lock().unwrap();
        store.batch_create_tasks(tasks)?
    };
    broadcast_from(&app, &window, json!({ "action": "TASKS_BATCH_CREATED" }));
    Ok(res)
}

#[tauri::command]
pub fn tasks_update(app: AppHandle, window: tauri::Window, state: State<AppState>, id: String, updates: Value) -> Result<Task, String> {
    let res = {
        let mut store = state.lock().unwrap();
        store.update_task(&id, updates)?
    };
    broadcast_from(&app, &window, json!({ "action": "TASK_UPDATED", "id": id, "payload": res }));
    Ok(res)
}

#[tauri::command]
pub fn tasks_delete(app: AppHandle, window: tauri::Window, state: State<AppState>, id: String) -> Result<Value, String> {
    let res = {
        let mut store = state.lock().unwrap();
        store.delete_task(&id)?
    };
    let payload = json!({ "deleted": res.clone(), "promoted": [], "promotedTasks": [] });
    broadcast_from(&app, &window, json!({ "action": "TASK_DELETED", "id": id, "payload": payload.clone() }));
    Ok(payload)
}

#[tauri::command]
pub fn tasks_complete(app: AppHandle, window: tauri::Window, state: State<AppState>, id: String) -> Result<Vec<Task>, String> {
    let mut store = state.lock().unwrap();
    let (target, affected) = store.complete_task(&id)?;
    let mut all_completed = vec![target];
    all_completed.extend(affected);
    let ids: Vec<String> = all_completed.iter().map(|t| t.id.clone()).collect();
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASK_COMPLETED", "id": id, "payload": { "ids": ids } }));
    Ok(all_completed)
}

#[tauri::command]
pub fn tasks_uncomplete(app: AppHandle, window: tauri::Window, state: State<AppState>, id: String) -> Result<Task, String> {
    let mut store = state.lock().unwrap();
    let res = store.uncomplete_task(&id)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASK_UNCOMPLETED", "id": id, "payload": res }));
    Ok(res)
}

#[tauri::command]
pub fn tasks_batch_complete(app: AppHandle, window: tauri::Window, state: State<AppState>, ids: Vec<String>) -> Result<Vec<String>, String> {
    let mut store = state.lock().unwrap();
    let res = store.batch_complete_tasks(ids.clone())?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASKS_BATCH_COMPLETED", "ids": ids }));
    Ok(res)
}

#[tauri::command]
pub fn tasks_batch_uncomplete(app: AppHandle, window: tauri::Window, state: State<AppState>, ids: Vec<String>) -> Result<Vec<String>, String> {
    let mut store = state.lock().unwrap();
    let res = store.batch_uncomplete_tasks(ids.clone())?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASKS_BATCH_UNCOMPLETED", "ids": ids }));
    Ok(res)
}

#[tauri::command]
pub fn tasks_batch_delete(app: AppHandle, window: tauri::Window, state: State<AppState>, ids: Vec<String>) -> Result<usize, String> {
    let mut store = state.lock().unwrap();
    let count = store.batch_delete_tasks(ids.clone())?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASKS_BATCH_DELETED", "ids": ids }));
    Ok(count)
}

#[tauri::command]
pub fn tasks_batch_set_priority(app: AppHandle, window: tauri::Window, state: State<AppState>, ids: Vec<String>, priority: Option<String>) -> Result<usize, String> {
    let mut store = state.lock().unwrap();
    let count = store.batch_set_priority(ids.clone(), priority.as_deref())?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASKS_BATCH_PRIORITY", "ids": ids }));
    Ok(count)
}

#[tauri::command]
pub fn tasks_reorder(app: AppHandle, window: tauri::Window, state: State<AppState>, items: Vec<Value>) -> Result<bool, String> {
    let mut store = state.lock().unwrap();
    let res = store.reorder_tasks(items)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASK_REORDERED" }));
    Ok(res)
}

#[tauri::command]
pub fn tasks_cleanup(app: AppHandle, window: tauri::Window, state: State<AppState>) -> Result<Value, String> {
    let mut store = state.lock().unwrap();
    let count = store.cleanup_tasks()?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "TASKS_CLEANED" }));
    Ok(json!({ "removed": count }))
}

// ==================== Reports ====================
#[tauri::command]
pub fn reports_list(state: State<AppState>) -> Result<Vec<WeeklyReport>, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.list_reports())
}

#[tauri::command]
pub fn reports_get(state: State<AppState>, week_id: String) -> Result<Option<WeeklyReport>, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.get_report(&week_id))
}

#[tauri::command]
pub fn reports_generate(app: AppHandle, window: tauri::Window, state: State<AppState>, week_id: String) -> Result<WeeklyReport, String> {
    let mut store = state.lock().unwrap();
    let report = store.generate_report(&week_id)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "REPORT_GENERATED", "weekId": week_id }));
    Ok(report)
}

#[tauri::command]
pub fn reports_current_week_id() -> String {
    DataStore::current_week_id()
}

#[tauri::command]
pub fn reports_last_week_id() -> String {
    DataStore::last_week_id()
}

#[tauri::command]
pub fn reports_delete(app: AppHandle, window: tauri::Window, state: State<AppState>, week_id: String) -> Result<bool, String> {
    let mut store = state.lock().unwrap();
    let res = store.delete_report(&week_id)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "REPORT_DELETED", "weekId": week_id }));
    Ok(res)
}

#[tauri::command]
pub fn reports_update(app: AppHandle, window: tauri::Window, state: State<AppState>, week_id: String, updates: Value) -> Result<WeeklyReport, String> {
    let mut store = state.lock().unwrap();
    let res = store.update_report(&week_id, updates)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "REPORT_UPDATED", "weekId": week_id }));
    Ok(res)
}

// ==================== Clipboard ====================
#[tauri::command]
pub fn clipboard_write(app: AppHandle, text: String) -> Result<bool, String> {
    app.clipboard().write_text(text).map_err(|e| e.to_string())?;
    Ok(true)
}

// ==================== Config ====================
#[tauri::command]
pub fn config_get(state: State<AppState>) -> Result<AppConfig, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.get_config())
}

#[tauri::command]
pub fn config_update(app: AppHandle, window: tauri::Window, state: State<AppState>, updates: Value) -> Result<AppConfig, String> {
    let lang_updated = updates.get("language").is_some();
    let res = {
        let mut store = state.lock().unwrap();
        store.update_config(updates)?
    };
    if lang_updated {
        crate::update_tray_language(&app, &res.language);
    }
    broadcast_from(&app, &window, json!({ "action": "CONFIG_UPDATED", "payload": res }));
    Ok(res)
}

// ==================== Gantt ====================
#[tauri::command]
pub fn gantt_data(state: State<AppState>) -> Result<Vec<GanttTask>, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.get_gantt_data())
}

#[tauri::command]
pub fn gantt_request_save_path(app: AppHandle, window: tauri::Window) -> Result<Value, String> {
    let stamp = Local::now().format("%Y%m%d").to_string();
    let default_name = format!("甘特图-{}.png", stamp);

    let file_path = app.dialog()
        .file()
        .add_filter("PNG 图像", &["png"])
        .set_file_name(&default_name)
        .blocking_save_file();

    if let Some(path) = file_path {
        let local_path = path.as_path().ok_or("请选择本地文件路径")?.to_path_buf();
        let p_str = local_path.to_string_lossy().to_string();
        let token = crate::image_save::authorize(window.label(), local_path)?;
        Ok(json!({ "filePath": p_str, "token": token }))
    } else {
        Ok(json!({ "canceled": true }))
    }
}

#[tauri::command]
pub fn gantt_write_image_buffer(window: tauri::Window, file_path: String, data: Vec<u8>, token: Option<String>) -> Result<Value, String> {
    crate::image_save::write(window.label(), &file_path, &data, token.as_deref())?;
    Ok(json!({ "success": true, "path": file_path }))
}

#[tauri::command]
pub fn gantt_export_excel(
    app: AppHandle,
    state: State<AppState>,
    project_scope_ids: Option<Vec<String>>,
) -> Result<Value, String> {
    let stamp = Local::now().format("%Y%m%d").to_string();
    let default_name = format!("甘特图-{}.xlsx", stamp);

    let file_path = app.dialog()
        .file()
        .add_filter("Excel 工作簿", &["xlsx"])
        .set_file_name(&default_name)
        .blocking_save_file();

    if let Some(path) = file_path {
        let local_path = path.as_path().ok_or("请选择本地文件路径")?;
        let scope_ids = project_scope_ids.unwrap_or_default();
        let mut store = state.lock().unwrap();
        store.refresh_from_disk()?;
        let gantt_tasks = store.get_scoped_gantt_data(&scope_ids);
        drop(store);

        crate::xlsx_gantt::export_gantt_xlsx(local_path, &gantt_tasks)?;
        Ok(json!({
            "success": true,
            "path": local_path.to_string_lossy().to_string(),
            "count": gantt_tasks.len()
        }))
    } else {
        Ok(json!({ "canceled": true }))
    }
}

#[tauri::command]
pub fn gantt_export_csv(
    app: AppHandle,
    state: State<AppState>,
    project_scope_ids: Option<Vec<String>>,
) -> Result<Value, String> {
    let stamp = Local::now().format("%Y%m%d").to_string();
    let default_name = format!("甘特图-{}.csv", stamp);

    let file_path = app.dialog()
        .file()
        .add_filter("CSV 表格", &["csv"])
        .set_file_name(&default_name)
        .blocking_save_file();

    if let Some(path) = file_path {
        let local_path = path.as_path().ok_or("请选择本地文件路径")?;
        let scope_ids = project_scope_ids.unwrap_or_default();
        let mut store = state.lock().unwrap();
        store.refresh_from_disk()?;
        let gantt_tasks = store.get_scoped_gantt_data(&scope_ids);
        drop(store);

        let mut csv = String::from("\u{FEFF}"); // UTF-8 BOM
        csv.push_str("任务ID,任务内容,层级,开始日期,截止日期\n");
        let count = gantt_tasks.len();
        for t in gantt_tasks {
            csv.push_str(&format!(
                "\"{}\",\"{}\",{},\"{}\",\"{}\"\n",
                t.id,
                t.content.replace('"', "\"\""),
                t.level,
                t.start,
                t.end
            ));
        }

        std::fs::write(local_path, csv).map_err(|e| e.to_string())?;
        Ok(json!({
            "success": true,
            "path": local_path.to_string_lossy().to_string(),
            "count": count
        }))
    } else {
        Ok(json!({ "canceled": true }))
    }
}

// ==================== Auto Backups ====================
#[tauri::command]
pub fn backups_list(state: State<AppState>) -> Result<Vec<BackupEntry>, String> {
    let store = state.lock().unwrap();
    store.list_backups()
}

#[tauri::command]
pub fn backups_restore(
    app: AppHandle,
    window: tauri::Window,
    state: State<AppState>,
    id: String,
) -> Result<RestoreBackupResult, String> {
    let (res, lang) = {
        let mut store = state.lock().unwrap();
        let res = store.restore_backup(&id)?;
        let lang = store.get_config().language;
        (res, lang)
    };
    crate::update_tray_language(&app, &lang);
    broadcast_from(&app, &window, json!({ "action": "DATA_IMPORTED" }));
    Ok(res)
}

// ==================== Undo ====================
#[tauri::command]
pub fn undo_list(state: State<AppState>) -> Vec<Value> {
    state.lock().unwrap().undo_list().into_iter().rev().map(|label| json!({ "label": label })).collect()
}

#[tauri::command]
pub fn undo_can_undo(state: State<AppState>) -> bool {
    state.lock().unwrap().can_undo()
}

#[tauri::command]
pub fn undo_undo(app: AppHandle, window: tauri::Window, state: State<AppState>) -> Result<Value, String> {
    let mut store = state.lock().unwrap();
    let action = store.undo()?;
    let remaining = store.undo_stack.len();
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "DATA_UNDO", "restoredAction": action }));
    Ok(json!({ "ok": true, "label": action, "restoredAction": action, "remaining": remaining }))
}

#[tauri::command]
pub fn undo_clear(state: State<AppState>) {
    state.lock().unwrap().clear_undo();
}

// ==================== Debug ====================
#[tauri::command]
pub fn debug_data_path(state: State<AppState>) -> String {
    state.lock().unwrap().file_path.to_string_lossy().to_string()
}

// ==================== Dialog ====================
#[derive(Debug, Deserialize)]
pub struct ConfirmOptions {
    pub message: Option<String>,
    pub detail: Option<String>,
    pub title: Option<String>,
}

#[tauri::command]
pub fn dialog_confirm(app: AppHandle, options: Option<ConfirmOptions>) -> bool {
    let opts = options.unwrap_or(ConfirmOptions {
        message: Some("确定要执行此操作吗？".to_string()),
        detail: None,
        title: Some("确认操作".to_string()),
    });

    let title = opts.title.unwrap_or_else(|| "确认操作".to_string());
    let msg = opts.message.unwrap_or_else(|| "确定要继续吗？".to_string());
    let detail = opts.detail.unwrap_or_default();
    let full_msg = if detail.is_empty() { msg } else { format!("{}\n\n{}", msg, detail) };

    app.dialog()
        .message(full_msg)
        .title(title)
        .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancel)
        .blocking_show()
}

// ==================== Data Export / Import ====================
#[tauri::command]
pub fn data_export(app: AppHandle, state: State<AppState>) -> Result<Value, String> {
    let stamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let default_name = format!("数据备份-{}.json", stamp);

    let file_path = app.dialog()
        .file()
        .add_filter("JSON 数据文件", &["json"])
        .set_file_name(&default_name)
        .blocking_save_file();

    if let Some(path) = file_path {
        let mut store = state.lock().unwrap();
        store.refresh_from_disk()?;
        let snapshot = store.export_snapshot();
        let task_count = store.data.tasks.len();
        drop(store);
        let content = serde_json::to_string_pretty(&snapshot).map_err(|e| e.to_string())?;
        std::fs::write(path.as_path().ok_or("请选择本地文件路径")?, content).map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true, "path": path.to_string(), "tasks": task_count }))
    } else {
        Ok(json!({ "ok": false, "canceled": true }))
    }
}

#[tauri::command]
pub fn data_read_file(app: AppHandle) -> Result<Value, String> {
    let file_path = app.dialog()
        .file()
        .add_filter("JSON 数据文件", &["json"])
        .blocking_pick_file();

    if let Some(path) = file_path {
        let p_buf = path.as_path().ok_or("请选择本地文件路径")?;
        let raw = std::fs::read_to_string(p_buf).map_err(|e| e.to_string())?;
        let snapshot: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let task_count = snapshot.get("tasks").and_then(|t| t.as_array()).map(|a| a.len()).unwrap_or(0);
        Ok(json!({
            "ok": true,
            "path": path.to_string(),
            "snapshot": snapshot,
            "taskCount": task_count
        }))
    } else {
        Ok(json!({ "ok": false, "canceled": true }))
    }
}

#[tauri::command]
pub fn data_import(app: AppHandle, window: tauri::Window, state: State<AppState>, snapshot: Value, mode: Option<String>) -> Result<Value, String> {
    let mut store = state.lock().unwrap();
    let m = mode.unwrap_or_else(|| "merge".to_string());
    let res = store.import_snapshot(snapshot, &m)?;
    let lang = store.get_config().language;
    drop(store);
    crate::update_tray_language(&app, &lang);
    broadcast_from(&app, &window, json!({ "action": "DATA_IMPORTED" }));
    Ok(res)
}

// ==================== Notes ====================
#[tauri::command]
pub fn notes_list(state: State<AppState>) -> Result<Vec<Note>, String> {
    let mut store = state.lock().unwrap();
    store.refresh_from_disk()?;
    Ok(store.get_notes())
}

#[tauri::command]
pub fn notes_create(app: AppHandle, window: tauri::Window, state: State<AppState>, input: Value) -> Result<Note, String> {
    let mut store = state.lock().unwrap();
    let note = store.create_note(input)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "NOTE_CREATED", "payload": note }));
    Ok(note)
}

#[tauri::command]
pub fn notes_update(app: AppHandle, window: tauri::Window, state: State<AppState>, id: String, updates: Value) -> Result<Note, String> {
    let mut store = state.lock().unwrap();
    let note = store.update_note(&id, updates)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "NOTE_UPDATED", "id": id, "payload": note }));
    Ok(note)
}

#[tauri::command]
pub fn notes_delete(app: AppHandle, window: tauri::Window, state: State<AppState>, id: String) -> Result<bool, String> {
    let mut store = state.lock().unwrap();
    let res = store.delete_note(&id)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "NOTE_DELETED", "id": id }));
    Ok(res)
}

#[tauri::command]
pub fn notes_reorder(app: AppHandle, window: tauri::Window, state: State<AppState>, items: Vec<Value>) -> Result<bool, String> {
    let mut store = state.lock().unwrap();
    let res = store.reorder_notes(items)?;
    drop(store);
    broadcast_from(&app, &window, json!({ "action": "NOTES_REORDERED" }));
    Ok(res)
}

// ==================== Widget Window Control ====================
static WIDGET_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn flush_widget_bounds_for_window(window: &tauri::Window) {
    if window.label() != "widget" { return; }
    let visible = window.is_visible().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(true);
    if !visible || minimized { return; }
    if let Ok(scale) = window.scale_factor() {
        if let (Ok(pos), Ok(size)) = (window.outer_position(), window.outer_size()) {
            let logical_pos = pos.to_logical::<f64>(scale);
            let logical_size = size.to_logical::<f64>(scale);
            save_widget_bounds(
                logical_pos.x,
                logical_pos.y,
                logical_size.width,
                logical_size.height,
            );
        }
    }
}

pub fn flush_widget_bounds_for_app(app: &AppHandle) {
    if let Some(widget) = app.get_webview_window("widget") {
        flush_widget_bounds_for_window(&widget.as_ref().window());
    }
}

#[tauri::command]
pub fn widget_toggle(app: AppHandle) -> Value {
    if let Some(widget) = app.get_webview_window("widget") {
        let is_visible = widget.is_visible().unwrap_or(false);
        if is_visible {
            flush_widget_bounds_for_window(&widget.as_ref().window());
            let _ = widget.hide();
            json!({ "open": false })
        } else {
            restore_widget_state(&app);
            let _ = widget.show();
            let _ = widget.set_focus();
            json!({ "open": true })
        }
    } else {
        json!({ "open": false })
    }
}

#[tauri::command]
pub fn widget_status(app: AppHandle) -> Value {
    if let Some(widget) = app.get_webview_window("widget") {
        let is_visible = widget.is_visible().unwrap_or(false);
        json!({ "open": is_visible })
    } else {
        json!({ "open": false })
    }
}

#[tauri::command]
pub fn widget_focus_main(app: AppHandle) -> Value {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
    json!({ "ok": true })
}

fn get_user_data_dir() -> std::path::PathBuf {
    crate::store::DataStore::resolve_data_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

fn get_hotkey_pref_file() -> std::path::PathBuf {
    get_user_data_dir().join("hotkey-pref.json")
}

fn get_widget_state_file() -> std::path::PathBuf {
    get_user_data_dir().join("widget-state.json")
}

pub fn get_saved_hotkey() -> String {
    let p = get_hotkey_pref_file();
    if p.exists() {
        if let Ok(content) = std::fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&content) {
                if let Some(k) = v.get("hotkey").and_then(|s| s.as_str()) {
                    return k.to_string();
                }
            }
        }
    }
    "CommandOrControl+Shift+M".to_string()
}

pub fn load_widget_state() -> Value {
    let _guard = WIDGET_STATE_LOCK.lock().unwrap();
    let p = get_widget_state_file();
    if p.exists() {
        if let Ok(content) = std::fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&content) {
                return v;
            }
        }
    }
    json!({ "isPinned": true, "width": 340, "height": 520 })
}

pub fn save_widget_bounds(x: f64, y: f64, width: f64, height: f64) {
    let _guard = WIDGET_STATE_LOCK.lock().unwrap();
    let p = get_widget_state_file();
    let mut state = json!({ "isPinned": true, "width": 340, "height": 520 });
    if p.exists() {
        if let Ok(content) = std::fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&content) {
                state = v;
            }
        }
    }
    if let Value::Object(ref mut map) = state {
        map.insert("x".to_string(), json!(x));
        map.insert("y".to_string(), json!(y));
        map.insert("width".to_string(), json!(width));
        map.insert("height".to_string(), json!(height));
    }
    let _ = std::fs::write(&p, serde_json::to_string(&state).unwrap_or_default());
}

pub fn restore_widget_state(app: &AppHandle) {
    if let Some(widget) = app.get_webview_window("widget") {
        let state = load_widget_state();
        let is_pinned = state.get("isPinned").and_then(|b| b.as_bool()).unwrap_or(true);
        let _ = widget.set_always_on_top(is_pinned);

        const DEFAULT_WIDTH: f64 = 340.0;
        const DEFAULT_HEIGHT: f64 = 520.0;
        let mut width = state.get("width").and_then(|n| n.as_f64()).unwrap_or(DEFAULT_WIDTH);
        let mut height = state.get("height").and_then(|n| n.as_f64()).unwrap_or(DEFAULT_HEIGHT);

        if width < 280.0 { width = DEFAULT_WIDTH; }
        if height < 400.0 { height = DEFAULT_HEIGHT; }

        let _ = widget.set_size(tauri::Size::Logical(tauri::LogicalSize::new(width, height)));

        let x = state.get("x").and_then(|n| n.as_f64());
        let y = state.get("y").and_then(|n| n.as_f64());

        if let (Some(px), Some(py)) = (x, y) {
            if let Ok(monitors) = widget.available_monitors() {
                let scale = widget.scale_factor().unwrap_or(1.0);
                let win_phys_x = px * scale;
                let win_phys_y = py * scale;
                let win_phys_w = width * scale;
                let win_phys_h = height * scale;

                let mut is_visible = false;
                for mon in &monitors {
                    let m_pos = mon.position();
                    let m_size = mon.size();
                    let mon_x = m_pos.x as f64;
                    let mon_y = m_pos.y as f64;
                    let mon_w = m_size.width as f64;
                    let mon_h = m_size.height as f64;

                    // Physical rectangle intersection: must have at least 50px overlap
                    let overlap_w = (win_phys_x + win_phys_w).min(mon_x + mon_w) - win_phys_x.max(mon_x);
                    let overlap_h = (win_phys_y + win_phys_h).min(mon_y + mon_h) - win_phys_y.max(mon_y);

                    if overlap_w >= 50.0 && overlap_h >= 50.0 {
                        is_visible = true;
                        break;
                    }
                }

                if is_visible {
                    let _ = widget.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(px, py)));
                } else if let Some(primary) = monitors.first() {
                    let p_scale = primary.scale_factor();
                    let p_pos = primary.position();
                    let p_size = primary.size();
                    let safe_x = (p_pos.x as f64 + (p_size.width as f64 - win_phys_w).max(0.0) / 2.0) / p_scale;
                    let safe_y = (p_pos.y as f64 + (p_size.height as f64 - win_phys_h).max(0.0) / 2.0) / p_scale;
                    let _ = widget.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(safe_x, safe_y)));
                }
            }
        }
    }
}

#[tauri::command]
pub fn widget_set_always_on_top(app: AppHandle, flag: bool) -> Value {
    let _guard = WIDGET_STATE_LOCK.lock().unwrap();
    let p = get_widget_state_file();
    let mut state = json!({ "isPinned": true, "width": 340, "height": 520 });
    if p.exists() {
        if let Ok(content) = std::fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&content) {
                state = v;
            }
        }
    }
    if let Value::Object(ref mut map) = state {
        map.insert("isPinned".to_string(), Value::Bool(flag));
    }
    let _ = std::fs::write(&p, serde_json::to_string(&state).unwrap_or_default());

    if let Some(widget) = app.get_webview_window("widget") {
        let _ = widget.set_always_on_top(flag);
        json!({ "ok": true, "isPinned": flag })
    } else {
        json!({ "ok": false })
    }
}

#[tauri::command]
pub fn widget_get_pinned(_app: AppHandle) -> bool {
    let state = load_widget_state();
    state.get("isPinned").and_then(|b| b.as_bool()).unwrap_or(true)
}

const HOTKEY_TRIGGER_COOLDOWN: std::time::Duration = std::time::Duration::from_millis(250);

struct HotkeyRuntimeState {
    /// Canonical string of the currently OS-registered shortcut, if any.
    registered_key: Option<String>,
    /// True while settings window is actively recording a new hotkey.
    paused: bool,
    /// Key to restore when exiting recording mode without saving a new key.
    paused_restore_key: Option<String>,
    /// Timestamp of the last accepted Pressed event for debounce.
    last_trigger_at: Option<std::time::Instant>,
}

impl HotkeyRuntimeState {
    const fn new() -> Self {
        Self {
            registered_key: None,
            paused: false,
            paused_restore_key: None,
            last_trigger_at: None,
        }
    }

    fn begin_pause(&mut self, fallback_key: String) -> Option<String> {
        if self.paused {
            return None;
        }
        let active = self.registered_key.clone();
        self.paused = true;
        self.paused_restore_key = active.clone().or(Some(fallback_key));
        active
    }

    fn take_resume_target(&mut self, fallback_key: String) -> Option<String> {
        if !self.paused && self.registered_key.is_some() {
            return None;
        }
        self.paused = false;
        self.paused_restore_key.take().or(Some(fallback_key))
    }

    fn mark_registered(&mut self, key: String) {
        self.registered_key = Some(key);
        self.paused = false;
        self.paused_restore_key = None;
    }

    fn mark_unregistered(&mut self) {
        self.registered_key = None;
    }
}

static HOTKEY_RUNTIME_LOCK: std::sync::Mutex<HotkeyRuntimeState> =
    std::sync::Mutex::new(HotkeyRuntimeState::new());

fn should_trigger_hotkey(
    last: &mut Option<std::time::Instant>,
    now: std::time::Instant,
    cooldown: std::time::Duration,
) -> bool {
    if let Some(prev) = *last {
        if now.duration_since(prev) < cooldown {
            return false;
        }
    }
    *last = Some(now);
    true
}

fn try_acquire_hotkey_trigger(cooldown: std::time::Duration) -> bool {
    let mut state = match HOTKEY_RUNTIME_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if state.paused {
        return false;
    }
    should_trigger_hotkey(&mut state.last_trigger_at, std::time::Instant::now(), cooldown)
}

fn normalize_hotkey_key(key: &str) -> String {
    key.split('+')
        .map(|part| {
            let trimmed = part.trim();
            if trimmed.eq_ignore_ascii_case("ctrl") {
                "CommandOrControl"
            } else {
                trimmed
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn is_reserved_hotkey(key: &str) -> bool {
    const RESERVED: [&str; 5] = [
        "alt+f4",
        "commandorcontrol+alt+delete",
        "printscreen",
        "control+alt+delete",
        "ctrl+alt+delete",
    ];
    let k_clean = key.replace(' ', "").to_lowercase();
    RESERVED.iter().any(|r| k_clean.contains(r))
}

fn validate_and_parse_hotkey(key: &str) -> Result<(String, Shortcut), String> {
    use std::str::FromStr;

    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("快捷键不能为空".to_string());
    }
    if is_reserved_hotkey(trimmed) {
        return Err(format!("快捷键 \"{}\" 为系统保留，不可设置", trimmed));
    }

    let norm_key = normalize_hotkey_key(trimmed);
    let shortcut = Shortcut::from_str(&norm_key)
        .map_err(|e| format!("快捷键格式无效 \"{}\": {}", trimmed, e))?;
    if shortcut.mods.is_empty() {
        return Err("快捷键需要修饰键 + 字母/数字/符号".to_string());
    }
    Ok((norm_key, shortcut))
}

fn register_shortcut_with_async_handler(
    app: &AppHandle,
    shortcut: Shortcut,
) -> Result<(), String> {
    let gs = app.global_shortcut();
    let app_handle = app.clone();
    gs.on_shortcut(shortcut, move |_app, _shortcut, event| {
        if event.state != ShortcutState::Pressed {
            return;
        }
        if !try_acquire_hotkey_trigger(HOTKEY_TRIGGER_COOLDOWN) {
            return;
        }
        // Dispatch off the hotkey callback / WM_HOTKEY path to avoid re-entrant window deadlocks.
        let app_for_task = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            let app_for_main = app_for_task.clone();
            let _ = app_for_task.run_on_main_thread(move || {
                let _ = widget_toggle(app_for_main);
            });
        });
    })
    .map_err(|e| format!("快捷键注册失败: {}", e))
}

fn unregister_single_if_present(app: &AppHandle, key: &str) {
    if let Ok((_, shortcut)) = validate_and_parse_hotkey(key) {
        let gs = app.global_shortcut();
        if gs.is_registered(shortcut) {
            if let Err(e) = gs.unregister(shortcut) {
                log::warn!("[hotkey] unregister failed for {}: {}", key, e);
            }
        }
    }
}

fn write_hotkey_pref_atomic(path: &std::path::Path, key: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建配置目录失败: {}", e))?;
    }
    let payload = serde_json::to_string(&json!({ "hotkey": key }))
        .map_err(|e| format!("序列化快捷键配置失败: {}", e))?;
    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, payload.as_bytes())
        .map_err(|e| format!("写入快捷键配置失败: {}", e))?;
    if let Err(rename_err) = std::fs::rename(&tmp_path, path) {
        // Fallback for Windows targets where rename over an existing file can fail.
        if let Err(write_err) = std::fs::write(path, payload.as_bytes()) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("保存快捷键配置失败: {} ({})", write_err, rename_err));
        }
        let _ = std::fs::remove_file(&tmp_path);
    }
    Ok(())
}

pub fn register_hotkey(app: &AppHandle, key: &str) -> Result<(), String> {
    // 1. Validate & parse BEFORE touching any currently registered shortcut.
    let (norm_key, new_shortcut) = validate_and_parse_hotkey(key)?;

    let prev_registered = {
        let state = match HOTKEY_RUNTIME_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.registered_key.clone()
    };

    // Already active? Just clear paused state idempotently.
    if prev_registered.as_deref() == Some(norm_key.as_str())
        && app.global_shortcut().is_registered(new_shortcut)
    {
        if let Ok(mut state) = HOTKEY_RUNTIME_LOCK.lock() {
            state.mark_registered(norm_key);
        }
        return Ok(());
    }

    // 2. Unregister only the previously registered key (avoid unregister_all(), which in
    //    tauri-plugin-global-shortcut 2.4.1 holds the shortcuts mutex across run_main_thread!).
    if let Some(ref prev_key) = prev_registered {
        unregister_single_if_present(app, prev_key);
    }

    // 3. Register new shortcut; rollback previous key if registration fails.
    if let Err(err) = register_shortcut_with_async_handler(app, new_shortcut) {
        let mut restored_key = None;
        if let Some(ref prev_key) = prev_registered {
            if let Ok((prev_norm, prev_shortcut)) = validate_and_parse_hotkey(prev_key) {
                if register_shortcut_with_async_handler(app, prev_shortcut).is_ok() {
                    restored_key = Some(prev_norm);
                }
            }
        }
        if let Ok(mut state) = HOTKEY_RUNTIME_LOCK.lock() {
            match restored_key {
                Some(k) => state.mark_registered(k),
                None => state.mark_unregistered(),
            }
        }
        return Err(err);
    }

    if let Ok(mut state) = HOTKEY_RUNTIME_LOCK.lock() {
        state.mark_registered(norm_key);
    }
    Ok(())
}

pub fn resume_hotkey_if_paused(app: &AppHandle) {
    let target = {
        let mut state = match HOTKEY_RUNTIME_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if !state.paused {
            return;
        }
        state.take_resume_target(get_saved_hotkey())
    };
    if let Some(key) = target {
        if let Err(e) = register_hotkey(app, &key) {
            log::warn!("[hotkey] resume failed for {}: {}", key, e);
        }
    }
}

// ==================== Hotkey ====================
#[tauri::command]
pub fn hotkey_pause(app: AppHandle) -> Value {
    let fallback = get_saved_hotkey();
    let active_to_unregister = {
        let mut state = match HOTKEY_RUNTIME_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.begin_pause(fallback)
    };

    if let Some(active_key) = active_to_unregister {
        unregister_single_if_present(&app, &active_key);
        if let Ok(mut state) = HOTKEY_RUNTIME_LOCK.lock() {
            state.mark_unregistered();
        }
    }

    json!({ "ok": true, "paused": true })
}

#[tauri::command]
pub fn hotkey_resume(app: AppHandle) -> Value {
    let fallback = get_saved_hotkey();
    let target = {
        let mut state = match HOTKEY_RUNTIME_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.take_resume_target(fallback)
    };

    match target {
        Some(key) => match register_hotkey(&app, &key) {
            Ok(()) => json!({ "ok": true, "paused": false, "hotkey": key }),
            Err(e) => json!({ "ok": false, "paused": false, "error": e }),
        },
        None => {
            let current = HOTKEY_RUNTIME_LOCK
                .lock()
                .ok()
                .and_then(|s| s.registered_key.clone())
                .unwrap_or_else(get_saved_hotkey);
            json!({ "ok": true, "paused": false, "hotkey": current })
        }
    }
}

#[tauri::command]
pub fn hotkey_set(app: AppHandle, key: String) -> Value {
    // Validate & parse first so invalid input never disturbs the active hotkey or saved pref.
    let (norm_key, _shortcut) = match validate_and_parse_hotkey(&key) {
        Ok(parsed) => parsed,
        Err(e) => return json!({ "ok": false, "error": e }),
    };

    let old_saved = get_saved_hotkey();
    let was_paused_restore = {
        let state = match HOTKEY_RUNTIME_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        state.paused_restore_key.clone()
    };
    let rollback_key = was_paused_restore.unwrap_or(old_saved);

    if let Err(e) = register_hotkey(&app, &norm_key) {
        // If we were paused before saving and register_hotkey had no previous active key,
        // ensure the previously saved key is restored.
        if rollback_key != norm_key {
            let _ = register_hotkey(&app, &rollback_key);
        }
        return json!({ "ok": false, "error": e });
    }

    let p = get_hotkey_pref_file();
    if let Err(e) = write_hotkey_pref_atomic(&p, &norm_key) {
        // Rollback OS registration so runtime state stays consistent with persisted pref.
        if rollback_key != norm_key {
            let _ = register_hotkey(&app, &rollback_key);
        }
        return json!({ "ok": false, "error": e });
    }

    json!({ "ok": true, "hotkey": norm_key })
}

#[tauri::command]
pub fn hotkey_get() -> Value {
    json!({ "hotkey": get_saved_hotkey() })
}

// ==================== Reminder ====================
const REMINDER_OVERDUE_LIST_CAP: usize = 50;

fn format_parent_chain(task: &Task, task_map: &std::collections::HashMap<&str, &Task>) -> String {
    let mut names: std::collections::VecDeque<&str> = std::collections::VecDeque::new();
    let mut cur = task;
    let mut guard: std::collections::HashSet<&str> = std::collections::HashSet::new();
    while let Some(ref pid) = cur.parent_id {
        if !guard.insert(cur.id.as_str()) {
            break;
        }
        let Some(&parent) = task_map.get(pid.as_str()) else {
            break;
        };
        names.push_front(parent.content.as_str());
        cur = parent;
    }
    names.push_back(task.content.as_str());
    match names.len() {
        0 => String::new(),
        1 => names[0].to_string(),
        2 => format!("{} › {}", names[0], names[1]),
        n => format!("{} › … › {}", names[0], names[n - 1]),
    }
}

fn reminder_rows(list: &[&Task], task_map: &std::collections::HashMap<&str, &Task>) -> Vec<Value> {
    list.iter()
        .map(|t| {
            json!({
                "id": t.id,
                "content": t.content,
                "deadline": t.deadline.as_deref().unwrap_or(""),
                "chain": format_parent_chain(t, task_map),
            })
        })
        .collect()
}

#[tauri::command]
pub fn reminder_get_payload(state: State<AppState>, opts: Value) -> Value {
    let mut store = state.lock().unwrap();
    let _ = store.refresh_from_disk();
    let all_tasks = store.get_all_tasks();
    let cfg = store.get_config();
    drop(store);

    let mode = match opts.get("mode").and_then(|v| v.as_str()) {
        Some("near") => "near",
        Some("overdue") => "overdue",
        _ => "full",
    };
    let use_scope = opts.get("useScope").and_then(|v| v.as_bool()).unwrap_or(false);
    let overdue_cap = opts
        .get("overdueCap")
        .and_then(|v| v.as_u64())
        .map(|n| n.min(1000) as usize)
        .unwrap_or(REMINDER_OVERDUE_LIST_CAP);
    let empty_cheer = opts
        .get("emptyCheer")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| mode == "full");

    let tasks: Vec<Task> = if use_scope {
        let scope_ids: Vec<String> = cfg
            .project_scope_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if scope_ids.is_empty() {
            all_tasks
        } else {
            let mut children: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
            for t in &all_tasks {
                if let Some(ref pid) = t.parent_id {
                    children.entry(pid.clone()).or_default().push(t.id.clone());
                }
            }
            let mut visible: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut stack: Vec<String> = scope_ids;
            while let Some(id) = stack.pop() {
                if !visible.insert(id.clone()) {
                    continue;
                }
                if let Some(kids) = children.get(&id) {
                    for kid in kids {
                        stack.push(kid.clone());
                    }
                }
            }
            all_tasks
                .into_iter()
                .filter(|t| visible.contains(&t.id))
                .collect()
        }
    } else {
        all_tasks
    };

    let task_map: std::collections::HashMap<&str, &Task> =
        tasks.iter().map(|t| (t.id.as_str(), t)).collect();

    let today_dt = Local::now().date_naive();
    let tomorrow_dt = today_dt + chrono::Duration::days(1);
    let today_str = today_dt.format("%Y-%m-%d").to_string();
    let tomorrow_str = tomorrow_dt.format("%Y-%m-%d").to_string();

    let mut bucket_today: Vec<&Task> = Vec::new();
    let mut bucket_tomorrow: Vec<&Task> = Vec::new();
    let mut bucket_overdue: Vec<&Task> = Vec::new();

    for t in &tasks {
        if t.completed {
            continue;
        }
        let Some(ref dl) = t.deadline else {
            continue;
        };
        let dl_trimmed = dl.trim();
        let Some(prefix) = dl_trimmed.get(..10) else {
            continue;
        };
        let Ok(dl_date) = NaiveDate::parse_from_str(prefix, "%Y-%m-%d") else {
            continue;
        };
        if dl_date == today_dt {
            bucket_today.push(t);
        } else if dl_date == tomorrow_dt {
            bucket_tomorrow.push(t);
        } else if dl_date < today_dt {
            bucket_overdue.push(t);
        }
    }

    bucket_overdue.sort_by(|a, b| {
        a.deadline
            .as_deref()
            .unwrap_or("")
            .cmp(b.deadline.as_deref().unwrap_or(""))
    });
    let by_order = |a: &&Task, b: &&Task| {
        let oa = a.order.as_ref().and_then(|v| v.as_f64()).unwrap_or(0.0);
        let ob = b.order.as_ref().and_then(|v| v.as_f64()).unwrap_or(0.0);
        oa.total_cmp(&ob)
    };
    bucket_today.sort_by(by_order);
    bucket_tomorrow.sort_by(by_order);

    let overdue_total = bucket_overdue.len();
    let overdue_shown_len = overdue_total.min(overdue_cap);
    let overdue_shown = &bucket_overdue[..overdue_shown_len];
    let overdue_more = overdue_total.saturating_sub(overdue_shown_len);

    let mut sections: Vec<Value> = Vec::new();
    if mode == "full" || mode == "near" {
        sections.push(json!({
            "key": "today",
            "title": "今天到期",
            "rows": reminder_rows(&bucket_today, &task_map),
        }));
        sections.push(json!({
            "key": "tomorrow",
            "title": "明天到期",
            "rows": reminder_rows(&bucket_tomorrow, &task_map),
        }));
    }
    if mode == "full" || mode == "overdue" {
        sections.push(json!({
            "key": "overdue",
            "title": "已逾期",
            "rows": reminder_rows(overdue_shown, &task_map),
            "more": overdue_more,
        }));
    }

    let total_near = bucket_today.len() + bucket_tomorrow.len();
    let total_all = total_near + overdue_total;
    let total_visible: usize = sections
        .iter()
        .filter_map(|s| s.get("rows").and_then(|r| r.as_array()).map(|a| a.len()))
        .sum();
    let headline_count = match mode {
        "near" => total_near,
        "overdue" => overdue_total,
        _ => total_all,
    };

    let is_en = cfg.language == "en-US";
    let empty_message: Option<&str> = if total_visible == 0 && (mode == "near" || overdue_more == 0) {
        if mode == "full" && empty_cheer {
            Some(if is_en { "All tasks are completed, time to wrap up!" } else { "所有任务都已完成，快下班吧！" })
        } else if mode == "near" {
            Some(if is_en { "No tasks due in the next two days" } else { "近两日没有到期任务" })
        } else if mode == "overdue" {
            Some(if is_en { "No overdue tasks" } else { "没有延期任务" })
        } else {
            Some(if is_en { "No tasks need attention" } else { "没有需要关注的任务" })
        }
    } else {
        None
    };

    json!({
        "mode": mode,
        "todayStr": today_str,
        "tomorrowStr": tomorrow_str,
        "sections": sections,
        "counts": {
            "today": bucket_today.len(),
            "tomorrow": bucket_tomorrow.len(),
            "overdue": overdue_total,
            "near": total_near,
            "all": headline_count,
        },
        "emptyMessage": empty_message,
        "emptyCheer": empty_cheer && mode == "full" && total_all == 0,
    })
}

#[tauri::command]
pub fn reminder_open_panel(app: AppHandle, opts: Value) -> Value {
    if let Some(reminder) = app.get_webview_window("reminder") {
        let _ = reminder.show();
        let _ = reminder.set_focus();
        let _ = app.emit("reminder-show", opts);
    }
    json!({ "ok": true })
}

#[tauri::command]
pub fn reminder_focus_task(app: AppHandle, id: String) -> Value {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
        let _ = app.emit("reminder-navigate-task", id);
    }
    json!({ "ok": true })
}

// ==================== App Info ====================
#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub fn app_update_tray_language(app: AppHandle, lang: String) -> Result<(), String> {
    crate::update_tray_language(&app, &lang);
    Ok(())
}

#[tauri::command]
pub fn app_open_settings(app: AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

// ==================== AI ====================
#[tauri::command]
pub fn ai_get_config() -> Result<crate::ai::AiConfigPublic, String> {
    let path = crate::ai::resolve_secrets_path();
    let config = crate::ai::load_ai_config(&path)?;
    Ok(config.to_public())
}

#[tauri::command]
pub fn ai_save_config(input: crate::ai::AiConfigInput) -> Result<crate::ai::AiConfigPublic, String> {
    let path = crate::ai::resolve_secrets_path();
    let mut config = crate::ai::load_ai_config(&path)?;
    config.apply_input(input);
    crate::ai::save_ai_config(&path, &config)?;
    Ok(config.to_public())
}

#[tauri::command]
pub async fn ai_test_connection(input: Option<crate::ai::AiConfigInput>) -> Result<String, String> {
    let path = crate::ai::resolve_secrets_path();
    let mut config = crate::ai::load_ai_config(&path)?;
    if let Some(inp) = input {
        config.apply_input(inp);
    }
    crate::ai::test_connection(&config).await
}

#[tauri::command]
pub async fn ai_list_models(input: Option<crate::ai::AiConfigInput>) -> Result<Vec<String>, String> {
    let path = crate::ai::resolve_secrets_path();
    let mut config = crate::ai::load_ai_config(&path)?;
    if let Some(inp) = input {
        config.apply_input(inp);
    }
    crate::ai::list_models(&config).await
}

#[tauri::command]
pub async fn ai_generate_weekly_report(
    state: State<'_, AppState>,
    week_id: Option<String>,
    report_text: Option<String>,
    language: Option<String>,
) -> Result<String, String> {
    let (config_lang, resolved_text) = {
        let mut store = state.lock().unwrap();
        store.refresh_from_disk()?;
        let cfg_lang = store.get_config().language;
        let text = if let Some(t) = report_text.filter(|s| !s.trim().is_empty()) {
            t
        } else if let Some(wid) = week_id.filter(|s| !s.trim().is_empty()) {
            let rep = store
                .get_report(&wid)
                .ok_or_else(|| format!("Weekly report '{}' not found", wid))?;
            let mut lines = vec![
                format!("Week: {} ({} ~ {})", rep.week_id, rep.start_date, rep.end_date),
                format!("Completed tasks: {}", rep.count),
            ];
            for e in &rep.entries {
                let parent = e
                    .parent_content
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|p| format!("[{}] ", p))
                    .unwrap_or_default();
                lines.push(format!("- {}{} ({})", parent, e.content, e.completed_at));
            }
            if let Some(notes) = rep.notes.as_deref().filter(|s| !s.trim().is_empty()) {
                lines.push(format!("Notes:\n{}", notes.trim()));
            }
            lines.join("\n")
        } else {
            return Err("weekId or reportText is required".to_string());
        };
        (cfg_lang, text)
    };
    let lang = crate::resolve_tray_language(
        language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&config_lang),
    );
    let ai_config = crate::ai::load_ai_config(&crate::ai::resolve_secrets_path())?;
    crate::ai::generate_weekly_report(&ai_config, &resolved_text, lang).await
}

#[tauri::command]
pub async fn ai_breakdown_task(
    state: State<'_, AppState>,
    task_id: Option<String>,
    task_content: Option<String>,
    task_notes: Option<String>,
    instruction: Option<String>,
    max_subtasks_depth: Option<usize>,
    max_tasks: Option<usize>,
    language: Option<String>,
) -> Result<crate::ai::BreakdownResult, String> {
    let (config_lang, resolved_content, resolved_notes) = {
        let mut store = state.lock().unwrap();
        store.refresh_from_disk()?;
        let cfg_lang = store.get_config().language;
        let found_task = task_id.as_deref().and_then(|id| {
            store.get_all_tasks().into_iter().find(|t| t.id == id)
        });
        let content = task_content
            .filter(|s| !s.trim().is_empty())
            .or_else(|| found_task.as_ref().map(|t| t.content.clone()))
            .ok_or_else(|| "Task content is required".to_string())?;
        let notes = task_notes.or_else(|| found_task.and_then(|t| t.notes));
        (cfg_lang, content, notes)
    };
    let lang = crate::resolve_tray_language(
        language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&config_lang),
    );
    let ai_config = crate::ai::load_ai_config(&crate::ai::resolve_secrets_path())?;
    crate::ai::breakdown_task(
        &ai_config,
        &resolved_content,
        resolved_notes.as_deref(),
        instruction.as_deref(),
        max_subtasks_depth.unwrap_or(2),
        max_tasks.unwrap_or(5),
        lang,
    )
    .await
}

#[tauri::command]
pub async fn ai_notes_to_tasks(
    state: State<'_, AppState>,
    note_id: Option<String>,
    note_content: Option<String>,
    language: Option<String>,
) -> Result<Vec<crate::ai::GeneratedTaskItem>, String> {
    let (config_lang, resolved_content) = {
        let mut store = state.lock().unwrap();
        store.refresh_from_disk()?;
        let cfg_lang = store.get_config().language;
        let content = if let Some(c) = note_content.filter(|s| !s.trim().is_empty()) {
            c
        } else if let Some(nid) = note_id.filter(|s| !s.trim().is_empty()) {
            let note = store
                .get_notes()
                .into_iter()
                .find(|n| n.id == nid)
                .ok_or_else(|| format!("Note '{}' not found", nid))?;
            if note.content.trim().is_empty() {
                return Err("Note content is empty".to_string());
            }
            note.content
        } else {
            return Err("noteId or noteContent is required".to_string());
        };
        (cfg_lang, content)
    };
    let lang = crate::resolve_tray_language(
        language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&config_lang),
    );
    let ai_config = crate::ai::load_ai_config(&crate::ai::resolve_secrets_path())?;
    crate::ai::notes_to_tasks(&ai_config, &resolved_content, lang).await
}

#[cfg(test)]
mod tests {
    use super::{
        is_reserved_hotkey, normalize_hotkey_key, should_trigger_hotkey, validate_and_parse_hotkey,
        HotkeyRuntimeState,
    };
    use std::str::FromStr;
    use std::time::{Duration, Instant};
    use tauri_plugin_global_shortcut::Shortcut;

    #[test]
    fn test_shortcuts() {
        assert!(Shortcut::from_str("CommandOrControl+Shift+M").is_ok());
        assert!(Shortcut::from_str("Ctrl+Shift+M").is_ok());
        assert!(Shortcut::from_str("Alt+M").is_ok());
        assert!(Shortcut::from_str("CommandOrControl+Shift+Digit1").is_ok());
        assert!(Shortcut::from_str("CommandOrControl+Shift+BracketLeft").is_ok());
        assert!(Shortcut::from_str("CommandOrControl+Shift+Equal").is_ok());
        assert!(Shortcut::from_str("CommandOrControl+Shift+Space").is_ok());

        // Shifted symbols are rejected by global-hotkey parser; frontend must send e.code names.
        assert!(Shortcut::from_str("CommandOrControl+Shift+!").is_err());
        assert!(Shortcut::from_str("CommandOrControl+Shift++").is_err());
        assert!(Shortcut::from_str("CommandOrControl+Shift+{").is_err());
    }

    #[test]
    fn test_normalize_and_validate_hotkey() {
        assert_eq!(normalize_hotkey_key("Ctrl+Shift+M"), "CommandOrControl+Shift+M");
        assert_eq!(normalize_hotkey_key("ctrl + Alt + KeyK"), "CommandOrControl+Alt+KeyK");
        assert_eq!(
            normalize_hotkey_key("CommandOrControl+Shift+BracketLeft"),
            "CommandOrControl+Shift+BracketLeft"
        );

        let (norm, parsed) = validate_and_parse_hotkey("ctrl+Shift+Digit1").expect("valid hotkey");
        assert_eq!(norm, "CommandOrControl+Shift+Digit1");
        assert!(!parsed.mods.is_empty());

        assert!(validate_and_parse_hotkey("").is_err());
        assert!(validate_and_parse_hotkey("KeyM").is_err(), "modifier required");
        assert!(validate_and_parse_hotkey("CommandOrControl+Shift").is_err(), "main key required");
        assert!(validate_and_parse_hotkey("Alt+F4").is_err(), "reserved hotkey rejected");
        assert!(is_reserved_hotkey("Ctrl + Alt + Delete"));
        assert!(!is_reserved_hotkey("CommandOrControl+Shift+KeyM"));
    }

    #[test]
    fn test_hotkey_state_machine_and_cooldown() {
        let mut state = HotkeyRuntimeState::new();
        state.mark_registered("CommandOrControl+Shift+KeyM".to_string());

        // First pause captures active key; second pause is idempotent.
        assert_eq!(
            state.begin_pause("CommandOrControl+Shift+M".to_string()),
            Some("CommandOrControl+Shift+KeyM".to_string())
        );
        state.mark_unregistered();
        assert_eq!(state.begin_pause("CommandOrControl+Shift+M".to_string()), None);

        // Resume restores captured key and second resume is idempotent.
        assert_eq!(
            state.take_resume_target("CommandOrControl+Shift+M".to_string()),
            Some("CommandOrControl+Shift+KeyM".to_string())
        );
        state.mark_registered("CommandOrControl+Shift+KeyM".to_string());
        assert_eq!(state.take_resume_target("CommandOrControl+Shift+M".to_string()), None);

        // Cooldown suppresses rapid repeat presses within window.
        let mut last = None;
        let t0 = Instant::now();
        let cooldown = Duration::from_millis(250);
        assert!(should_trigger_hotkey(&mut last, t0, cooldown));
        assert!(!should_trigger_hotkey(&mut last, t0 + Duration::from_millis(100), cooldown));
        assert!(should_trigger_hotkey(&mut last, t0 + Duration::from_millis(250), cooldown));
    }
}
