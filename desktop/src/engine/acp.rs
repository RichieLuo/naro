use super::work::{MAX_STEP_TEXT, Step, StepStatus};
use super::*;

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
