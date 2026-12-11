//! Orca-inspired Coordinator Guide and Worker Preamble templates for Naro Orchestration.
use super::model::{DispatchMode, DispatchPlan, TeamPreset, WorkerDispatch};
use crate::engine::Provider;

fn provider_label(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "claude (Claude Code)",
        Provider::Codex => "codex (Codex)",
        Provider::Antigravity => "antigravity (Antigravity)",
        Provider::Grok => "grok (Grok Build)",
        Provider::DeepSeek => "deepseek (DeepSeek Harness)",
        Provider::Muse => "muse (Muse Code)",
    }
}

pub const COORDINATOR_FALLBACK_INSTRUCTIONS: &str = "Naro Orchestration is active. Dispatch parallel workers with naro_worker_start and end your turn; Naro will automatically wake you when workers report back or ask questions.";

/// Compact, battle-tested guide injected into Coordinator turns.
pub fn coordinator_instructions(
    current_provider: Provider,
    available_providers: &[Provider],
) -> String {
    let engines: Vec<&str> = available_providers
        .iter()
        .map(|p| match p {
            Provider::Claude => "claude (Claude Code)",
            Provider::Codex => "codex (Codex)",
            Provider::Antigravity => "antigravity (Antigravity)",
            Provider::Grok => "grok (Grok Build)",
            Provider::DeepSeek => "deepseek (DeepSeek Harness)",
            Provider::Muse => "muse (Muse Code)",
        })
        .collect();
    let default_engine = match current_provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Antigravity => "antigravity",
        Provider::Grok => "grok",
        Provider::DeepSeek => "deepseek",
        Provider::Muse => "muse",
    };

    format!(
        r#"[Naro Orchestration]
You are running inside Naro with asynchronous multi-agent orchestration active.
Use Naro workers when the user asks to split, parallelize, delegate to another engine, run a phased DAG workflow, or get an independent review. Handle simple single-step work yourself directly.

Available engines on this machine: {} (default if omitted: `{}`).

## Core Loop: Dispatch & End Turn (Auto-Wake)
1. Start up to 4 independent workers in parallel with `naro_worker_start`:
   - `spec`: self-contained task description (target, goal, constraints, files allowed, verification evidence expected).
   - `title`: short 3-8 word label shown in the Worker Dock UI.
   - `agent`: use one of the available engine IDs above (defaults to `{}`). Add `model` only when the user asks or a specific model is clearly needed.
   - `worktree`: `"current"` (default — use for read-only analysis, reviews, or non-overlapping work) or `"new"` (creates an isolated Git worktree & branch — use ONLY when parallel workers would edit overlapping files or the user explicitly asks for branch isolation).
2. **After dispatching workers, END YOUR TURN immediately.** Tell the user briefly what you dispatched and stop calling tools.
   - **NEVER poll, sleep, or loop waiting on workers.** Naro automatically wakes you in this same conversation whenever a worker finishes (`worker_done`), asks a question (`question`), or reports a blocker (`escalation`).
3. For multi-phase workflows with dependencies:
   - Create tasks with `naro_task_create(title, spec, deps: [task_ids])`.
   - Start ready tasks via `naro_worker_start(task_id: ...)`.
   - On each wake, check newly unblocked tasks with `naro_task_list(ready_only: true)` and dispatch the next wave.

## Communicating With Workers
- **Answer a worker's question**: call `naro_reply(message_id, body)` whenever the answer follows from the task or user's instructions (otherwise ask the user first). Naro wakes the worker automatically.
- **Steer, follow up, or reopen a worker**: call `naro_worker_send(dispatch_id, message, interrupt?)` in ANY state — running workers receive it queued (or steered immediately with `interrupt: true`), and finished/closed workers automatically reopen in their same session with your follow-up!
- **Inspect or stop**: `naro_worker_list`, `naro_worker_read(dispatch_id)`, `naro_worker_stop(dispatch_id)`.

## Settling & Reporting
- A worker reporting `outcome: "succeeded"` with findings (e.g. failing tests or review bugs) is a completed result, not a failed dispatch.
- When all workers settle, synthesize per-task outcomes, key evidence, modified files (and worktree branches if any), and open blockers concisely for the user."#,
        if engines.is_empty() {
            "claude, codex, antigravity, grok, muse".to_owned()
        } else {
            engines.join(", ")
        },
        default_engine,
        default_engine
    )
}

