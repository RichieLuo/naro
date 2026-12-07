use super::*;
use std::cell::RefCell;

#[test]
fn catalog_uses_concrete_display_names_for_resolved_aliases() {
    let id = "claude-opus-5-5";
    let mut row = json!({"value":"opus", "displayName":"Opus", "resolvedModel":id,
        "description":"Opus 5.5 · Best for everyday, complex tasks · $4/$20 per Mtok"});
    assert_eq!(model_label(&row, id), "Opus 5.5");
    row["description"] = json!("Opus 5.5 is available");
    assert_eq!(model_label(&row, id), "Opus");
    row["displayName"] = json!("Enterprise model");
    assert_eq!(model_label(&row, id), "Enterprise model");
    row["displayName"] = json!(" ");
    assert_eq!(model_label(&row, id), id);
    row["value"] = json!("default");
    row["displayName"] = json!("Default (recommended)");
    assert_eq!(model_label(&row, id), id);
}

#[test]
fn catalog_adds_ultra_only_when_the_cli_reports_it_available() {
    let mut model = Model {
        id: "opus".into(),
        label: "Opus".into(),
        reasoning_efforts: ["high", "xhigh", "max"].map(ReasoningChoice::from).to_vec(),
        default_reasoning_effort: None,
        fast_mode: false,
        default_fast_mode: None,
    };
    apply_catalog_effort(&mut model, &json!({
        "model":"sonnet", "effort":"high", "ultracodeAvailable":true,
    }));
    assert_eq!(model.reasoning_efforts.len(), 3);
    assert!(model.default_reasoning_effort.is_none());

    apply_catalog_effort(&mut model, &json!({
        "model":"opus", "effort":"xhigh", "ultracodeAvailable":false,
    }));
    assert_eq!(model.reasoning_efforts.len(), 3);
    assert_eq!(model.default_reasoning_effort.as_deref(), Some("xhigh"));

    apply_catalog_effort(&mut model, &json!({
        "model":"opus", "effort":"max", "ultracodeAvailable":true, "ultracode":false,
    }));
    assert_eq!(model.reasoning_efforts.last().unwrap().id, "ultra");
    assert_eq!(model.reasoning_efforts.last().unwrap().label, "Ultra");
    assert_eq!(model.default_reasoning_effort.as_deref(), Some("max"));

    apply_catalog_effort(&mut model, &json!({
        "model":"opus", "effort":"xhigh", "ultracodeAvailable":true, "ultracode":true,
    }));
    assert_eq!(model.reasoning_efforts.len(), 4);
    assert_eq!(model.default_reasoning_effort.as_deref(), Some("ultra"));
}

#[test]
fn ultra_launch_uses_max_with_ultracode_and_explicit_lower_efforts_turn_it_off() {
    let mut options: ModelOptions = serde_json::from_value(json!({"fast_mode": true})).unwrap();
    assert_eq!(turn_settings(Some(&options), false), (json!({"fastMode":true}), None));

    options.reasoning_effort = Some("ultra".into());
    assert_eq!(
        turn_settings(Some(&options), false),
        (json!({"fastMode":true,"ultracode":true}), Some("max"))
    );

    let (isolated, effort) = turn_settings(Some(&options), true);
    assert_eq!(effort, Some("max"));
    assert_eq!(isolated["ultracode"], false);
    assert_eq!(isolated["permissions"]["deny"], json!(["*"]));

    options.reasoning_effort = Some("max".into());
    assert_eq!(
        turn_settings(Some(&options), false),
        (json!({"fastMode":true,"ultracode":false}), Some("max"))
    );
}

