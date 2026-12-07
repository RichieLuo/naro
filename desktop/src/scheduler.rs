//! Local scheduled prompts. The host must keep one `Scheduler` alive and shut it down
//! before dropping the service. Only one scheduler may own a state directory.

use crate::{
    engine::TurnRequest,
    service::{Service, Status},
    settings,
};
use chrono::{Datelike, Local, LocalResult, TimeZone, Timelike};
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
const MAX_RECENT_RUNS: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleRule {
    Daily {
        hour: u8,
        minute: u8,
    },
    /// `days` uses ISO weekday numbers: 1 = Monday .. 7 = Sunday.
    Weekly {
        days: Vec<u8>,
        hour: u8,
        minute: u8,
    },
    /// Standard 5-field cron expression evaluated in local time:
    /// `minute hour day-of-month month day-of-week`.
    Cron {
        expression: String,
    },
    /// Legacy fixed-interval rule kept for backward compatibility.
    Interval {
        minutes: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleRunStatus {
    Running,
    Success,
    Failed,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRunRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    pub status: ScheduleRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub manual: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub enabled: bool,
    /// Legacy field kept so older `scheduled-prompts.json` files load seamlessly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_minutes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<ScheduleRule>,
    /// Unix timestamp in seconds. Missed occurrences are never replayed.
    pub next_run_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<ScheduleRunRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_runs: Vec<ScheduleRunRecord>,
    pub request: TurnRequest,
}

impl Schedule {
    pub fn effective_rule(&self) -> Result<ScheduleRule, String> {
        if let Some(rule) = &self.rule {
            return Ok(rule.clone());
        }
        if let Some(minutes) = self.interval_minutes {
            return Ok(ScheduleRule::Interval { minutes });
        }
        Err("缺少有效的调度规则".into())
    }

    pub fn display_name(&self) -> String {
        let trimmed = self.name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
        let first_line = self
            .request
            .prompt
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim();
        if first_line.is_empty() {
            return "未命名任务".to_owned();
        }
        let mut chars = first_line.chars();
        let preview: String = chars.by_ref().take(28).collect();
        if chars.next().is_some() {
            format!("{preview}…")
        } else {
            preview
        }
    }
}

struct State {
    schedules: Vec<Schedule>,
    active: HashMap<String, String>,
    stopping: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    path: PathBuf,
    service: Service,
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
            if schedule.rule.is_none()
                && let Some(minutes) = schedule.interval_minutes
            {
                schedule.rule = Some(ScheduleRule::Interval { minutes });
                changed = true;
            }
            validate(schedule)?;
            // Any run still marked Running from a previous process was interrupted on restart.
            if mark_stale_runs_stopped(schedule, now) {
                changed = true;
            }
            if schedule.enabled && schedule.next_run_at <= now {
                let rule = schedule.effective_rule()?;
                schedule.next_run_at = next_occurrence(&rule, schedule.next_run_at, now)?;
                changed = true;
            }
        }
        if changed {
            save(&path, &schedules)?;
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                schedules,
                active: HashMap::new(),
                stopping: false,
            }),
            wake: Condvar::new(),
            path,
            service,
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("naro-scheduler".into())
            .spawn(move || worker_loop(worker_shared))
            .map_err(|e| format!("无法启动定时任务线程: {e}"))?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn create(
        &self,
        name: String,
        request: TurnRequest,
        rule: ScheduleRule,
        enabled: bool,
    ) -> Result<Schedule, String> {
        validate_request_cwd(&request)?;
        let rule = normalize_rule(rule)?;
        let timestamp = now();
        let interval_minutes = match &rule {
            ScheduleRule::Interval { minutes } => Some(*minutes),
            _ => None,
        };
        let next_run_at = next_occurrence(&rule, timestamp, timestamp)?;
        let schedule = Schedule {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.trim().to_owned(),
            enabled,
            interval_minutes,
            rule: Some(rule),
            next_run_at,
            last_run: None,
            recent_runs: Vec::new(),
            request,
        };
        validate(&schedule)?;
        self.update(|schedules| {
            schedules.push(schedule.clone());
            Ok(())
        })?;
        Ok(schedule)
    }

    pub fn update_schedule(
        &self,
        id: &str,
        name: String,
        request: TurnRequest,
        rule: ScheduleRule,
        enabled: bool,
    ) -> Result<Schedule, String> {
        validate_request_cwd(&request)?;
        let rule = normalize_rule(rule)?;
        let timestamp = now();
        let next_run_at = next_occurrence(&rule, timestamp, timestamp)?;
        let interval_minutes = match &rule {
            ScheduleRule::Interval { minutes } => Some(*minutes),
            _ => None,
        };
        let mut updated_schedule = None;
        self.update(|schedules| {
            let schedule = schedules
                .iter_mut()
                .find(|s| s.id == id)
                .ok_or("找不到定时任务")?;
            schedule.name = name.trim().to_owned();
            schedule.enabled = enabled;
            schedule.interval_minutes = interval_minutes;
            schedule.rule = Some(rule.clone());
            schedule.next_run_at = next_run_at;
            schedule.request = request;
            validate(schedule)?;
            updated_schedule = Some(schedule.clone());
            Ok(())
        })?;
        updated_schedule.ok_or_else(|| "找不到定时任务".into())
    }

    pub fn list(&self) -> Result<Vec<Schedule>, String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "定时任务状态锁已损坏".to_owned())?;
        if sync_active_runs(&self.shared.service, &mut state, now()) {
            let _ = save(&self.shared.path, &state.schedules);
        }
        Ok(state.schedules.clone())
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "定时任务状态锁已损坏".to_owned())?;
        if state.stopping {
            return Err("定时任务已停止".into());
        }
        let mut updated = state.schedules.clone();
        let index = updated
            .iter()
            .position(|s| s.id == id)
            .ok_or("找不到定时任务")?;
        updated.remove(index);
        save(&self.shared.path, &updated)?;
        state.schedules = updated;
        state.active.remove(id);
        self.shared.wake.notify_one();
        Ok(())
    }

    /// Re-enabling starts from the next future occurrence rather than replaying missed runs.
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        self.update(|schedules| {
            let schedule = schedules
                .iter_mut()
                .find(|s| s.id == id)
                .ok_or("找不到定时任务")?;
            if enabled && !schedule.enabled {
                let timestamp = now();
                let rule = schedule.effective_rule()?;
                schedule.next_run_at = next_occurrence(&rule, timestamp, timestamp)?;
            }
            schedule.enabled = enabled;
            Ok(())
        })
    }

    /// Triggers a schedule immediately without shifting its next scheduled occurrence.
    pub fn run_now(&self, id: &str) -> Result<ScheduleRunRecord, String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "定时任务状态锁已损坏".to_owned())?;
        if state.stopping {
            return Err("定时任务已停止".into());
        }
        let timestamp = now();
        sync_active_runs(&self.shared.service, &mut state, timestamp);
        if state.active.contains_key(id) {
            return Err("该定时任务正在运行中，请等待当前执行完成".into());
        }
        let index = state
            .schedules
            .iter()
            .position(|s| s.id == id)
            .ok_or("找不到定时任务")?;
        let mut request = state.schedules[index].request.clone();
        request.client_message_id = Some(uuid::Uuid::new_v4());
        let record = match self.shared.service.start(request) {
            Ok(run) => {
                state.active.insert(id.to_owned(), run.id.clone());
                ScheduleRunRecord {
                    run_id: Some(run.id),
                    conversation_id: (!run.conversation_id.is_empty())
                        .then_some(run.conversation_id),
                    started_at: timestamp,
                    finished_at: None,
                    status: ScheduleRunStatus::Running,
                    error: None,
                    manual: true,
                }
            }
            Err(error) => {
                let record = ScheduleRunRecord {
                    run_id: None,
                    conversation_id: state.schedules[index].request.conversation_id.clone(),
                    started_at: timestamp,
                    finished_at: Some(timestamp),
                    status: ScheduleRunStatus::Failed,
                    error: Some(error.clone()),
                    manual: true,
                };
                push_run_record(&mut state.schedules[index], record);
                let _ = save(&self.shared.path, &state.schedules);
                return Err(error);
            }
        };
        push_run_record(&mut state.schedules[index], record.clone());
        let _ = save(&self.shared.path, &state.schedules);
        self.shared.wake.notify_one();
        Ok(record)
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

