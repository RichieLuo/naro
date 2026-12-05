//! Local recurring prompts. The host must keep one `Scheduler` alive and shut it down
//! before dropping the service. Only one scheduler may own a state directory.

use crate::{engine::TurnRequest, service::Service, settings};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const FILE_NAME: &str = "scheduled-prompts.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub enabled: bool,
    pub interval_minutes: u64,
    /// Unix timestamp in seconds. Missed occurrences are never replayed.
    pub next_run_at: u64,
    pub request: TurnRequest,
}

struct State {
    schedules: Vec<Schedule>,
    stopping: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    path: PathBuf,
}

/// Owns the worker thread. Dropping it signals and joins the worker.
pub struct Scheduler {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Scheduler {
    pub fn start(service: Service) -> Result<Self, String> {
        Self::start_at(service, &settings::state_dir()?)
    }

    /// Uses a specified state directory; useful for tests and alternate hosts.
    pub fn start_at(service: Service, directory: &Path) -> Result<Self, String> {
        let path = directory.join(FILE_NAME);
        let mut schedules = load(&path)?;
        let now = now();
        let mut changed = false;
        for schedule in &mut schedules {
            validate(schedule)?;
            if schedule.enabled && schedule.next_run_at <= now {
                schedule.next_run_at =
                    next_after(schedule.next_run_at, schedule.interval_minutes, now)?;
                changed = true;
            }
        }
        if changed {
            save(&path, &schedules)?;
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                schedules,
                stopping: false,
            }),
            wake: Condvar::new(),
            path,
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("naro-scheduler".into())
            .spawn(move || worker_loop(worker_shared, service))
            .map_err(|e| format!("无法启动定时任务线程: {e}"))?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    /// Creates an enabled schedule whose first occurrence is one interval from now.
    /// A missing conversation ID creates a new conversation for each occurrence.
    pub fn create(&self, request: TurnRequest, interval_minutes: u64) -> Result<Schedule, String> {
        if !request.cwd.is_absolute() || !request.cwd.is_dir() {
            return Err("定时任务工作目录必须是存在的绝对路径".into());
        }
        let timestamp = now();
        let schedule = Schedule {
            id: uuid::Uuid::new_v4().to_string(),
            enabled: true,
            interval_minutes,
            next_run_at: next_after(timestamp, interval_minutes, timestamp)?,
            request,
        };
        validate(&schedule)?;
        self.update(|schedules| {
            schedules.push(schedule.clone());
            Ok(())
        })?;
        Ok(schedule)
    }

    pub fn list(&self) -> Result<Vec<Schedule>, String> {
        Ok(self
            .shared
            .state
            .lock()
            .map_err(|_| "定时任务状态锁已损坏".to_owned())?
            .schedules
            .clone())
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.update(|schedules| {
            let index = schedules
                .iter()
                .position(|s| s.id == id)
                .ok_or("找不到定时任务")?;
            schedules.remove(index);
            Ok(())
        })
    }

    /// Re-enabling starts a new interval rather than replaying missed occurrences.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        self.update(|schedules| {
            let schedule = schedules
                .iter_mut()
                .find(|s| s.id == id)
                .ok_or("找不到定时任务")?;
            if enabled && !schedule.enabled {
                let timestamp = now();
                schedule.next_run_at = next_after(timestamp, schedule.interval_minutes, timestamp)?;
            }
            schedule.enabled = enabled;
            Ok(())
        })
    }

    fn update(
        &self,
        change: impl FnOnce(&mut Vec<Schedule>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "定时任务状态锁已损坏".to_owned())?;
        if state.stopping {
            return Err("定时任务已停止".into());
        }
        let mut updated = state.schedules.clone();
        change(&mut updated)?;
        save(&self.shared.path, &updated)?;
        state.schedules = updated;
        self.shared.wake.notify_one();
        Ok(())
    }

    /// Waits for any in-progress Service::start call to return; does not cancel runs.
    pub fn shutdown(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.stopping = true;
            self.shared.wake.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop(shared: Arc<Shared>, service: Service) {
    let mut active: HashMap<String, String> = HashMap::new();
    loop {
        let mut state = match shared.state.lock() {
            Ok(state) => state,
            Err(_) => return,
        };
        if state.stopping {
            return;
        }
        let timestamp = now();
        if let Some(index) = state
            .schedules
            .iter()
            .position(|s| s.enabled && s.next_run_at <= timestamp)
        {
            let mut updated = state.schedules.clone();
            let schedule = &mut updated[index];
            let Ok(next) = next_after(schedule.next_run_at, schedule.interval_minutes, timestamp)
            else {
                return;
            };
            schedule.next_run_at = next;
            let schedule_id = schedule.id.clone();
            let mut request = schedule.request.clone();
            // Every occurrence must have its own deduplication identity.
            request.client_message_id = Some(uuid::Uuid::new_v4());
            // Persist before launching to avoid replay after a crash.
            if save(&shared.path, &updated).is_ok() {
                state.schedules = updated;
                // Keep the lock until start returns: after disable/delete returns,
                // no previously selected occurrence can still be launched.
                let running = service.running();
                active.retain(|_, id| running.iter().any(|run| &run.id == id));
                if active.contains_key(&schedule_id) {
                    continue;
                }
                match service.start(request) {
                    Ok(run) => {
                        active.insert(schedule_id, run.id);
                    }
                    Err(error) => eprintln!("Naro scheduled prompt skipped: {error}"),
                }
                continue;
            }
            eprintln!("Naro scheduled prompt: unable to persist next occurrence");
            let _ = shared.wake.wait_timeout(state, Duration::from_secs(30));
            continue;
        }
        let seconds = state
            .schedules
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.next_run_at.saturating_sub(timestamp))
            .min()
            .unwrap_or(60)
            .min(60)
            .max(1);
        let _ = shared
            .wake
            .wait_timeout(state, Duration::from_secs(seconds));
    }
}