#[test]
fn streams_thinking_and_tools_without_repeating_text_or_exposing_signatures() {
    let cancel = AtomicBool::new(false);
    let work = RefCell::new(Work::default());
    let text = RefCell::new(String::new());
    let emit = |event| match event {
        Event::Step(step) => work.borrow_mut().record(step),
        Event::Text(delta) => text.borrow_mut().push_str(&delta),
        _ => {}
    };
    let turn = Turn {
        cancel: &cancel,
        images: &[],
        emit: &emit,
        next_steering: &|| None,
    };
    let mut output = Output::default();
    output.stream(
        &json!({"type":"message_start","message":{"id":"m1"}}),
        &turn,
    );
    output.stream(
        &json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}),
        &turn,
    );
    output.stream(&json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Inspecting "}}), &turn);
    output.stream(&json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"the repository"}}), &turn);
    output.stream(&json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"private signature"}}), &turn);
    assert_eq!(work.borrow().steps[0].status, StepStatus::Running);
    assert_eq!(work.borrow().steps[0].text, "Inspecting the repository");
    output.stream(&json!({"type":"content_block_stop","index":0}), &turn);
    output.stream(&json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Checking"}}), &turn);
    output.stream(&json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"Bash","input":{}}}), &turn);
    output.stream(&json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"command\":"}}), &turn);
    output.stream(&json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"\"git status --short\"}"}}), &turn);
    output.stream(&json!({"type":"content_block_stop","index":2}), &turn);
    let snapshot = json!({"id":"m1","content":[
        {"type":"thinking","thinking":"Inspecting the repository","signature":"private signature"},
        {"type":"text","text":"Checking the repository"},
        {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"git status --short"}}
    ]});
    output.snapshot(&snapshot, &turn);
    assert_eq!(text.borrow().as_str(), "Checking the repository");
    assert_eq!(work.borrow().steps.len(), 2);
    assert_eq!(work.borrow().steps[0].status, StepStatus::Complete);
    assert_eq!(work.borrow().steps[0].kind, StepKind::Thinking);
    assert_eq!(work.borrow().steps[1].kind, StepKind::Command);
    assert_eq!(work.borrow().steps[1].text, "git status --short");
    assert_eq!(work.borrow().steps[1].status, StepStatus::Running);
    output.finish_tool("t1", true, &turn);
    output.snapshot(&snapshot, &turn);
    assert_eq!(work.borrow().steps[1].status, StepStatus::Failed);
    assert!(
        !serde_json::to_string(&*work.borrow())
            .unwrap()
            .contains("private")
    );
    output.snapshot(
        &json!({"id":"m2","content":[{"type":"text","text":"Done"}]}),
        &turn,
    );
    assert_eq!(text.borrow().as_str(), "Checking the repository\n\nDone");
}

#[test]
fn snapshots_capture_tools_without_partial_events_and_keep_bounds() {
    let cancel = AtomicBool::new(false);
    let work = RefCell::new(Work::default());
    let emit = |event| {
        if let Event::Step(step) = event {
            work.borrow_mut().record(step);
        }
    };
    let turn = Turn {
        cancel: &cancel,
        images: &[],
        emit: &emit,
        next_steering: &|| None,
    };
    let mut output = Output::default();
    output.snapshot(
        &json!({"id":"snapshot","content":[
            {"type":"tool_use","id":"read","name":"Read","input":{"file_path":"src/main.rs"}},
            {"type":"redacted_thinking","data":"secret","thinking":"hidden"},
            {"type":"thinking","thinking":"Visible snapshot","signature":"secret"}
        ]}),
        &turn,
    );
    output.finish_tool("read", false, &turn);
    assert_eq!(work.borrow().steps[0].text, "Read · src/main.rs");
    assert_eq!(work.borrow().steps[0].status, StepStatus::Complete);
    assert_eq!(work.borrow().steps.len(), 2);
    assert_eq!(work.borrow().steps[1].text, "Visible snapshot");
    assert!(
        !serde_json::to_string(&*work.borrow())
            .unwrap()
            .contains("secret")
    );
    let step = tool_step(&json!({"type":"tool_use","id":"large","name":"Bash","input":{"command":"中".repeat(MAX_STEP_TEXT)}}), StepStatus::Running).unwrap();
    assert!(step.text.len() <= MAX_STEP_TEXT);
    assert!(tool_step(&json!({"name":"Read"}), StepStatus::Running).is_none());
}