fn worker_loop(shared: Arc<Shared>) {
    loop {
        let mut state = match shared.state.lock() {
            Ok(state) => state,
            Err(_) => return,
        };
        if state.stopping {
            return;
        }
        let timestamp = now();
        if sync_active_runs(&shared.service, &mut state, timestamp) {
            let _ = save(&shared.path, &state.schedules);
        }
        if let Some(index) = state
            .schedules
            .iter()
            .position(|s| s.enabled && s.next_run_at <= timestamp)
        {
            let mut updated = state.schedules.clone();
            let schedule = &mut updated[index];
            let Ok(rule) = schedule.effective_rule() else {
                schedule.enabled = false;
                let _ = save(&shared.path, &updated);
                state.schedules = updated;
                continue;
            };
            let Ok(next) = next_occurrence(&rule, schedule.next_run_at, timestamp) else {
                schedule.enabled = false;
                let _ = save(&shared.path, &updated);
                state.schedules = updated;
                continue;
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
                if state.active.contains_key(&schedule_id) {
                    continue;
                }
                let record = match shared.service.start(request) {
                    Ok(run) => {
                        state.active.insert(schedule_id.clone(), run.id.clone());
                        ScheduleRunRecord {
                            run_id: Some(run.id),
                            conversation_id: (!run.conversation_id.is_empty())
                                .then_some(run.conversation_id),
                            started_at: timestamp,
                            finished_at: None,
                            status: ScheduleRunStatus::Running,
                            error: None,
                            manual: false,
                        }
                    }
                    Err(error) => {
                        eprintln!("Naro scheduled prompt skipped: {error}");
                        ScheduleRunRecord {
                            run_id: None,
                            conversation_id: state.schedules[index].request.conversation_id.clone(),
                            started_at: timestamp,
                            finished_at: Some(timestamp),
                            status: ScheduleRunStatus::Failed,
                            error: Some(error),
                            manual: false,
                        }
                    }
                };
                if let Some(schedule) = state.schedules.iter_mut().find(|s| s.id == schedule_id) {
                    push_run_record(schedule, record);
                    let _ = save(&shared.path, &state.schedules);
                }
                continue;
            }
            eprintln!("Naro scheduled prompt: unable to persist next occurrence");
            let _ = shared.wake.wait_timeout(state, Duration::from_secs(30));
            continue;
        }
        let max_wait = if state.active.is_empty() { 30 } else { 3 };
        let seconds = state
            .schedules
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.next_run_at.saturating_sub(timestamp))
            .min()
            .unwrap_or(max_wait)
            .min(max_wait)
            .max(1);
        let _ = shared
            .wake
            .wait_timeout(state, Duration::from_secs(seconds));
    }
}

