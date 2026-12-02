use super::*;

pub(super) fn action_menu_row(ui: &mut Ui, label: &str) -> bool {
    let label = Language::in_ui(ui).text(label);
    ui.add(
        Button::new((label, Atom::grow()))
            .frame_when_inactive(false)
            .min_size(vec2(ui.available_width(), 30.)),
    )
    .clicked()
}

pub(super) fn action_dialog_field(ui: &mut Ui, label: &str, edit: TextEdit<'_>) -> egui::Response {
    let palette = Palette::of(ui);
    let label = ui.label(RichText::new(label).size(13.).color(palette.muted));
    input::text_edit(
        ui,
        edit.desired_width(f32::INFINITY)
            .background_color(palette.canvas)
            .margin(Margin::symmetric(12, 10))
            .min_size(vec2(0., 42.)),
        false,
    )
    .labelled_by(label.id)
}

pub(super) fn action_dialog_primary(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let palette = Palette::of(ui);
    let (fill, hover, text) = if enabled {
        (palette.accent, palette.accent_hover, palette.on_accent)
    } else {
        (palette.soft, palette.soft, palette.muted)
    };
    solid(ui, fill, hover, |ui| {
        ui.add_enabled(
            enabled,
            Button::new(RichText::new(label).strong().color(text))
                .min_size(vec2(80., 36.))
                .corner_radius(10),
        )
    })
    .clicked()
}

pub(super) fn approval_preview(approval: &Approval) -> (bool, Option<String>) {
    let details = approval.details.trim();
    let structured = details.starts_with(['{', '[']);
    let input: serde_json::Value = if structured {
        serde_json::from_str(details).unwrap_or_default()
    } else {
        serde_json::Value::Null
    };
    let raw = &input["rawInput"];
    let command = [
        &raw["CommandLine"],
        &raw["command"],
        &input["CommandLine"],
        &input["command"],
    ]
    .into_iter()
    .filter_map(serde_json::Value::as_str)
    .map(str::trim)
    .find(|text| !text.is_empty());
    let is_command = command.is_some()
        || input["kind"] == "execute"
        || input["name"] == "run_command"
        || matches!(approval.title.as_str(), "Bash" | "Codex 请求执行命令");
    let summary = command
        .or_else(|| {
            [
                &raw["toolSummary"],
                &raw["description"],
                &input["description"],
                &input["file_path"],
                &input["path"],
                &input["pattern"],
                &input["url"],
                &input["plan"],
            ]
            .into_iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::trim)
            .find(|text| !text.is_empty())
        })
        .or_else(|| {
            (!structured).then(|| {
                let plain = details.strip_prefix("命令\n").unwrap_or(details);
                plain.split("\n\n").next().unwrap_or_default()
            })
        })
        .filter(|text| !text.is_empty())
        .map(|text| {
            let mut line = engine::short(text, 241);
            if line.chars().count() > 240 {
                line.pop();
                line.push('…');
            }
            line
        });
    (is_command, summary)
}

pub(super) fn render_approval(ui: &mut Ui, approval: &Approval, pending: bool) -> Option<RunCommand> {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let (is_command, summary) = approval_preview(approval);
    surface(palette, palette.notice, Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = if is_command {
                language.text("运行命令").to_owned()
            } else {
                language.format(
                    "确认操作 · {title}",
                    &[("title", language.text(&approval.title))],
                )
            };
            ui.add(Label::new(RichText::new(title).strong()).truncate());
            let details_label = language.text("查看审批详情");
            let mut text =
                RichText::new(summary.as_deref().unwrap_or(details_label)).color(palette.accent);
            if is_command && summary.is_some() {
                text = text.monospace();
            }
            if ui
                .add(Button::new(text).truncate().frame_when_inactive(false))
                .on_hover_text(details_label)
                .clicked()
            {
                ui.ctx().data_mut(|data| {
                    data.insert_temp(egui::Id::new(APPROVAL_DETAILS), approval.id.clone());
                });
            }

            let mut decision = None;
            ui.horizontal_wrapped(|ui| {
                if approval.options.is_empty() {
                    for (allow, label) in [
                        (true, language.text("允许一次")),
                        (false, language.text("拒绝")),
                    ] {
                        if ui.add_enabled(!pending, Button::new(label)).clicked() {
                            decision = Some(RunCommand::Approve {
                                approval_id: approval.id.clone(),
                                allow,
                            });
                        }
                    }
                } else {
                    for option in &approval.options {
                        let button = Button::new(language.text(&option.label)).wrap();
                        if ui.add_enabled(!pending, button).clicked() {
                            decision = Some(RunCommand::ApproveOption {
                                approval_id: approval.id.clone(),
                                option_id: option.id.clone(),
                            });
                        }
                    }
                }
            });
            decision
        })
        .inner
}

