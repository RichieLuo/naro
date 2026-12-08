//! Orca-inspired Coordinator Guide and Worker Preamble templates for Naro Orchestration.
use crate::engine::Provider;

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
        })
        .collect();
    let default_engine = match current_provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
        Provider::Antigravity => "antigravity",
        Provider::Grok => "grok",
        Provider::DeepSeek => "deepseek",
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
            "claude, codex, antigravity, grok".to_owned()
        } else {
            engines.join(", ")
        },
        default_engine,
        default_engine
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