fn validate(schedule: &Schedule) -> Result<(), String> {
    if schedule.id.trim().is_empty()
        || schedule
            .request
            .conversation_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty())
    {
        return Err("无效的定时任务或会话标识".into());
    }
    if schedule.request.prompt.trim().is_empty() {
        return Err("定时任务提示词不能为空".into());
    }
    if schedule.request.materials_only
        || schedule.request.helper_tools.is_some()
        || !schedule.request.local_files.is_empty()
        || !schedule.request.images.is_empty()
    {
        return Err("定时任务不支持仅材料模式、辅助工具或附件".into());
    }
    next_after(
        schedule.next_run_at,
        schedule.interval_minutes,
        schedule.next_run_at,
    )?;
    Ok(())
}

fn next_after(previous: u64, minutes: u64, timestamp: u64) -> Result<u64, String> {
    let interval = minutes
        .checked_mul(60)
        .filter(|v| *v > 0)
        .ok_or("无效的定时间隔")?;
    let steps = timestamp
        .saturating_sub(previous)
        .checked_div(interval)
        .and_then(|v| v.checked_add(1))
        .ok_or("定时任务时间溢出")?;
    previous
        .checked_add(steps.checked_mul(interval).ok_or("定时任务时间溢出")?)
        .ok_or_else(|| "定时任务时间溢出".into())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn load(path: &Path) -> Result<Vec<Schedule>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("无法解析定时任务: {e}")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("无法读取定时任务: {e}")),
    }
}

fn save(path: &Path, schedules: &[Schedule]) -> Result<(), String> {
    let directory = path.parent().ok_or("无效的定时任务目录")?;
    fs::create_dir_all(directory).map_err(|e| format!("无法创建定时任务目录: {e}"))?;
    let bytes =
        serde_json::to_vec_pretty(schedules).map_err(|e| format!("无法序列化定时任务: {e}"))?;
    let mut temp = tempfile::NamedTempFile::new_in(directory)
        .map_err(|e| format!("无法创建定时任务临时文件: {e}"))?;
    temp.write_all(&bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| format!("无法写入定时任务: {e}"))?;
    temp.persist(path)
        .map_err(|e| format!("无法保存定时任务: {}", e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advances_past_missed_occurrences() {
        assert_eq!(next_after(100, 2, 100).unwrap(), 220);
        assert_eq!(next_after(100, 2, 341).unwrap(), 460);
        assert!(next_after(100, 0, 100).is_err());
        assert!(next_after(u64::MAX, 1, u64::MAX).is_err());
    }

    #[test]
    fn preserves_request_options_across_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let request: TurnRequest = serde_json::from_value(serde_json::json!({
            "provider": "codex",
            "cwd": dir.path(),
            "prompt": "scheduled prompt",
            "model": "test-model",
            "reasoning_effort": "high",
            "fast_mode": true,
            "permission_mode": "acceptEdits",
            "routing_mode": "group",
            "routing_group_id": "test-group"
        }))
        .unwrap();
        let schedule = Schedule {
            id: "test-schedule".into(),
            enabled: true,
            interval_minutes: 30,
            next_run_at: 12345,
            request,
        };

        save(&path, &[schedule]).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        let request = &loaded[0].request;
        assert_eq!(request.options.model.as_deref(), Some("test-model"));
        assert_eq!(request.options.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(request.options.fast_mode, Some(true));
        assert_eq!(
            request.options.permission_mode.as_deref(),
            Some("acceptEdits")
        );
        assert_eq!(
            request.routing_mode,
            Some(crate::routing::SessionRoutingMode::Group)
        );
        assert_eq!(request.routing_group_id.as_deref(), Some("test-group"));
    }

    #[test]
    fn loads_older_request_without_routing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let old_schedule = serde_json::json!([{
            "id": "old-schedule",
            "enabled": true,
            "interval_minutes": 30,
            "next_run_at": 12345,
            "request": {
                "provider": "codex",
                "cwd": dir.path(),
                "prompt": "older prompt",
                "model": "old-model",
                "reasoning_effort": "medium",
                "permission_mode": "default"
            }
        }]);
        fs::write(&path, serde_json::to_vec(&old_schedule).unwrap()).unwrap();

        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        let request = &loaded[0].request;
        assert_eq!(request.prompt, "older prompt");
        assert_eq!(request.options.model.as_deref(), Some("old-model"));
        assert_eq!(request.options.reasoning_effort.as_deref(), Some("medium"));
        assert_eq!(request.options.fast_mode, None);
        assert_eq!(request.options.permission_mode.as_deref(), Some("default"));
        assert_eq!(request.routing_enabled, None);
        assert_eq!(request.routing_mode, None);
        assert_eq!(request.routing_group_id, None);
    }

    #[test]
    fn persists_and_rejects_corrupt_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        assert!(load(&path).unwrap().is_empty());
        save(&path, &[]).unwrap();
        assert!(load(&path).unwrap().is_empty());
        fs::write(&path, b"invalid").unwrap();
        assert!(load(&path).is_err());
    }
}