pub(super) fn show_approval_details(
    ctx: &egui::Context,
    approval: Option<&Approval>,
    mode: Option<&PermissionChoice>,
) {
    let id = egui::Id::new(APPROVAL_DETAILS);
    let Some(open) = ctx.data(|data| data.get_temp::<String>(id)) else {
        return;
    };
    let Some(approval) = approval.filter(|approval| approval.id == open) else {
        ctx.data_mut(|data| data.remove::<String>(id));
        return;
    };
    let palette = Palette::from_context(ctx);
    let screen = ctx.content_rect();
    let modal = egui::Modal::new(id.with(&approval.id))
        .frame(popup(palette, Margin::same(16)).corner_radius(16))
        .backdrop_color(palette.backdrop)
        .show(ctx, |ui| {
            let language = Language::in_ui(ui);
            ui.set_width((screen.width() - 56.).clamp(1., 640.));
            let close = ui
                .horizontal(|ui| {
                    ui.label(RichText::new(language.text("审批详情")).strong().size(17.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        Icon::Close
                            .button(ui, language.text("关闭"), palette.muted)
                            .clicked()
                    })
                    .inner
                })
                .inner;
            ui.separator();
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height((screen.height() - 120.).max(1.))
                .show(ui, |ui| {
                    if !approval.title.is_empty() && !approval.details.contains(&approval.title) {
                        ui.add(
                            Label::new(RichText::new(language.text(&approval.title)).strong())
                                .wrap(),
                        );
                    }
                    if let Some(mode) = mode {
                        ui.label(
                            RichText::new(language.format(
                                "当前回复使用{mode}。",
                                &[("mode", language.text(&mode.label))],
                            ))
                            .color(palette.muted)
                            .size(12.),
                        );
                    }
                    if !approval.details.is_empty() {
                        ui.add(
                            Label::new(RichText::new(&approval.details).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    }
                });
            close
        });
    if modal.inner || modal.should_close() {
        ctx.data_mut(|data| data.remove::<String>(id));
    }
}

pub(super) enum ActionDialogChoice {
    Submit(engine::SessionAction),
    Command(String),
    SaveTurnSettings(StartupDraft),
    Close,
}

pub(super) fn action_dialog_header(ui: &mut Ui, dialog: &ActionDialog) -> bool {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    let is_rename = matches!(&dialog.body, ActionBody::Rename { .. });
    let title_size = 21.;
    let subtitle_size = 12.;
    let spacing = 3.;
    let text_height = ui.fonts_mut(|fonts| {
        let title = fonts.row_height(&FontId::proportional(title_size));
        if is_rename {
            title
        } else {
            title + spacing + fonts.row_height(&FontId::proportional(subtitle_size))
        }
    });
    let icon = match &dialog.body {
        ActionBody::Rename { .. } => Icon::Pencil,
        ActionBody::Goal { .. } => Icon::Check,
        ActionBody::Review { .. } => Icon::Code,
        ActionBody::Rewind { .. } => Icon::Refresh,
        ActionBody::Context => Icon::Usage,
        ActionBody::TurnSettings(_) => Icon::Sliders,
        ActionBody::Extensions { .. } => Icon::Terminal,
        ActionBody::Confirm { .. } => Icon::Folder,
    };
    egui::Frame::new()
        .inner_margin(Margin {
            left: ACTION_DIALOG_INSET,
            right: 16,
            top: 17,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), text_height.max(36.)),
                Layout::right_to_left(Align::Center),
                |ui| {
                    let close = Icon::Close
                        .button(ui, language.text("关闭"), palette.muted)
                        .clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(36., 36.), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 11, palette.tint);
                        icon.paint(ui.painter(), rect.center(), palette.accent);
                        let title_width = ui.available_width();
                        ui.allocate_ui_with_layout(
                            vec2(title_width, text_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(title_width);
                                ui.spacing_mut().item_spacing.y = spacing;
                                ui.add(
                                    Label::new(
                                        RichText::new(language.text(dialog.body.title()))
                                            .size(title_size)
                                            .strong(),
                                    )
                                    .truncate(),
                                );
                                if !is_rename {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&dialog.session.title)
                                                .size(subtitle_size)
                                                .color(palette.muted),
                                        )
                                        .truncate(),
                                    );
                                }
                            },
                        );
                    });
                    close
                },
            )
            .inner
        })
        .inner
}

