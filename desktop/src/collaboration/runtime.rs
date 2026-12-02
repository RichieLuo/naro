use super::*;
use crate::{
    engine::{
        TurnRequest,
        work::{StepKind, StepStatus},
    },
    service::Status,
};
use std::time::Instant;

const MAX_CONCURRENT_HELPERS: usize = 4;

impl Collaborations {
    pub fn call(&self, token: &str, name: &str, args: Value) -> Result<Value, String> {
        let cid = self
            .0
            .tokens
            .lock()
            .unwrap()
            .get(token)
            .cloned()
            .ok_or("当前轮次协作通道已关闭")?;
        let c = self.get(&cid)?;
        if !c.authorization.enabled || c.status != "active" {
            return Err("当前轮次已结束或智能团队已停止".into());
        }
        if !self
            .0
            .service
            .client_authorized(c.origin_client_id.as_deref())
        {
            return Err("发起设备授权已撤销".into());
        }
        match name {
            "naro_start_helper" => self.start_helper(&cid, args),
            "naro_message_helper" => self.message_helper(&cid, args),
            "naro_helper_status" => {
                if let Some(hid) = args["helper_id"].as_str() {
                    Ok(helper_tool_summary(find_helper(&c, hid)?))
                } else {
                    Ok(json!({
                        "members": c.authorization.profiles.iter().map(|p| json!({
                            "profile_id": p.id,
                            "name": p.name,
                            "provider": p.provider,
                            "model": p.model,
                            "purpose": p.purpose,
                            "read_only": p.read_only,
                            "permission_mode": p.permission_mode,
                        })).collect::<Vec<_>>(),
                        "profiles": c.authorization.profiles,
                        "helpers": c.helpers.iter().map(helper_tool_summary).collect::<Vec<_>>(),
                        "launch_count": c.launch_count,
                        "attempt_count": c.attempt_count,
                        "limits": {
                            "max_helpers": c.authorization.max_helpers,
                            "max_attempts": c.authorization.max_attempts,
                            "concurrency": MAX_CONCURRENT_HELPERS
                        }
                    }))
                }
            }
            "naro_wait_helper" => {
                let hid = required_text(&args, "helper_id", 128)?;
                let seconds = args["timeout_seconds"]
                    .as_u64()
                    .unwrap_or(120)
                    .clamp(1, 300);
                let deadline = Instant::now() + Duration::from_secs(seconds);
                let mut db = self.0.store.lock().unwrap();
                loop {
                    if !self.0.tokens.lock().unwrap().contains_key(token)
                        || !self
                            .0
                            .service
                            .client_authorized(c.origin_client_id.as_deref())
                    {
                        return Err("当前轮次已结束或停止".into());
                    }
                    let c = db.data.records.get_mut(&cid).ok_or("协作记录不存在")?;
                    let h = c
                        .helpers
                        .iter_mut()
                        .find(|h| h.id == hid)
                        .ok_or("未找到该团队成员任务")?;
                    if !h.active()
                        || matches!(h.status.as_str(), "waiting_approval" | "waiting_question")
                        || Instant::now() >= deadline
                    {
                        if !h.active() {
                            h.delivery = "tool_result".into();
                        }
                        let result = helper_tool_summary(h);
                        db.save()?;
                        return Ok(result);
                    }
                    let duration = deadline.saturating_duration_since(Instant::now());
                    let (next, _) = self.0.changed.wait_timeout(db, duration).unwrap();
                    db = next;
                }
            }
            "naro_stop_helper" => {
                let op = optional_text(&args, "operation_id", 64);
                let hid = required_text(&args, "helper_id", 128)?;
                let _actions = self.0.actions.lock().unwrap();
                let payload = json!({"cid": cid, "name": name, "args": args});
                {
                    let db = self.0.store.lock().unwrap();
                    if let Some(v) = db.repeated(&op, &payload)? {
                        return Ok(v);
                    }
                }
                self.stop(&cid, Some(&hid))?;
                let value = helper_tool_summary(find_helper(&self.get(&cid)?, &hid)?);
                let mut db = self.0.store.lock().unwrap();
                db.remember(&op, &payload, value.clone());
                db.save()?;
                Ok(value)
            }
            _ => Err("未知协作工具".into()),
        }
    }