fn sync_active_runs(service: &Service, state: &mut State, timestamp: u64) -> bool {
    if state.active.is_empty() {
        return false;
    }
    let running_ids: Vec<String> = service.running().into_iter().map(|run| run.id).collect();
    let mut finished_ids = Vec::new();
    let mut changed = false;

    for (schedule_id, run_id) in &state.active {
        let mut resolved_conv_id = None;
        let mut resolved_status = None;
        let mut resolved_error = None;

        if let Ok(run) = service.run(run_id) {
            let snap = run.snapshot();
            if !snap.run.conversation_id.is_empty() {
                resolved_conv_id = Some(snap.run.conversation_id.clone());
            }
            match snap.status {
                Status::Running => {}
                Status::Complete => resolved_status = Some(ScheduleRunStatus::Success),
                Status::Stopped => resolved_status = Some(ScheduleRunStatus::Stopped),
                Status::Failed => {
                    resolved_status = Some(ScheduleRunStatus::Failed);
                    resolved_error = snap.error;
                }
            }
        } else if !running_ids.iter().any(|id| id == run_id) {
            resolved_status = Some(ScheduleRunStatus::Success);
        }

        if let Some(schedule) = state.schedules.iter_mut().find(|s| &s.id == schedule_id) {
            if let Some(conv_id) = resolved_conv_id {
                if let Some(last) = &mut schedule.last_run
                    && last.run_id.as_deref() == Some(run_id.as_str())
                    && last.conversation_id.as_deref() != Some(conv_id.as_str())
                {
                    last.conversation_id = Some(conv_id.clone());
                    changed = true;
                }
                if let Some(rec) = schedule
                    .recent_runs
                    .iter_mut()
                    .find(|r| r.run_id.as_deref() == Some(run_id.as_str()))
                    && rec.conversation_id.as_deref() != Some(conv_id.as_str())
                {
                    rec.conversation_id = Some(conv_id);
                    changed = true;
                }
            }
            if let Some(final_status) = resolved_status {
                if let Some(last) = &mut schedule.last_run
                    && last.run_id.as_deref() == Some(run_id.as_str())
                {
                    last.status = final_status;
                    last.finished_at = Some(timestamp);
                    if resolved_error.is_some() {
                        last.error = resolved_error.clone();
                    }
                    changed = true;
                }
                if let Some(rec) = schedule
                    .recent_runs
                    .iter_mut()
                    .find(|r| r.run_id.as_deref() == Some(run_id.as_str()))
                {
                    rec.status = final_status;
                    rec.finished_at = Some(timestamp);
                    if resolved_error.is_some() {
                        rec.error = resolved_error.clone();
                    }
                    changed = true;
                }
                finished_ids.push(schedule_id.clone());
            }
        } else {
            finished_ids.push(schedule_id.clone());
        }
    }

    for schedule_id in finished_ids {
        state.active.remove(&schedule_id);
    }
    changed
}