pub(super) fn action_dialog_footer(
    ui: &mut Ui,
    dialog: &ActionDialog,
    busy: bool,
) -> Option<ActionDialogChoice> {
    use engine::SessionAction as A;
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    egui::Frame::new()
        .fill(palette.canvas)
        .corner_radius(egui::CornerRadius {
            sw: 17,
            se: 17,
            ..Default::default()
        })
        .inner_margin(Margin::symmetric(ACTION_DIALOG_INSET, 13))
        .show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut choice = None;
                let mut dismiss = "关闭";
                match &dialog.body {
                    ActionBody::Rename { name } => {
                        dismiss = "取消";
                        let valid = !name.trim().is_empty()
                            && name.len() <= 512
                            && !name.chars().any(char::is_control);
                        if action_dialog_primary(ui, language.text("保存"), !busy && valid) {
                            choice = Some(ActionDialogChoice::Submit(A::Rename {
                                name: name.trim().into(),
                            }));
                        }
                    }
                    ActionBody::TurnSettings(startup) => {
                        dismiss = "取消";
                        if action_dialog_primary(ui, language.text("保存"), !busy) {
                            choice = Some(ActionDialogChoice::SaveTurnSettings(startup.clone()));
                        }
                    }
                    ActionBody::Goal {
                        objective,
                        budget,
                        loaded: true,
                    } => {
                        dismiss = "取消";
                        let token_budget = budget.trim().parse::<u64>().ok();
                        let valid = (budget.trim().is_empty()
                            || token_budget.is_some_and(|n| n > 0))
                            && !objective.trim().is_empty();
                        if action_dialog_primary(ui, language.text("保存"), !busy && valid) {
                            choice = Some(ActionDialogChoice::Submit(A::GoalSet {
                                objective: objective.trim().into(),
                                token_budget,
                            }));
                        }
                    }
                    ActionBody::Review {
                        branch_mode,
                        branch,
                    } => {
                        dismiss = "取消";
                        let valid = !*branch_mode
                            || (!branch.trim().is_empty() && !branch.chars().any(char::is_control));
                        if action_dialog_primary(ui, language.text("填入输入框"), !busy && valid)
                        {
                            let command = if *branch_mode {
                                format!("/review {}", branch.trim())
                            } else {
                                "/review".into()
                            };
                            choice = Some(ActionDialogChoice::Command(command));
                        }
                    }
                    ActionBody::Confirm { label, action } if dialog.status.is_none() => {
                        dismiss = "取消";
                        if action_dialog_primary(ui, language.text(label), !busy) {
                            choice = Some(ActionDialogChoice::Submit(action.clone()));
                        }
                    }
                    _ => {}
                }
                let dismiss = if dialog.pending { "关闭" } else { dismiss };
                let dismiss_button = ui.add(
                    Button::new(language.text(dismiss))
                        .min_size(vec2(72., 36.))
                        .corner_radius(10),
                );
                if dismiss_button.clicked() {
                    return Some(ActionDialogChoice::Close);
                }
                if dialog.pending {
                    dismiss_button.on_hover_text(language.text("关闭不会取消已提交操作。"));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Spinner::new().size(14.).color(palette.accent));
                        ui.label(RichText::new(language.text("正在处理…")).color(palette.muted));
                    });
                } else if matches!(&dialog.body, ActionBody::Goal { loaded: true, .. }) {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let clear = Button::new(language.text("清除目标"))
                            .frame_when_inactive(false)
                            .min_size(vec2(0., 36.));
                        if ui.add_enabled(!busy, clear).clicked() {
                            choice = Some(ActionDialogChoice::Submit(A::GoalClear));
                        }
                    });
                }
                choice
            })
            .inner
        })
        .inner
}

