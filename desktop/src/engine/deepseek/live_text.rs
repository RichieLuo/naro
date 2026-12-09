use super::*;

const PLUGIN: &str = include_str!("live-text.mjs");
pub(super) const METHOD: &str = "naro/deepseekLiveText";

pub(super) struct Overlay {
    _directory: tempfile::TempDir,
    pub(super) path: PathBuf,
}

impl Overlay {
    pub(super) fn new() -> std::io::Result<Self> {
        let directory = tempfile::tempdir()?;
        let working_dir = strip_windows_verbatim(directory.path());
        let plugin = working_dir.join("naro-live-text.mjs");
        let path = working_dir.join("naro-live-text.yml");
        std::fs::write(&plugin, PLUGIN)?;
        // JSON is also valid YAML; quoting the path this way works on Windows.
        std::fs::write(
            &path,
            json!([{"insert":[{"id":"naro-live-text","name":plugin}]}]).to_string(),
        )?;
        Ok(Self {
            _directory: directory,
            path,
        })
    }
}

#[derive(Default)]
pub(super) struct Preview(Option<Attempt>);

struct Attempt {
    id: String,
    message: Option<String>,
}

impl Preview {
    pub(super) fn observe(&mut self, params: &Value, emit: &mut dyn FnMut(Event)) {
        let Some(id) = params["attemptId"].as_str() else {
            return;
        };
        if params["type"] == "delta"
            && let Some(text) = params["text"].as_str().filter(|text| !text.is_empty())
        {
            // Never start a preview halfway through an attempt if its first chunk
            // arrived while the previous preview was still awaiting confirmation.
            if self.0.is_none() && params["first"] == true {
                self.0 = Some(Attempt {
                    id: id.to_owned(),
                    message: None,
                });
            }
            if self
                .0
                .as_ref()
                .is_some_and(|a| a.id == id && a.message.is_none())
            {
                emit(Event::TextPreview(text.to_owned()));
            }
            return;
        }
        let Some(attempt) = self.0.as_mut().filter(|a| a.id == id) else {
            return;
        };
        match params["type"].as_str() {
            Some("commit") => attempt.message = params["messageId"].as_str().map(str::to_owned),
            Some("discard") => self.clear(emit),
            _ => {}
        }
    }

    pub(super) fn confirm(&mut self, update: &Value, emit: &mut dyn FnMut(Event)) -> bool {
        if update["sessionUpdate"] == "agent_message_chunk"
            && let Some(id) = update["messageId"].as_str()
            && self.0.as_ref().and_then(|a| a.message.as_deref()) == Some(id)
            && let Some(text) = update["content"]["text"]
                .as_str()
                .filter(|text| !text.is_empty())
        {
            self.0 = None;
            emit(Event::CommitTextPreview(text.to_owned()));
            return true;
        }
        false
    }

    pub(super) fn clear(&mut self, emit: &mut dyn FnMut(Event)) {
        if self.0.take().is_some() {
            emit(Event::CommitTextPreview(String::new()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn deepseek_preview_replaces_the_right_attempt_with_canonical_text_once() {
        let mut preview = Preview::default();
        let events = RefCell::new(Vec::new());
        let mut emit = |event| match event {
            Event::TextPreview(text) => events.borrow_mut().push(("preview", text)),
            Event::CommitTextPreview(text) => events.borrow_mut().push(("commit", text)),
            _ => unreachable!(),
        };
        let delta =
            |id, first, text| json!({"type":"delta","attemptId":id,"first":first,"text":text});
        let message = |id, text| {
            json!({
                "sessionUpdate":"agent_message_chunk","messageId":id,"content":{"type":"text","text":text}
            })
        };

        preview.observe(&delta("failed", true, "old "), &mut emit);
        preview.observe(&json!({"type":"discard","attemptId":"failed"}), &mut emit);
        preview.observe(&delta("failed", false, "stale"), &mut emit);
        preview.observe(&delta("current", true, "你"), &mut emit);
        preview.observe(&delta("current", false, "好"), &mut emit);
        assert_eq!(
            events.borrow()[2..],
            [("preview", "你".into()), ("preview", "好".into())]
        );
        preview.observe(
            &json!({"type":"commit","attemptId":"current","messageId":"m1"}),
            &mut emit,
        );
        assert!(!preview.confirm(&message("other", "another message"), &mut emit));
        assert!(preview.confirm(&message("m1", "你好。"), &mut emit));
        // Subsequent canonical blocks are regular ACP text chunks, not previews.
        assert!(!preview.confirm(&message("m1", " next block"), &mut emit));
        preview.clear(&mut emit);
        assert_eq!(
            events.into_inner(),
            [
                ("preview", "old ".into()),
                ("commit", String::new()),
                ("preview", "你".into()),
                ("preview", "好".into()),
                ("commit", "你好。".into()),
            ]
        );
    }
}