    fn start_helper(&self, cid: &str, args: Value) -> Result<Value, String> {
        let _actions = self.0.actions.lock().unwrap();
        let op = optional_text(&args, "operation_id", 64);
        let payload = json!({"cid": cid, "name": "start", "args": args});
        {
            let db = self.0.store.lock().unwrap();
            if let Some(v) = db.repeated(&op, &payload)? {
                return Ok(v);
            }
        }
        let profile_ref = required_text(&args, "profile_id", 128)?;
        let goal = args["goal"]
            .as_str()
            .or_else(|| args["task"].as_str())
            .or_else(|| args["prompt"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 32000 && !s.contains('\0'))
            .ok_or("请提供清晰的任务目标（goal）")?
            .to_owned();
        if contains_private_key(&goal) {
            return Err("任务内容包含私钥块，已拒绝传递".into());
        }
        let context = optional_text(&args, "context", 256 * 1024);
        if contains_private_key(&context) {
            return Err("上下文包含私钥块，已拒绝传递".into());
        }
        let work_key = {
            let raw = optional_text(&args, "work_key", 128);
            if raw.is_empty() { id() } else { raw }
        };
        let c = self.get(cid)?;
        let p = resolve_profile(&c.authorization.profiles, &profile_ref)
            .ok_or("未找到对应的已配置团队成员，请先调用 naro_helper_status 查看 profile_id")?
            .clone();

        if let Some(existing) = c.helpers.iter().find(|h| h.work_key == work_key) {
            let result = json!({
                "helper": helper_tool_summary(existing),
                "helper_id": existing.id,
                "duplicate_work": true,
                "message": "该任务已派发，返回已有任务状态"
            });
            let mut db = self.0.store.lock().unwrap();
            db.remember(&op, &payload, result.clone());
            db.save()?;
            return Ok(result);
        }
        if c.helpers.len() >= c.authorization.max_helpers as usize
            || c.attempt_count >= c.authorization.max_attempts
        {
            return self.budget_error(cid);
        }

        let h = Helper {
            id: id(),
            work_key,
            profile: p.clone(),
            goal,
            scope: optional_text(&args, "scope", 16000),
            constraints: optional_text(&args, "constraints", 16000),
            context,
            allowed_actions: optional_text(&args, "allowed_actions", 16000),
            expected_return: optional_text(&args, "expected_return", 16000),
            assignment_reason: optional_text(&args, "assignment_reason", 4096),
            status: "starting".into(),
            session_id: None,
            run_id: None,
            attempts: vec![],
            output: String::new(),
            error: None,
            reported_model: None,
            model_source: None,
            work: Default::default(),
            approval: None,
            question: None,
            delivery: "awaiting_tool".into(),
            created_at: now(),
            updated_at: now(),
            stop_requested_at: None,
            messages: vec![],
        };
        let summary = helper_tool_summary(&h);
        let mut db = self.0.store.lock().unwrap();
        let c = db.data.records.get_mut(cid).ok_or("协作不存在")?;
        if !c.authorization.enabled || c.status != "active" {
            return Err("智能团队已停止，无法派发新任务".into());
        }
        c.event(
            "delegated",
            format!("指派 {}：{}", h.profile.name, engine::short(&h.goal, 120)),
        );
        c.helpers.push(h);
        db.remember(&op, &payload, summary.clone());
        db.save()?;
        drop(db);
        self.0.changed.notify_all();
        // Trigger immediate dispatch instead of waiting for the next tick interval.
        self.tick();
        Ok(summary)
    }

    fn message_helper(&self, cid: &str, args: Value) -> Result<Value, String> {
        let _actions = self.0.actions.lock().unwrap();
        let op = optional_text(&args, "operation_id", 64);
        let hid = required_text(&args, "helper_id", 128)?;
        let text = required_text(&args, "text", 256 * 1024)?;
        if contains_private_key(&text) {
            return Err("消息内容包含私钥块，已拒绝传递".into());
        }
        let payload = json!({"cid": cid, "name": "message", "args": args});
        let mut db = self.0.store.lock().unwrap();
        if let Some(v) = db.repeated(&op, &payload)? {
            return Ok(v);
        }
        let c = db.data.records.get_mut(cid).ok_or("协作不存在")?;
        if !c.authorization.enabled || c.status != "active" {
            return Err("智能团队已停止或当前轮次已结束".into());
        }
        if c.attempt_count >= c.authorization.max_attempts && args["question_id"].is_null() {
            drop(db);
            return self.budget_error(cid);
        }
        let h = c
            .helpers
            .iter_mut()
            .find(|h| h.id == hid)
            .ok_or("未找到该团队成员任务")?;
        if let Some(question_id) = args["question_id"].as_str() {
            let question = h
                .question
                .as_ref()
                .filter(|q| {
                    q.id == question_id
                        && !q
                            .questions
                            .iter()
                            .any(|q| q.secret || q.id.starts_with("mcp_tool_call_approval_"))
                })
                .ok_or("该问题已失效或需由用户亲自回答")?;
            let answers: engine::QuestionAnswers =
                serde_json::from_value(args["answers"].clone())
                    .map_err(|_| "请提供结构化答案（answers）")?;
            if h.status != "waiting_question"
                || h.stop_requested_at.is_some()
                || question
                    .questions
                    .iter()
                    .any(|q| answers.get(&q.id).is_none_or(|a| !q.accepts(a)))
            {
                return Err("问题已结束或答案格式无效".into());
            }
            let run = self
                .0
                .service
                .run(h.run_id.as_deref().ok_or("成员尚未启动")?)?;
            run.answer(question_id, answers)?;
            h.messages.push(text);
            h.question = None;
            h.status = "running".into();
            let result = helper_tool_summary(h);
            c.event("question_answered", "主智能体已回复成员提问");
            db.remember(&op, &payload, result.clone());
            db.save()?;
            return Ok(result);
        }
        if h.active() {
            return Err("该成员正在执行中，请先等待完成（naro_wait_helper）后再补充指令".into());
        }
        h.messages.push(text);
        h.status = "starting".into();
        h.delivery = "awaiting_tool".into();
        h.run_id = None;
        h.error = None;
        h.stop_requested_at = None;
        let result = helper_tool_summary(h);
        let name = h.profile.name.clone();
        c.event("supplement", format!("向 {name} 发送后续指示"));
        db.remember(&op, &payload, result.clone());
        db.save()?;
        drop(db);
        self.0.changed.notify_all();
        self.tick();
        Ok(result)
    }

    fn budget_error(&self, cid: &str) -> Result<Value, String> {
        let mut db = self.0.store.lock().unwrap();
        if let Some(c) = db.data.records.get_mut(cid) {
            c.error = Some("已达到本次团队任务上限".into());
            c.event("budget", "团队任务数已达上限");
        }
        db.save()?;
        Err("已达到本次团队任务上限，请汇总现有结果回复用户".into())
    }

    pub fn action(&self, cid: &str, mut action: Action) -> Result<Collaboration, String> {
        let _actions = self.0.actions.lock().unwrap();
        if action.operation_id.trim().is_empty() {
            action.operation_id = id();
        }
        let payload = json!({"cid": cid, "action": action});
        {
            let db = self.0.store.lock().unwrap();
            if db.repeated(&action.operation_id, &payload)?.is_some() {
                return self.get_without_lock(cid, &db);
            }
        }
        match action.action.as_str() {
            "stop" => {
                self.stop(cid, None)?;
            }
            "stop_helper" => {
                self.stop(
                    cid,
                    Some(action.helper_id.as_deref().ok_or("缺少成员 ID")?),
                )?;
            }
            "approve" | "answer" => {
                let c = self.get(cid)?;
                if matches!(c.status.as_str(), "stopping" | "stopped") {
                    return Err("任务已停止".into());
                }
                let h = find_helper(&c, action.helper_id.as_deref().ok_or("缺少成员 ID")?)?;
                if !h.active() || h.stop_requested_at.is_some() {
                    return Err("成员任务已结束或已停止".into());
                }
                let run = self
                    .0
                    .service
                    .run(h.run_id.as_deref().ok_or("成员尚未启动")?)?;
                if action.action == "answer" {
                    run.answer(
                        action.question_id.as_deref().ok_or("缺少问题 ID")?,
                        action.answers.clone().ok_or("缺少答案")?,
                    )?;
                } else {
                    let approval = action.approval_id.as_deref().ok_or("缺少审批 ID")?;
                    if let Some(option) = &action.option_id {
                        run.approve_option(approval, option)?;
                    } else {
                        run.approve(approval, action.allow.ok_or("缺少审批决定")?)?;
                    }
                }
            }
            "reconcile" => {
                let text = action
                    .text
                    .as_deref()
                    .unwrap_or("已确认")
                    .trim()
                    .to_owned();
                let mut db = self.0.store.lock().unwrap();
                if let Some(c) = db.data.records.get_mut(cid) {
                    c.status = "stopped".into();
                    c.authorization.enabled = false;
                    c.event("reconciled", format!("已确认：{text}"));
                    db.save()?;
                }
            }
            _ => return Err("未知协作操作".into()),
        }
        let c = self.get(cid)?;
        let mut db = self.0.store.lock().unwrap();
        db.remember(&action.operation_id, &payload, json!({"id": cid}));
        db.save()?;
        self.0.changed.notify_all();
        Ok(c)
    }

    fn get_without_lock(&self, cid: &str, db: &Store) -> Result<Collaboration, String> {
        db.data.records.get(cid).cloned().ok_or("协作不存在".into())
    }

    pub(super) fn stop(&self, cid: &str, helper: Option<&str>) -> Result<(), String> {
        let mut db = self.0.store.lock().unwrap();
        let c = db.data.records.get_mut(cid).ok_or("协作不存在")?;
        if helper.is_none() {
            c.authorization.enabled = false;
            c.status = "stopping".into();
            if let Some(session) = &c.parent_session_id {
                self.0.grants.lock().unwrap().remove(&(
                    c.parent_provider,
                    session.clone(),
                    c.origin_client_id.clone(),
                ));
            }
        }
        let mut runs = vec![];
        let mut found = helper.is_none();
        for h in c
            .helpers
            .iter_mut()
            .filter(|h| helper.is_none_or(|id| id == h.id))
        {
            found = true;
            if !h.active() {
                continue;
            }
            h.stop_requested_at = Some(now());
            h.approval = None;
            h.question = None;
            h.delivery = "stopped".into();
            if let Some(run) = &h.run_id {
                h.status = "stopping".into();
                runs.push(run.clone());
            } else {
                h.status = "stopped".into();
            }
        }
        if !found {
            return Err("未找到该团队成员任务".into());
        }
        if helper.is_none() && !c.helpers.iter().any(|h| h.active()) {
            c.status = "stopped".into();
        }
        c.event("stop_requested", "已停止团队任务");
        db.save()?;
        drop(db);
        if helper.is_none() {
            self.0.tokens.lock().unwrap().retain(|_, id| id != cid);
        }
        for id in runs {
            if let Ok(run) = self.0.service.run(&id) {
                run.stop();
            }
        }
        self.0.changed.notify_all();
        Ok(())
    }

    pub(super) fn tick(&self) {
        for c in self.list() {
            let parent_stopped = self
                .0
                .service
                .run(&c.parent_run_id)
                .ok()
                .is_some_and(|r| r.is_cancelled());
            if (parent_stopped
                || !self
                    .0
                    .service
                    .client_authorized(c.origin_client_id.as_deref()))
                && c.authorization.enabled
            {
                let _ = self.stop(&c.id, None);
                continue;
            }

            if c.authorization.enabled {
                for h in c
                    .helpers
                    .iter()
                    .filter(|h| matches!(h.status.as_str(), "starting" | "queued_until_parent_idle"))
                {
                    let key = format!("{}:{}", c.id, h.id);
                    {
                        let mut workers = self.0.workers.lock().unwrap();
                        if workers.len() >= MAX_CONCURRENT_HELPERS || workers.contains(&key) {
                            continue;
                        }
                        workers.insert(key.clone());
                    }
                    let host = self.clone();
                    let cid = c.id.clone();
                    let hid = h.id.clone();
                    if let Err(e) = std::thread::Builder::new()
                        .name("naro-helper".into())
                        .spawn(move || host.run_helper(&cid, &hid, &key))
                    {
                        self.fail(&c.id, &h.id, &format!("无法启动团队成员：{e}"));
                        self.0
                            .workers
                            .lock()
                            .unwrap()
                            .remove(&format!("{}:{}", c.id, h.id));
                    }
                }
            }

            if c.status == "stopping" && !c.helpers.iter().any(|h| h.active()) {
                let mut db = self.0.store.lock().unwrap();
                if let Some(current) = db.data.records.get_mut(&c.id) {
                    current.status = "stopped".into();
                    let _ = db.save();
                }
            }
        }
    }

    fn fail(&self, cid: &str, hid: &str, error: &str) {
        let mut db = self.0.store.lock().unwrap();
        if let Some(c) = db.data.records.get_mut(cid) {
            if let Some(h) = c.helpers.iter_mut().find(|h| h.id == hid) {
                h.status = "failed".into();
                h.error = Some(error.into());
                h.approval = None;
                h.question = None;
                for a in h.attempts.iter_mut().filter(|a| a.ended_at.is_none()) {
                    a.status = "failed".into();
                    a.error = Some(error.into());
                    a.ended_at = Some(now());
                }
            }
            c.event("helper_failed", format!("执行失败：{error}"));
        }
        let _ = db.save();
        self.0.changed.notify_all();
    }

    fn run_helper(&self, cid: &str, hid: &str, key: &str) {
        let outcome = self.execute_helper(cid, hid);
        if let Err(error) = outcome {
            self.fail(cid, hid, &error);
        }
        self.0.workers.lock().unwrap().remove(key);
        self.0.changed.notify_all();
    }

    fn execute_helper(&self, cid: &str, hid: &str) -> Result<(), String> {
        let c = self.get(cid)?;
        let h = find_helper(&c, hid)?.clone();
        if !c.authorization.enabled || h.stop_requested_at.is_some() {
            return Ok(());
        }
        // Best-effort snapshot for diff summary; never block or fail execution on large/non-git repos.
        let baseline = snapshot::capture(&c.cwd)
            .ok()
            .and_then(|s| snapshot::save(&self.0.snapshots, &s).ok().map(|()| s));

        let requested = h.profile.options();
        let mut effective = requested.clone();
        let permissions = engine::helper_permission_options(
            h.profile.provider,
            requested.permission_mode.as_deref(),
            h.profile.read_only,
        )?;
        effective.permission_mode = permissions.permission_mode.clone();
        effective.approval_policy = permissions.approval_policy.clone();

        let prompt = build_helper_prompt(&h, &c.cwd);
        let mut request: TurnRequest = serde_json::from_value(json!({
            "provider": h.profile.provider,
            "session_id": h.session_id,
            "cwd": c.cwd,
            "model": requested.model,
            "reasoning_effort": requested.reasoning_effort,
            "fast_mode": requested.fast_mode,
            "permission_mode": effective.permission_mode,
            "approval_policy": effective.approval_policy,
            "prompt": prompt
        }))
        .map_err(|e| e.to_string())?;
        // Always give team members real native tools (read-only members use native plan/read-only mode).
        request.materials_only = false;

        {
            let mut db = self.0.store.lock().unwrap();
            let c = db.data.records.get_mut(cid).ok_or("协作不存在")?;
            if !c.authorization.enabled || c.attempt_count >= c.authorization.max_attempts {
                return Err("团队已停止或达到任务上限".into());
            }
            let h = c
                .helpers
                .iter_mut()
                .find(|h| h.id == hid)
                .ok_or("未找到该团队成员任务")?;
            if h.stop_requested_at.is_some() {
                return Ok(());
            }
            h.status = "starting".into();
            h.run_id = None;
            h.attempts.push(Attempt {
                id: id(),
                run_id: None,
                session_id: h.session_id.clone(),
                requested_options: requested.clone(),
                effective_options: effective,
                status: "starting".into(),
                started_at: now(),
                ended_at: None,
                output: String::new(),
                error: None,
                reported_model: None,
                model_source: None,
                work: Default::default(),
                baseline_id: baseline.as_ref().map(|s| s.id.clone()),
                snapshot_id: None,
                changes: vec![],
                verification: vec![],
                unverified: vec![],
            });
            c.attempt_count += 1;
            db.save()?;
        }

        let summary = self.0.service.start_collaboration_helper(
            request,
            None,
            c.origin_client_id.clone(),
        )?;
        let run = self.0.service.run(&summary.id)?;
        {
            let mut db = self.0.store.lock().unwrap();
            let c = db.data.records.get_mut(cid).unwrap();
            c.launch_count += 1;
            let h = c.helpers.iter_mut().find(|h| h.id == hid).unwrap();
            h.run_id = Some(summary.id.clone());
            h.attempts.last_mut().unwrap().run_id = Some(summary.id.clone());
            if h.stop_requested_at.is_some() || !c.authorization.enabled {
                run.stop();
            }
            db.save()?;
        }

        let start = Instant::now();
        let mut revision = run.subscribe();
        let mut stop_at = None;
        let event_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|e| e.to_string())?;
        loop {
            let current = self.get(cid)?;
            let helper = find_helper(&current, hid)?;
            if helper.stop_requested_at.is_some() || !current.authorization.enabled {
                run.stop();
                stop_at.get_or_insert_with(Instant::now);
            }
            let snap = run.snapshot();
            let pending = snap.approval.is_some() || snap.question.is_some();
            if start.elapsed()
                > Duration::from_secs(if pending {
                    24 * 60 * 60
                } else {
                    current.authorization.timeout_seconds as u64
                })
            {
                run.stop();
                stop_at.get_or_insert_with(Instant::now);
            }
            if stop_at.is_some_and(|at| at.elapsed() > Duration::from_secs(20))
                && snap.status == Status::Running
            {
                let mut db = self.0.store.lock().unwrap();
                let c = db.data.records.get_mut(cid).unwrap();
                let h = c.helpers.iter_mut().find(|h| h.id == hid).unwrap();
                h.status = "stopped".into();
                h.delivery = "stopped".into();
                h.approval = None;
                h.question = None;
                h.error = Some("停止超时".into());
                db.save()?;
                return Ok(());
            }
            {
                let mut db = self.0.store.lock().unwrap();
                let c = db.data.records.get_mut(cid).unwrap();
                let enabled = c.authorization.enabled;
                let h = c.helpers.iter_mut().find(|h| h.id == hid).unwrap();
                let stopped = h.stop_requested_at.is_some() || !enabled || stop_at.is_some();
                h.status = if snap.status == Status::Running {
                    if stopped {
                        "stopping"
                    } else if snap.approval.is_some() {
                        "waiting_approval"
                    } else if snap.question.is_some() {
                        "waiting_question"
                    } else {
                        "running"
                    }
                } else if stopped || snap.status == Status::Stopped {
                    "stopped"
                } else if snap.status == Status::Failed {
                    "failed"
                } else {
                    "collecting_evidence"
                }
                .into();
                h.session_id = snap.run.session_id.clone().or_else(|| h.session_id.clone());
                h.updated_at = now();
                if !stopped {
                    h.output = snap
                        .replies()
                        .iter()
                        .map(|r| r.text.as_ref())
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    h.work = snap.work.clone();
                    h.error = snap.error.clone();
                    h.reported_model = snap.reported_model.clone();
                    h.model_source = snap.model_source.clone();
                    h.approval = snap.approval.clone();
                    h.question = snap.question.clone();
                } else {
                    h.approval = None;
                    h.question = None;
                    h.delivery = "stopped".into();
                }
                let a = h.attempts.last_mut().unwrap();
                a.status = h.status.clone();
                a.session_id = h.session_id.clone();
                a.output = h.output.clone();
                a.work = h.work.clone();
                a.error = h.error.clone();
                a.reported_model = h.reported_model.clone();
                a.model_source = h.model_source.clone();
                if snap.status != Status::Running {
                    a.ended_at = Some(now());
                }
                c.revision += 1;
                c.updated_at = now();
                db.save()?;
            }
            self.0.changed.notify_all();
            if snap.status != Status::Running {
                break;
            }
            let _ = event_runtime.block_on(async {
                tokio::time::timeout(Duration::from_secs(1), revision.changed()).await
            });
        }

        let after = if baseline.is_some() {
            snapshot::capture(&c.cwd)
                .ok()
                .and_then(|s| snapshot::save(&self.0.snapshots, &s).ok().map(|()| s))
        } else {
            None
        };
        let mut db = self.0.store.lock().unwrap();
        let c = db.data.records.get_mut(cid).unwrap();
        let parent_finished = c.status != "active";
        let h = c.helpers.iter_mut().find(|h| h.id == hid).unwrap();
        let a = h.attempts.last_mut().unwrap();
        if let (Some(before), Some(after)) = (&baseline, &after) {
            a.snapshot_id = Some(after.id.clone());
            a.changes = snapshot::changes(before, after);
        }
        a.verification = verification(&a.work);
        if h.status == "collecting_evidence" {
            h.status = "completed".into();
            a.status = "completed".into();
        }
        if parent_finished && h.delivery != "stopped" {
            h.delivery = "next_turn".into();
        }
        let name = h.profile.name.clone();
        c.event("returned", format!("{name} 已完成任务"));
        db.save()?;
        Ok(())
    }
}

