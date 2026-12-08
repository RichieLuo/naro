use super::work::{ContextUsage, MAX_STEP_TEXT, PlanStep, Step, StepStatus};
use super::*;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

pub(super) fn prompt_blocks(prompt: &str, images: &[attachments::ImageAttachment]) -> Vec<Value> {
    let mut blocks = vec![json!({"type":"text","text":prompt})];
    blocks.extend(
        images.iter().map(
            |image| json!({"type":"image","mimeType":image.media_type(),"data":image.base64()}),
        ),
    );
    blocks
}

pub(super) fn cancel_permission(rpc: &Rpc, id: &Value) -> Result<(), String> {
    rpc.send(json!({"id":id,"result":{"outcome":{"outcome":"cancelled"}}}))
}

pub(super) fn update_tool_details(details: &mut Value, update: &Value) {
    for key in [
        "title",
        "kind",
        "name",
        "args",
        "rawInput",
        "rawOutput",
        "exitCode",
        "exit_code",
        "locations",
        "content",
    ] {
        if let Some(value) = update.get(key).filter(|value| !value.is_null()) {
            details[key] = value.clone();
        }
    }
}

pub(super) fn native_tool_step(id: &str, details: &Value, status: StepStatus) -> Step {
    let command = details["kind"] == "execute" || details["name"] == "run_command";
    let title = if command {
        details["rawInput"]["CommandLine"]
            .as_str()
            .or_else(|| details["rawInput"]["command"].as_str())
            .or_else(|| details["args"]["CommandLine"].as_str())
            .or_else(|| details["title"].as_str())
    } else {
        details["title"].as_str()
    }
    .unwrap_or_default();
    let output = details["rawOutput"]["output"]
        .as_str()
        .or_else(|| details["rawOutput"].as_str());
    let mut text = cut(title, 1024).to_owned();
    if let Some(output) = output.filter(|text| !text.is_empty()) {
        text.push('\n');
        text.push_str(cut(output, MAX_STEP_TEXT.saturating_sub(text.len())));
    } else if let Some(content) = details["content"].as_array() {
        for block in content {
            if text.len() >= MAX_STEP_TEXT {
                break;
            }
            if block["type"] == "content"
                && block["content"]["type"] == "text"
                && let Some(output) = block["content"]["text"].as_str()
            {
                text.push('\n');
                text.push_str(cut(output, MAX_STEP_TEXT.saturating_sub(text.len())));
            }
        }
    }
    // Only structured native fields count. Never parse a prose "exit 0" or
    // infer success from ACP's tool status (completed can have exit code 1).
    let exit_code = details["rawOutput"]["exit_code"]
        .as_i64()
        .or_else(|| details["rawOutput"]["exitCode"].as_i64())
        .or_else(|| details["exitCode"].as_i64())
        .or_else(|| details["exit_code"].as_i64());
    Step {
        id: id.into(),
        kind: if command {
            work::StepKind::Command
        } else {
            work::StepKind::Tool
        },
        status,
        after: None,
        text_offset: None,
        text,
        exit_code,
        operation: if status == StepStatus::Running {
            tool_operation(details)
        } else {
            None
        },
    }
}