fn mark_stale_runs_stopped(schedule: &mut Schedule, timestamp: u64) -> bool {
    let mut changed = false;
    if let Some(last) = &mut schedule.last_run
        && last.status == ScheduleRunStatus::Running
    {
        last.status = ScheduleRunStatus::Stopped;
        last.finished_at = Some(timestamp);
        changed = true;
    }
    for rec in &mut schedule.recent_runs {
        if rec.status == ScheduleRunStatus::Running {
            rec.status = ScheduleRunStatus::Stopped;
            rec.finished_at = Some(timestamp);
            changed = true;
        }
    }
    changed
}

fn push_run_record(schedule: &mut Schedule, record: ScheduleRunRecord) {
    schedule.last_run = Some(record.clone());
    schedule.recent_runs.insert(0, record);
    if schedule.recent_runs.len() > MAX_RECENT_RUNS {
        schedule.recent_runs.truncate(MAX_RECENT_RUNS);
    }
}

fn validate_request_cwd(request: &TurnRequest) -> Result<(), String> {
    if !request.cwd.is_absolute() || !request.cwd.is_dir() {
        return Err("定时任务工作目录必须是存在的绝对路径".into());
    }
    Ok(())
}

fn normalize_rule(rule: ScheduleRule) -> Result<ScheduleRule, String> {
    match rule {
        ScheduleRule::Daily { hour, minute } => {
            validate_hm(hour, minute)?;
            Ok(ScheduleRule::Daily { hour, minute })
        }
        ScheduleRule::Weekly {
            mut days,
            hour,
            minute,
        } => {
            validate_hm(hour, minute)?;
            days.retain(|d| (1..=7).contains(d));
            days.sort_unstable();
            days.dedup();
            if days.is_empty() {
                return Err("请至少选择一个星期几".into());
            }
            Ok(ScheduleRule::Weekly { days, hour, minute })
        }
        ScheduleRule::Cron { expression } => {
            let trimmed = expression.trim().to_owned();
            parse_cron(&trimmed)?;
            Ok(ScheduleRule::Cron {
                expression: trimmed,
            })
        }
        ScheduleRule::Interval { minutes } => {
            if minutes == 0 || minutes.checked_mul(60).is_none() {
                return Err("定时间隔必须是大于 0 的整数".into());
            }
            Ok(ScheduleRule::Interval { minutes })
        }
    }
}

fn validate_hm(hour: u8, minute: u8) -> Result<(), String> {
    if hour > 23 || minute > 59 {
        return Err("时间必须在 00:00 到 23:59 之间".into());
    }
    Ok(())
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
    let rule = normalize_rule(schedule.effective_rule()?)?;
    next_occurrence(&rule, schedule.next_run_at, schedule.next_run_at)?;
    Ok(())
}