fn row(id: &str, parent: Option<&str>, kind: &str, content: Value) -> HistoryRow {
    let value =
        json!({"uuid":id,"parentUuid":parent,"type":kind,"message":{"id":id,"content":content}});
    HistoryRow {
        id: id.into(),
        parent: parent.map(str::to_owned),
        message: history_message(&value),
        results: tool_results(&value).collect(),
        notice: None,
        model: None,
    }
}

#[test]
fn history_merges_work_and_tool_results_with_their_reply() {
    let mut messages = Vec::new();
    let mut agent_ids = HashMap::new();
    for entry in [
        row("user", None, "user", json!("Check the code")),
        row(
            "thinking",
            Some("user"),
            "assistant",
            json!([
                {"type":"thinking","thinking":"Inspecting the existing code","signature":"private signature"},
                {"type":"redacted_thinking","data":"private data"},
                {"type":"text","text":"Checking"},
                {"type":"tool_use","id":"tool","name":"Read","input":{"file_path":"src/main.rs"}}
            ]),
        ),
        row(
            "result",
            Some("thinking"),
            "user",
            json!([
                {"type":"tool_result","tool_use_id":"tool","is_error":false,"content":"private file contents"}
            ]),
        ),
        row(
            "answer",
            Some("result"),
            "assistant",
            json!([{"type":"text","text":"Done"}]),
        ),
        row("follow-up", Some("answer"), "user", json!("Run tests")),
        row(
            "command",
            Some("follow-up"),
            "assistant",
            json!([
                {"type":"tool_use","id":"command","name":"Bash","input":{"command":"cargo test"}}
            ]),
        ),
        row(
            "failed",
            Some("command"),
            "user",
            json!([
                {"type":"tool_result","tool_use_id":"command","is_error":true,"content":"failed"}
            ]),
        ),
    ] {
        merge_history(&mut messages, entry, &mut agent_ids);
    }
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[1].text, "Checking\n\nDone");
    assert_eq!(messages[1].work.steps.len(), 2);
    assert_eq!(
        messages[1].work.steps[0].text,
        "Inspecting the existing code"
    );
    assert_eq!(messages[1].work.steps[1].status, StepStatus::Complete);
    assert_eq!(messages[3].work.steps[0].status, StepStatus::Failed);
    assert!(
        !serde_json::to_string(&messages)
            .unwrap()
            .contains("private")
    );
}

#[test]
fn history_filters_hidden_work_and_interrupts_unfinished_calls() {
    for flag in ["isMeta", "isSidechain", "isVisibleInTranscriptOnly"] {
        let mut value = json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","id":"hidden","name":"Bash","input":{"command":"secret"}}
        ]}});
        value[flag] = json!(true);
        assert!(history_message(&value).is_none());
    }
    let mut messages = Vec::new();
    merge_history(
        &mut messages,
        row(
            "tool",
            None,
            "assistant",
            json!([
                {"type":"tool_use","id":"pending","name":"Glob","input":{"pattern":"**/*.rs"}}
            ]),
        ),
        &mut HashMap::new(),
    );
    messages[0].work.finish(false);
    assert_eq!(messages[0].work.steps[0].status, StepStatus::Interrupted);
}

#[test]
fn per_block_snapshots_do_not_repeat_streamed_text_after_thinking() {
    let cancel = AtomicBool::new(false);
    let text = RefCell::new(String::new());
    let emit = |event| {
        if let Event::Text(delta) = event {
            text.borrow_mut().push_str(&delta);
        }
    };
    let turn = Turn {
        cancel: &cancel,
        images: &[],
        emit: &emit,
        next_steering: &|| None,
    };
    let mut output = Output::default();
    output.stream(
        &json!({"type":"message_start","message":{"id":"m1"}}),
        &turn,
    );
    output.stream(
        &json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}),
        &turn,
    );
    output.stream(&json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"检查代码 🛠️"}}), &turn);
    let snapshot = json!({"id":"m1","content":[{"type":"text","text":"检查代码 🛠️，然后测试。"}]});
    output.snapshot(&snapshot, &turn);
    output.snapshot(&snapshot, &turn);
    assert_eq!(*text.borrow(), "检查代码 🛠️，然后测试。");
    output.reset_for_steer();
    output.snapshot(
        &json!({"id":"m2","content":[{"type":"text","text":"按新要求处理。"}]}),
        &turn,
    );
    assert_eq!(*text.borrow(), "检查代码 🛠️，然后测试。按新要求处理。");
}

