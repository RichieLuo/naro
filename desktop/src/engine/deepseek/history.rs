//! Read the Harness JSONL store without taking a session's writer lock.
use super::*;
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};

const MAX_ROW: u64 = 8 * 1024 * 1024;
const MAX_HISTORY: u64 = 64 * 1024 * 1024;
const MAX_TEXT: usize = 8 * 1024 * 1024;

pub(in crate::engine) fn sessions_root() -> PathBuf {
    home().join("sessions")
}

fn home() -> PathBuf {
    std::env::var_os("DSH_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| current_workspace().join(".dsh"))
}

fn project_key(cwd: &Path) -> String {
    let cwd = cwd.to_string_lossy();
    #[cfg(windows)]
    let cwd = if let Some(unc) = cwd.strip_prefix(r"\\?\UNC\") {
        std::borrow::Cow::Owned(format!(r"\\{unc}"))
    } else {
        std::borrow::Cow::Borrowed(cwd.strip_prefix(r"\\?\").unwrap_or(&cwd))
    };
    let mut readable = String::new();
    let mut separator = false;
    for unit in cwd.encode_utf16() {
        match unit {
            47 | 92 | 58 => {
                if !separator {
                    readable.push('-');
                }
                separator = true;
            }
            45 | 46 | 48..=57 | 65..=90 | 95 | 97..=122 => {
                readable.push(char::from_u32(u32::from(unit)).unwrap());
                separator = false;
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut readable, "~{unit:04X}");
                separator = false;
            }
        }
    }
    let slug = readable.trim_start_matches('-');
    format!(
        "--{}--",
        if slug.is_empty() {
            "root"
        } else {
            cut(slug, 251)
        }
    )
}

fn generation(name: &str) -> Option<u32> {
    let name = name.strip_suffix(".zstd").unwrap_or(name);
    if name == "session.jsonl" {
        return Some(0);
    }
    let version = name.strip_prefix("session.v")?.strip_suffix(".jsonl")?;
    let number: u32 = version.parse().ok()?;
    (number > 0 && number.to_string() == version).then_some(number)
}

pub(in crate::engine) fn latest_log(directory: &Path) -> io::Result<Option<PathBuf>> {
    let mut latest = None;
    for entry in directory.read_dir()? {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && let Some(version) = entry.file_name().to_str().and_then(generation)
            && latest.as_ref().is_none_or(|(old, _)| version > *old)
        {
            latest = Some((version, entry.path()));
        }
    }
    Ok(latest.map(|(_, path)| path))
}

pub(in crate::engine) fn open_log(path: &Path) -> io::Result<Box<dyn BufRead>> {
    let file = File::open(path)?;
    if path
        .extension()
        .is_some_and(|extension| extension == "zstd")
    {
        let mut reader = zstd::stream::read::Decoder::new(file)?;
        reader.window_log_max(26)?;
        Ok(Box::new(BufReader::new(reader)))
    } else {
        Ok(Box::new(BufReader::new(file)))
    }
}

fn log_path(cwd: &Path, id: &str) -> Option<PathBuf> {
    if !likely_id(id) {
        return None;
    }
    let project = sessions_root().join(project_key(cwd));
    let directory = project.join(id);
    if !project.symlink_metadata().ok()?.is_dir() || !directory.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    latest_log(&directory).ok().flatten()
}

fn read_rows(
    path: &Path,
    id: &str,
    limit: u64,
    mut observe: impl FnMut(Value) -> bool,
) -> io::Result<bool> {
    let mut reader = open_log(path)?.take(limit);
    let mut line = Vec::new();
    reader.by_ref().take(MAX_ROW).read_until(b'\n', &mut line)?;
    let valid = serde_json::from_slice::<Value>(&line)
        .is_ok_and(|header| header["type"] == "session" && header["id"] == id);
    if !valid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid DSH session header",
        ));
    }
    let mut partial = false;
    loop {
        line.clear();
        if reader.by_ref().take(MAX_ROW).read_until(b'\n', &mut line)? == 0 {
            return Ok(partial);
        }
        if !line.ends_with(b"\n") {
            partial = true;
            reader.skip_until(b'\n')?;
            continue;
        }
        match serde_json::from_slice(&line) {
            Ok(row) => {
                if !observe(row) {
                    return Ok(partial);
                }
            }
            Err(_) => partial = true,
        }
    }
}