pub(super) fn startup_paths(raw: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            items.push(trimmed.to_string());
            if items.len() >= 16 {
                break;
            }
        }
    }
    items
}

pub(super) fn startup_path_list(
    ui: &mut Ui,
    palette: Palette,
    language: Language,
    label: &str,
    add_label: &str,
    raw: &mut String,
    local_cwd: Option<&Path>,
    pick_dirs: bool,
) {
    let mut items = startup_paths(raw);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(language.text(label));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(cwd) = local_cwd {
                if ui
                    .add_enabled(
                        items.len() < 16,
                        Button::new(RichText::new(language.text(add_label)).small()),
                    )
                    .clicked()
                {
                    let mut dialog = rfd::FileDialog::new().set_title(language.text(add_label));
                    if cwd.is_dir() {
                        dialog = dialog.set_directory(cwd);
                    }
                    let picked: Vec<PathBuf> = if pick_dirs {
                        dialog.pick_folder().into_iter().collect()
                    } else {
                        dialog.pick_files().unwrap_or_default()
                    };
                    for path in picked {
                        let text = path.to_string_lossy().into_owned();
                        if !items.contains(&text) && items.len() < 16 {
                            items.push(text);
                            changed = true;
                        }
                    }
                }
            }
        });
    });
    if local_cwd.is_some() {
        if items.is_empty() {
            ui.label(
                RichText::new(language.text("未添加"))
                    .small()
                    .color(palette.muted),
            );
        } else {
            let mut remove = None;
            for (index, path) in items.iter().enumerate() {
                let name = Path::new(path)
                    .file_name()
                    .and_then(|value| value.to_str())
                    .filter(|value| !value.is_empty())
                    .unwrap_or(path.as_str());
                ui.horizontal(|ui| {
                    let row_width = (ui.available_width() - 26.).max(40.);
                    ui.add_sized(
                        [row_width, 20.],
                        Label::new(RichText::new(name).small().color(palette.ink)).truncate(),
                    )
                    .on_hover_text(path);
                    if ui
                        .small_button("×")
                        .on_hover_text(language.text("移除"))
                        .clicked()
                    {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                items.remove(index);
                changed = true;
            }
        }
        if changed {
            *raw = items.join("\n");
        }
    } else {
        ui.add(
            TextEdit::multiline(raw)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text(language.text("每行一个绝对路径")),
        );
    }
}

pub(super) fn startup_settings(
    ui: &mut Ui,
    draft: &mut StartupDraft,
    provider: Provider,
    new: bool,
    local_cwd: Option<&Path>,
) {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    ui.label(
        RichText::new(language.text("此设置仅用于下一次启动，不会改变正在运行的回复。"))
            .small()
            .color(palette.muted),
    );
    startup_path_list(
        ui,
        palette,
        language,
        "附加目录",
        "选择目录",
        &mut draft.additional_directories,
        local_cwd,
        true,
    );
    startup_path_list(
        ui,
        palette,
        language,
        "文件上下文",
        "选择文件",
        &mut draft.context_files,
        local_cwd,
        false,
    );
    if provider != Provider::Codex {
        ui.label(language.text("Agent 名称"));
        ui.add(TextEdit::singleline(&mut draft.agent).desired_width(f32::INFINITY));
    }
    if new && provider == Provider::Claude {
        ui.label(language.text("独立 Worktree"));
        ui.add(TextEdit::singleline(&mut draft.worktree).desired_width(f32::INFINITY));
    }
}

pub(super) fn render_context_details(ui: &mut Ui, report: Option<&engine::work::ContextUsage>) {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    ui.label(
        RichText::new(language.text("最近一次引擎报告"))
            .small()
            .color(palette.muted),
    );
    for (label, value) in [
        ("已用", report.and_then(|report| report.used)),
        ("上限", report.and_then(|report| report.limit)),
        ("剩余", report.and_then(|report| report.remaining)),
    ] {
        let value = value
            .map(|n| n.to_string())
            .unwrap_or_else(|| language.text("引擎未报告").into());
        ui.label(format!("{} · {value}", language.text(label)));
    }
    ui.add_space(8.);
}

pub(super) fn render_rewind_preview(ui: &mut Ui, value: &serde_json::Value) {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    ui.separator();
    ui.label(
        RichText::new(language.text("文件列表与增删统计，不是完整差异。"))
            .small()
            .color(palette.muted),
    );
    if let Some(files) = value["filesChanged"].as_array() {
        for file in files {
            if let Some(path) = file.as_str().or_else(|| file["path"].as_str()) {
                ui.add(Label::new(path).wrap().selectable(true));
            }
        }
        if files.is_empty() {
            ui.label(language.text("没有需要回退的文件"));
        }
    } else {
        ui.label(language.text("引擎未返回文件列表"));
    }
    let number = |key: &str| {
        value[key]
            .as_u64()
            .map(|n| n.to_string())
            .unwrap_or_else(|| language.text("未知").into())
    };
    ui.label(format!(
        "+{} / −{}",
        number("insertions"),
        number("deletions")
    ));
}

pub(super) fn render_mcp_servers(ui: &mut Ui, value: &serde_json::Value) {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    let servers = value["data"]
        .as_array()
        .or_else(|| value["mcpServers"].as_array())
        .or_else(|| value["servers"].as_array())
        .or_else(|| value.as_array());
    let Some(servers) = servers else {
        ui.label(
            RichText::new(language.text("当前引擎未报告可读条目"))
                .small()
                .color(palette.muted),
        );
        return;
    };
    if servers.is_empty() {
        ui.label(language.text("没有已配置的 MCP 服务器"));
    }
    for (index, server) in servers.iter().enumerate() {
        ui.push_id(index, |ui| {
            let name = server["name"]
                .as_str()
                .unwrap_or(language.text("未命名服务器"));
            ui.strong(name);
            for (label, key) in [("连接状态", "status"), ("授权状态", "authStatus")] {
                if let Some(status) = server[key].as_str().or_else(|| {
                    (key == "status")
                        .then(|| server["runtimeStatus"].as_str())
                        .flatten()
                }) {
                    let status = match status {
                        "connected" => "已连接",
                        "failed" => "连接失败",
                        "pending" => "连接中",
                        "disabled" => "已停用",
                        "needs-auth" | "notLoggedIn" => "需要授权",
                        "oAuth" => "已授权",
                        "bearerToken" => "已配置令牌",
                        "unsupported" => "不支持授权",
                        other => other,
                    };
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            language.text(label),
                            language.text(status)
                        ))
                        .small()
                        .color(palette.muted),
                    );
                }
            }
            if let Some(error) = server["error"].as_str() {
                ui.label(RichText::new(error).color(palette.warn));
            }
            let tools: Vec<&str> = if let Some(tools) = server["tools"].as_object() {
                tools.keys().map(String::as_str).collect()
            } else if let Some(tools) = server["tools"].as_array() {
                tools
                    .iter()
                    .filter_map(|tool| tool.as_str().or_else(|| tool["name"].as_str()))
                    .collect()
            } else {
                Vec::new()
            };
            if !tools.is_empty() {
                ui.collapsing(language.text("工具"), |ui| {
                    for name in tools {
                        ui.add(Label::new(name).wrap());
                    }
                });
            }
            ui.add_space(6.);
        });
    }
}