#[test]
fn history_keeps_tools_between_the_text_that_surrounded_them() {
    let mut messages = vec![];
    let mut agent_ids = HashMap::new();
    for entry in [
        row(
            "first",
            None,
            "assistant",
            json!([
                {"type":"text","text":"先检查 🛠️"},
                {"type":"tool_use","id":"read","name":"Read","input":{"file_path":"src/main.rs"}}
            ]),
        ),
        row(
            "second",
            Some("first"),
            "assistant",
            json!([
                {"type":"text","text":"再修改"},
                {"type":"tool_use","id":"edit","name":"Edit","input":{"file_path":"src/main.rs"}},
                {"type":"text","text":"完成"}
            ]),
        ),
    ] {
        merge_history(&mut messages, entry, &mut agent_ids);
    }
    let entry = &messages[0];
    let parts = entry.work.reply_parts(&entry.text);
    let text_parts: Vec<_> = parts
        .iter()
        .filter_map(|part| {
            if let work::ReplyPart::Text { text, .. } = part {
                Some(*text)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(text_parts, ["先检查 🛠️", "\n\n再修改", "\n完成"]);
    assert_eq!(
        entry.work.steps[0].text_offset,
        Some("先检查 🛠️".chars().count())
    );
    assert_eq!(
        entry.work.steps[1].text_offset,
        Some("先检查 🛠️\n\n再修改".chars().count())
    );
}

#[test]
fn similar_text_blocks_keep_their_own_stream_indexes() {
    let cancel = AtomicBool::new(false);
    let text = RefCell::new(String::new());
    let emit = |event| {
        if let Event::Text(delta) = event {
            text.borrow_mut().push_str(&delta);
        }
    };
    let turn = Turn {
        cancel: &cancel,
        images: &[],
        emit: &emit,
        next_steering: &|| None,
    };
    let mut output = Output::default();
    output.stream(
        &json!({"type":"message_start","message":{"id":"same-prefix"}}),
        &turn,
    );
    output.stream(
        &json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"a"}}),
        &turn,
    );
    output.stream(
        &json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"ab"}}),
        &turn,
    );
    let snapshot = json!({"id":"same-prefix","content":[{"type":"text","text":"abc"},{"type":"text","text":"ab"}]});
    output.snapshot(&snapshot, &turn);
    assert_eq!(*text.borrow(), "aabbc");
    output.snapshot(&snapshot, &turn);
    assert_eq!(*text.borrow(), "aabbc");
}

#[test]
fn per_block_snapshot_with_normalized_trailing_whitespace_does_not_repeat_text() {
    for (streamed, complete) in [
        ("检查完成。\n", "检查完成。"),
        ("检查完成。\r\n", "检查完成。"),
        ("检查完成。  ", "检查完成。"),
        ("检查完成。", "检查完成。\n"),
    ] {
        let cancel = AtomicBool::new(false);
        let text = RefCell::new(String::new());
        let emit = |event| {
            if let Event::Text(delta) = event {
                text.borrow_mut().push_str(&delta);
            }
        };
        let turn = Turn {
            cancel: &cancel,
            images: &[],
            emit: &emit,
            next_steering: &|| None,
        };
        let mut output = Output::default();
        output.stream(
            &json!({"type":"message_start","message":{"id":"normalized"}}),
            &turn,
        );
        output.stream(
            &json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}),
            &turn,
        );
        output.stream(&json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":streamed}}), &turn);
        let snapshot = json!({"id":"normalized","content":[{"type":"text","text":complete}]});
        output.snapshot(&snapshot, &turn);
        output.snapshot(&snapshot, &turn);
        assert_eq!(
            text.borrow().trim_end(),
            "检查完成。",
            "streamed={streamed:?}, complete={complete:?}"
        );
    }
}