fn human_prompt(data: &Value) -> bool {
    matches!(
        data["source"]["kind"].as_str(),
        Some("user" | "user-rpc" | "sdk-query")
    )
}

fn text_blocks(content: &Value) -> impl Iterator<Item = &str> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| {
            (block["type"] == "text")
                .then(|| block["text"].as_str())
                .flatten()
        })
}

pub(super) fn session(id: &str, cwd: PathBuf, row: &Value) -> Session {
    let rollout = log_path(&cwd, id);
    let mut title = row["title"]
        .as_str()
        .filter(|title| !title.trim().is_empty())
        .map(|title| short(title, 150));
    let mut preview = None;
    if let Some(path) = rollout.as_ref() {
        let _ = read_rows(path, id, 256 * 1024, |event| {
            let data = &event["data"];
            if preview.is_none() && event["type"] == "user/message" && human_prompt(data) {
                preview = text_blocks(&data["content"])
                    .next()
                    .map(strip_handoff_preamble)
                    .map(|text| Message::new(Role::User, text.into()))
                    .map(|message| short(&message.text, 150))
                    .filter(|text| !text.trim().is_empty());
            } else if title.is_none() && event["type"] == "session/title" {
                title = data["title"]
                    .as_str()
                    .map(|title| short(title, 150))
                    .filter(|title| !title.trim().is_empty());
            }
            title.is_none() || preview.is_none()
        });
    }
    let updated = quota_reset(&row["updatedAt"])
        .or_else(|| {
            let modified = rollout.as_ref()?.metadata().ok()?.modified().ok()?;
            Some(unix_time(modified))
        })
        .unwrap_or_default();
    Session {
        provider: Provider::DeepSeek,
        id: id.into(),
        title: title
            .or_else(|| preview.clone())
            .unwrap_or_else(|| "DeepSeek Harness 会话".into()),
        named: false,
        cwd,
        project_id: None,
        model: None,
        updated,
        preview,
        rollout,
        conversation_id: None,
        active_provider: None,
        linked_providers: Vec::new(),
        bindings: BTreeMap::new(),
        worktree: None,
    }
}