fn tool_operation(details: &Value) -> Option<work::RunOperation> {
    use work::RunOperation;

    match details["kind"].as_str() {
        Some("read") => Some(RunOperation::ReadingFiles),
        Some("edit" | "delete" | "move") => Some(RunOperation::EditingFiles),
        Some("search" | "fetch") => Some(RunOperation::Searching),
        Some("think") => Some(RunOperation::Thinking),
        Some("execute") => Some(RunOperation::for_command(
            details["rawInput"]["command"]
                .as_str()
                .or_else(|| details["rawInput"]["CommandLine"].as_str())
                .unwrap_or_default(),
        )),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Updates {
    tools: HashMap<String, Value>,
    thought: Option<Step>,
}

impl Updates {
    pub(super) fn finish_thought(&mut self, emit: &mut dyn FnMut(Event)) {
        if let Some(mut step) = self.thought.take() {
            step.status = StepStatus::Complete;
            emit(Event::Step(step));
        }
    }

    pub(super) fn observe(&mut self, update: &Value, emit: &mut dyn FnMut(Event)) {
        let text = update["content"]["text"].as_str().unwrap_or_default();
        match update["sessionUpdate"].as_str() {
            Some("agent_thought_chunk") if !text.is_empty() => {
                let step = self.thought.get_or_insert_with(|| {
                    Step::thinking(
                        format!("acp-thought-{}", uuid::Uuid::new_v4()),
                        StepStatus::Running,
                        "",
                    )
                });
                step.text.push_str(cut(
                    text,
                    work::MAX_STEP_TEXT.saturating_sub(step.text.len()),
                ));
                emit(Event::Step(step.clone()));
            }
            Some("agent_message_chunk") if !text.is_empty() => {
                self.finish_thought(emit);
                emit(Event::Text(text.into()));
            }
            Some("tool_call" | "tool_call_update") => {
                self.finish_thought(emit);
                let Some(id) = update["toolCallId"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() <= 256)
                else {
                    return;
                };
                if self.tools.len() >= 128 && !self.tools.contains_key(id) {
                    return;
                }
                let details = self.tools.entry(id.into()).or_default();
                update_tool_details(details, update);
                let status = match update["status"].as_str() {
                    Some("completed") => StepStatus::Complete,
                    Some("failed") => StepStatus::Failed,
                    _ => StepStatus::Running,
                };
                let step = native_tool_step(id, details, status);
                if !step.text.is_empty() || step.exit_code.is_some() {
                    emit(Event::Step(step));
                }
                if status != StepStatus::Running {
                    self.tools.remove(id);
                }
            }
            Some("plan") => emit(Event::Plan(
                update["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(64)
                    .filter_map(|entry| {
                        Some(PlanStep {
                            step: cut(entry["content"].as_str()?, 4096).into(),
                            status: entry["status"].as_str()?.into(),
                        })
                    })
                    .collect(),
            )),
            Some("usage_update") => emit(Event::Context(ContextUsage::new(
                update["used"].as_u64(),
                update["size"].as_u64(),
            ))),
            Some("turn_completed") => self.finish_thought(emit),
            _ => {}
        }
    }
}

impl Updates {
    pub(super) fn request_permission(
        &self,
        rpc: &Rpc,
        id: &Value,
        params: &Value,
        turn: &Turn<'_>,
        pending: &Arc<Mutex<HashSet<Value>>>,
        fallback_title: &str,
    ) -> Result<(), String> {
        if !pending.lock().unwrap().insert(id.clone()) {
            return Ok(());
        }
        let call = &params["toolCall"];
        let details = call["toolCallId"]
            .as_str()
            .and_then(|id| self.tools.get(id))
            .cloned()
            .unwrap_or_default();
        let mut details = details;
        update_tool_details(&mut details, call);
        let choices = params["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|choice| {
                let id = choice["optionId"].as_str()?;
                Some((
                    ApprovalOption {
                        id: id.into(),
                        label: choice["name"].as_str().unwrap_or(id).into(),
                        kind: choice["kind"].as_str().unwrap_or_default().into(),
                    },
                    json!(id),
                ))
            })
            .collect();
        let writer = rpc.process.writer.clone();
        let response_id = id.clone();
        let active = Arc::clone(pending);
        if !turn.native_decision(
            id.clone(),
            details["title"].as_str().unwrap_or(fallback_title),
            serde_json::to_string_pretty(&details).unwrap_or_default(),
            choices,
            move |option| {
                let mut active = active.lock().unwrap();
                if !active.contains(&response_id) {
                    return Err("CLI 已结束这次请求".into());
                }
                Process::send_to(
                    &writer,
                    json!({"jsonrpc":"2.0","id":response_id,"result":{
                        "outcome":{"outcome":"selected","optionId":option}
                    }}),
                )?;
                active.remove(&response_id);
                Ok(())
            },
        ) {
            pending.lock().unwrap().remove(id);
            cancel_permission(rpc, id)?;
        }
        Ok(())
    }
}
