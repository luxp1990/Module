use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Timelike, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::model::*;

#[cfg(test)]
#[path = "store_audit_tests.rs"]
mod audit_tests;

pub const MAX_TASK_LEVEL: usize = 4;
pub const MAX_DAILY_BACKUPS: usize = 10;
pub const MAX_PRE_CHANGE_BACKUPS: usize = 5;

#[cfg(test)]
thread_local! { static DEADLINE_SNAPSHOTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

static BACKUP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveBackupMode {
    Normal,
    PreImport,
}

pub struct DataStore {
    pub file_path: PathBuf,
    pub data: AppData,
    pub undo_stack: Vec<UndoEntry>,
    pub(crate) disk_revision: Option<Vec<u8>>,
    pub(crate) pending_external_sync: bool,
}

impl DataStore {
    pub fn new() -> Self {
        let file_path = Self::resolve_data_path();
        let mut store = Self::for_path(file_path);
        store.load();
        store.pending_external_sync = false;
        store
    }

    pub fn for_path(file_path: PathBuf) -> Self {
        Self {
            file_path,
            data: AppData::default(),
            undo_stack: Vec::new(),
            disk_revision: None,
            pending_external_sync: false,
        }
    }

    pub fn resolve_data_path() -> PathBuf {
        // Same override as the Node bridge, also useful for isolated diagnostics.
        if let Some(path) = std::env::var_os("MODULE_DATA_PATH").filter(|p| !p.is_empty()) {
            return PathBuf::from(path);
        }
        let appdata = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        let p1 = appdata.join("task-manager").join("tasks-data.json");
        if p1.exists() {
            return p1;
        }
        let p2 = appdata.join("Module").join("tasks-data.json");
        if p2.exists() {
            return p2;
        }
        p1
    }

    pub fn load(&mut self) {
        // A failed load must not reset data or bless unreadable bytes as a writable revision.
        if let Err(error) = self.refresh_from_disk() {
            log::error!("{}", error);
        }
    }

    pub fn parse_and_validate_app_data(bytes: &[u8]) -> Result<AppData, String> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|e| format!("JSON 格式无效: {}", e))?;
        let obj = value
            .as_object()
            .ok_or_else(|| "数据顶层必须是 JSON 对象".to_string())?;
        if !obj.get("tasks").is_some_and(Value::is_array) {
            return Err("数据缺少有效的 tasks 数组".to_string());
        }
        let data: AppData = serde_json::from_value(value)
            .map_err(|e| format!("数据结构无效: {}", e))?;
        Self::validate_tasks(&data.tasks)?;
        Ok(data)
    }

    pub fn refresh_from_disk(&mut self) -> Result<(), String> {
        let bytes = match fs::read(&self.file_path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && self.disk_revision.is_none() => return Ok(()),
            Err(e) => return Err(format!("无法读取任务数据（{}），已保留原文件: {}", self.file_path.display(), e)),
        };
        if self.disk_revision.as_ref() != Some(&bytes) {
            let data = Self::parse_and_validate_app_data(&bytes).map_err(|e| {
                format!(
                    "任务数据格式无效（{}），已保留原文件且禁止覆盖，请修复文件或恢复备份: {}",
                    self.file_path.display(),
                    e
                )
            })?;
            self.data = data;
            self.disk_revision = Some(bytes);
            // Old history could overwrite another process's completed work.
            self.undo_stack.clear();
            self.pending_external_sync = true;
        }
        Ok(())
    }

    pub fn check_external_sync(&mut self) -> Result<bool, String> {
        self.refresh_from_disk()?;
        Ok(std::mem::take(&mut self.pending_external_sync))
    }

    pub fn backup_dir_for(file_path: &Path) -> PathBuf {
        let parent = file_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stem = file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("data");
        let safe_stem: String = stem
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let safe_stem = if safe_stem.is_empty() {
            "data".to_string()
        } else {
            safe_stem
        };

        let mut normalized = file_path.to_string_lossy().replace('\\', "/");
        if cfg!(windows) {
            normalized = normalized.to_lowercase();
        }
        let mut hash: u64 = 0xcbf29ce484222325;
        for b in normalized.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        parent
            .join("backups")
            .join(format!("{}-{:08x}", safe_stem, hash as u32))
    }

    pub fn backup_dir(&self) -> PathBuf {
        Self::backup_dir_for(&self.file_path)
    }

    pub fn validate_backup_id(id: &str) -> Result<&'static str, String> {
        if id.is_empty()
            || id.contains('/')
            || id.contains('\\')
            || id.contains("..")
            || id.contains('\0')
            || id.ends_with(".tmp")
            || !id.ends_with(".json")
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err("无效的备份文件名".to_string());
        }

        if let Some(rest) = id.strip_prefix("daily-") {
            if rest.len() > 11
                && rest.as_bytes()[10] == b'_'
                && NaiveDate::parse_from_str(&rest[..10], "%Y-%m-%d").is_ok()
            {
                return Ok("daily");
            }
            return Err("无效的备份文件名".to_string());
        }
        if id.starts_with("pre-import-") {
            return Ok("pre-import");
        }
        if id.starts_with("pre-restore-") {
            return Ok("pre-restore");
        }
        Err("无效的备份文件名".to_string())
    }

    fn backup_sort_key(filename: &str) -> String {
        if let Some(rest) = filename.strip_prefix("daily-") {
            if rest.len() >= 10 {
                return format!("{}{}", rest[..10].replace('-', ""), &rest[10..]);
            }
        }
        if let Some(rest) = filename.strip_prefix("pre-import-") {
            return rest.to_string();
        }
        if let Some(rest) = filename.strip_prefix("pre-restore-") {
            return rest.to_string();
        }
        filename.to_string()
    }

    fn make_backup_filename(kind: &str) -> String {
        let now = Local::now();
        let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed) % 10000;
        let short_id = Uuid::new_v4().simple().to_string();
        let short = &short_id[..6];
        match kind {
            "daily" => format!(
                "daily-{}_{}-{:04}-{}.json",
                now.format("%Y-%m-%d"),
                now.format("%H%M%S%3f"),
                seq,
                short
            ),
            "pre-import" => format!(
                "pre-import-{}_{}-{:04}-{}.json",
                now.format("%Y%m%d"),
                now.format("%H%M%S%3f"),
                seq,
                short
            ),
            _ => format!(
                "pre-restore-{}_{}-{:04}-{}.json",
                now.format("%Y%m%d"),
                now.format("%H%M%S%3f"),
                seq,
                short
            ),
        }
    }

    fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> Result<(), String> {
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp_name = format!(
            ".{}.{}.tmp",
            target.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
            Uuid::new_v4().simple()
        );
        let tmp_path = parent.join(tmp_name);
        if let Err(e) = Self::write_synced(&tmp_path, bytes) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp_path, target) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.to_string());
        }
        Ok(())
    }

    fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), String> {
        let mut file = fs::File::create(path).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn write_backup_bytes(&self, kind: &str, bytes: &[u8]) -> Result<String, String> {
        let dir = self.backup_dir();
        if !dir.exists() {
            fs::create_dir_all(&dir).map_err(|e| format!("创建备份目录失败: {}", e))?;
        }
        let filename = Self::make_backup_filename(kind);
        let dest = dir.join(&filename);
        Self::atomic_write_bytes(&dest, bytes)
            .map_err(|e| format!("写入自动备份失败: {}", e))?;
        Ok(filename)
    }

    fn rotate_backups_in(dir: &Path) -> Result<(), String> {
        if !dir.exists() {
            return Ok(());
        }
        let mut daily: Vec<String> = Vec::new();
        let mut pre_change: Vec<String> = Vec::new();

        let entries = fs::read_dir(dir).map_err(|e| format!("读取备份目录失败: {}", e))?;
        for entry in entries.flatten() {
            if !entry.path().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            match Self::validate_backup_id(&name) {
                Ok("daily") => daily.push(name),
                Ok("pre-import") | Ok("pre-restore") => pre_change.push(name),
                _ => {}
            }
        }

        daily.sort_by(|a, b| Self::backup_sort_key(b).cmp(&Self::backup_sort_key(a)));
        for old in daily.into_iter().skip(MAX_DAILY_BACKUPS) {
            let _ = fs::remove_file(dir.join(old));
        }

        pre_change.sort_by(|a, b| Self::backup_sort_key(b).cmp(&Self::backup_sort_key(a)));
        for old in pre_change.into_iter().skip(MAX_PRE_CHANGE_BACKUPS) {
            let _ = fs::remove_file(dir.join(old));
        }

        Ok(())
    }

    fn has_today_daily_backup(dir: &Path, today_prefix: &str) -> Result<bool, String> {
        if !dir.exists() {
            return Ok(false);
        }
        let entries = fs::read_dir(dir).map_err(|e| format!("检查今日备份失败: {}", e))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(today_prefix)
                && Self::validate_backup_id(&name).ok() == Some("daily")
                && fs::read(&path)
                    .ok()
                    .and_then(|bytes| Self::parse_and_validate_app_data(&bytes).ok())
                    .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn maybe_backup_before_save(&self, old_bytes: &[u8], mode: SaveBackupMode) -> Result<(), String> {
        if Self::parse_and_validate_app_data(old_bytes).is_err() {
            return Ok(());
        }
        let dir = self.backup_dir();
        let today_prefix = format!("daily-{}_", Local::now().format("%Y-%m-%d"));
        let has_daily = Self::has_today_daily_backup(&dir, &today_prefix)?;
        if !has_daily {
            self.write_backup_bytes("daily", old_bytes)?;
        }
        if mode == SaveBackupMode::PreImport {
            self.write_backup_bytes("pre-import", old_bytes)?;
        }
        Self::rotate_backups_in(&dir)?;
        Ok(())
    }

    pub fn save(&mut self) -> Result<(), String> {
        self.save_with_mode(SaveBackupMode::Normal)
    }

    fn save_with_mode(&mut self, backup_mode: SaveBackupMode) -> Result<(), String> {
        let parent = self.file_path.parent().unwrap_or_else(|| Path::new("."));
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // OS locks release on process exit, including crashes. Never unlink the lock file:
        // another process may already hold a handle to it.
        let mut lock_path = self.file_path.as_os_str().to_os_string();
        lock_path.push(".lock");
        let lock_file = fs::OpenOptions::new().read(true).write(true).create(true)
            .open(PathBuf::from(lock_path)).map_err(|e| e.to_string())?;
        lock_file.try_lock().map_err(|_| "另一个进程正在保存任务，请稍后重试".to_string())?;
        let current = match fs::read(&self.file_path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        if current != self.disk_revision {
            return Err("任务数据已被其他进程修改，本次保存已取消；请刷新数据或重启程序后再试".to_string());
        }

        if let Some(ref old_bytes) = current {
            self.maybe_backup_before_save(old_bytes, backup_mode)?;
        }

        let tmp_path = self.file_path.with_extension("tmp");
        let content = serde_json::to_string_pretty(&self.data).map_err(|e| e.to_string())?;
        if let Err(e) = Self::write_synced(&tmp_path, content.as_bytes()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp_path, &self.file_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.to_string());
        }
        self.disk_revision = Some(content.into_bytes());
        Ok(())
    }

    pub fn push_undo(&mut self, action: &str) {
        self.push_snapshot(action, UndoSnapshot::Tasks(self.data.tasks.clone()));
    }

    fn push_snapshot(&mut self, action: &str, snapshot: UndoSnapshot) {
        self.undo_stack.push(UndoEntry {
            action: action.to_string(),
            snapshot,
        });
        if self.undo_stack.len() > 30 {
            self.undo_stack.remove(0);
        }
    }

    pub fn undo(&mut self) -> Result<String, String> {
        let entry = self.undo_stack.last().cloned().ok_or("No actions to undo")?;
        let before = self.data.clone();
        match entry.snapshot {
            UndoSnapshot::Tasks(tasks) => self.data.tasks = tasks,
            UndoSnapshot::Notes(notes) => self.data.notes = notes,
            UndoSnapshot::ReportNotes(week_id, notes) => {
                if let Some(report) = self.data.weekly_reports.iter_mut().find(|r| r.week_id == week_id) {
                    report.notes = notes;
                }
            }
            UndoSnapshot::ReportDeletion(week_id, previous, was_deleted) => {
                // Generation runs independently of undo, including in the background.
                if let Some(report) = previous {
                    if let Some(current) = self.data.weekly_reports.iter_mut().find(|r| r.week_id == week_id) {
                        current.notes = report.notes;
                    } else {
                        self.data.weekly_reports.push(report);
                    }
                }
                if !was_deleted {
                    self.data.deleted_weekly_reports.retain(|id| id != &week_id);
                }
            }
            UndoSnapshot::Import(mut data) => {
                data.config = self.data.config.clone();
                self.data = data;
            }
        }
        if let Err(e) = self.save() {
            self.data = before;
            return Err(e);
        }
        self.undo_stack.pop();
        Ok(entry.action)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn clear_undo(&mut self) {
        self.undo_stack.clear();
    }

    pub fn undo_list(&self) -> Vec<String> {
        self.undo_stack.iter().map(|e| e.action.clone()).collect()
    }

    fn transaction<T>(&mut self, operation: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.transaction_with_mode(SaveBackupMode::Normal, operation)
    }

    fn transaction_with_mode<T>(&mut self, backup_mode: SaveBackupMode, operation: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        let before = self.data.clone();
        let history = self.undo_stack.clone();
        let result = operation(self).and_then(|value| self.save_with_mode(backup_mode).map(|()| value));
        match result {
            Ok(result) => Ok(result),
            Err(error) => { self.data = before; self.undo_stack = history; Err(error) }
        }
    }

    pub fn create_task(&mut self, task: Task) -> Result<Task, String> {
        self.transaction(|store| store.create_task_inner(task))
    }

    pub fn batch_create_tasks(&mut self, tasks: Vec<Task>) -> Result<Vec<Task>, String> {
        self.transaction(|store| store.batch_create_tasks_inner(tasks))
    }

    pub fn update_task(&mut self, id: &str, updates: Value) -> Result<Task, String> {
        self.transaction(|store| store.update_task_inner(id, updates))
    }

    pub fn complete_task(&mut self, id: &str) -> Result<(Task, Vec<Task>), String> {
        self.transaction(|store| {
            store.push_undo("完成任务");
            store.complete_task_inner(id)
        })
    }

    pub fn uncomplete_task(&mut self, id: &str) -> Result<Task, String> {
        self.transaction(|store| {
            store.push_undo("恢复任务");
            store.uncomplete_task_inner(id)
        })
    }

    pub fn delete_task(&mut self, id: &str) -> Result<Vec<String>, String> {
        self.transaction(|store| store.delete_task_inner(id))
    }

    pub fn batch_complete_tasks(&mut self, ids: Vec<String>) -> Result<Vec<String>, String> {
        self.transaction(|store| store.batch_complete_tasks_inner(ids))
    }

    pub fn batch_uncomplete_tasks(&mut self, ids: Vec<String>) -> Result<Vec<String>, String> {
        self.transaction(|store| store.batch_uncomplete_tasks_inner(ids))
    }

    pub fn batch_delete_tasks(&mut self, ids: Vec<String>) -> Result<usize, String> {
        self.transaction(|store| store.batch_delete_tasks_inner(ids))
    }

    pub fn batch_set_priority(&mut self, ids: Vec<String>, priority: Option<&str>) -> Result<usize, String> {
        self.transaction(|store| store.batch_set_priority_inner(ids, priority))
    }

    pub fn reorder_tasks(&mut self, items: Vec<Value>) -> Result<bool, String> {
        self.transaction(|store| store.reorder_tasks_inner(items))
    }

    pub fn cleanup_tasks(&mut self) -> Result<usize, String> {
        self.transaction(|store| store.cleanup_tasks_inner())
    }

    pub fn generate_report(&mut self, week_id: &str) -> Result<WeeklyReport, String> {
        self.transaction(|store| store.generate_report_inner(week_id))
    }

    pub fn update_report(&mut self, week_id: &str, updates: Value) -> Result<WeeklyReport, String> {
        self.transaction(|store| store.update_report_inner(week_id, updates))
    }

    pub fn delete_report(&mut self, week_id: &str) -> Result<bool, String> {
        self.transaction(|store| store.delete_report_inner(week_id))
    }

    pub fn create_note(&mut self, input: Value) -> Result<Note, String> {
        self.transaction(|store| store.create_note_inner(input))
    }

    pub fn update_note(&mut self, id: &str, updates: Value) -> Result<Note, String> {
        self.transaction(|store| store.update_note_inner(id, updates))
    }

    pub fn delete_note(&mut self, id: &str) -> Result<bool, String> {
        self.transaction(|store| store.delete_note_inner(id))
    }

    pub fn reorder_notes(&mut self, items: Vec<Value>) -> Result<bool, String> {
        self.transaction(|store| store.reorder_notes_inner(items))
    }

    pub fn update_config(&mut self, updates: Value) -> Result<AppConfig, String> {
        self.transaction(|store| store.update_config_inner(updates))
    }

    pub fn import_snapshot(&mut self, snapshot: Value, mode: &str) -> Result<Value, String> {
        let backup_mode = if mode != "merge" {
            SaveBackupMode::PreImport
        } else {
            SaveBackupMode::Normal
        };
        self.transaction_with_mode(backup_mode, |store| store.import_snapshot_inner(snapshot, mode))
    }

    // ==================== Task Queries ====================
    pub fn get_all_tasks(&self) -> Vec<Task> {
        self.data.tasks.clone()
    }

    pub fn get_active_tasks(&self) -> Vec<Task> {
        self.data.tasks.iter().filter(|t| !t.completed).cloned().collect()
    }

    pub fn get_completed_tasks(&self) -> Vec<Task> {
        self.data.tasks.iter().filter(|t| t.completed).cloned().collect()
    }

    pub fn get_task(&self, id: &str) -> Option<&Task> {
        self.data.tasks.iter().find(|t| t.id == id)
    }

    // Validate the proposed tree before changing live state or the undo stack.
    fn validate_tasks(tasks: &[Task]) -> Result<(), String> {
        let mut by_id = HashMap::new();
        for task in tasks {
            if task.id.trim().is_empty() || by_id.insert(task.id.as_str(), task).is_some() {
                return Err("任务 ID 为空或重复".to_string());
            }
        }
        for task in tasks {
            let mut visited = HashSet::from([task.id.as_str()]);
            let mut parent_id = task.parent_id.as_deref();
            let mut level = 0;
            while let Some(pid) = parent_id {
                if !visited.insert(pid) {
                    return Err("任务层级存在循环引用".to_string());
                }
                let parent = by_id.get(pid).ok_or("父任务不存在")?;
                if !task.completed && parent.completed {
                    return Err("未完成任务不能隶属于已完成任务，请先恢复父任务".to_string());
                }
                level += 1;
                parent_id = parent.parent_id.as_deref();
            }
            if !task.completed && level > MAX_TASK_LEVEL {
                return Err("此操作会导致任务层级超过五层限制".to_string());
            }
            let mut seen_preds = HashSet::with_capacity(task.predecessor_ids.len());
            for pred_id in &task.predecessor_ids {
                if pred_id.trim().is_empty() {
                    return Err("前置任务 ID 不能为空".to_string());
                }
                if pred_id == &task.id {
                    return Err("任务不能将自身设为前置任务".to_string());
                }
                if !by_id.contains_key(pred_id.as_str()) {
                    return Err("前置任务不存在".to_string());
                }
                if !seen_preds.insert(pred_id.as_str()) {
                    return Err("前置任务 ID 存在重复".to_string());
                }
            }
        }
        // 3-color iterative DFS cycle detection on predecessor graph (0 = unvisited, 1 = visiting, 2 = done)
        let mut state: HashMap<&str, u8> = HashMap::with_capacity(tasks.len());
        for task in tasks {
            if state.get(task.id.as_str()).copied().unwrap_or(0) != 0 {
                continue;
            }
            let mut stack: Vec<(&str, bool)> = vec![(task.id.as_str(), false)];
            while let Some((cur_id, expanded)) = stack.pop() {
                if expanded {
                    state.insert(cur_id, 2);
                    continue;
                }
                let st = state.get(cur_id).copied().unwrap_or(0);
                if st == 2 {
                    continue;
                }
                if st == 1 {
                    return Err("前置任务存在循环引用".to_string());
                }
                state.insert(cur_id, 1);
                stack.push((cur_id, true));
                if let Some(cur_task) = by_id.get(cur_id) {
                    for pred_id in &cur_task.predecessor_ids {
                        let pst = state.get(pred_id.as_str()).copied().unwrap_or(0);
                        if pst == 1 {
                            return Err("前置任务存在循环引用".to_string());
                        }
                        if pst == 0 {
                            stack.push((pred_id.as_str(), false));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    // ==================== Hierarchy & Depth ====================
    pub fn compute_level(&self, task: &Task) -> usize {
        let mut level = 0;
        let mut cur_pid = task.parent_id.as_deref();
        let mut visited = HashSet::new();
        visited.insert(task.id.as_str());

        while let Some(pid) = cur_pid {
            if visited.contains(pid) {
                break;
            }
            visited.insert(pid);
            level += 1;
            if let Some(parent) = self.get_task(pid) {
                cur_pid = parent.parent_id.as_deref();
            } else {
                break;
            }
        }
        level
    }

    pub fn get_subtree_max_depth(&self, task_id: &str) -> usize {
        let mut visited = HashSet::new();
        visited.insert(task_id.to_string());
        self.get_subtree_max_depth_inner(task_id, &mut visited)
    }

    fn get_subtree_max_depth_inner(&self, task_id: &str, visited: &mut HashSet<String>) -> usize {
        let children: Vec<&Task> = self.data.tasks.iter()
            .filter(|t| t.parent_id.as_deref() == Some(task_id) && !t.completed)
            .collect();

        if children.is_empty() {
            return 1;
        }

        let mut max = 1;
        for c in children {
            if visited.contains(&c.id) {
                continue;
            }
            visited.insert(c.id.clone());
            let d = self.get_subtree_max_depth_inner(&c.id, visited);
            if d + 1 > max {
                max = d + 1;
            }
        }
        max
    }

    // ==================== AutoPlan Propagation ====================
    pub fn propagate_dates_to_ancestors(&mut self, start_id: &str, skip_start_id: bool) {
        self.propagate_dates_from_seeds(vec![(start_id.to_string(), skip_start_id)]);
    }

    fn merge_date_range(
        min_start: &mut Option<String>,
        max_deadline: &mut Option<String>,
        sd: Option<&str>,
        dl: Option<&str>,
    ) {
        if let Some(s) = sd {
            if min_start.as_deref().is_none_or(|cur| s < cur) {
                *min_start = Some(s.to_string());
            }
        }
        if let Some(d) = dl {
            if max_deadline.as_deref().is_none_or(|cur| d > cur) {
                *max_deadline = Some(d.to_string());
            }
        }
    }

    fn propagate_dates_from_seeds(&mut self, seeds: Vec<(String, bool)>) {
        if !self.data.config.auto_plan || seeds.is_empty() || self.data.tasks.is_empty() {
            return;
        }

        let n = self.data.tasks.len();
        let mut id_to_idx: HashMap<String, usize> = HashMap::with_capacity(n);
        for (i, t) in self.data.tasks.iter().enumerate() {
            id_to_idx.insert(t.id.clone(), i);
        }

        let mut parent_idx: Vec<Option<usize>> = vec![None; n];
        let mut active_children: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, t) in self.data.tasks.iter().enumerate() {
            if let Some(ref pid) = t.parent_id {
                if let Some(&p) = id_to_idx.get(pid) {
                    parent_idx[i] = Some(p);
                    if !t.completed {
                        active_children[p].push(i);
                    }
                }
            }
        }

        let mut affected_set: HashSet<usize> = HashSet::new();
        for (seed_id, skip_self) in seeds {
            let mut cur = id_to_idx.get(&seed_id).copied();
            if skip_self {
                cur = cur.and_then(|i| parent_idx[i]);
            }
            while let Some(idx) = cur {
                if !affected_set.insert(idx) {
                    break;
                }
                cur = parent_idx[idx];
            }
        }

        if affected_set.is_empty() {
            return;
        }

        let mut depth: Vec<Option<usize>> = vec![None; n];
        let mut affected_list: Vec<usize> = affected_set.into_iter().collect();
        for &start in &affected_list {
            if depth[start].is_some() {
                continue;
            }
            let mut chain = Vec::new();
            let mut cur = Some(start);
            let mut guard = 0usize;
            let mut base_depth = 0usize;
            while let Some(idx) = cur {
                if let Some(d) = depth[idx] {
                    base_depth = d + 1;
                    break;
                }
                if guard >= n {
                    break;
                }
                chain.push(idx);
                cur = parent_idx[idx];
                guard += 1;
            }
            for (offset, &idx) in chain.iter().rev().enumerate() {
                depth[idx] = Some(base_depth + offset);
            }
        }

        affected_list.sort_by(|&a, &b| depth[b].unwrap_or(0).cmp(&depth[a].unwrap_or(0)));

        // Memoized active subtree (min_start, max_deadline) including the node itself once finalized.
        let mut memo: Vec<Option<(Option<String>, Option<String>)>> = vec![None; n];

        for u in affected_list {
            if active_children[u].is_empty() {
                continue;
            }

            let mut desc_min: Option<String> = None;
            let mut desc_max: Option<String> = None;

            for &child in &active_children[u] {
                if memo[child].is_none() {
                    let mut post_stack: Vec<(usize, bool)> = vec![(child, false)];
                    let mut seen: HashSet<usize> = HashSet::new();
                    while let Some((v, ready)) = post_stack.pop() {
                        if memo[v].is_some() {
                            continue;
                        }
                        if ready {
                            let mut ms = self.data.tasks[v].start_date.clone();
                            let mut md = self.data.tasks[v].deadline.clone();
                            for &gc in &active_children[v] {
                                if let Some((ref cms, ref cmd)) = memo[gc] {
                                    Self::merge_date_range(&mut ms, &mut md, cms.as_deref(), cmd.as_deref());
                                }
                            }
                            memo[v] = Some((ms, md));
                        } else if seen.insert(v) {
                            post_stack.push((v, true));
                            for &gc in &active_children[v] {
                                if memo[gc].is_none() {
                                    post_stack.push((gc, false));
                                }
                            }
                        }
                    }
                }
                if let Some((ref cms, ref cmd)) = memo[child] {
                    Self::merge_date_range(&mut desc_min, &mut desc_max, cms.as_deref(), cmd.as_deref());
                }
            }

            if let Some(ref ms) = desc_min {
                if self.data.tasks[u].start_date.as_ref() != Some(ms) {
                    self.data.tasks[u].start_date = Some(ms.clone());
                }
            }
            if let Some(ref md) = desc_max {
                if self.data.tasks[u].deadline.as_ref() != Some(md) {
                    self.data.tasks[u].deadline = Some(md.clone());
                }
            }

            let mut self_min = self.data.tasks[u].start_date.clone();
            let mut self_max = self.data.tasks[u].deadline.clone();
            Self::merge_date_range(&mut self_min, &mut self_max, desc_min.as_deref(), desc_max.as_deref());
            memo[u] = Some((self_min, self_max));
        }
    }

    // ==================== Task Mutations ====================
    fn canonical_priority(v: &Value) -> Result<Option<String>, String> {
        match v {
            Value::Null => Ok(None),
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                let lower = trimmed.to_ascii_lowercase();
                if matches!(lower.as_str(), "p1" | "p2" | "p3" | "p4") {
                    Ok(Some(lower))
                } else {
                    Err("优先级无效，应为 p1-p4".to_string())
                }
            }
            _ => Err("优先级必须是字符串或 null".to_string()),
        }
    }

    fn normalize_task_date(v: &Value, label: &str) -> Result<Option<String>, String> {
        match v {
            Value::Null => Ok(None),
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                let err = || format!("{}格式无效，应为 YYYY-MM-DD", label);
                let date_part = trimmed.get(..10).ok_or_else(err)?;
                let date_ok = date_part.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                }) && NaiveDate::parse_from_str(date_part, "%Y-%m-%d").is_ok();
                if !date_ok {
                    return Err(err());
                }
                let rest = &trimmed[10..];
                if !rest.is_empty() {
                    let time_part = rest
                        .strip_prefix('T')
                        .or_else(|| rest.strip_prefix('t'))
                        .ok_or_else(err)?;
                    let bytes = time_part.as_bytes();
                    let time_ok = match bytes.len() {
                        5 => {
                            bytes[0].is_ascii_digit()
                                && bytes[1].is_ascii_digit()
                                && bytes[2] == b':'
                                && bytes[3].is_ascii_digit()
                                && bytes[4].is_ascii_digit()
                                && chrono::NaiveTime::parse_from_str(time_part, "%H:%M").is_ok()
                        }
                        8 => {
                            bytes[0].is_ascii_digit()
                                && bytes[1].is_ascii_digit()
                                && bytes[2] == b':'
                                && bytes[3].is_ascii_digit()
                                && bytes[4].is_ascii_digit()
                                && bytes[5] == b':'
                                && bytes[6].is_ascii_digit()
                                && bytes[7].is_ascii_digit()
                                && chrono::NaiveTime::parse_from_str(time_part, "%H:%M:%S").is_ok()
                        }
                        _ => false,
                    };
                    if !time_ok {
                        return Err(err());
                    }
                }
                Ok(Some(s.to_string()))
            }
            _ => Err(format!("{}必须是字符串或 null", label)),
        }
    }

    fn normalize_opt_string_priority(priority: &Option<String>) -> Result<Option<String>, String> {
        let v = priority.as_deref().map(|s| Value::String(s.to_string())).unwrap_or(Value::Null);
        Self::canonical_priority(&v)
    }

    fn normalize_opt_string_date(date: &Option<String>, label: &str) -> Result<Option<String>, String> {
        let v = date.as_deref().map(|s| Value::String(s.to_string())).unwrap_or(Value::Null);
        Self::normalize_task_date(&v, label)
    }

    fn normalize_predecessor_ids(ids: &[String]) -> Result<Vec<String>, String> {
        let mut seen: HashSet<String> = HashSet::with_capacity(ids.len());
        let mut out: Vec<String> = Vec::with_capacity(ids.len());
        for raw in ids {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("前置任务 ID 不能为空".to_string());
            }
            if seen.insert(trimmed.to_string()) {
                out.push(trimmed.to_string());
            }
        }
        Ok(out)
    }

    fn normalize_predecessor_ids_value(v: &Value) -> Result<Vec<String>, String> {
        if v.is_null() {
            return Ok(Vec::new());
        }
        let arr = v
            .as_array()
            .ok_or_else(|| "前置任务 ID 必须是字符串数组或 null".to_string())?;
        let mut raw = Vec::with_capacity(arr.len());
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| "前置任务 ID 数组元素必须是字符串".to_string())?;
            raw.push(s.to_string());
        }
        Self::normalize_predecessor_ids(&raw)
    }

    fn is_valid_date_str(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && b[0..4].iter().all(|c| c.is_ascii_digit())
            && b[5..7].iter().all(|c| c.is_ascii_digit())
            && b[8..10].iter().all(|c| c.is_ascii_digit())
    }

    /// One top-down and one bottom-up walk per snapshot, including archived/deep branches.
    fn effective_deadline_snapshot(&self) -> HashMap<String, Option<String>> {
        #[cfg(test)]
        DEADLINE_SNAPSHOTS.with(|n| n.set(n.get() + 1));
        let tasks = &self.data.tasks;
        let by_id: HashMap<&str, usize> = tasks.iter().enumerate()
            .map(|(i, t)| (t.id.as_str(), i)).collect();
        let own: Vec<_> = tasks.iter().map(|t|
            t.deadline.as_deref().filter(|d| Self::is_valid_date_str(d))).collect();
        let mut children = vec![Vec::new(); tasks.len()];
        let mut order = Vec::with_capacity(tasks.len());
        for (i, t) in tasks.iter().enumerate() {
            match t.parent_id.as_deref().and_then(|id| by_id.get(id)) {
                Some(&p) => children[p].push(i),
                None => order.push(i),
            }
        }
        let mut inherited = vec![None; tasks.len()];
        let mut pos = 0;
        while pos < order.len() {
            let i = order[pos];
            for &child in &children[i] {
                inherited[child] = own[i].or(inherited[i]); // nearest ancestor's own date
                order.push(child);
            }
            pos += 1;
        }
        let mut active_max = vec![None; tasks.len()];
        for &i in order.iter().rev() {
            let mut latest = own[i].filter(|_| !tasks[i].completed);
            for &child in &children[i] { latest = latest.max(active_max[child]); }
            active_max[i] = latest;
        }
        tasks.iter().enumerate().map(|(i, t)| {
            let date = own[i].max(active_max[i]).or(inherited[i]);
            (t.id.clone(), date.map(str::to_owned))
        }).collect()
    }

    fn before_schedule_change(&self, relevant: bool) -> Option<HashMap<String, Option<String>>> {
        (relevant && self.data.tasks.iter().any(|t| !t.completed && !t.predecessor_ids.is_empty()))
            .then(|| self.effective_deadline_snapshot())
    }

    /// Each wave uses one immutable effective-date index, so a postponed child can
    /// wake its parent's successor regardless of task ordering. Every changed deadline
    /// strictly increases to an existing date; even mixed hierarchy/dependency paths terminate.
    fn cascade_predecessor_postpone(&mut self, before: Option<HashMap<String, Option<String>>>) {
        let Some(mut previous) = before else { return };
        loop {
            let current = self.effective_deadline_snapshot();
            let increases: HashSet<&str> = current.iter().filter_map(|(id, date)| {
                let date = date.as_ref()?;
                previous.get(id).filter(|old| old.as_ref().is_none_or(|d| d < date))
                    .map(|_| id.as_str())
            }).collect();
            if increases.is_empty() { break }
            let mut deadline_changed = false;
            for t in &mut self.data.tasks {
                if t.completed || !t.predecessor_ids.iter().any(|p| increases.contains(p.as_str())) {
                    continue;
                }
                let Some(required) = t.predecessor_ids.iter()
                    .filter_map(|p| current.get(p)?.as_deref()).max() else { continue };
                if t.start_date.as_deref().is_some_and(|d| d >= required) { continue }
                t.start_date = Some(required.to_string());
                if t.deadline.as_deref().is_some_and(|d| d < required) {
                    t.deadline = Some(required.to_string());
                    deadline_changed = true;
                }
                t.updated_at = Some(Utc::now().to_rfc3339());
            }
            if !deadline_changed { break }
            previous = current;
        }
    }

    fn compute_predecessor_start_date(&self, task_idx: usize) -> Option<String> {
        let ids = &self.data.tasks[task_idx].predecessor_ids;
        if ids.is_empty() { return None }
        let dates = self.effective_deadline_snapshot();
        ids.iter().filter_map(|p| dates.get(p)?.as_ref()).max().cloned()
    }

    fn apply_predecessor_start_date(&mut self, task_id: &str) -> bool {
        let Some(task_idx) = self.data.tasks.iter().position(|t| t.id == task_id) else {
            return false;
        };
        if let Some(new_start) = self.compute_predecessor_start_date(task_idx) {
            if self.data.tasks[task_idx].start_date.as_deref() != Some(new_start.as_str()) {
                self.data.tasks[task_idx].start_date = Some(new_start);
                return true;
            }
        }
        false
    }

    fn remove_deleted_predecessor_refs(&mut self, deleted_ids: &HashSet<String>) {
        if deleted_ids.is_empty() {
            return;
        }
        for task in &mut self.data.tasks {
            task.predecessor_ids.retain(|pid| !deleted_ids.contains(pid));
        }
    }

    fn create_task_inner(&mut self, mut task: Task) -> Result<Task, String> {
        if task.id.is_empty() {
            task.id = Uuid::new_v4().to_string();
        }

        if task.content.trim().is_empty() { return Err("任务内容不能为空".into()); }
        task.priority = Self::normalize_opt_string_priority(&task.priority)?;
        task.deadline = Self::normalize_opt_string_date(&task.deadline, "截止日期")?;
        task.start_date = Self::normalize_opt_string_date(&task.start_date, "开始日期")?;
        task.predecessor_ids = Self::normalize_predecessor_ids(&task.predecessor_ids)?;

        // Validate hierarchy limit
        if let Some(ref pid) = task.parent_id {
            if let Some(parent) = self.get_task(pid) {
                let p_level = self.compute_level(parent);
                if p_level >= MAX_TASK_LEVEL {
                    return Err(format!("Cannot add child task: maximum nesting level ({}) reached", MAX_TASK_LEVEL + 1));
                }
            }
        }

        let now = Utc::now().to_rfc3339();
        if task.created_at.is_none() {
            task.created_at = Some(now.clone());
        }
        task.updated_at = Some(now);
        task.completed = false;

        let task_id = task.id.clone();
        let before = self.before_schedule_change(task.parent_id.is_some());
        self.push_undo("创建任务");
        self.data.tasks.push(task);
        Self::validate_tasks(&self.data.tasks)?;

        self.apply_predecessor_start_date(&task_id);
        if self.data.config.auto_plan {
            self.propagate_dates_to_ancestors(&task_id, false);
        }

        self.cascade_predecessor_postpone(before);
        let created = self
            .data
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .cloned()
            .ok_or_else(|| "Task not found".to_string())?;
        Ok(created)
    }

    fn batch_create_tasks_inner(&mut self, tasks: Vec<Task>) -> Result<Vec<Task>, String> {
        let mut prepared = Vec::with_capacity(tasks.len());
        let now = Utc::now().to_rfc3339();

        for mut t in tasks {
            if t.content.trim().is_empty() {
                return Err("任务内容不能为空".into());
            }
            t.priority = Self::normalize_opt_string_priority(&t.priority)?;
            t.deadline = Self::normalize_opt_string_date(&t.deadline, "截止日期")?;
            t.start_date = Self::normalize_opt_string_date(&t.start_date, "开始日期")?;
            t.predecessor_ids = Self::normalize_predecessor_ids(&t.predecessor_ids)?;
            if t.id.is_empty() {
                t.id = Uuid::new_v4().to_string();
            }
            if t.created_at.is_none() {
                t.created_at = Some(now.clone());
            }
            t.updated_at = Some(now.clone());
            t.completed = false;
            prepared.push(t);
        }

        let created_ids: Vec<String> = prepared.iter().map(|t| t.id.clone()).collect();
        let before = self.before_schedule_change(prepared.iter().any(|t| t.parent_id.is_some()));
        self.push_undo("批量创建任务");
        self.data.tasks.extend(prepared);

        Self::validate_tasks(&self.data.tasks)?;
        for cid in &created_ids {
            self.apply_predecessor_start_date(cid);
        }
        if self.data.config.auto_plan {
            let seeds: Vec<(String, bool)> = created_ids.iter().map(|id| (id.clone(), false)).collect();
            self.propagate_dates_from_seeds(seeds);
        }

        self.cascade_predecessor_postpone(before);
        let created: Vec<Task> = created_ids
            .iter()
            .filter_map(|id| self.data.tasks.iter().find(|t| &t.id == id).cloned())
            .collect();
        Ok(created)
    }

    fn update_task_inner(&mut self, id: &str, updates: Value) -> Result<Task, String> {
        let task_idx = self.data.tasks.iter().position(|t| t.id == id).ok_or_else(|| "Task not found".to_string())?;
        let Value::Object(map) = updates else {
            return Err("更新内容必须是对象".into());
        };

        let mut staged_content: Option<String> = None;
        let mut staged_notes: Option<Option<String>> = None;
        let mut staged_deadline: Option<Option<String>> = None;
        let mut staged_start_date: Option<Option<String>> = None;
        let mut staged_priority: Option<Option<String>> = None;
        let mut staged_status: Option<Option<String>> = None;
        let mut staged_order: Option<Option<Value>> = None;
        let mut staged_parent_id: Option<Option<String>> = None;
        let mut staged_predecessor_ids: Option<Vec<String>> = None;

        for (k, v) in map {
            match k.as_str() {
                "content" => {
                    let s = v.as_str().ok_or_else(|| "任务内容必须是字符串".to_string())?;
                    if s.trim().is_empty() {
                        return Err("任务内容不能为空".into());
                    }
                    staged_content = Some(s.to_string());
                }
                "notes" => {
                    let notes = if v.is_null() {
                        None
                    } else if let Some(s) = v.as_str() {
                        Some(s.to_string())
                    } else {
                        return Err("备注必须是字符串或 null".into());
                    };
                    staged_notes = Some(notes);
                }
                "deadline" => {
                    staged_deadline = Some(Self::normalize_task_date(&v, "截止日期")?);
                }
                "startDate" => {
                    staged_start_date = Some(Self::normalize_task_date(&v, "开始日期")?);
                }
                "priority" => {
                    staged_priority = Some(Self::canonical_priority(&v)?);
                }
                "status" => {
                    let status = if v.is_null() {
                        None
                    } else if let Some(s) = v.as_str() {
                        Some(s.to_string())
                    } else {
                        return Err("状态必须是字符串或 null".into());
                    };
                    staged_status = Some(status);
                }
                "order" => {
                    if !v.as_f64().is_some_and(f64::is_finite) {
                        return Err("排序值必须是有限数字".into());
                    }
                    staged_order = Some(Some(v));
                }
                "parentId" => {
                    let np = if v.is_null() {
                        None
                    } else if let Some(s) = v.as_str() {
                        Some(s.to_string())
                    } else {
                        return Err("父任务 ID 必须是字符串或 null".into());
                    };
                    staged_parent_id = Some(np);
                }
                "predecessorIds" => {
                    staged_predecessor_ids = Some(Self::normalize_predecessor_ids_value(&v)?);
                }
                "id" | "completed" | "completedAt" | "createdAt" | "updatedAt" => {}
                _ => return Err(format!("未知字段: {}", k)),
            }
        }

        self.push_undo("更新任务");

        let task = &self.data.tasks[task_idx];
        let schedule_change = staged_deadline.as_ref().is_some_and(|v| v != &task.deadline)
            || staged_parent_id.as_ref().is_some_and(|v| v != &task.parent_id)
            || (self.data.config.auto_plan && (staged_start_date.as_ref().is_some_and(|v| v != &task.start_date)
                || staged_predecessor_ids.as_ref().is_some_and(|v| v != &task.predecessor_ids)
                || (!task.predecessor_ids.is_empty() && task.start_date.is_none())));
        let eff_before = self.before_schedule_change(schedule_change);
        let old_pred_set: HashSet<String> = self.data.tasks[task_idx]
            .predecessor_ids
            .iter()
            .cloned()
            .collect();
        let old_parent = self.data.tasks[task_idx].parent_id.clone();
        let mut new_parent_changed = false;

        {
            let task = &mut self.data.tasks[task_idx];
            if let Some(c) = staged_content {
                task.content = c;
            }
            if let Some(n) = staged_notes {
                task.notes = n;
            }
            if let Some(d) = staged_deadline {
                task.deadline = d;
            }
            if let Some(sd) = staged_start_date {
                task.start_date = sd;
            }
            if let Some(p) = staged_priority {
                task.priority = p;
            }
            if let Some(st) = staged_status {
                task.status = st;
            }
            if let Some(o) = staged_order {
                task.order = o;
            }
            if let Some(np) = staged_parent_id {
                if np != task.parent_id {
                    task.parent_id = np;
                    new_parent_changed = true;
                }
            }
            if let Some(preds) = staged_predecessor_ids {
                task.predecessor_ids = preds;
            }
            task.updated_at = Some(Utc::now().to_rfc3339());
        }

        Self::validate_tasks(&self.data.tasks)?;
        if self.data.tasks[task_idx].content.trim().is_empty() { return Err("任务内容不能为空".into()); }
        // 手动开始日期保护：仅前置集合变化、或前置非空且开始为空时按前置重算
        let pred_changed = {
            let new_pred_set: HashSet<String> = self.data.tasks[task_idx]
                .predecessor_ids
                .iter()
                .cloned()
                .collect();
            new_pred_set != old_pred_set
        };
        let should_apply_pred = pred_changed
            || (!self.data.tasks[task_idx].predecessor_ids.is_empty()
                && self.data.tasks[task_idx].start_date.is_none());
        if should_apply_pred {
            self.apply_predecessor_start_date(id);
        }
        if self.data.config.auto_plan && schedule_change {
            let mut seeds = vec![(id.to_string(), true)];
            if new_parent_changed {
                if let Some(ref op) = old_parent {
                    seeds.push((op.clone(), false));
                }
            }
            self.propagate_dates_from_seeds(seeds);
        }
        self.cascade_predecessor_postpone(eff_before);

        Ok(self.data.tasks[task_idx].clone())
    }

    fn complete_task_inner(&mut self, id: &str) -> Result<(Task, Vec<Task>), String> {
        let task_idx = self.data.tasks.iter().position(|t| t.id == id).ok_or_else(|| "Task not found".to_string())?;

        let now = Utc::now().to_rfc3339();
        self.data.tasks[task_idx].completed = true;
        self.data.tasks[task_idx].completed_at = Some(now.clone());
        self.data.tasks[task_idx].updated_at = Some(now.clone());

        let target_task = self.data.tasks[task_idx].clone();

        // Cascade complete descendants
        let mut affected = Vec::new();
        let mut queue = vec![id.to_string()];
        while let Some(pid) = queue.pop() {
            let child_ids: Vec<String> = self.data.tasks.iter()
                .filter(|t| t.parent_id.as_deref() == Some(&pid) && !t.completed)
                .map(|t| t.id.clone())
                .collect();

            for cid in child_ids {
                if let Some(t) = self.data.tasks.iter_mut().find(|t| t.id == cid) {
                    t.completed = true;
                    t.completed_at = Some(now.clone());
                    t.updated_at = Some(now.clone());
                    affected.push(t.clone());
                }
                queue.push(cid);
            }
        }

        if self.data.config.auto_plan {
            if let Some(ref pid) = target_task.parent_id {
                self.propagate_dates_to_ancestors(pid, false);
            }
        }

        Ok((target_task, affected))
    }

    fn uncomplete_task_inner(&mut self, id: &str) -> Result<Task, String> {
        let task_idx = self.data.tasks.iter().position(|t| t.id == id).ok_or_else(|| "Task not found".to_string())?;

        let old_parent_id = self.data.tasks[task_idx].parent_id.clone();
        let now = Utc::now().to_rfc3339();

        // 自动剥离已完成父级
        let mut detached_from_parent = false;
        if let Some(ref opid) = old_parent_id {
            if let Some(parent) = self.data.tasks.iter().find(|t| t.id == *opid) {
                if parent.completed {
                    let prefix = format!("[原属: {}] ", parent.content);
                    let task = &mut self.data.tasks[task_idx];
                    if !task.content.starts_with(&prefix) {
                        task.content = format!("{}{}", prefix, task.content);
                    }
                    task.parent_id = None;
                    detached_from_parent = true;
                }
            }
        }

        let task = &mut self.data.tasks[task_idx];
        task.completed = false;
        task.completed_at = None;
        task.updated_at = Some(now);

        let res_task = task.clone();
        Self::validate_tasks(&self.data.tasks)?;

        if self.data.config.auto_plan {
            self.propagate_dates_to_ancestors(id, false);
            if detached_from_parent {
                if let Some(ref opid) = old_parent_id {
                    self.propagate_dates_to_ancestors(opid, false);
                }
            }
        }

        Ok(res_task)
    }

    fn delete_task_inner(&mut self, id: &str) -> Result<Vec<String>, String> {
        let parent_id = self.get_task(id).and_then(|t| t.parent_id.clone());
        self.push_undo("删除任务");

        // Collect id and all descendants
        let mut to_delete = HashSet::new();
        to_delete.insert(id.to_string());
        let mut queue = vec![id.to_string()];

        while let Some(pid) = queue.pop() {
            for c in self.data.tasks.iter().filter(|t| t.parent_id.as_deref() == Some(&pid)) {
                if !to_delete.contains(&c.id) {
                    to_delete.insert(c.id.clone());
                    queue.push(c.id.clone());
                }
            }
        }

        self.data.tasks.retain(|t| !to_delete.contains(&t.id));
        self.remove_deleted_predecessor_refs(&to_delete);
        let deleted_ids: Vec<String> = to_delete.into_iter().collect();

        if self.data.config.auto_plan {
            if let Some(ref pid) = parent_id {
                self.propagate_dates_to_ancestors(pid, false);
            }
        }

        Ok(deleted_ids)
    }

    fn batch_complete_tasks_inner(&mut self, ids: Vec<String>) -> Result<Vec<String>, String> {
        let before = self.data.tasks.clone();
        let active: HashSet<&str> = before.iter().filter(|t| !t.completed).map(|t| t.id.as_str()).collect();
        for id in &ids {
            if self.get_task(id).is_some_and(|t| !t.completed) {
                self.complete_task_inner(id)?;
            }
        }
        let affected = self.data.tasks.iter().filter(|t| t.completed && active.contains(t.id.as_str())).map(|t| t.id.clone()).collect();
        self.push_snapshot("批量完成任务", UndoSnapshot::Tasks(before));
        Ok(affected)
    }

    fn batch_uncomplete_tasks_inner(&mut self, ids: Vec<String>) -> Result<Vec<String>, String> {
        let before = self.data.tasks.clone();
        let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
        // Parent-first order prevents a selected child from being detached from a selected parent.
        let mut ordered: Vec<Task> = self.data.tasks.iter().filter(|t| selected.contains(t.id.as_str())).cloned().collect();
        ordered.sort_by_key(|t| self.compute_level(t));
        let mut affected = Vec::new();
        for task in ordered {
            self.uncomplete_task_inner(&task.id)?;
            affected.push(task.id);
        }
        self.push_snapshot("批量恢复任务", UndoSnapshot::Tasks(before));
        Ok(affected)
    }

    fn batch_delete_tasks_inner(&mut self, ids: Vec<String>) -> Result<usize, String> {
        self.push_undo("批量删除任务");
        let initial_len = self.data.tasks.len();
        let mut to_delete = HashSet::new();

        for id in ids {
            to_delete.insert(id.clone());
            let mut queue = vec![id];
            while let Some(pid) = queue.pop() {
                for c in self.data.tasks.iter().filter(|t| t.parent_id.as_deref() == Some(&pid)) {
                    if !to_delete.contains(&c.id) {
                        to_delete.insert(c.id.clone());
                        queue.push(c.id.clone());
                    }
                }
            }
        }

        let affected_parents: HashSet<String> = self.data.tasks.iter()
            .filter(|t| to_delete.contains(&t.id)).filter_map(|t| t.parent_id.clone())
            .filter(|pid| !to_delete.contains(pid)).collect();
        self.data.tasks.retain(|t| !to_delete.contains(&t.id));
        self.remove_deleted_predecessor_refs(&to_delete);
        if self.data.config.auto_plan {
            let seeds: Vec<(String, bool)> = affected_parents.into_iter().map(|pid| (pid, false)).collect();
            self.propagate_dates_from_seeds(seeds);
        }
        let count = initial_len - self.data.tasks.len();
        Ok(count)
    }

    fn batch_set_priority_inner(&mut self, ids: Vec<String>, priority: Option<&str>) -> Result<usize, String> {
        let normalized = Self::normalize_opt_string_priority(&priority.map(str::to_string))?;
        self.push_undo("批量设置优先级");
        let now = Utc::now().to_rfc3339();
        let mut count = 0;

        for id in ids {
            if let Some(t) = self.data.tasks.iter_mut().find(|t| t.id == id) {
                t.priority = normalized.clone();
                t.updated_at = Some(now.clone());
                count += 1;
            }
        }

        Ok(count)
    }

    fn task_order_f64(task: &Task) -> f64 {
        let n = task
            .order
            .as_ref()
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0);
        if n == 0.0 { 0.0 } else { n }
    }

    fn renormalize_affected_sibling_orders(&mut self, affected_parents: &HashSet<Option<String>>) {
        for pid in affected_parents {
            let mut indices: Vec<usize> = self
                .data
                .tasks
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.completed && &t.parent_id == pid)
                .map(|(i, _)| i)
                .collect();
            if indices.len() <= 1 {
                continue;
            }
            indices.sort_by(|&a, &b| {
                Self::task_order_f64(&self.data.tasks[a])
                    .total_cmp(&Self::task_order_f64(&self.data.tasks[b]))
            });

            let mut needs_renorm = indices.iter().any(|&i| {
                self.data.tasks[i]
                    .order
                    .as_ref()
                    .and_then(|v| v.as_f64())
                    .is_some_and(|n| !n.is_finite())
            });
            if !needs_renorm {
                for pair in indices.windows(2) {
                    let a = Self::task_order_f64(&self.data.tasks[pair[0]]);
                    let b = Self::task_order_f64(&self.data.tasks[pair[1]]);
                    if (b - a).abs() < 1e-6 {
                        needs_renorm = true;
                        break;
                    }
                }
            }
            if needs_renorm {
                for (pos, idx) in indices.into_iter().enumerate() {
                    self.data.tasks[idx].order = Some(json!((pos as i64) * 1000));
                }
            }
        }
    }

    fn reorder_tasks_inner(&mut self, items: Vec<Value>) -> Result<bool, String> {
        let mut staged: Vec<(usize, Option<Option<String>>, Option<Value>)> = Vec::with_capacity(items.len());
        for item in items {
            let obj = item.as_object().ok_or("排序项必须是对象")?;
            let id = obj.get("id").and_then(Value::as_str).ok_or("缺少任务 ID")?;
            let task_idx = self.data.tasks.iter().position(|t| t.id == id).ok_or("任务不存在")?;
            let new_parent = if let Some(parent) = obj.get("parentId") {
                if !parent.is_null() && !parent.is_string() {
                    return Err("父任务 ID 无效".into());
                }
                Some(parent.as_str().filter(|s| !s.is_empty()).map(str::to_string))
            } else {
                None
            };
            let new_order = if let Some(order) = obj.get("order") {
                if !order.as_f64().is_some_and(f64::is_finite) {
                    return Err("排序值必须是有限数字".into());
                }
                Some(order.clone())
            } else {
                None
            };
            staged.push((task_idx, new_parent, new_order));
        }

        let mut affected_parents: HashSet<Option<String>> = HashSet::new();
        self.push_undo("重新排序任务");
        let now = Utc::now().to_rfc3339();
        for (task_idx, new_parent, new_order) in staged {
            let task = &mut self.data.tasks[task_idx];
            affected_parents.insert(task.parent_id.clone());
            if let Some(np) = new_parent {
                task.parent_id = np;
            }
            if let Some(o) = new_order {
                task.order = Some(o);
            }
            affected_parents.insert(task.parent_id.clone());
            task.updated_at = Some(now.clone());
        }
        Self::validate_tasks(&self.data.tasks)?;
        self.renormalize_affected_sibling_orders(&affected_parents);
        if self.data.config.auto_plan {
            let seeds: Vec<(String, bool)> = affected_parents
                .into_iter()
                .flatten()
                .map(|pid| (pid, false))
                .collect();
            self.propagate_dates_from_seeds(seeds);
        }
        Ok(true)
    }

    fn cleanup_tasks_inner(&mut self) -> Result<usize, String> {
        let retention_days = self.data.config.task_retention_days;
        if retention_days <= 0 {
            return Ok(0);
        }

        let cutoff = Utc::now() - Duration::days(retention_days);
        let initial_len = self.data.tasks.len();

        self.push_undo("清理已归档任务");
        self.data.tasks.retain(|t| {
            if !t.completed {
                return true;
            }
            if let Some(ref cat) = t.completed_at {
                if let Ok(dt) = DateTime::parse_from_rfc3339(cat) {
                    if dt.with_timezone(&Utc) < cutoff {
                        return false;
                    }
                }
            }
            true
        });

        let surviving_ids: HashSet<String> = self.data.tasks.iter().map(|t| t.id.clone()).collect();
        for task in &mut self.data.tasks {
            let mut changed = false;
            if task.parent_id.as_ref().is_some_and(|pid| !surviving_ids.contains(pid)) {
                task.parent_id = None;
                changed = true;
            }
            let before_preds = task.predecessor_ids.len();
            task.predecessor_ids.retain(|pid| surviving_ids.contains(pid));
            if task.predecessor_ids.len() != before_preds {
                changed = true;
            }
            if changed {
                task.updated_at = Some(Utc::now().to_rfc3339());
            }
        }
        let count = initial_len - self.data.tasks.len();
        Ok(count)
    }

    // ==================== Weekly Reports ====================
    pub fn get_week_range(week_id: &str) -> Result<(DateTime<Utc>, DateTime<Utc>), String> {
        let parts: Vec<&str> = week_id.split("-W").collect();
        if parts.len() != 2 {
            return Err("Invalid weekId format (expected YYYY-Www)".to_string());
        }
        let year: i32 = parts[0].parse().map_err(|_| "Invalid year")?;
        let week: u32 = parts[1].parse().map_err(|_| "Invalid week number")?;
        if week == 0 || week > 53 {
            return Err("Invalid week number (must be 1-53)".to_string());
        }

        let target_monday = NaiveDate::from_isoywd_opt(year, week, chrono::Weekday::Mon).ok_or("Invalid ISO week")?;
        let target_sunday = target_monday.checked_add_signed(Duration::days(6)).ok_or("Invalid date")?;

        // Local day boundaries converted to UTC to respect user's local timezone
        let naive_start = target_monday.and_hms_opt(0, 0, 0).unwrap();
        let naive_end = target_sunday.and_hms_nano_opt(23, 59, 59, 999_999_999).unwrap();
        let local_start = naive_start.and_local_timezone(Local).earliest().unwrap_or_else(|| naive_start.and_utc().with_timezone(&Local));
        let local_end = naive_end.and_local_timezone(Local).latest().unwrap_or_else(|| naive_end.and_utc().with_timezone(&Local));

        let start_dt = local_start.with_timezone(&Utc);
        let end_dt = local_end.with_timezone(&Utc);
        Ok((start_dt, end_dt))
    }

    pub fn current_week_id() -> String {
        let now = Local::now();
        format!("{}-W{:02}", now.iso_week().year(), now.iso_week().week())
    }

    pub fn last_week_id() -> String {
        let last = Local::now() - Duration::days(7);
        format!("{}-W{:02}", last.iso_week().year(), last.iso_week().week())
    }

    pub fn list_reports(&self) -> Vec<WeeklyReport> {
        let mut reports = self.data.weekly_reports.clone();
        reports.sort_by(|a, b| b.week_id.cmp(&a.week_id));
        let max = self.data.config.report_retention_weeks as usize;
        reports.truncate(max);
        reports
    }

    pub fn get_report(&self, week_id: &str) -> Option<WeeklyReport> {
        self.data.weekly_reports.iter().find(|r| r.week_id == week_id).cloned()
    }

    pub fn try_auto_weekly_report(&mut self) -> Vec<String> {
        if let Err(error) = self.refresh_from_disk() {
            log::error!("Auto weekly report skipped: {}", error);
            return Vec::new();
        }
        let mut generated = Vec::new();
        let now = Local::now();
        let weekday = now.weekday();
        let hour = now.hour();
        let min = now.minute();

        // 1. 周五 17:30 之后或周末：触发生成本周周报
        let is_friday_after_cutoff = weekday == chrono::Weekday::Fri && (hour > 17 || (hour == 17 && min >= 30));
        let is_weekend = weekday == chrono::Weekday::Sat || weekday == chrono::Weekday::Sun;
        if is_friday_after_cutoff || is_weekend {
            let cur_week = Self::current_week_id();
            if self.get_report(&cur_week).is_none() && !self.data.deleted_weekly_reports.contains(&cur_week) {
                if let Ok(_) = self.generate_report(&cur_week) {
                    generated.push(cur_week);
                }
            }
        }

        // 2. 跨周补漏与终态收尾：检查上周周报
        let last_week = Self::last_week_id();
        if !self.data.deleted_weekly_reports.contains(&last_week) {
            if let Ok((_start, end)) = Self::get_week_range(&last_week) {
                let now_utc = now.with_timezone(&Utc);
                if now_utc > end {
                    let existing = self.get_report(&last_week);
                    let needs_gen = match existing {
                        None => true,
                        Some(ref r) => {
                            if let Ok(gen_dt) = DateTime::parse_from_rfc3339(&r.generated_at) {
                                gen_dt.with_timezone(&Utc) <= end
                            } else {
                                false
                            }
                        }
                    };
                    if needs_gen {
                        if let Ok(_) = self.generate_report(&last_week) {
                            generated.push(last_week);
                        }
                    }
                }
            }
        }

        generated
    }

    pub fn claim_daily_reminder(&mut self, now: DateTime<Local>) -> Result<bool, String> {
        self.refresh_from_disk()?;
        let today = now.format("%Y-%m-%d").to_string();
        let config = &self.data.config;
        if !config.daily_reminder_enabled || config.last_daily_reminder_date.as_deref() == Some(&today) {
            return Ok(false);
        }
        if now.hour() < config.daily_reminder_hour
            || (now.hour() == config.daily_reminder_hour && now.minute() < config.daily_reminder_minute) {
            return Ok(false);
        }
        self.update_config(json!({ "lastDailyReminderDate": today }))?;
        Ok(true)
    }

    fn generate_report_inner(&mut self, week_id: &str) -> Result<WeeklyReport, String> {
        let (start, end) = Self::get_week_range(week_id)?;

        let mut entries = Vec::new();
        for t in self.data.tasks.iter().filter(|t| t.completed && t.completed_at.is_some()) {
            if let Some(ref cat) = t.completed_at {
                if let Ok(dt) = DateTime::parse_from_rfc3339(cat) {
                    let dt_utc = dt.with_timezone(&Utc);
                    if dt_utc >= start && dt_utc <= end {
                        let parent = t.parent_id.as_deref().and_then(|pid| self.get_task(pid));
                        entries.push(WeeklyEntry {
                            task_id: t.id.clone(),
                            content: t.content.clone(),
                            completed_at: cat.clone(),
                            level: self.compute_level(t),
                            parent_content: parent.map(|p| p.content.clone()),
                        });
                    }
                }
            }
        }

        entries.sort_by(|a, b| a.completed_at.cmp(&b.completed_at));

        let existing_notes = self.data.weekly_reports.iter()
            .find(|r| r.week_id == week_id)
            .and_then(|r| r.notes.clone());

        let report = WeeklyReport {
            week_id: week_id.to_string(),
            start_date: start.with_timezone(&Local).format("%Y-%m-%d").to_string(),
            end_date: end.with_timezone(&Local).format("%Y-%m-%d").to_string(),
            generated_at: Utc::now().to_rfc3339(),
            count: entries.len(),
            entries,
            notes: existing_notes,
        };

        self.data.weekly_reports.retain(|r| r.week_id != week_id);
        self.data.weekly_reports.push(report.clone());
        self.data.deleted_weekly_reports.retain(|id| id != week_id);

        let max = self.data.config.report_retention_weeks as usize;
        self.data.weekly_reports.sort_by(|a, b| b.week_id.cmp(&a.week_id));
        self.data.weekly_reports.truncate(max);

        Ok(report)
    }

    fn update_report_inner(&mut self, week_id: &str, updates: Value) -> Result<WeeklyReport, String> {
        self.push_snapshot("更新周报备注", UndoSnapshot::ReportNotes(week_id.to_string(), self.get_report(week_id).and_then(|r| r.notes)));
        let report = self.data.weekly_reports.iter_mut().find(|r| r.week_id == week_id).ok_or("Report not found")?;
        if let Some(notes) = updates.get("notes").and_then(|v| v.as_str()) {
            report.notes = Some(notes.to_string());
        }
        let report = report.clone();
        Ok(report)
    }

    fn delete_report_inner(&mut self, week_id: &str) -> Result<bool, String> {
        self.push_snapshot("删除周报", UndoSnapshot::ReportDeletion(
            week_id.to_string(), self.get_report(week_id), self.data.deleted_weekly_reports.iter().any(|id| id == week_id),
        ));
        self.data.weekly_reports.retain(|r| r.week_id != week_id);
        if !self.data.deleted_weekly_reports.contains(&week_id.to_string()) {
            self.data.deleted_weekly_reports.push(week_id.to_string());
        }
        Ok(true)
    }

    // ==================== Notes CRUD ====================
    pub fn get_notes(&self) -> Vec<Note> {
        let mut notes = self.data.notes.clone();
        notes.sort_by(|a, b| {
            if a.pinned && !b.pinned {
                return std::cmp::Ordering::Less;
            }
            if !a.pinned && b.pinned {
                return std::cmp::Ordering::Greater;
            }
            if let (Some(ao), Some(bo)) = (a.order, b.order) {
                return ao.cmp(&bo);
            }
            b.updated_at.cmp(&a.updated_at)
        });
        notes
    }

    fn create_note_inner(&mut self, input: Value) -> Result<Note, String> {
        self.push_snapshot("创建便签", UndoSnapshot::Notes(self.data.notes.clone()));
        let content = input.get("content").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        if content.is_empty() {
            return Err("便签内容不能为空".to_string());
        }
        let color = input.get("color").and_then(|v| v.as_str()).unwrap_or("default").to_string();
        let max_order = self.data.notes.iter()
            .filter(|n| !n.pinned)
            .filter_map(|n| n.order)
            .max()
            .unwrap_or(0);

        let now = Utc::now().to_rfc3339();
        let note = Note {
            id: Uuid::new_v4().to_string(),
            content,
            color,
            pinned: false,
            order: Some(max_order + 1),
            created_at: now.clone(),
            updated_at: now,
            extra: HashMap::new(),
        };

        self.data.notes.push(note.clone());
        Ok(note)
    }

    fn update_note_inner(&mut self, id: &str, updates: Value) -> Result<Note, String> {
        let note_idx = self.data.notes.iter().position(|n| n.id == id).ok_or("备忘录不存在")?;
        let Value::Object(map) = updates else {
            return Err("更新内容必须是对象".into());
        };

        let mut staged_content: Option<String> = None;
        let mut staged_color: Option<String> = None;
        let mut staged_pinned: Option<bool> = None;
        let mut staged_order: Option<Option<i64>> = None;

        for (k, v) in map {
            match k.as_str() {
                "content" => {
                    if v.is_null() {
                        staged_content = Some(String::new());
                    } else if let Some(c) = v.as_str() {
                        staged_content = Some(c.trim().to_string());
                    } else {
                        return Err("便签内容必须是字符串或 null".into());
                    }
                }
                "color" => {
                    if v.is_null() {
                        staged_color = Some("default".to_string());
                    } else if let Some(col) = v.as_str() {
                        staged_color = Some(col.to_string());
                    } else {
                        return Err("便签颜色必须是字符串或 null".into());
                    }
                }
                "pinned" => {
                    let p = v.as_bool().ok_or_else(|| "置顶状态必须是布尔值".to_string())?;
                    staged_pinned = Some(p);
                }
                "order" => {
                    let o = v.as_i64().ok_or_else(|| "排序值必须是整数".to_string())?;
                    staged_order = Some(Some(o));
                }
                "id" | "createdAt" | "updatedAt" => {}
                _ => return Err(format!("未知字段: {}", k)),
            }
        }

        self.push_snapshot("更新便签", UndoSnapshot::Notes(self.data.notes.clone()));
        let note = &mut self.data.notes[note_idx];
        if let Some(c) = staged_content {
            note.content = c;
        }
        if let Some(col) = staged_color {
            note.color = col;
        }
        if let Some(p) = staged_pinned {
            note.pinned = p;
        }
        if let Some(o) = staged_order {
            note.order = o;
        }
        note.updated_at = Utc::now().to_rfc3339();
        Ok(note.clone())
    }

    fn delete_note_inner(&mut self, id: &str) -> Result<bool, String> {
        self.push_snapshot("删除便签", UndoSnapshot::Notes(self.data.notes.clone()));
        let initial_len = self.data.notes.len();
        self.data.notes.retain(|n| n.id != id);
        if self.data.notes.len() < initial_len {
                Ok(true)
        } else {
            Err("Note not found".to_string())
        }
    }

    fn reorder_notes_inner(&mut self, items: Vec<Value>) -> Result<bool, String> {
        let mut staged: Vec<(usize, i64)> = Vec::with_capacity(items.len());
        for item in items {
            let obj = item.as_object().ok_or("排序项必须是对象")?;
            let id = obj.get("id").and_then(Value::as_str).ok_or("缺少便签 ID")?;
            let note_idx = self.data.notes.iter().position(|n| n.id == id).ok_or("便签不存在")?;
            let order = obj.get("order").and_then(Value::as_i64).ok_or("排序值必须是整数")?;
            staged.push((note_idx, order));
        }

        self.push_snapshot("排序便签", UndoSnapshot::Notes(self.data.notes.clone()));
        for (note_idx, order) in staged {
            self.data.notes[note_idx].order = Some(order);
        }
        Ok(true)
    }

    // ==================== Config ====================
    pub fn get_config(&self) -> AppConfig {
        self.data.config.clone()
    }

    fn update_config_inner(&mut self, updates: Value) -> Result<AppConfig, String> {
        let Value::Object(map) = updates else {
            return Err("配置更新必须是对象".into());
        };
        for (k, v) in map {
            match k.as_str() {
                "taskRetentionDays" => {
                    let n = v.as_i64().ok_or_else(|| "任务保留天数必须是非负整数".to_string())?;
                    if n < 0 {
                        return Err("任务保留天数不能为负数".to_string());
                    }
                    self.data.config.task_retention_days = n;
                }
                "reportRetentionWeeks" => {
                    let n = v.as_i64().ok_or_else(|| "周报保留周数必须是整数".to_string())?;
                    self.data.config.report_retention_weeks = n.clamp(5, 22);
                }
                "autoPlan" => {
                    let b = v.as_bool().ok_or_else(|| "自动规划开关必须是布尔值".to_string())?;
                    self.data.config.auto_plan = b;
                }
                "theme" => {
                    let s = v.as_str().ok_or_else(|| "主题必须是字符串".to_string())?;
                    if !matches!(s, "light" | "dark") {
                        return Err("主题无效，应为 light 或 dark".to_string());
                    }
                    self.data.config.theme = s.to_string();
                }
                "language" => {
                    let s = v.as_str().ok_or_else(|| "语言必须是字符串".to_string())?;
                    if !matches!(s, "auto" | "zh-CN" | "en-US") {
                        return Err("语言无效，应为 auto、zh-CN 或 en-US".to_string());
                    }
                    self.data.config.language = s.to_string();
                }
                "projectScopeIds" => {
                    let arr = v.as_array().ok_or_else(|| "项目范围必须是字符串数组".to_string())?;
                    let mut ids = Vec::with_capacity(arr.len());
                    for x in arr {
                        let s = x.as_str().ok_or_else(|| "项目范围元素必须是字符串".to_string())?;
                        ids.push(s.to_string());
                    }
                    self.data.config.project_scope_ids = ids;
                }
                "widgetProjectScopeIds" => {
                    let arr = v.as_array().ok_or_else(|| "小组件项目范围必须是字符串数组".to_string())?;
                    let mut ids = Vec::with_capacity(arr.len());
                    for x in arr {
                        let s = x.as_str().ok_or_else(|| "小组件项目范围元素必须是字符串".to_string())?;
                        ids.push(s.to_string());
                    }
                    self.data.config.widget_project_scope_ids = ids;
                }
                "lastView" => {
                    let s = v.as_str().ok_or_else(|| "上次视图必须是字符串".to_string())?;
                    self.data.config.last_view = s.to_string();
                }
                "dailyReminderEnabled" => {
                    let b = v.as_bool().ok_or_else(|| "每日提醒开关必须是布尔值".to_string())?;
                    self.data.config.daily_reminder_enabled = b;
                }
                "dailyReminderHour" => {
                    let h = v.as_u64().ok_or_else(|| "每日提醒小时必须是 0-23 的整数".to_string())?;
                    self.data.config.daily_reminder_hour = h.min(23) as u32;
                }
                "dailyReminderMinute" => {
                    let m = v.as_u64().ok_or_else(|| "每日提醒分钟必须是 0-59 的整数".to_string())?;
                    self.data.config.daily_reminder_minute = m.min(59) as u32;
                }
                "lastDailyReminderDate" => {
                    if v.is_null() {
                        self.data.config.last_daily_reminder_date = None;
                    } else if let Some(s) = v.as_str() {
                        self.data.config.last_daily_reminder_date = Some(s.to_string());
                    } else {
                        return Err("上次提醒日期必须是字符串或 null".to_string());
                    }
                }
                _ => {
                    self.data.config.extra.insert(k, v);
                }
            }
        }
        Ok(self.data.config.clone())
    }

    // ==================== Gantt Data ====================
    pub fn get_gantt_data(&self) -> Vec<GanttTask> {
        let active = self.get_active_tasks();
        let mut sorted = active.clone();
        sorted.sort_by(|a, b| Self::task_order_f64(a).total_cmp(&Self::task_order_f64(b)));

        let mut children_map: HashMap<String, Vec<&Task>> = HashMap::new();
        for t in &sorted {
            let pid = t.parent_id.clone().unwrap_or_else(|| "__root__".to_string());
            children_map.entry(pid).or_default().push(t);
        }

        let mut dfs_order: HashMap<String, usize> = HashMap::new();
        let mut dfs_idx = 0;
        fn walk<'a>(
            pid: &str,
            children_map: &HashMap<String, Vec<&'a Task>>,
            dfs_order: &mut HashMap<String, usize>,
            dfs_idx: &mut usize,
        ) {
            if let Some(children) = children_map.get(pid) {
                for c in children {
                    dfs_order.insert(c.id.clone(), *dfs_idx);
                    *dfs_idx += 1;
                    walk(&c.id, children_map, dfs_order, dfs_idx);
                }
            }
        }
        walk("__root__", &children_map, &mut dfs_order, &mut dfs_idx);

        let today = Local::now().naive_local().date();
        let mut result = Vec::new();
        for t in active.iter().filter(|t| t.deadline.is_some()) {
            let end_str = t.deadline.as_ref().unwrap().clone();
            let start_str = if let Some(ref sd) = t.start_date {
                sd.clone()
            } else if let Some(ref cd) = t.created_at {
                if let Some(c_slice) = cd.trim().get(..10) {
                    if c_slice > end_str.as_str() {
                        end_str.clone()
                    } else {
                        c_slice.to_string()
                    }
                } else {
                    end_str.clone()
                }
            } else {
                end_str.clone()
            };

            let level = self.compute_level(t);
            let order_val = dfs_order.get(&t.id).copied().unwrap_or(99999);
            let (urgency, days_left) = if let Ok(dl) = NaiveDate::parse_from_str(end_str.trim().get(..10).unwrap_or(&end_str), "%Y-%m-%d") {
                let diff = (dl - today).num_days();
                let u = if diff < 0 {
                    "overdue"
                } else if diff == 0 {
                    "today"
                } else if diff <= 7 {
                    "due-soon"
                } else {
                    "normal"
                };
                (Some(u.to_string()), Some(diff))
            } else {
                (None, None)
            };

            result.push(GanttTask {
                id: t.id.clone(),
                content: t.content.clone(),
                start: start_str,
                end: end_str,
                parent_id: t.parent_id.clone(),
                level,
                dfs_order: order_val,
                urgency,
                days_left,
            });
        }

        result.sort_by_key(|t| t.dfs_order);
        result
    }

    pub fn get_scoped_gantt_data(&self, scope_ids: &[String]) -> Vec<GanttTask> {
        let mut items = self.get_gantt_data();
        let cleaned_ids: Vec<String> = scope_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if cleaned_ids.is_empty() {
            return items;
        }

        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for t in &self.data.tasks {
            if let Some(ref pid) = t.parent_id {
                children.entry(pid.as_str()).or_default().push(t.id.as_str());
            }
        }
        let mut visible: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = cleaned_ids.iter().map(String::as_str).collect();
        while let Some(id) = stack.pop() {
            if !visible.insert(id) {
                continue;
            }
            if let Some(kids) = children.get(id) {
                for kid in kids {
                    stack.push(kid);
                }
            }
        }

        items.retain(|g| visible.contains(g.id.as_str()));
        items
    }

    // ==================== Auto Backups & Recovery ====================
    fn parse_backup_created_at(filename: &str, meta: &fs::Metadata) -> String {
        let stamp_part = Self::backup_sort_key(filename);
        if stamp_part.len() >= 15 && stamp_part.as_bytes()[8] == b'_' {
            let d = &stamp_part[..8];
            let t = &stamp_part[9..15];
            if d.bytes().all(|b| b.is_ascii_digit()) && t.bytes().all(|b| b.is_ascii_digit()) {
                return format!(
                    "{}-{}-{} {}:{}:{}",
                    &d[0..4], &d[4..6], &d[6..8],
                    &t[0..2], &t[2..4], &t[4..6]
                );
            }
        }
        meta.modified()
            .ok()
            .map(|st| DateTime::<Local>::from(st).format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_default()
    }

    pub fn list_backups(&self) -> Result<Vec<BackupEntry>, String> {
        let dir = self.backup_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&dir).map_err(|e| format!("读取备份目录失败: {}", e))?;
        let mut list = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let kind = match Self::validate_backup_id(&name) {
                Ok(k) => k,
                Err(_) => continue,
            };
            let Ok(bytes) = fs::read(&path) else { continue };
            let Ok(parsed) = Self::parse_and_validate_app_data(&bytes) else { continue };
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            list.push(BackupEntry {
                created_at: Self::parse_backup_created_at(&name, &meta),
                id: name,
                kind: kind.to_string(),
                task_count: parsed.tasks.len(),
                note_count: parsed.notes.len(),
                report_count: parsed.weekly_reports.len(),
                size_bytes: meta.len(),
            });
        }
        list.sort_by(|a, b| Self::backup_sort_key(&b.id).cmp(&Self::backup_sort_key(&a.id)));
        Ok(list)
    }

    pub fn restore_backup(&mut self, backup_id: &str) -> Result<RestoreBackupResult, String> {
        let _kind = Self::validate_backup_id(backup_id)?;
        let backup_path = self.backup_dir().join(backup_id);
        let backup_bytes = fs::read(&backup_path)
            .map_err(|e| format!("无法读取备份文件 {}: {}", backup_id, e))?;
        let restored = Self::parse_and_validate_app_data(&backup_bytes)
            .map_err(|e| format!("备份文件无效: {}", e))?;

        let parent = self
            .file_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut lock_path = self.file_path.as_os_str().to_os_string();
        lock_path.push(".lock");
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(PathBuf::from(lock_path))
            .map_err(|e| e.to_string())?;
        lock_file
            .try_lock()
            .map_err(|_| "另一个进程正在保存任务，请稍后重试".to_string())?;

        let current = match fs::read(&self.file_path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("读取当前任务文件失败: {}", e)),
        };

        let mut corrupt_backup_path: Option<String> = None;
        let mut undo_before: Option<AppData> = None;
        let mut disk_changed_since_load = false;

        if let Some(ref cur_bytes) = current {
            match Self::parse_and_validate_app_data(cur_bytes) {
                Ok(old_data) => {
                    disk_changed_since_load = self.disk_revision.as_ref() != Some(cur_bytes);
                    let dir = self.backup_dir();
                    let today_prefix = format!("daily-{}_", Local::now().format("%Y-%m-%d"));
                    if !Self::has_today_daily_backup(&dir, &today_prefix)? {
                        self.write_backup_bytes("daily", cur_bytes)?;
                    }
                    self.write_backup_bytes("pre-restore", cur_bytes)?;
                    Self::rotate_backups_in(&dir)?;
                    undo_before = Some(old_data);
                }
                Err(_) => {
                    let now = Local::now();
                    let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed) % 10000;
                    let file_name = self
                        .file_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("tasks-data.json");
                    let diag_name = format!(
                        "{}.corrupt-{}_{}-{:04}.bak",
                        file_name,
                        now.format("%Y%m%d"),
                        now.format("%H%M%S%3f"),
                        seq
                    );
                    let diag_path = parent.join(diag_name);
                    Self::atomic_write_bytes(&diag_path, cur_bytes)
                        .map_err(|e| format!("保存损坏文件诊断副本失败，已取消恢复: {}", e))?;
                    corrupt_backup_path = Some(diag_path.to_string_lossy().to_string());
                }
            }
        }

        let content = serde_json::to_string_pretty(&restored).map_err(|e| e.to_string())?;
        Self::atomic_write_bytes(&self.file_path, content.as_bytes())
            .map_err(|e| format!("写入恢复数据失败: {}", e))?;

        let task_count = restored.tasks.len();
        let note_count = restored.notes.len();
        self.data = restored;
        self.disk_revision = Some(content.into_bytes());
        self.pending_external_sync = false;

        let undoable = if let Some(old_data) = undo_before {
            if disk_changed_since_load {
                self.undo_stack.clear();
            }
            self.push_snapshot("恢复备份", UndoSnapshot::Import(old_data));
            true
        } else {
            self.undo_stack.clear();
            false
        };

        Ok(RestoreBackupResult {
            ok: true,
            restored_from: backup_id.to_string(),
            corrupt_backup_path,
            undoable,
            task_count,
            note_count,
        })
    }

    // ==================== Export / Import ====================
    pub fn export_snapshot(&self) -> Value {
        json!({
            "version": "2.0.0",
            "exportedAt": Utc::now().to_rfc3339(),
            "tasks": self.data.tasks,
            "weeklyReports": self.data.weekly_reports,
            "deletedWeeklyReports": self.data.deleted_weekly_reports,
            "notes": self.data.notes,
            "config": self.data.config,
        })
    }

    fn import_snapshot_inner(&mut self, snapshot: Value, mode: &str) -> Result<Value, String> {
        if !["replace", "overwrite", "merge"].contains(&mode) {
            return Err(format!("未知导入模式: {}", mode));
        }
        if !snapshot.get("tasks").is_some_and(Value::is_array) {
            return Err("快照必须包含 tasks 数组".into());
        }
        let imported: AppData = serde_json::from_value(snapshot).map_err(|e| format!("Invalid snapshot format: {}", e))?;
        let before = self.data.clone();
        let mut added_count = 0;
        if mode != "merge" {
            self.data = imported;
        } else {
            fn time(values: &[Option<&str>]) -> i64 {
                values.iter().flatten().filter_map(|s| DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp_millis()).max().unwrap_or(i64::MIN)
            }
            for t in imported.tasks {
                if let Some(existing) = self.data.tasks.iter_mut().find(|e| e.id == t.id) {
                    if time(&[t.updated_at.as_deref(), t.completed_at.as_deref(), t.created_at.as_deref()]) > time(&[existing.updated_at.as_deref(), existing.completed_at.as_deref(), existing.created_at.as_deref()]) { *existing = t; }
                } else { self.data.tasks.push(t); added_count += 1; }
            }
            for n in imported.notes {
                if let Some(existing) = self.data.notes.iter_mut().find(|e| e.id == n.id) {
                    if time(&[Some(&n.updated_at), Some(&n.created_at)]) > time(&[Some(&existing.updated_at), Some(&existing.created_at)]) { *existing = n; }
                } else { self.data.notes.push(n); }
            }
            for id in imported.deleted_weekly_reports {
                if !self.data.deleted_weekly_reports.contains(&id) { self.data.deleted_weekly_reports.push(id); }
            }
            for report in imported.weekly_reports {
                if let Some(existing) = self.data.weekly_reports.iter_mut().find(|e| e.week_id == report.week_id) {
                    if time(&[Some(&report.generated_at)]) > time(&[Some(&existing.generated_at)]) { *existing = report; }
                } else { self.data.weekly_reports.push(report); }
            }
            self.data.weekly_reports.retain(|r| !self.data.deleted_weekly_reports.contains(&r.week_id));
        }
        Self::validate_tasks(&self.data.tasks)?;
        self.push_snapshot("导入数据", UndoSnapshot::Import(before));
        Ok(json!({ "mode": mode, "addedTasks": added_count, "taskCount": self.data.tasks.len(), "totalTasks": self.data.tasks.len() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auto_weekly_report_structure() {
        let mut store = DataStore::for_path(PathBuf::from("dummy.json"));

        let cur_week = DataStore::current_week_id();
        assert!(cur_week.contains("-W"));
        let last_week = DataStore::last_week_id();
        assert!(last_week.contains("-W"));

        // If explicitly deleted, auto generation will not restore it
        store.data.deleted_weekly_reports.push(cur_week.clone());
        store.data.deleted_weekly_reports.push(last_week.clone());
        let generated = store.try_auto_weekly_report();
        assert!(generated.is_empty());
    }

    struct TempStore(DataStore, PathBuf);

    impl TempStore {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("module-pred-test-{}", Uuid::new_v4().simple()));
            let _ = fs::create_dir_all(&dir);
            let path = dir.join("tasks-data.json");
            Self(DataStore::for_path(path), dir)
        }
    }

    impl Drop for TempStore {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.1);
        }
    }

    fn make_task(id: &str, start: Option<&str>, deadline: Option<&str>, preds: &[&str]) -> Task {
        serde_json::from_value(json!({
            "id": id,
            "content": id,
            "startDate": start,
            "deadline": deadline,
            "predecessorIds": preds
        }))
        .unwrap()
    }

    #[test]
    fn test_legacy_json_without_predecessor_ids() {
        let legacy = json!({
            "id": "legacy-1",
            "content": "旧任务",
            "deadline": "2026-05-01"
        });
        let task: Task = serde_json::from_value(legacy).unwrap();
        assert!(task.predecessor_ids.is_empty());
        assert!(!task.extra.contains_key("predecessorIds"));

        let serialized = serde_json::to_value(&task).unwrap();
        assert!(serialized.get("predecessorIds").is_none());

        let with_pred: Task = serde_json::from_value(json!({
            "id": "new-1",
            "content": "新任务",
            "predecessorIds": ["legacy-1"]
        }))
        .unwrap();
        assert_eq!(with_pred.predecessor_ids, vec!["legacy-1"]);
        assert!(!with_pred.extra.contains_key("predecessorIds"));
        let serialized_with = serde_json::to_value(&with_pred).unwrap();
        assert_eq!(serialized_with.get("predecessorIds"), Some(&json!(["legacy-1"])));
    }

    #[test]
    fn test_update_predecessor_sets_start_date_to_max_deadline() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("p1", None, Some("2026-05-01"), &[])).unwrap();
        s.create_task(make_task("p2", None, Some("2026-05-10"), &[])).unwrap();
        s.create_task(make_task("t", Some("2026-04-01"), Some("2026-05-20"), &[])).unwrap();

        let updated = s.update_task("t", json!({ "predecessorIds": ["p1", "p2"] })).unwrap();
        assert_eq!(updated.start_date.as_deref(), Some("2026-05-10"));

        // Predecessor postponement cascades immediately (conflict-only push)
        s.update_task("p2", json!({ "deadline": "2026-05-15" })).unwrap();
        assert_eq!(s.get_task("t").unwrap().start_date.as_deref(), Some("2026-05-15"));
        // Unrelated update keeps start_date (manual protection)
        let kept = s.update_task("t", json!({ "notes": "keep" })).unwrap();
        assert_eq!(kept.start_date.as_deref(), Some("2026-05-15"));

        // Clearing predecessorIds with null allows explicit startDate to take effect
        let cleared = s.update_task("t", json!({ "predecessorIds": null, "startDate": "2026-04-12" })).unwrap();
        assert!(cleared.predecessor_ids.is_empty());
        assert_eq!(cleared.start_date.as_deref(), Some("2026-04-12"));
    }

    #[test]
    fn test_predecessor_without_deadline_keeps_start_date() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("p", None, None, &[])).unwrap();
        s.create_task(make_task("t", Some("2026-04-10"), Some("2026-05-01"), &[])).unwrap();

        let updated = s.update_task("t", json!({ "predecessorIds": ["p"] })).unwrap();
        assert_eq!(updated.start_date.as_deref(), Some("2026-04-10"));
    }

    #[test]
    fn test_predecessor_self_reference_error() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("t", None, None, &[])).unwrap();

        let err = s.update_task("t", json!({ "predecessorIds": ["t"] })).unwrap_err();
        assert!(err.contains("自身"));
        assert!(s.get_task("t").unwrap().predecessor_ids.is_empty());
    }

    #[test]
    fn test_predecessor_transitive_cycle_error() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("c", None, None, &[])).unwrap();
        s.create_task(make_task("b", None, None, &["c"])).unwrap();
        s.create_task(make_task("a", None, None, &["b"])).unwrap();

        let err = s.update_task("c", json!({ "predecessorIds": ["a"] })).unwrap_err();
        assert!(err.contains("循环引用"));
        assert!(s.get_task("c").unwrap().predecessor_ids.is_empty());
    }

    #[test]
    fn test_predecessor_nonexistent_id_error() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("t", None, None, &[])).unwrap();

        let err = s.update_task("t", json!({ "predecessorIds": ["missing"] })).unwrap_err();
        assert!(err.contains("不存在"));
        assert!(s.get_task("t").unwrap().predecessor_ids.is_empty());
    }

    #[test]
    fn test_delete_predecessor_cleans_refs_and_allows_subsequent_update() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("a", None, Some("2026-05-01"), &[])).unwrap();
        s.create_task(make_task("b", None, Some("2026-05-10"), &["a"])).unwrap();

        s.delete_task("a").unwrap();
        assert!(s.get_task("b").unwrap().predecessor_ids.is_empty());
        let updated = s.update_task("b", json!({ "notes": "ok" })).unwrap();
        assert_eq!(updated.notes.as_deref(), Some("ok"));
    }

    #[test]
    fn test_predecessor_dedup_and_trim() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("p1", None, None, &[])).unwrap();
        s.create_task(make_task("p2", None, None, &[])).unwrap();

        let created = s.create_task(make_task("t", None, None, &[" p1 ", "p2", "p1"])).unwrap();
        assert_eq!(created.predecessor_ids, vec!["p1", "p2"]);

        let updated = s.update_task("t", json!({ "predecessorIds": ["p2", " p1 ", "p2"] })).unwrap();
        assert_eq!(updated.predecessor_ids, vec!["p2", "p1"]);

        assert!(s.update_task("t", json!({ "predecessorIds": ["   "] })).is_err());
    }

    #[test]
    fn test_batch_create_mutual_predecessor_refs() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        let created = s
            .batch_create_tasks(vec![
                make_task("b", Some("2026-04-01"), Some("2026-06-15"), &["a"]),
                make_task("a", None, Some("2026-06-01"), &[]),
            ])
            .unwrap();
        assert_eq!(created[0].id, "b");
        assert_eq!(created[0].start_date.as_deref(), Some("2026-06-01"));
    }

    #[test]
    fn test_import_rejects_predecessor_cycle_and_dangling() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("keep", None, None, &[])).unwrap();

        let cyclic = json!({
            "tasks": [
                { "id": "x", "content": "x", "predecessorIds": ["y"] },
                { "id": "y", "content": "y", "predecessorIds": ["x"] }
            ]
        });
        assert!(s.import_snapshot(cyclic, "replace").is_err());
        assert!(s.get_task("keep").is_some());

        let dangling = json!({
            "tasks": [
                { "id": "x", "content": "x", "predecessorIds": ["nope"] }
            ]
        });
        assert!(s.import_snapshot(dangling, "replace").is_err());
        assert!(s.get_task("keep").is_some());
    }

    #[test]
    fn test_predecessor_effective_deadline_inherits_from_ancestor() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("parent", None, Some("2026-05-08"), &[])).unwrap();
        let child: Task = serde_json::from_value(json!({
            "id": "pred", "content": "pred", "parentId": "parent"
        })).unwrap();
        s.create_task(child).unwrap();
        s.create_task(make_task("t", None, Some("2026-05-20"), &[])).unwrap();
        let updated = s.update_task("t", json!({ "predecessorIds": ["pred"] })).unwrap();
        assert_eq!(updated.start_date.as_deref(), Some("2026-05-08"));
    }

    #[test]
    fn test_predecessor_effective_deadline_from_active_descendants() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("pred", None, None, &[])).unwrap();
        let c1: Task = serde_json::from_value(json!({
            "id": "c1", "content": "c1", "parentId": "pred", "deadline": "2026-05-12"
        })).unwrap();
        let c2: Task = serde_json::from_value(json!({
            "id": "c2", "content": "c2", "parentId": "pred", "deadline": "2026-05-30"
        })).unwrap();
        s.create_task(c1).unwrap();
        s.create_task(c2).unwrap();
        s.complete_task("c2").unwrap();
        s.create_task(make_task("t", None, Some("2026-06-01"), &[])).unwrap();
        let updated = s.update_task("t", json!({ "predecessorIds": ["pred"] })).unwrap();
        assert_eq!(updated.start_date.as_deref(), Some("2026-05-12"));
    }

    #[test]
    fn test_predecessor_preserves_manual_start_date() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("p1", None, Some("2026-05-01"), &[])).unwrap();
        s.create_task(make_task("p2", None, Some("2026-05-20"), &[])).unwrap();
        let created = s.create_task(make_task("t", None, Some("2026-06-01"), &["p1"])).unwrap();
        assert_eq!(created.start_date.as_deref(), Some("2026-05-01"));
        let manual = s.update_task("t", json!({ "startDate": "2026-05-05" })).unwrap();
        assert_eq!(manual.start_date.as_deref(), Some("2026-05-05"));
        let unrelated = s.update_task("t", json!({ "notes": "manual" })).unwrap();
        assert_eq!(unrelated.start_date.as_deref(), Some("2026-05-05"));
        let backfilled = s.update_task("t", json!({ "startDate": null })).unwrap();
        assert_eq!(backfilled.start_date.as_deref(), Some("2026-05-01"));
        let recalced = s.update_task("t", json!({ "predecessorIds": ["p1", "p2"] })).unwrap();
        assert_eq!(recalced.start_date.as_deref(), Some("2026-05-20"));
    }

    #[test]
    fn test_cascade_postpone_only_and_transitive() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("a", None, Some("2026-05-01"), &[])).unwrap();
        s.create_task(make_task("b", None, Some("2026-05-03"), &["a"])).unwrap();
        s.create_task(make_task("c", None, Some("2026-05-04"), &["b"])).unwrap();
        assert_eq!(s.get_task("b").unwrap().start_date.as_deref(), Some("2026-05-01"));
        assert_eq!(s.get_task("c").unwrap().start_date.as_deref(), Some("2026-05-03"));
        // Postpone a beyond b's deadline: b start+deadline pushed, c cascades
        s.update_task("a", json!({ "deadline": "2026-05-10" })).unwrap();
        let b = s.get_task("b").unwrap();
        assert_eq!(b.start_date.as_deref(), Some("2026-05-10"));
        assert_eq!(b.deadline.as_deref(), Some("2026-05-10"));
        let c = s.get_task("c").unwrap();
        assert_eq!(c.start_date.as_deref(), Some("2026-05-10"));
        assert_eq!(c.deadline.as_deref(), Some("2026-05-10"));
        // Moving predecessor earlier does not pull successors back
        s.update_task("a", json!({ "deadline": "2026-05-02" })).unwrap();
        assert_eq!(s.get_task("b").unwrap().start_date.as_deref(), Some("2026-05-10"));
    }

    #[test]
    fn cascade_sees_ancestor_affected_by_postponed_child_and_child_creation() {
        let mut tmp = TempStore::new();
        let s = &mut tmp.0;
        s.create_task(make_task("p", None, None, &[])).unwrap();
        s.create_task(make_task("c", None, Some("2026-05-04"), &["p"])).unwrap();
        s.create_task(make_task("a", None, Some("2026-05-01"), &[])).unwrap();
        let mut b = make_task("b", None, Some("2026-05-03"), &["a"]);
        b.parent_id = Some("p".into());
        s.create_task(b).unwrap();
        assert_eq!(s.get_task("c").unwrap().start_date.as_deref(), Some("2026-05-03"));
        s.update_task("a", json!({"deadline":"2026-05-10"})).unwrap();
        for id in ["b","c"] {
            assert_eq!(s.get_task(id).unwrap().deadline.as_deref(), Some("2026-05-10"));
        }
        let mut later = make_task("later", None, Some("2026-05-15"), &[]);
        later.parent_id = Some("p".into());
        s.batch_create_tasks(vec![later]).unwrap();
        assert_eq!(s.get_task("c").unwrap().deadline.as_deref(), Some("2026-05-15"));
    }

    #[test]
    fn note_only_edits_skip_all_effective_deadline_snapshots() {
        let mut tmp = TempStore::new();
        let s = &mut tmp.0;
        s.create_task(make_task("a", None, Some("2026-05-01"), &[])).unwrap();
        s.create_task(make_task("b", None, Some("2026-05-03"), &["a"])).unwrap();
        s.data.config.auto_plan = true;
        DEADLINE_SNAPSHOTS.with(|n| n.set(0));
        s.update_task("b", json!({"notes":"n","deadline":"2026-05-03","startDate":"2026-05-01","predecessorIds":["a"]})).unwrap();
        DEADLINE_SNAPSHOTS.with(|n| assert_eq!(n.get(), 0));
    }

    #[test]
    fn test_cascade_skips_completed_successor() {
        let mut ts = TempStore::new();
        let s = &mut ts.0;
        s.create_task(make_task("a", None, Some("2026-05-01"), &[])).unwrap();
        s.create_task(make_task("b", None, Some("2026-05-03"), &["a"])).unwrap();
        s.complete_task("b").unwrap();
        s.update_task("a", json!({ "deadline": "2026-05-10" })).unwrap();
        assert_eq!(s.get_task("b").unwrap().start_date.as_deref(), Some("2026-05-01"));
    }
}