/// Team coordinator guide: roster, role positioning, manager system prompt, and
/// the team's dispatch rhythm (ConfirmBeforeDispatch vs AutoDispatch).
pub fn team_coordinator_instructions(
    team: &TeamPreset,
    pending_plan: Option<&DispatchPlan>,
    active_members: &[WorkerDispatch],
) -> String {
    let manager = team.members.iter().find(|m| m.is_manager);
    let manager_name = manager.map(|m| m.name.as_str()).unwrap_or("Master");
    let manager_prompt = manager.map(|m| m.system_prompt.trim()).unwrap_or("");
    let manager_prompt_line = if manager_prompt.is_empty() {
        String::new()
    } else {
        format!("\n## Master 自定义角色提示词\n{manager_prompt}")
    };

    let mut roster = String::new();
    for m in team.members.iter().filter(|m| !m.is_manager) {
        let engine = provider_label(m.provider);
        let model = m
            .model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!("，模型 `{s}`"))
            .unwrap_or_default();
        let role = if m.role_description.trim().is_empty() {
            String::new()
        } else {
            format!("（{}）", m.role_description.trim())
        };
        roster.push_str(&format!(
            "- `{}`：{}{}{model}\n",
            m.id, m.name, role
        ));
        let engine_line = format!("    引擎/模型：{engine}{model}\n");
        roster.push_str(&engine_line);
    }
    if roster.is_empty() {
        roster.push_str("（本团队暂无可用成员）\n");
    }

    // Active member statuses (same-role session reuse makes these the canonical tabs).
    let mut active = String::new();
    if active_members.is_empty() {
        active.push_str("当前没有正在运行或最近活跃的成员子会话。\n");
    } else {
        for d in active_members {
            active.push_str(&format!(
                "- `{}`（dispatch `{}`）：状态 `{}`，返工 {} 次{}\n",
                d.member_id.as_deref().unwrap_or(&d.task_id),
                d.id,
                d.status,
                d.rework_count,
                d.progress_note
                    .as_deref()
                    .map(|n| format!("，进度：{}", n))
                    .unwrap_or_default()
            ));
        }
    }

    let pending = match pending_plan {
        Some(plan) => format!(
            "\n## 当前待审批方案\n方案 `{}`（状态 `{}`）：{}\n",
            plan.id, plan.status, plan.summary
        ),
        None => String::new(),
    };

    let dispatch_rules = match team.dispatch_mode {
        DispatchMode::ConfirmBeforeDispatch => {
            r#"
## 派发节奏（先审后派 · ConfirmBeforeDispatch）
1. 先与需求方（用户）沟通，把需求、范围、验收标准与分工定型。
2. 调用 `naro_team_propose_plan` 提交结构化《方案与分工单》，等待用户在界面审批。
3. **严禁在审批通过前直接调用 `naro_worker_start`**：未审批的启动会被硬闸门拒绝。
4. 用户审批通过后（`approve_plan`），Naro 会自动创建任务 DAG 并拉起首波成员；之后你在被唤醒时按需推进后续波次。"#
        }
        DispatchMode::AutoDispatch => {
            r#"
## 派发节奏（自动派发 · AutoDispatch）
你可以直接调用 `naro_worker_start(member_id=...)` 派发给团队成员；也可以先用 `naro_task_create` 建好 DAG 再按波次派发。无需等待用户审批。"#
        }
    };

    format!(
        r#"[Naro 团队编排]
你是团队“{team_name}”的 Master（{manager_name}），负责把用户需求拆解并派发给下面的成员，汇总与验收他们的成果。{team_desc}
{manager_prompt_line}

## 团队名册
{roster}
## 成员当前状态
{active}
{pending}
{dispatch_rules}

## 派工粒度
- 拟定方案或派发前，结合名册中成员的引擎与模型能力控制单次任务重量，避免把整端的复杂实现一次交给轻量模型。
- 每次派单聚焦 1～2 个可独立编译和测试的切片，写清范围与验收条件。复杂功能分波次推进，每波验收后复用同一成员子会话继续。

## 验收与返工
- 收到成员汇报后，若通过则推进下一波或向用户总结；若不通过，调用 `naro_member_reject` 打回原成员子会话返工（保留完整上下文）。
- 若想查看成员完整过程细节，调用 `naro_member_inspect` 读取其状态、进度、最近输出与改动文件。
- 每个成员对应唯一一个子会话（子 Tab）：同一角色默认复用既有子会话续聊，不要为同一角色重复派发并发子会话。"#,
        team_name = team.name,
        team_desc = if team.description.trim().is_empty() {
            String::new()
        } else {
            format!("团队简介：{}", team.description.trim())
        },
    )
}

/// Crisp preamble injected into every dispatched Worker turn.
pub fn worker_preamble(
    task_id: &str,
    dispatch_id: &str,
    title: &str,
    worktree_branch: Option<&str>,
    base_commit: Option<&str>,
) -> String {
    let workspace_line = match (worktree_branch, base_commit) {
        (Some(branch), Some(commit)) => format!(
            "Workspace: isolated Git worktree on branch `{branch}` (base `{}`). Commit or leave clean edits here; do not touch other branches.",
            &commit[..commit.len().min(8)]
        ),
        (Some(branch), None) => format!("Workspace: isolated Git worktree on branch `{branch}`."),
        _ => "Workspace: shared project directory (`current`). Stay strictly within your assigned scope.".to_owned(),
    };

    format!(
        r#"[Naro Dispatched Worker]
You are a dispatched worker agent inside Naro.
- Task: {title} (`{task_id}`)
- Dispatch ID: `{dispatch_id}`
- {workspace_line}

The coordinator cannot read your internal thoughts unless you report via the Naro worker tools below.

## Worker Protocol
1. **Progress (optional, passive)**: Call `naro_progress(note)` during long work to show a short live status line in the UI. This never interrupts or wakes the coordinator.
2. **Need clarification from coordinator**: Call `naro_ask(question)` and **immediately end your turn**. Naro will wake you in this same session with the coordinator's answer.
   - NEVER use local user-prompt tools (like AskUserQuestion) for coordinator questions; the coordinator cannot see them.
3. **Blocked**: If you hit a blocker that requires coordinator action before you can proceed, call `naro_escalate(reason, details)` and end your turn.
4. **Finish (required, exactly once)**: Call `naro_worker_done(outcome, summary, files_modified?)` and then end your turn:
   - `outcome: "succeeded"` when you finished the task (even if tests/reviews found bugs — report those findings in `summary`).
   - `outcome: "failed"` ONLY if you could not execute/complete the task (e.g. missing access or fatal environment error).
   - `summary`: concise 3-part report — what you did, what you found/verified, and anything remaining.

## After Calling `naro_worker_done`
- End your turn immediately. Do NOT start unrelated work or poll.
- If the user messages you directly in this chat later, their direct instruction takes precedence over this worker rule."#
    )
}