fn build_helper_prompt(h: &Helper, cwd: &Path) -> String {
    if let Some(followup) = h.messages.last()
        && h.session_id.is_some()
    {
        return followup.clone();
    }
    let mut parts = vec![format!(
        "你是 Naro 智能团队中的成员「{}」{}。请直接在当前工作区（{}）完成以下任务，并在最后清晰总结结论、改动和验证情况。",
        h.profile.name,
        if h.profile.purpose.is_empty() {
            String::new()
        } else {
            format!("（职责：{}）", h.profile.purpose)
        },
        cwd.display()
    )];
    if h.profile.read_only {
        parts.push("当前模式：仅分析与审查（请勿修改项目文件）。".into());
    }
    parts.push(format!("任务目标：\n{}", h.goal));
    if !h.scope.is_empty() {
        parts.push(format!("关注范围：\n{}", h.scope));
    }
    if !h.context.is_empty() {
        parts.push(format!("背景与上下文：\n{}", h.context));
    }
    if !h.constraints.is_empty() {
        parts.push(format!("约束条件：\n{}", h.constraints));
    }
    if !h.expected_return.is_empty() {
        parts.push(format!("期望交付：\n{}", h.expected_return));
    }
    if let Some(followup) = h.messages.last() {
        parts.push(format!("补充说明：\n{followup}"));
    }
    parts.join("\n\n")
}