/// Computes the next `count` upcoming run timestamps (Unix seconds) strictly after `now()`.
pub fn next_run_preview(rule: &ScheduleRule, count: usize) -> Result<Vec<u64>, String> {
    let rule = normalize_rule(rule.clone())?;
    let mut results = Vec::with_capacity(count);
    let mut cursor = now();
    for _ in 0..count {
        let next = next_occurrence(&rule, cursor, cursor)?;
        results.push(next);
        cursor = next;
    }
    Ok(results)
}

pub fn next_occurrence(rule: &ScheduleRule, previous: u64, after: u64) -> Result<u64, String> {
    match rule {
        ScheduleRule::Interval { minutes } => next_after_interval(previous, *minutes, after),
        ScheduleRule::Daily { hour, minute } => {
            validate_hm(*hour, *minute)?;
            let cron = CronSpec {
                minutes: 1u64 << (*minute as u32),
                hours: 1u32 << (*hour as u32),
                doms: u32::MAX,
                dom_wildcard: true,
                months: u16::MAX,
                dows: 0b0111_1111,
                dow_wildcard: true,
            };
            next_cron_after(&cron, after)
        }
        ScheduleRule::Weekly { days, hour, minute } => {
            validate_hm(*hour, *minute)?;
            if days.is_empty() {
                return Err("请至少选择一个星期几".into());
            }
            let mut dows = 0u8;
            for &d in days {
                if !(1..=7).contains(&d) {
                    return Err("无效的星期设置".into());
                }
                // Cron dow bitmask: 0 = Sun, 1 = Mon .. 6 = Sat
                let bit = if d == 7 { 0 } else { d };
                dows |= 1u8 << bit;
            }
            let cron = CronSpec {
                minutes: 1u64 << (*minute as u32),
                hours: 1u32 << (*hour as u32),
                doms: u32::MAX,
                dom_wildcard: true,
                months: u16::MAX,
                dows,
                dow_wildcard: false,
            };
            next_cron_after(&cron, after)
        }
        ScheduleRule::Cron { expression } => {
            let cron = parse_cron(expression)?;
            next_cron_after(&cron, after)
        }
    }
}

fn next_after_interval(previous: u64, minutes: u64, timestamp: u64) -> Result<u64, String> {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronSpec {
    minutes: u64,      // bits 0..=59
    hours: u32,        // bits 0..=23
    doms: u32,         // bits 1..=31
    dom_wildcard: bool,
    months: u16,       // bits 1..=12
    dows: u8,          // bits 0..=6 (0 = Sunday)
    dow_wildcard: bool,
}

/// Parses a standard 5-field cron expression: `minute hour day-of-month month day-of-week`.
pub fn parse_cron(expression: &str) -> Result<CronSpec, String> {
    let fields: Vec<&str> = expression.split_whitespace().collect();
    if fields.len() != 5 {
        return Err("Cron 表达式需要 5 个字段：分 时 日 月 周（例如 0 9 * * 1-5）".into());
    }
    let minutes = parse_cron_field(fields[0], 0, 59, false)?;
    let hours = parse_cron_field(fields[1], 0, 23, false)? as u32;
    let dom_wildcard = fields[2] == "*";
    let doms = parse_cron_field(fields[2], 1, 31, false)? as u32;
    let months = parse_cron_field(fields[3], 1, 12, false)? as u16;
    let dow_wildcard = fields[4] == "*";
    let dows = parse_cron_field(fields[4], 0, 7, true)? as u8;
    Ok(CronSpec {
        minutes,
        hours,
        doms,
        dom_wildcard,
        months,
        dows,
        dow_wildcard,
    })
}

fn parse_cron_field(field: &str, min: u8, max: u8, is_dow: bool) -> Result<u64, String> {
    if field.is_empty() {
        return Err("Cron 字段不能为空".into());
    }
    let mut mask = 0u64;
    for part in field.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(format!("无效的 Cron 字段：{field}"));
        }
        let (range_part, step) = if let Some((left, right)) = part.split_once('/') {
            let step: u8 = right
                .parse()
                .map_err(|_| format!("无效的 Cron 步长：{part}"))?;
            if step == 0 {
                return Err(format!("Cron 步长必须大于 0：{part}"));
            }
            (left, step)
        } else {
            (part, 1)
        };
        let (start, end) = if range_part == "*" {
            (min, if is_dow { 6 } else { max })
        } else if let Some((a, b)) = range_part.split_once('-') {
            let a = parse_cron_value(a, min, max, is_dow)?;
            let b = parse_cron_value(b, min, max, is_dow)?;
            if a > b {
                return Err(format!("无效的 Cron 范围：{part}"));
            }
            (a, b)
        } else {
            let v = parse_cron_value(range_part, min, max, is_dow)?;
            if part.contains('/') {
                (v, if is_dow { 6 } else { max })
            } else {
                (v, v)
            }
        };
        let mut cur = start;
        while cur <= end {
            let bit = if is_dow && cur == 7 { 0 } else { cur };
            mask |= 1u64 << (bit as u32);
            match cur.checked_add(step) {
                Some(next) => cur = next,
                None => break,
            }
        }
    }
    if mask == 0 {
        return Err(format!("Cron 字段未匹配任何值：{field}"));
    }
    Ok(mask)
}

