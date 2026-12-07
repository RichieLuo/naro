use super::i18n::Language;
use crate::service::SessionAttention;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::mpsc::{self, Receiver},
};

pub(super) const NOTIFICATION_SETTINGS_KEY: &str = "notification_settings_v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct NotificationSettings {
    pub(super) enabled: bool,
    pub(super) approval: bool,
    pub(super) question: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            approval: true,
            question: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum NotificationKind {
    Approval,
    Question,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct NotificationTarget {
    pub(super) conversation_id: String,
    pub(super) run_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NotificationPayload {
    pub(super) identifier: String,
    pub(super) kind: NotificationKind,
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) body: String,
    pub(super) target: NotificationTarget,
}

#[derive(Deserialize, Serialize)]
struct EncodedNotificationId {
    event_id: String,
    conversation_id: String,
    run_id: String,
}

const TARGET_ID_PREFIX: &str = "naro-target:";

pub(super) fn encode_notification_identifier(
    event_id: &str,
    target: &NotificationTarget,
) -> String {
    let encoded = EncodedNotificationId {
        event_id: event_id.to_owned(),
        conversation_id: target.conversation_id.clone(),
        run_id: target.run_id.clone(),
    };
    serde_json::to_string(&encoded)
        .map(|json| format!("{TARGET_ID_PREFIX}{json}"))
        .unwrap_or_else(|_| format!("naro:{event_id}"))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn decode_notification_identifier(identifier: &str) -> Option<NotificationTarget> {
    let json = identifier.strip_prefix(TARGET_ID_PREFIX)?;
    let decoded: EncodedNotificationId = serde_json::from_str(json).ok()?;
    if decoded.conversation_id.is_empty() && decoded.run_id.is_empty() {
        return None;
    }
    Some(NotificationTarget {
        conversation_id: decoded.conversation_id,
        run_id: decoded.run_id,
    })
}

pub(super) struct NotificationCenter {
    handled: HashSet<(NotificationKind, String)>,
    click_rx: Receiver<NotificationTarget>,
    #[cfg(target_os = "windows")]
    windows: Option<super::windows::DesktopNotifier>,
}

impl NotificationCenter {
    pub(super) fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (click_tx, click_rx) = mpsc::channel();
        #[cfg(target_os = "macos")]
        super::macos::install_notification_center(cc.egui_ctx.clone(), click_tx);
        #[cfg(not(target_os = "macos"))]
        let _ = click_tx;
        Self {
            handled: HashSet::new(),
            click_rx,
            #[cfg(target_os = "windows")]
            windows: super::windows::DesktopNotifier::new(cc),
        }
    }

    #[cfg(test)]
    pub(super) fn for_test() -> Self {
        let (_click_tx, click_rx) = mpsc::channel();
        Self {
            handled: HashSet::new(),
            click_rx,
            #[cfg(target_os = "windows")]
            windows: None,
        }
    }

    pub(super) fn reset_workspace(&mut self) {
        self.handled.clear();
    }

    pub(super) fn drain_clicked(&self) -> Vec<NotificationTarget> {
        let mut targets = Vec::new();
        while let Ok(target) = self.click_rx.try_recv() {
            targets.push(target);
        }
        targets
    }

    pub(super) fn collect_notifications<F>(
        &mut self,
        settings: NotificationSettings,
        language: Language,
        attention: &[SessionAttention],
        is_focused_session: F,
    ) -> Vec<NotificationPayload>
    where
        F: Fn(&SessionAttention) -> bool,
    {
        let mut active_keys = HashSet::new();
        for entry in attention {
            if let Some(approval) = &entry.pending_approval {
                active_keys.insert((NotificationKind::Approval, approval.approval_id.clone()));
            }
            if let Some(question) = &entry.pending_question {
                active_keys.insert((NotificationKind::Question, question.question_id.clone()));
            }
        }
        self.handled.retain(|key| active_keys.contains(key));

        let mut payloads = Vec::new();
        for entry in attention {
            let focused = is_focused_session(entry);
            let session_title = compact_text(
                if entry.title.trim().is_empty() {
                    entry.provider.label()
                } else {
                    entry.title.trim()
                },
                64,
            );
            let target = NotificationTarget {
                conversation_id: entry.conversation_id.clone(),
                run_id: entry.run_id.clone(),
            };
            if let Some(approval) = &entry.pending_approval {
                let key = (NotificationKind::Approval, approval.approval_id.clone());
                if self.handled.insert(key) && !focused && settings.enabled && settings.approval {
                    let body = approval
                        .title
                        .as_deref()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(|text| compact_text(text, 140))
                        .unwrap_or_else(|| {
                            language.format(
                                "会话「{title}」正在等待你的权限审批。",
                                &[("title", &session_title)],
                            )
                        });
                    payloads.push(NotificationPayload {
                        identifier: encode_notification_identifier(&approval.approval_id, &target),
                        kind: NotificationKind::Approval,
                        title: language.text("需要权限审批").to_owned(),
                        subtitle: session_title.clone(),
                        body,
                        target: target.clone(),
                    });
                }
            }
            if let Some(question) = &entry.pending_question {
                let key = (NotificationKind::Question, question.question_id.clone());
                if self.handled.insert(key) && !focused && settings.enabled && settings.question {
                    let body = question
                        .prompt
                        .as_deref()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(|text| compact_text(text, 140))
                        .unwrap_or_else(|| {
                            language.format(
                                "会话「{title}」正在等待你的回答。",
                                &[("title", &session_title)],
                            )
                        });
                    payloads.push(NotificationPayload {
                        identifier: encode_notification_identifier(&question.question_id, &target),
                        kind: NotificationKind::Question,
                        title: language.text("需要回答问题").to_owned(),
                        subtitle: session_title.clone(),
                        body,
                        target,
                    });
                }
            }
        }
        payloads
    }

    pub(super) fn process_attention<F>(
        &mut self,
        settings: NotificationSettings,
        language: Language,
        attention: &[SessionAttention],
        is_focused_session: F,
    ) where
        F: Fn(&SessionAttention) -> bool,
    {
        for payload in self.collect_notifications(settings, language, attention, is_focused_session) {
            self.send(&payload.identifier, &payload.title, &payload.subtitle, &payload.body);
        }
    }

    pub(super) fn send_test(&self, language: Language) {
        let id = format!("naro-test:{}", uuid::Uuid::new_v4());
        self.send(
            &id,
            language.text("Naro 通知测试"),
            "",
            language.text("这是一条测试通知。需要权限审批或回答问题时，系统会以同样方式提醒你。"),
        );
    }

    fn send(&self, identifier: &str, title: &str, subtitle: &str, body: &str) {
        #[cfg(target_os = "macos")]
        {
            super::macos::send_notification(identifier, title, subtitle, body);
        }
        #[cfg(target_os = "windows")]
        {
            let _ = identifier;
            let combined_title = format!("Naro · {title}");
            let combined_body = if subtitle.is_empty() {
                body.to_owned()
            } else {
                format!("{subtitle}\n{body}")
            };
            if let Some(notifier) = &self.windows {
                notifier.send(&combined_title, &combined_body);
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = identifier;
            let combined_title = format!("Naro · {title}");
            let combined_body = if subtitle.is_empty() {
                body.to_owned()
            } else {
                format!("{subtitle}\n{body}")
            };
            let _ = std::thread::Builder::new()
                .name("naro-notify".into())
                .spawn(move || {
                    let _ = std::process::Command::new("notify-send")
                        .arg("--app-name=Naro")
                        .arg(&combined_title)
                        .arg(&combined_body)
                        .output();
                });
        }
    }
}

fn compact_text(text: &str, max_chars: usize) -> String {
    let single_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::Provider,
        service::{AttentionApproval, AttentionQuestion},
    };

    fn sample_attention(
        conversation_id: &str,
        run_id: &str,
        approval: Option<(&str, Option<&str>)>,
        question: Option<(&str, Option<&str>)>,
    ) -> SessionAttention {
        SessionAttention {
            conversation_id: conversation_id.to_owned(),
            provider: Provider::Codex,
            run_id: run_id.to_owned(),
            title: "Build feature".to_owned(),
            unread_reply: None,
            unread_error: None,
            pending_approval: approval.map(|(id, title)| AttentionApproval {
                run_id: run_id.to_owned(),
                approval_id: id.to_owned(),
                title: title.map(str::to_owned),
            }),
            pending_question: question.map(|(id, prompt)| AttentionQuestion {
                run_id: run_id.to_owned(),
                question_id: id.to_owned(),
                prompt: prompt.map(str::to_owned),
            }),
        }
    }

    #[test]
    fn skips_notifications_when_session_is_focused() {
        let mut center = NotificationCenter::for_test();
        let entries = [sample_attention(
            "conv-1",
            "run-1",
            Some(("appr-1", Some("Run cargo test"))),
            Some(("q-1", Some("Which branch?"))),
        )];
        let payloads = center.collect_notifications(
            NotificationSettings::default(),
            Language::Chinese,
            &entries,
            |_| true,
        );
        assert!(payloads.is_empty());

        // Switching away later does not retroactively notify for already-seen requests.
        let later = center.collect_notifications(
            NotificationSettings::default(),
            Language::Chinese,
            &entries,
            |_| false,
        );
        assert!(later.is_empty());
    }

    #[test]
    fn notifies_once_per_pending_approval_and_question_when_unfocused() {
        let mut center = NotificationCenter::for_test();
        let entries = [sample_attention(
            "conv-1",
            "run-1",
            Some(("appr-1", Some("Run shell command"))),
            Some(("q-1", Some("Continue with migration?"))),
        )];
        let payloads = center.collect_notifications(
            NotificationSettings::default(),
            Language::Chinese,
            &entries,
            |_| false,
        );
        assert_eq!(payloads.len(), 2);
        assert_eq!(payloads[0].kind, NotificationKind::Approval);
        assert_eq!(payloads[0].title, "需要权限审批");
        assert_eq!(payloads[0].subtitle, "Build feature");
        assert_eq!(payloads[0].body, "Run shell command");
        assert_eq!(payloads[1].kind, NotificationKind::Question);
        assert_eq!(payloads[1].title, "需要回答问题");
        assert_eq!(payloads[1].body, "Continue with migration?");

        // Polling again with the same IDs produces no duplicates.
        let repeat = center.collect_notifications(
            NotificationSettings::default(),
            Language::Chinese,
            &entries,
            |_| false,
        );
        assert!(repeat.is_empty());

        // A new approval ID notifies again.
        let next = [sample_attention(
            "conv-1",
            "run-1",
            Some(("appr-2", None)),
            None,
        )];
        let payloads = center.collect_notifications(
            NotificationSettings::default(),
            Language::Chinese,
            &next,
            |_| false,
        );
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].kind, NotificationKind::Approval);
        assert!(payloads[0].body.contains("Build feature"));
    }

    #[test]
    fn respects_master_and_per_kind_toggles() {
        let entries = [sample_attention(
            "conv-1",
            "run-1",
            Some(("appr-1", Some("Allow write"))),
            Some(("q-1", Some("Choose option"))),
        )];

        let mut center = NotificationCenter::for_test();
        let disabled = center.collect_notifications(
            NotificationSettings {
                enabled: false,
                approval: true,
                question: true,
            },
            Language::Chinese,
            &entries,
            |_| false,
        );
        assert!(disabled.is_empty());

        let mut center = NotificationCenter::for_test();
        let approval_only = center.collect_notifications(
            NotificationSettings {
                enabled: true,
                approval: true,
                question: false,
            },
            Language::Chinese,
            &entries,
            |_| false,
        );
        assert_eq!(approval_only.len(), 1);
        assert_eq!(approval_only[0].kind, NotificationKind::Approval);

        let mut center = NotificationCenter::for_test();
        let question_only = center.collect_notifications(
            NotificationSettings {
                enabled: true,
                approval: false,
                question: true,
            },
            Language::Chinese,
            &entries,
            |_| false,
        );
        assert_eq!(question_only.len(), 1);
        assert_eq!(question_only[0].kind, NotificationKind::Question);
    }

    #[test]
    fn identifier_round_trips_notification_target() {
        let target = NotificationTarget {
            conversation_id: "conv-123".to_owned(),
            run_id: "run-456".to_owned(),
        };
        let encoded = encode_notification_identifier("evt-1", &target);
        assert_eq!(decode_notification_identifier(&encoded), Some(target));
        assert_eq!(decode_notification_identifier("naro-test:123"), None);
    }
}