pub(super) fn render_extensions(ui: &mut Ui, value: &serde_json::Value, full: bool) {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    if !full {
        render_mcp_servers(ui, value);
        return;
    }
    ui.strong(language.text("MCP 状态"));
    render_mcp_servers(ui, &value["mcp"]);
    for (label, key, error_key) in [
        ("Hooks", "hooks", "hooks_error"),
        ("插件", "plugins", "plugins_error"),
        ("应用", "apps", "apps_error"),
    ] {
        ui.separator();
        ui.strong(language.text(label));
        if let Some(error) = value[error_key].as_str() {
            ui.label(RichText::new(error).color(palette.warn));
        } else {
            let result = &value[key];
            let rows = result
                .as_array()
                .or_else(|| result["data"].as_array())
                .or_else(|| result[key].as_array())
                .or_else(|| result["installed"].as_array());
            if let Some(rows) = rows {
                for row in rows {
                    if let Some(name) = row["name"].as_str().or_else(|| row["displayName"].as_str())
                    {
                        ui.add(Label::new(name).wrap());
                    }
                }
                if rows.is_empty() {
                    ui.label(
                        RichText::new(language.text("无条目"))
                            .small()
                            .color(palette.muted),
                    );
                } else if !rows
                    .iter()
                    .any(|row| row["name"].is_string() || row["displayName"].is_string())
                {
                    ui.label(
                        RichText::new(language.text("已读取状态；详细配置请在原生 CLI 中查看。"))
                            .small()
                            .color(palette.muted),
                    );
                }
            } else {
                ui.label(
                    RichText::new(language.text(if result.is_null() {
                        "引擎未报告"
                    } else {
                        "已读取状态；详细配置请在原生 CLI 中查看。"
                    }))
                    .small()
                    .color(palette.muted),
                );
            }
        }
    }
}


