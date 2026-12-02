use super::*;

#[test]
fn draft_defaults_to_session_scope_and_non_readonly_profiles() {
    let profile = Profile::new_for("codex");
    assert!(!profile.read_only);
    assert_eq!(profile.provider, "codex");
    assert_eq!(profile.display_name(), "Codex");

    let mut draft = Draft::default();
    draft.enable_with(vec![profile.clone()], "session".into());
    let req = draft.request_value(false).unwrap();
    assert_eq!(req["enabled"], true);
    assert_eq!(req["scope"], "session");
    assert_eq!(req["profiles"].as_array().unwrap().len(), 1);

    // Session-scoped authorization persists across turns
    draft.sent(false);
    assert!(draft.request_value(false).is_some());

    // Turn-scoped clears after send
    draft.enable_with(vec![profile], "turn".into());
    draft.sent(false);
    assert!(draft.request_value(false).is_none());
}

#[test]
fn disable_sends_explicit_revocation_once() {
    let mut draft = Draft::default();
    draft.enable_with(vec![Profile::new_for("claude")], "session".into());
    draft.disable();
    let req = draft.request_value(false).unwrap();
    assert_eq!(req["enabled"], false);
    draft.sent(false);
    assert!(draft.request_value(false).is_none());
}

#[test]
fn validation_accepts_all_three_engines() {
    let state = Collaborations::default();
    let auth = Authorization {
        enabled: true,
        scope: "session".into(),
        profiles: vec![
            Profile::new_for("claude"),
            Profile::new_for("codex"),
            Profile::new_for("antigravity"),
        ],
        max_helpers: None,
        max_attempts: None,
        timeout_seconds: None,
    };
    for caller in Provider::ALL {
        assert!(state.validate(&auth, caller).is_ok());
    }
}