pub(super) fn transcript(session: &Session) -> Result<Transcript, String> {
    let path = log_path(&session.cwd, &session.id)
        .ok_or("找不到 DeepSeek Harness 会话记录。请检查 DSH_HOME 和会话存储位置。")?;
    let mut transcript = Transcript::default();
    let mut budget = MAX_TEXT;
    let mut image_budget = attachments::MAX_ENCODED_IMAGE_BYTES;
    let mut stop = false;
    let mut updates = Updates::default();
    let partial = read_rows(&path, &session.id, MAX_HISTORY, |event| {
        let data = &event["data"];
        match event["type"].as_str() {
            Some("user/message") if human_prompt(data) => {
                let mut text = String::new();
                for block in text_blocks(&data["content"]) {
                    append(&mut text, block, &mut budget);
                }
                let mut message = Message::new(Role::User, text);
                message.provider = Some(Provider::DeepSeek);
                for block in data["content"].as_array().into_iter().flatten() {
                    if block["type"] == "image" && message.attachments.len() < 16 {
                        let image = image_from_store(&block["attachment"], &mut image_budget)
                            .map(attachments::HistoryImage::Inline);
                        message.attachments.push(attachments::UserAttachment {
                            name: format!("图片 {}", message.attachments.len() + 1),
                            image,
                        });
                    }
                }
                transcript.messages.push(message);
                updates = Updates::default();
            }
            Some("assistant/message") => {
                let native = &data["message"];
                let source = &native["source"];
                if let Some((provider, model)) = source["provider"]
                    .as_str()
                    .zip(reported_model(&source["model"]))
                {
                    transcript.model = Some(model_id(provider, model));
                }
                let model = transcript.model.clone();
                let message = assistant(&mut transcript.messages);
                message.model = model;
                for block in native["content"].as_array().into_iter().flatten() {
                    let Some(text) = block["text"].as_str() else {
                        continue;
                    };
                    match block["type"].as_str() {
                        Some("text") => {
                            if !message.text.is_empty() {
                                append(&mut message.text, "\n\n", &mut budget);
                            }
                            append(&mut message.text, text, &mut budget);
                        }
                        Some("reasoning") => {
                            use work::{Step, StepStatus};
                            let mut body = String::new();
                            append(&mut body, cut(text, work::MAX_STEP_TEXT), &mut budget);
                            if !body.is_empty() {
                                let mut step = Step::thinking(
                                    format!(
                                        "dsh-thought-{}-{}",
                                        event["seq"],
                                        message.work.steps.len()
                                    ),
                                    StepStatus::Complete,
                                    &body,
                                );
                                step.text_offset = Some(message.text.chars().count());
                                message.work.record(step);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some("tool/call" | "tool/result") => {
                if let Some(update) = tool_update(&event) {
                    updates.observe(&update, &mut |event| {
                        if let Event::Step(mut step) = event {
                            let message = assistant(&mut transcript.messages);
                            step.text_offset = Some(message.text.chars().count());
                            step.text.truncate(cut(&step.text, budget).len());
                            budget -= step.text.len();
                            message.work.record(step);
                        }
                    });
                }
            }
            _ => {}
        }
        stop = budget == 0 || transcript.messages.len() >= 4000;
        !stop
    })
    .map_err(|_| "无法读取 DeepSeek Harness 会话记录。")?;
    if partial || stop {
        transcript.warning = Some("DeepSeek Harness 会话记录已截断显示。".into());
    }
    Ok(transcript)
}

fn assistant(messages: &mut Vec<Message>) -> &mut Message {
    if messages
        .last()
        .is_none_or(|message| message.role != Role::Assistant)
    {
        let mut message = Message::new(Role::Assistant, String::new());
        message.provider = Some(Provider::DeepSeek);
        messages.push(message);
    }
    messages.last_mut().unwrap()
}

fn append(output: &mut String, text: &str, budget: &mut usize) {
    let visible = cut(text, *budget);
    output.push_str(visible);
    *budget = if visible.len() == text.len() {
        *budget - visible.len()
    } else {
        0
    };
}

fn image_from_store(reference: &Value, budget: &mut usize) -> Option<attachments::InlineImage> {
    let digest = reference["attachmentId"]
        .as_str()?
        .strip_prefix("sha256:")?;
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let path = home()
        .join("attachments/v1/objects")
        .join(&digest[..2])
        .join(digest);
    let metadata = path.symlink_metadata().ok()?;
    let len = usize::try_from(metadata.len()).ok()?;
    if !metadata.is_file()
        || len > attachments::MAX_IMAGE_SOURCE_BYTES
        || len.div_ceil(3) * 4 > *budget
        || metadata.len() != reference["bytes"].as_u64()?
    {
        return None;
    }
    let mut data = Vec::with_capacity(len);
    File::open(path)
        .ok()?
        .take(len as u64 + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() != len || format!("{:x}", Sha256::digest(&data)) != digest {
        return None;
    }
    attachments::InlineImage::from_base64(
        reference["mediaType"].as_str()?,
        &base64::engine::general_purpose::STANDARD.encode(data),
        budget,
    )
}

fn tool_update(event: &Value) -> Option<Value> {
    let data = &event["data"];
    if event["type"] == "tool/call" {
        let args = data["arguments"]
            .as_str()
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        let update = json!({
            "sessionUpdate":"tool_call", "toolCallId":data["callId"].as_str()?,
            "title":data["name"], "kind":"other", "rawInput":args,
        });
        return Some(harness_tool_kind(&update).into_owned());
    }
    let message = &data["message"];
    let content = text_blocks(&message["content"]).take(16)
        .map(|text| json!({"type":"content","content":{"type":"text","text":cut(text, work::MAX_STEP_TEXT)}}))
        .collect::<Vec<_>>();
    Some(json!({
        "sessionUpdate":"tool_call_update", "toolCallId":message["toolCallId"].as_str()?,
        "status":if message["isError"] == true { "failed" } else { "completed" },
        "content":content,
    }))
}