#[test]
fn materials_permission_callback_denies_every_tool_and_permission_path() {
    for name in [
        "Read",
        "Write",
        "Bash",
        "Agent",
        "Task",
        "Skill",
        "AskUserQuestion",
        "ExitPlanMode",
        "mcp__fixture__write",
        "plugin__fixture",
        "unknown_future_tool",
    ] {
        let response = materials_denial(name);
        assert_eq!(response["response"]["request_id"], name);
        assert_eq!(response["response"]["response"]["behavior"], "deny");
        assert!(
            response["response"]["response"]
                .get("updatedInput")
                .is_none()
        );
    }
}

#[test]
fn helper_mcp_is_per_run_and_never_enabled_for_materials_only() {
    let mut request: TurnRequest = serde_json::from_value(json!({
        "provider":"claude","cwd":std::env::temp_dir(),"prompt":"normal native turn"
    }))
    .unwrap();
    assert!(helper_bridge(&request).unwrap().is_none());
    request.helper_tools = Some(crate::orchestration::ToolConnection {
        endpoint: "http://127.0.0.1:9/tools".into(),
        token: "per-run-test-secret".into(),
        role: crate::orchestration::ToolRole::Coordinator,
        instructions: String::new(),
    });
    let bridge = helper_bridge(&request).unwrap().unwrap();
    let config: Value = serde_json::from_str(&bridge.claude_config()).unwrap();
    assert_eq!(
        config["mcpServers"][crate::orchestration_bridge::MCP_SERVER_NAME]["args"],
        json!(["--orchestration-mcp"])
    );
    assert!(!config.to_string().contains("per-run-test-secret"));
    assert!(
        !serde_json::to_string(&request)
            .unwrap()
            .contains("per-run-test-secret")
    );
    request.materials_only = true;
    assert!(helper_bridge(&request).unwrap().is_none());
    // Even a malformed trusted connection must not be read for a helper.
    request.helper_tools.as_mut().unwrap().endpoint.clear();
    assert!(helper_bridge(&request).unwrap().is_none());
}

#[test]
fn native_bash_stdout_is_preserved_but_printed_exit_codes_stay_unknown() {
    let cancel = AtomicBool::new(false);
    let work = RefCell::new(Work::default());
    let emit = |event| {
        if let Event::Step(step) = event {
            work.borrow_mut().record(step);
        }
    };
    let turn = Turn {
        cancel: &cancel,
        images: &[],
        emit: &emit,
        next_steering: &|| None,
    };
    let mut output = Output::default();
    output.snapshot(&json!({"id":"assistant","content":[{"type":"tool_use","id":"bash-call","name":"Bash","input":{"command":"node test.mjs"}}]}),&turn);
    let row = json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"bash-call","content":"not model evidence","is_error":false}]},
        "toolUseResult":{"stdout":"boundary checks passed\nexit_code=0","stderr":"native stderr","interrupted":false}});
    for result in tool_results(&row) {
        output.tool_result(result, &turn);
    }
    let work = work.borrow();
    let step = &work.steps[0];
    assert_eq!(step.kind, StepKind::Command);
    assert!(
        step.text
            .starts_with("node test.mjs\nboundary checks passed")
    );
    assert!(step.text.contains("native stderr"));
    assert!(!step.text.contains("not model evidence"));
    assert_eq!(step.exit_code, None);
    let mut row = row;
    row["toolUseResult"]["exitCode"] = json!(7);
    assert_eq!(tool_results(&row).next().unwrap().exit_code, Some(7));
}