fn helper_tool_summary(h: &Helper) -> Value {
    let changed_files: Vec<String> = h
        .attempts
        .last()
        .map(|a| {
            a.changes
                .iter()
                .map(|c| format!("{}: {}", c.kind, c.path))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "id": h.id,
        "helper_id": h.id,
        "member": h.profile.name,
        "provider": h.profile.provider,
        "model": h.reported_model.as_deref().or(h.profile.model.as_deref()),
        "goal": h.goal,
        "status": h.status,
        "done": !h.active(),
        "output": h.output,
        "error": h.error,
        "changed_files": changed_files,
        "session_id": h.session_id,
        "waiting_approval": h.approval.as_ref().map(|a| json!({"id": a.id, "title": a.title})),
        "waiting_question": h.question.as_ref().map(|q| json!({"id": q.id, "questions": q.questions})),
    })
}

fn resolve_profile<'a>(profiles: &'a [Profile], reference: &str) -> Option<&'a Profile> {
    if let Some(p) = profiles.iter().find(|p| p.id == reference) {
        return Some(p);
    }
    let lower = reference.trim().to_ascii_lowercase();
    let by_name: Vec<_> = profiles
        .iter()
        .filter(|p| p.name.to_ascii_lowercase() == lower)
        .collect();
    if by_name.len() == 1 {
        return Some(by_name[0]);
    }
    let by_provider: Vec<_> = profiles
        .iter()
        .filter(|p| {
            format!("{:?}", p.provider).to_ascii_lowercase() == lower
                || p.provider.label().to_ascii_lowercase() == lower
        })
        .collect();
    if by_provider.len() == 1 {
        return Some(by_provider[0]);
    }
    None
}