fn parse_cron_value(token: &str, min: u8, max: u8, is_dow: bool) -> Result<u8, String> {
    let val: u8 = token
        .parse()
        .map_err(|_| format!("无效的 Cron 数值：{token}"))?;
    if val < min || val > max {
        return Err(format!(
            "Cron 数值 {val} 超出范围（允许 {min}..={max}）"
        ));
    }
    if is_dow && val == 7 {
        return Ok(7);
    }
    Ok(val)
}

fn next_cron_after(spec: &CronSpec, after_unix: u64) -> Result<u64, String> {
    let start_secs = after_unix
        .checked_div(60)
        .and_then(|m| m.checked_add(1))
        .and_then(|m| m.checked_mul(60))
        .ok_or("定时任务时间溢出")?;
    let start_i64 = i64::try_from(start_secs).map_err(|_| "定时任务时间溢出".to_owned())?;
    let start_dt = Local
        .timestamp_opt(start_i64, 0)
        .single()
        .ok_or("无法解析本地时间")?;

    let mut year = start_dt.year();
    let max_year = year + 8;
    let mut month = start_dt.month();
    let mut day = start_dt.day();
    let mut hour = start_dt.hour();
    let mut minute = start_dt.minute();

    while year <= max_year {
        if (spec.months & (1u16 << month)) == 0 {
            month += 1;
            if month > 12 {
                year += 1;
                month = 1;
            }
            day = 1;
            hour = 0;
            minute = 0;
            continue;
        }
        let dim = days_in_month(year, month);
        if day > dim {
            month += 1;
            if month > 12 {
                year += 1;
                month = 1;
            }
            day = 1;
            hour = 0;
            minute = 0;
            continue;
        }
        let Some(naive_date) = chrono::NaiveDate::from_ymd_opt(year, month, day) else {
            day += 1;
            hour = 0;
            minute = 0;
            continue;
        };
        let dow = naive_date.weekday().num_days_from_sunday(); // 0 = Sun .. 6 = Sat
        let dom_match = (spec.doms & (1u32 << day)) != 0;
        let dow_match = (spec.dows & (1u8 << dow)) != 0;
        let day_ok = if spec.dom_wildcard && spec.dow_wildcard {
            true
        } else if spec.dom_wildcard {
            dow_match
        } else if spec.dow_wildcard {
            dom_match
        } else {
            // Standard cron semantics: when both dom and dow are restricted, either matching triggers.
            dom_match || dow_match
        };
        if !day_ok {
            day += 1;
            hour = 0;
            minute = 0;
            continue;
        }
        if (spec.hours & (1u32 << hour)) == 0 {
            hour += 1;
            if hour > 23 {
                day += 1;
                hour = 0;
            }
            minute = 0;
            continue;
        }
        if (spec.minutes & (1u64 << minute)) == 0 {
            minute += 1;
            if minute > 59 {
                hour += 1;
                if hour > 23 {
                    day += 1;
                    hour = 0;
                }
                minute = 0;
            }
            continue;
        }
        if let Some(naive_dt) = naive_date.and_hms_opt(hour, minute, 0) {
            let ts = match Local.from_local_datetime(&naive_dt) {
                LocalResult::Single(dt) => Some(dt.timestamp()),
                LocalResult::Ambiguous(earliest, latest) => {
                    let e = earliest.timestamp();
                    if e > after_unix as i64 {
                        Some(e)
                    } else {
                        Some(latest.timestamp())
                    }
                }
                LocalResult::None => None,
            };
            if let Some(ts) = ts
                && ts > after_unix as i64
            {
                return u64::try_from(ts).map_err(|_| "定时任务时间溢出".to_owned());
            }
        }
        minute += 1;
        if minute > 59 {
            hour += 1;
            if hour > 23 {
                day += 1;
                hour = 0;
            }
            minute = 0;
        }
    }
    Err("未来 8 年内未找到匹配的触发时间，请检查 Cron 表达式".into())
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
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
    fn advances_past_missed_interval_occurrences() {
        assert_eq!(next_after_interval(100, 2, 100).unwrap(), 220);
        assert_eq!(next_after_interval(100, 2, 341).unwrap(), 460);
        assert!(next_after_interval(100, 0, 100).is_err());
        assert!(next_after_interval(u64::MAX, 1, u64::MAX).is_err());
    }

    #[test]
    fn parses_and_computes_daily_weekly_and_cron_schedules() {
        let base = Local
            .with_ymd_and_hms(2026, 12, 7, 8, 30, 0) // Monday 2026-12-07 08:30
            .single()
            .unwrap()
            .timestamp() as u64;

        // Daily at 09:00 -> same day 09:00
        let next_daily = next_occurrence(
            &ScheduleRule::Daily { hour: 9, minute: 0 },
            base,
            base,
        )
        .unwrap();
        let dt = Local.timestamp_opt(next_daily as i64, 0).single().unwrap();
        assert_eq!((dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute()), (2026, 12, 7, 9, 0));

        // Daily at 08:00 -> next day 08:00
        let next_daily_tomorrow = next_occurrence(
            &ScheduleRule::Daily { hour: 8, minute: 0 },
            base,
            base,
        )
        .unwrap();
        let dt = Local
            .timestamp_opt(next_daily_tomorrow as i64, 0)
            .single()
            .unwrap();
        assert_eq!((dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute()), (2026, 12, 8, 8, 0));

        // Weekly on Wed(3) and Fri(5) at 18:30 -> Wed 2026-12-09 18:30
        let next_weekly = next_occurrence(
            &ScheduleRule::Weekly {
                days: vec![3, 5],
                hour: 18,
                minute: 30,
            },
            base,
            base,
        )
        .unwrap();
        let dt = Local.timestamp_opt(next_weekly as i64, 0).single().unwrap();
        assert_eq!((dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute()), (2026, 12, 9, 18, 30));

        // Cron: every 15 minutes
        let next_cron = next_occurrence(
            &ScheduleRule::Cron {
                expression: "*/15 * * * *".into(),
            },
            base,
            base,
        )
        .unwrap();
        let dt = Local.timestamp_opt(next_cron as i64, 0).single().unwrap();
        assert_eq!((dt.hour(), dt.minute()), (8, 45));

        // Invalid cron rejected
        assert!(parse_cron("invalid").is_err());
        assert!(parse_cron("60 * * * *").is_err());
        assert!(parse_cron("*/0 * * * *").is_err());
    }

    #[test]
    fn preserves_request_options_and_rule_across_save_and_load() {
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
            name: "每日巡检".into(),
            enabled: true,
            interval_minutes: None,
            rule: Some(ScheduleRule::Daily { hour: 9, minute: 30 }),
            next_run_at: 12345,
            last_run: None,
            recent_runs: Vec::new(),
            request,
        };

        save(&path, &[schedule]).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "每日巡检");
        assert_eq!(
            loaded[0].effective_rule().unwrap(),
            ScheduleRule::Daily { hour: 9, minute: 30 }
        );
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
    fn loads_legacy_interval_schedule_without_new_fields() {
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
        assert_eq!(
            loaded[0].effective_rule().unwrap(),
            ScheduleRule::Interval { minutes: 30 }
        );
        assert_eq!(loaded[0].display_name(), "older prompt");
        let request = &loaded[0].request;
        assert_eq!(request.prompt, "older prompt");
        assert_eq!(request.options.model.as_deref(), Some("old-model"));
        assert_eq!(request.options.reasoning_effort.as_deref(), Some("medium"));
        assert_eq!(request.options.fast_mode, None);
        assert_eq!(request.options.permission_mode.as_deref(), Some("default"));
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