impl Desktop {
    pub(super) fn stage_command(&mut self, command: String) {
        self.view.show_draft(ComposerDraft {
            text: command,
            images: Vec::new(),
            local_files: Vec::new(),
            startup: self.view.startup.clone(),
            withdrawn: false,
            provider: None,
            selection: None,
        });
        self.restore_composer_focus = true;
    }

    pub(super) fn session_action_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        use engine::SessionAction as A;
        if action_menu_row(ui, "上下文用量") {
            self.open_action(ActionBody::Context);
            ui.close();
            return;
        }
        let ready = !self.view.busy() && !self.native_pending();
        if ui
            .add_enabled_ui(ready, |ui| action_menu_row(ui, "本轮设置"))
            .inner
        {
            self.open_action(ActionBody::TurnSettings(self.view.startup.clone()));
            ui.close();
            return;
        }
        if self.view.provider == Provider::Antigravity {
            return;
        }
        ui.separator();
        let language = self.language;
        if !ready {
            ui.label(
                RichText::new(language.text("运行或操作结束后可用"))
                    .small()
                    .color(Palette::of(ui).muted),
            );
        }
        let mut body = None;
        let mut load = None;
        ui.add_enabled_ui(ready, |ui| {
            if action_menu_row(ui, "重命名") {
                body = Some(ActionBody::Rename {
                    name: self.view.title.clone().unwrap_or_default(),
                });
            }
            if action_menu_row(ui, "创建分支") {
                body = Some(ActionBody::Confirm {
                    label: "创建分支",
                    action: A::Fork,
                });
            }
            match self.view.provider {
                Provider::Codex => {
                    if action_menu_row(ui, "目标") {
                        body = Some(ActionBody::Goal {
                            objective: String::new(),
                            budget: String::new(),
                            loaded: false,
                        });
                        load = Some(A::GoalGet);
                    }
                    if action_menu_row(ui, "Review") {
                        body = Some(ActionBody::Review {
                            branch_mode: false,
                            branch: String::new(),
                        });
                    }
                    if action_menu_row(ui, "归档") {
                        body = Some(ActionBody::Confirm {
                            label: "归档",
                            action: A::Archive,
                        });
                    }
                    // Session metadata does not identify archived rows, so restoration
                    // remains an explicit operation instead of guessing archive state.
                    if action_menu_row(ui, "恢复归档") {
                        body = Some(ActionBody::Confirm {
                            label: "恢复归档",
                            action: A::Unarchive,
                        });
                    }
                }
                Provider::Claude => {
                    if action_menu_row(ui, "文件回退") {
                        body = Some(ActionBody::Rewind {
                            selected: None,
                            preview: None,
                        });
                    }
                }
                Provider::Antigravity => {}
            }
            ui.separator();
            ui.collapsing(language.text("高级操作"), |ui| {
                if action_menu_row(ui, "MCP 状态") {
                    body = Some(ActionBody::Extensions {
                        result: None,
                        full: false,
                    });
                    load = Some(A::McpStatus);
                }
                if self.view.provider == Provider::Codex && action_menu_row(ui, "扩展状态") {
                    body = Some(ActionBody::Extensions {
                        result: None,
                        full: true,
                    });
                    load = Some(A::Extensions);
                }
            });
        });
        if let Some(body) = body {
            self.open_action(body);
            if let Some(action) = load {
                self.request_native_action(ctx, action);
            }
            ui.close();
        }
    }

    pub(super) fn paint_action_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.action_dialog.take() else {
            return;
        };
        if dialog.epoch != self.epoch
            || self.view.id.as_deref() != Some(&dialog.session.id)
            || self.view.provider != dialog.session.provider
        {
            self.restore_composer_focus = true;
            return;
        }
        let palette = Palette::from_context(ctx);
        let busy = self.view.busy() || self.native_pending();
        let screen = ctx.content_rect();
        let width: f32 = if matches!(&dialog.body, ActionBody::Rename { .. }) {
            416.
        } else {
            464.
        };
        let id = egui::Id::new(("session action", dialog.id));
        let modal = egui::Modal::new(id)
            .frame(popup(palette, Margin::same(0)).corner_radius(18))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                ui.set_width(width.min((screen.width() - 32.).max(1.)));
                ui.spacing_mut().item_spacing.y = 0.;
                let close = action_dialog_header(ui, &dialog);
                let choice = egui::ScrollArea::vertical()
                    .id_salt("action body")
                    .auto_shrink([false, true])
                    .max_height((screen.height() - 176.).max(48.))
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin {
                                left: ACTION_DIALOG_INSET,
                                right: ACTION_DIALOG_INSET,
                                top: 7,
                                bottom: 21,
                            })
                            .show(ui, |ui| self.action_dialog_body(ui, &mut dialog, busy))
                            .inner
                    })
                    .inner;
                let footer = action_dialog_footer(ui, &dialog, busy);
                if close {
                    Some(ActionDialogChoice::Close)
                } else {
                    footer.or(choice)
                }
            });

        if modal.should_close() {
            self.restore_composer_focus = true;
            return;
        }
        match modal.inner {
            Some(ActionDialogChoice::Close) => self.restore_composer_focus = true,
            Some(ActionDialogChoice::Command(command)) => self.stage_command(command),
            Some(ActionDialogChoice::SaveTurnSettings(startup)) => {
                self.view.startup = startup;
                self.restore_composer_focus = true;
            }
            Some(ActionDialogChoice::Submit(action)) => {
                self.action_dialog = Some(dialog);
                self.request_native_action(ctx, action);
            }
            None => self.action_dialog = Some(dialog),
        }
    }

    pub(super) fn action_dialog_body(
        &self,
        ui: &mut Ui,
        dialog: &mut ActionDialog,
        busy: bool,
    ) -> Option<ActionDialogChoice> {
        use engine::SessionAction as A;
        let language = self.language;
        let palette = Palette::of(ui);
        let is_context = matches!(&dialog.body, ActionBody::Context);
        let mut choice = None;
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.;
        ui.add_enabled_ui(!busy || is_context, |ui| match &mut dialog.body {
            ActionBody::Rename { name } => {
                let edit =
                    action_dialog_field(ui, language.text("会话名称"), TextEdit::singleline(name));
                if !ui.memory(|memory| memory.areas().visible_last_frame(&ui.layer_id())) && !busy {
                    edit.request_focus();
                }
            }
            ActionBody::Goal {
                objective,
                budget,
                loaded,
            } => {
                if !*loaded {
                    if ui.button(language.text("重新加载目标")).clicked() {
                        choice = Some(ActionDialogChoice::Submit(A::GoalGet));
                    }
                } else {
                    action_dialog_field(
                        ui,
                        language.text("目标"),
                        TextEdit::multiline(objective).desired_rows(3),
                    );
                    ui.add_space(3.);
                    action_dialog_field(
                        ui,
                        language.text("Token 预算"),
                        TextEdit::singleline(budget).hint_text(language.text("可选，留空不设预算")),
                    );
                    let valid_budget = budget.trim().is_empty()
                        || budget.trim().parse::<u64>().is_ok_and(|n| n > 0);
                    if !valid_budget {
                        ui.colored_label(palette.warn, language.text("请输入大于零的 Token 预算"));
                    }
                }
            }
            ActionBody::Review {
                branch_mode,
                branch,
            } => {
                ui.radio_value(branch_mode, false, language.text("未提交改动"));
                ui.radio_value(branch_mode, true, language.text("指定分支"));
                if *branch_mode {
                    action_dialog_field(
                        ui,
                        language.text("分支名称"),
                        TextEdit::singleline(branch),
                    );
                }
                ui.label(
                    RichText::new(language.text("返回输入框确认发送"))
                        .small()
                        .color(palette.muted),
                );
            }
            ActionBody::Rewind { selected, preview } => {
                ui.label(language.text("仅回退文件，不回退对话"));
                ui.add_space(6.);
                let mut choices = 0;
                for (index, message) in self
                    .view
                    .transcript
                    .messages
                    .iter()
                    .filter(|message| message.role == Role::User)
                    .enumerate()
                {
                    let Some(id) = message
                        .turn_id
                        .as_ref()
                        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
                    else {
                        continue;
                    };
                    choices += 1;
                    let summary = format!(
                        "{}. {}",
                        index + 1,
                        engine::short(
                            &message
                                .text
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" "),
                            90
                        )
                    );
                    if ui
                        .add(
                            Button::new(summary)
                                .selected(selected.as_ref() == Some(id))
                                .wrap(),
                        )
                        .clicked()
                    {
                        if selected.as_ref() != Some(id) {
                            *selected = Some(id.clone());
                            *preview = None;
                        }
                    }
                }
                if choices == 0 {
                    ui.label(language.text("暂无可回退的用户消息"));
                }
                if let Some(id) = selected {
                    if ui.button(language.text("预览文件回退")).clicked() {
                        *preview = None;
                        choice = Some(ActionDialogChoice::Submit(A::CheckpointPreview {
                            message_id: id.clone(),
                        }));
                    }
                    if let Some((target, value)) =
                        preview.as_ref().filter(|(target, _)| target == id)
                    {
                        render_rewind_preview(ui, value);
                        if ui.button(language.text("确认文件回退")).clicked() {
                            choice = Some(ActionDialogChoice::Submit(A::CheckpointRewind {
                                message_id: target.clone(),
                            }));
                        }
                    }
                }
            }
            ActionBody::Context => {
                render_context_details(ui, self.view.latest_context());
                if !busy && dialog.session.provider != Provider::Antigravity {
                    ui.horizontal_wrapped(|ui| {
                        if dialog.session.provider == Provider::Claude
                            && ui.button(language.text("刷新上下文")).clicked()
                        {
                            choice = Some(ActionDialogChoice::Submit(A::Context));
                        }
                        if ui.button(language.text("压缩上下文")).clicked() {
                            choice = Some(ActionDialogChoice::Command("/compact".into()));
                        }
                    });
                    ui.label(
                        RichText::new(language.text("返回输入框确认发送"))
                            .small()
                            .color(palette.muted),
                    );
                }
            }
            ActionBody::TurnSettings(startup) => {
                let cwd = self
                    .remote
                    .is_none()
                    .then_some(dialog.session.cwd.as_path());
                startup_settings(ui, startup, dialog.session.provider, false, cwd);
            }
            ActionBody::Extensions { result, full } => {
                if let Some(value) = result {
                    render_extensions(ui, value, *full);
                }
                if ui.button(language.text("刷新")).clicked() {
                    choice = Some(ActionDialogChoice::Submit(if *full {
                        A::Extensions
                    } else {
                        A::McpStatus
                    }));
                }
                if dialog.session.provider == Provider::Codex
                    && ui.button(language.text("重新加载 MCP")).clicked()
                {
                    choice = Some(ActionDialogChoice::Submit(A::McpReconnect));
                }
            }
            ActionBody::Confirm {
                action: confirmed, ..
            } => {
                ui.label(language.text(match confirmed {
                    A::Archive => "归档后会话仍可通过原生搜索恢复。",
                    A::Fork => "创建独立的原生会话分支，原会话保持不变。",
                    _ => "恢复后会话将重新出现在历史列表。",
                }));
            }
        });
        if busy
            && !dialog.pending
            && (!is_context || dialog.session.provider != Provider::Antigravity)
        {
            ui.label(
                RichText::new(language.text("运行或操作结束后可用"))
                    .small()
                    .color(palette.muted),
            );
        }
        if let Some(status) = dialog.status {
            ui.label(RichText::new(language.text(status)).color(palette.muted));
        }
        if let Some(error) = &dialog.error {
            egui::Frame::new()
                .fill(palette.danger_surface)
                .corner_radius(9)
                .inner_margin(Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(language.text(error))
                            .size(13.)
                            .color(palette.danger),
                    );
                });
        }
        choice
    }

}