fn contains_private_key(text: &str) -> bool {
    text.contains("-----BEGIN PRIVATE KEY-----")
        || text.contains("-----BEGIN RSA PRIVATE KEY-----")
        || text.contains("-----BEGIN OPENSSH PRIVATE KEY-----")
}

fn required_text(value: &Value, key: &str, max: usize) -> Result<String, String> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= max && !s.contains('\0'))
        .map(str::to_owned)
        .ok_or_else(|| format!("缺少必填参数 {key}"))
}

fn optional_text(value: &Value, key: &str, max: usize) -> String {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= max && !s.contains('\0'))
        .map(str::to_owned)
        .unwrap_or_default()
}

fn find_helper<'a>(c: &'a Collaboration, id: &str) -> Result<&'a Helper, String> {
    c.helpers
        .iter()
        .find(|h| h.id == id)
        .ok_or("未找到该团队成员任务".into())
}

fn verification(work: &engine::work::Work) -> Vec<Verification> {
    work.steps
        .iter()
        .filter(|s| s.kind == StepKind::Command)
        .map(|s| Verification {
            source: "cli_command_event".into(),
            description: engine::short(&s.text, 240),
            result: if s.status == StepStatus::Failed {
                "failed"
            } else if s.exit_code == Some(0) {
                "passed"
            } else {
                "unknown"
            }
            .into(),
            exit_code: s.exit_code,
            output: Some(s.text.clone()),
        })
        .collect()
}
