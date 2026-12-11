use super::*;
use crate::{
    service::task_share::{sanitize_share_title, valid_title},
    web::task_share::ShareAction,
};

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
                .scroll_source(SCROLL_SOURCE)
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
    RenameConversation { id: String, name: String },
    DeleteConversation { id: String },
    CreateProject,
    SaveProject { id: String, name: String, roots: Vec<PathBuf> },
    AskDeleteProject { id: String, name: String, conversation_count: usize },
    DeleteProject { id: String },
    Command(String),
    SaveTurnSettings(StartupDraft),
    SaveDraftDirectory(PathBuf),
    TaskShare {
        id: String,
        action: Option<ShareAction>,
    },
    Close,
}

pub(super) fn action_dialog_header(ui: &mut Ui, dialog: &ActionDialog) -> bool {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    let title_size = 20.;
    let text_height = ui.fonts_mut(|fonts| fonts.row_height(&FontId::proportional(title_size)));
    let icon = match &dialog.body {
        ActionBody::CreateProject(_) => Icon::Folder,
        ActionBody::RenameConversation { .. } | ActionBody::EditProject { .. } => Icon::Pencil,
        ActionBody::DeleteConversation { .. } | ActionBody::DeleteProject { .. } => Icon::Close,
        ActionBody::Context => Icon::Usage,
        ActionBody::TaskShare { .. } => Icon::Devices,
        ActionBody::TurnSettings(_) => Icon::Sliders,
        ActionBody::DraftDirectory(_) => Icon::Folder,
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
                        ui.add(
                            Label::new(
                                RichText::new(language.text(dialog.body.title()))
                                    .size(title_size)
                                    .strong(),
                            )
                            .truncate(),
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
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    let confirmation = matches!(&dialog.body, ActionBody::DeleteConversation { .. });
    egui::Frame::new()
        .fill(if confirmation { Color32::TRANSPARENT } else { palette.canvas })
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
                let mut remove_project = None;
                match &dialog.body {
                    ActionBody::RenameConversation {
                        conversation_id,
                        name,
                    } => {
                        dismiss = "取消";
                        let valid = !name.trim().is_empty()
                            && name.len() <= 512
                            && !name.chars().any(char::is_control);
                        if action_dialog_primary(ui, language.text("保存"), !busy && valid) {
                            choice = Some(ActionDialogChoice::RenameConversation {
                                id: conversation_id.clone(),
                                name: name.trim().into(),
                            });
                        }
                    }
                    ActionBody::DeleteConversation {
                        conversation_id, ..
                    } => {
                        dismiss = "取消";
                        if ui
                            .add_enabled(
                                !busy,
                                Button::new(RichText::new(language.text("确认删除")).color(palette.danger))
                                    .min_size(vec2(80., 36.))
                                    .corner_radius(10),
                            )
                            .clicked()
                        {
                            choice = Some(ActionDialogChoice::DeleteConversation {
                                id: conversation_id.clone(),
                            });
                        }
                    }
                    ActionBody::CreateProject(draft) => {
                        dismiss = "取消";
                        if action_dialog_primary(
                            ui,
                            language.text("创建项目"),
                            !busy && draft.has_valid_name(),
                        ) {
                            choice = Some(ActionDialogChoice::CreateProject);
                        }
                    }
                    ActionBody::EditProject {
                        project_id,
                        draft,
                        conversation_count,
                    } => {
                        dismiss = "取消";
                        if action_dialog_primary(
                            ui,
                            language.text("保存"),
                            !busy && draft.has_valid_name(),
                        ) {
                            choice = Some(ActionDialogChoice::SaveProject {
                                id: project_id.clone(),
                                name: draft.name.trim().into(),
                                roots: draft.roots.clone(),
                            });
                        }
                        remove_project =
                            Some((project_id.clone(), draft.name.clone(), *conversation_count));
                    }
                    ActionBody::DeleteProject { project_id, .. } => {
                        dismiss = "取消";
                        if action_dialog_primary(ui, language.text("确认移除"), !busy) {
                            choice = Some(ActionDialogChoice::DeleteProject {
                                id: project_id.clone(),
                            });
                        }
                    }
                    ActionBody::TurnSettings(startup) => {
                        dismiss = "取消";
                        if action_dialog_primary(ui, language.text("保存"), !busy) {
                            choice = Some(ActionDialogChoice::SaveTurnSettings(startup.clone()));
                        }
                    }
                    ActionBody::DraftDirectory(path) => {
                        dismiss = "取消";
                        if action_dialog_primary(ui, language.text("保存"), !busy) {
                            choice = Some(ActionDialogChoice::SaveDraftDirectory(PathBuf::from(path.trim())));
                        }
                    }
                    ActionBody::TaskShare {
                        conversation_id,
                        settings,
                        title,
                        content,
                    } => {
                        let (label, enabled, action) = match settings {
                            Some(settings) if settings.active.is_some() => {
                                ("关闭分享", !busy, Some(ShareAction::Disable))
                            }
                            Some(settings) if settings.relay_configured => (
                                "开启分享",
                                !busy && valid_title(title),
                                Some(ShareAction::Enable {
                                    title: title.clone(),
                                    content: *content,
                                }),
                            ),
                            Some(_) => ("刷新", !busy, None),
                            None => ("重试", !busy, None),
                        };
                        if action_dialog_primary(ui, language.text(label), enabled) {
                            choice = Some(ActionDialogChoice::TaskShare {
                                id: conversation_id.clone(),
                                action,
                            });
                        }
                    }
                    ActionBody::Context => {}
                }
                let dismiss = if dialog.pending { "关闭" } else { dismiss };
                let dismiss_button = ui.add_enabled(
                    action_dialog_can_close(dialog, busy),
                    Button::new(language.text(dismiss))
                        .min_size(vec2(72., 36.))
                        .corner_radius(10),
                );
                if dismiss_button.clicked() {
                    return Some(ActionDialogChoice::Close);
                }
                if dialog.pending {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Spinner::new().size(14.).color(palette.accent));
                        ui.label(RichText::new(language.text("正在处理…")).color(palette.muted));
                    });
                } else if let Some((id, name, conversation_count)) = remove_project {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let button = solid(ui, palette.danger.gamma_multiply(0.18), palette.danger.gamma_multiply(0.28), |ui| {
                            ui.add_enabled(
                                !busy,
                                Button::new(
                                    RichText::new(language.text("移除本地项目")).strong().color(palette.danger),
                                )
                                .min_size(vec2(80., 36.))
                                .corner_radius(10),
                            )
                        });
                        if button.clicked() {
                            choice = Some(ActionDialogChoice::AskDeleteProject { id, name, conversation_count });
                        }
                    });
                }
                choice
            })
            .inner
        })
        .inner
}

fn action_dialog_can_close(dialog: &ActionDialog, busy: bool) -> bool {
    !dialog.body.is_picking_project_folder()
        && (!busy
            || !matches!(
                &dialog.body,
                ActionBody::CreateProject(_) | ActionBody::DeleteConversation { .. }
            ))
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
                .hint_text(input::hint_text(language.text("每行一个绝对路径"))),
        );
    }
}

pub(super) fn startup_settings(
    ui: &mut Ui,
    draft: &mut StartupDraft,
    provider: Provider,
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
            references: Vec::new(),
            startup: self.view.startup.clone(),
            withdrawn: false,
            provider: None,
            selection: None,
        });
        self.restore_composer_focus = true;
    }

    pub(super) fn session_action_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(id) = self.view.id.clone() else {
            return;
        };
        if action_menu_row(ui, "上下文用量") {
            self.open_action(ActionBody::Context);
            ui.close();
            return;
        }
        if action_menu_row(ui, "任务分享") {
            let title = self
                .view
                .session
                .as_ref()
                .map(|conv| conv.title.as_str())
                .filter(|title| !title.trim().is_empty())
                .or(self.view.title.as_deref())
                .map(sanitize_share_title)
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| self.language.text("未命名会话").to_owned());
            self.open_action(ActionBody::TaskShare {
                conversation_id: id.clone(),
                settings: None,
                title,
                content: Default::default(),
            });
            self.request_task_share(ctx, id, None);
            ui.close();
            return;
        }
        let Some(conv) = self.view.session.clone() else {
            return;
        };
        let ready = !self.view.busy() && !self.native_pending();
        if ui
            .add_enabled_ui(ready, |ui| action_menu_row(ui, "本轮设置"))
            .inner
        {
            self.open_action(ActionBody::TurnSettings(self.view.startup.clone()));
            ui.close();
            return;
        }
        ui.separator();
        ui.add_enabled_ui(ready, |ui| {
            if action_menu_row(ui, "重命名") {
                self.open_action(ActionBody::RenameConversation {
                    conversation_id: conv.id.clone(),
                    name: conv.title.clone(),
                });
                ui.close();
            }
            let saved = self.conversations.iter().find(|row| row.id == conv.id).map_or(conv.pinned, |row| row.pinned);
            let pinned = self.sidebar_pinned(SidebarPin::Conversation, &conv.id, saved);
            let pin_label = if pinned { "取消置顶" } else { "置顶会话" };
            if action_menu_row(ui, pin_label) {
                self.set_sidebar_pin(ctx, SidebarPin::Conversation, conv.id.clone(), !pinned);
                ui.close();
            }
            let arch_label = if conv.archived { "恢复归档" } else { "归档" };
            if action_menu_row(ui, arch_label) {
                self.submit_conversation_patch(
                    ctx,
                    conv.id.clone(),
                    ConversationPatch {
                        archived: Some(!conv.archived),
                        ..Default::default()
                    },
                );
                ui.close();
            }
            ui.separator();
            if action_menu_row(ui, "删除会话") {
                self.open_action(ActionBody::DeleteConversation {
                    conversation_id: conv.id.clone(),
                    title: conv.title.clone(),
                });
                ui.close();
            }
        });
    }

    fn request_task_share(&mut self, ctx: &egui::Context, id: String, action: Option<ShareAction>) {
        let Some(dialog) = &mut self.action_dialog else {
            return;
        };
        dialog.pending = true;
        dialog.error = None;
        let serial = dialog.id;
        let local = self.gateway.task_share_request();
        self.background(ctx, move |workspace| {
            let result = match workspace {
                Workspace::Local(_) => local(&id, action),
                Workspace::Remote(remote) => remote.task_share_request(&id, action),
            };
            Update::TaskShareUpdated(serial, result)
        });
    }

    pub(super) fn paint_action_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.action_dialog.take() else {
            return;
        };
        if let ActionBody::CreateProject(draft) | ActionBody::EditProject { draft, .. } =
            &mut dialog.body
        {
            poll_picked_folder(&mut draft.roots, &mut draft.picking);
        }
        let palette = Palette::from_context(ctx);
        let busy = dialog.pending || self.action_pending || dialog.body.is_picking_project_folder();
        let can_close = action_dialog_can_close(&dialog, busy);
        let screen = ctx.content_rect();
        let confirmation = matches!(&dialog.body, ActionBody::DeleteConversation { .. });
        let width: f32 = if confirmation { 350. } else { 436. };
        let id = egui::Id::new(("naro action", dialog.id));
        let modal = egui::Modal::new(id)
            .frame(popup(palette, Margin::same(0)).corner_radius(18))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                ui.set_width(width.min((screen.width() - 32.).max(1.)));
                ui.spacing_mut().item_spacing.y = 0.;
                let close = if confirmation {
                    egui::Frame::new()
                        .inner_margin(Margin { left: ACTION_DIALOG_INSET, top: 17, bottom: 8, ..Margin::ZERO })
                        .show(ui, |ui| ui.heading(self.language.text("删除会话")));
                    false
                } else {
                    action_dialog_header(ui, &dialog)
                };
                let choice = egui::ScrollArea::vertical()
                    .scroll_source(SCROLL_SOURCE)
                    .id_salt("action body")
                    .auto_shrink([false, true])
                    .max_height((screen.height() - 176.).max(48.))
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin {
                                left: ACTION_DIALOG_INSET,
                                right: ACTION_DIALOG_INSET,
                                top: 7,
                                bottom: if confirmation { 5 } else { 21 },
                            })
                            .show(ui, |ui| self.action_dialog_body(ui, &mut dialog, busy))
                            .inner
                    })
                    .inner;
                let footer = action_dialog_footer(ui, &dialog, busy);
                if close && can_close {
                    Some(ActionDialogChoice::Close)
                } else {
                    footer.or(choice)
                }
            });

        if modal.should_close() && can_close {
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
            Some(ActionDialogChoice::SaveDraftDirectory(path)) => {
                if dialog.epoch == self.epoch && self.view.is_new() {
                    self.set_draft_directory(path);
                }
                self.restore_composer_focus = true;
            }
            Some(ActionDialogChoice::TaskShare { id, action }) => {
                self.action_dialog = Some(dialog);
                self.request_task_share(ctx, id, action);
            }
            Some(ActionDialogChoice::RenameConversation { id, name }) => {
                self.action_dialog = Some(dialog);
                self.submit_conversation_patch(
                    ctx,
                    id,
                    ConversationPatch {
                        title: Some(name),
                        ..Default::default()
                    },
                );
            }
            Some(ActionDialogChoice::DeleteConversation { id }) => {
                self.action_dialog = Some(dialog);
                self.submit_delete_conversation(ctx, id);
            }
            Some(ActionDialogChoice::CreateProject) => {
                let ActionBody::CreateProject(draft) = &dialog.body else {
                    return;
                };
                let name = draft.name.trim().to_owned();
                let roots = draft.roots.clone();
                self.action_dialog = Some(dialog);
                self.submit_create_project(ctx, name, roots);
            }
            Some(ActionDialogChoice::SaveProject { id, name, roots }) => {
                self.action_dialog = Some(dialog);
                self.submit_project_patch(
                    ctx,
                    id,
                    ProjectPatch {
                        name: Some(name),
                        roots: Some(roots),
                        ..Default::default()
                    },
                );
            }
            Some(ActionDialogChoice::AskDeleteProject { id, name, conversation_count }) => {
                dialog.body = ActionBody::DeleteProject {
                    project_id: id,
                    name,
                    conversation_count,
                };
                self.action_dialog = Some(dialog);
            }
            Some(ActionDialogChoice::DeleteProject { id }) => {
                self.action_dialog = Some(dialog);
                self.submit_delete_project(ctx, id);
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
        let language = self.language;
        let palette = Palette::of(ui);
        let is_context = matches!(&dialog.body, ActionBody::Context);
        let creating = matches!(&dialog.body, ActionBody::CreateProject(_));
        let mut choice = None;
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.;
        ui.add_enabled_ui(!busy || is_context, |ui| match &mut dialog.body {
            ActionBody::RenameConversation { name, .. } => {
                let edit =
                    action_dialog_field(ui, language.text("会话名称"), TextEdit::singleline(name));
                if !ui.memory(|memory| memory.areas().visible_last_frame(&ui.layer_id())) && !busy {
                    edit.request_focus();
                }
            }
            ActionBody::DeleteConversation { title, .. } => {
                let title = if title.is_empty() { language.text("未命名会话") } else { title.as_str() };
                ui.label(language.format("「{title}」将从 Naro 中删除。", &[("title", title)]));
            }
            ActionBody::CreateProject(draft) | ActionBody::EditProject { draft, .. } => {
                let edit = action_dialog_field(
                    ui,
                    language.text("项目名称"),
                    TextEdit::singleline(&mut draft.name).char_limit(120),
                );
                if !ui.memory(|memory| memory.areas().visible_last_frame(&ui.layer_id())) && !busy {
                    edit.request_focus();
                }
                if creating
                    && !busy
                    && draft.has_valid_name()
                    && edit.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter))
                {
                    choice = Some(ActionDialogChoice::CreateProject);
                }
                ui.add_space(4.);
                ui.label(RichText::new(language.text("源文件夹（可选）")).size(13.).color(palette.muted));
                project_roots_editor(
                    ui,
                    palette,
                    language,
                    &mut draft.roots,
                    &mut draft.path_input,
                    &mut draft.picking,
                    self.remote.is_some(),
                );
            }
            ActionBody::DeleteProject {
                name,
                conversation_count,
                ..
            } => {
                ui.label(
                    RichText::new(format!("确定从 Naro 移除项目「{name}」？"))
                        .strong()
                        .color(palette.ink),
                );
                ui.label(
                    RichText::new(format!(
                        "这会一并移除该项目在 Naro 中的 {conversation_count} 条会话记录，不会删除磁盘上的任何代码文件。"
                    ))
                    .small()
                    .color(palette.muted),
                );
            }
            ActionBody::Context => {
                render_context_details(ui, self.view.latest_context());
                if !self.view.busy() {
                    if ui.button(language.text("压缩上下文")).clicked() {
                        choice = Some(ActionDialogChoice::Command("/compact".into()));
                    }
                    ui.label(
                        RichText::new(language.text("返回输入框确认发送"))
                            .small()
                            .color(palette.muted),
                    );
                }
            }
            ActionBody::TaskShare { conversation_id, settings, title, content } => {
                if let Some(settings) = settings {
                    if let Some(active) = &settings.active {
                        ui.strong(language.text("分享已开启"));
                        ui.label(&active.title);
                        let options = [
                            (active.content.user, "我的消息"), (active.content.assistant, "智能体回复"),
                            (active.content.routing, "路由记录"),
                        ];
                        let visible = std::iter::once(language.text("任务进度"))
                            .chain(options.into_iter().filter(|(on, _)| *on).map(|(_, label)| language.text(label)))
                            .collect::<Vec<_>>().join(" · ");
                        ui.label(visible);
                        if let Some(url) = &active.url {
                            let mut text = url.as_str();
                            action_dialog_field(ui, language.text("分享链接"), TextEdit::singleline(&mut text));
                            if ui.button(language.text("复制链接")).clicked() {
                                ui.ctx().copy_text(url.clone());
                                dialog.status = Some("已复制");
                            }
                        } else if settings.relay_configured {
                            ui.label(language.text("无法在中继更新分享，请确认中继已更新且连接正常。"));
                            if ui.button(language.text("重试")).clicked() {
                                choice = Some(ActionDialogChoice::TaskShare { id: conversation_id.clone(), action: None });
                            }
                        } else {
                            ui.label(language.text("请先在目标电脑启用 Naro 远程连接。"));
                        }
                        ui.label(language.text("关闭后旧链接失效；如需调整内容，请关闭后重新开启。"));
                    } else if settings.relay_configured {
                        action_dialog_field(ui, language.text("公开标题"), TextEdit::singleline(title).char_limit(80));
                        ui.label(language.text("链接持有者无需登录。任务进度始终可见，勾选的内容会持续更新，包括后续消息。"));
                        ui.checkbox(&mut content.user, language.text("我的消息"));
                        ui.checkbox(&mut content.assistant, language.text("智能体回复"));
                        ui.checkbox(&mut content.routing, language.text("路由记录"));
                        ui.label(language.text("路由记录可能包含任务描述。附件不公开，链接不可点击。"));
                    } else {
                        ui.label(language.text("请先在目标电脑启用 Naro 远程连接。"));
                    }
                }
            }
            ActionBody::DraftDirectory(path) => {
                let edit = action_dialog_field(
                    ui,
                    language.text("目标电脑的工作目录"),
                    TextEdit::singleline(path),
                );
                if !ui.memory(|memory| memory.areas().visible_last_frame(&ui.layer_id())) {
                    edit.request_focus();
                }
            }
            ActionBody::TurnSettings(startup) => {
                let cwd = self
                    .remote
                    .is_none()
                    .then(|| {
                        self.view
                            .session
                            .as_ref()
                            .map(|s| s.cwd.as_path())
                            .unwrap_or(self.folder.as_path())
                    });
                startup_settings(ui, startup, self.view.target_provider, cwd);
            }
        });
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

    pub(super) fn paint_cli_import_dialog(&mut self, ctx: &egui::Context) {
        if self.cli_import.is_none() || self.remote.is_some() {
            return;
        }
        let palette = Palette::from_context(ctx);
        let language = self.language;
        let screen = ctx.content_rect();
        let mut close = false;
        let mut switch_provider: Option<Provider> = None;
        let mut rescan_provider: Option<Provider> = None;
        let mut do_import = false;

        let available_engines = self.available_engines();
        let modal = egui::Modal::new(egui::Id::new("cli import dialog"))
            .frame(popup(palette, Margin::same(18)).corner_radius(18))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                ui.set_width((screen.width() - 64.).clamp(360., 680.));
                let Some(state) = &mut self.cli_import else {
                    return;
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(language.text("从本机 CLI 导入会话"))
                            .size(18.)
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Icon::Close
                            .button(ui, language.text("关闭"), palette.muted)
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                ui.label(
                    RichText::new(language.text(
                        "按需扫描本机 CLI 的历史会话并导入 Naro。导入后由 Naro 独立维护，后续继续聊天会自动衔接原上下文。",
                    ))
                    .small()
                    .color(palette.muted),
                );
                ui.add_space(10.);

                ui.horizontal(|ui| {
                    if available_engines.is_empty() {
                        ui.label(
                            RichText::new(language.text("未检测到可用 CLI，请在设置中配置 CLI 路径。"))
                                .color(palette.muted)
                                .size(12.5),
                        );
                    } else {
                        ui.label(
                            RichText::new(language.text("引擎"))
                                .color(palette.muted)
                                .size(12.5),
                        );
                        ui.add_enabled_ui(!state.importing, |ui| {
                            provider_combo(
                                ui,
                                Some(state.provider),
                                egui::ComboBox::from_id_salt("cli-import-engine-picker")
                                    .width(200.)
                                    .height(220.)
                                    .selected_text(state.provider.label()),
                                |ui| {
                                    for &provider in &available_engines {
                                        let active = state.provider == provider;
                                        let item = Button::selectable(
                                            active,
                                            (provider_logo(ui, provider), provider.label()),
                                        )
                                        .min_size(vec2(ui.available_width(), 28.));
                                        if ui.add(item).clicked() && !active {
                                            switch_provider = Some(provider);
                                        }
                                    }
                                },
                            );
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !available_engines.is_empty() && !state.scanning && !state.importing,
                                Button::new(language.text("重新扫描")),
                            )
                            .clicked()
                        {
                            rescan_provider = Some(state.provider);
                        }
                    });
                });

                ui.add_space(8.);
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut state.filter)
                            .hint_text(input::hint_text(language.text("按标题或目录筛选")))
                            .desired_width((ui.available_width() - 160.).max(140.)),
                    );
                    let importable_ids: Vec<String> = state
                        .candidates
                        .iter()
                        .filter(|c| !c.already_imported)
                        .map(|c| c.native_session_id.clone())
                        .collect();
                    if ui
                        .add_enabled(
                            !state.scanning && !state.importing && !importable_ids.is_empty(),
                            Button::new(language.text("全选未导入")),
                        )
                        .clicked()
                    {
                        for id in importable_ids {
                            state.selected.insert(id);
                        }
                    }
                    if ui
                        .add_enabled(
                            !state.importing && !state.selected.is_empty(),
                            Button::new(language.text("清空")),
                        )
                        .clicked()
                    {
                        state.selected.clear();
                    }
                });

                ui.add_space(8.);
                if let Some(warning) = &state.warning {
                    ui.label(RichText::new(warning).small().color(palette.warn));
                }
                if let Some(error) = &state.error {
                    ui.label(RichText::new(error).small().color(palette.danger));
                }
                if let Some(report) = &state.report {
                    let msg = if report.errors.is_empty() {
                        format!(
                            "已导入 {} 条会话（跳过 {} 条已存在）",
                            report.imported.len(),
                            report.skipped
                        )
                    } else {
                        format!(
                            "已导入 {} 条，失败 {} 条：{}",
                            report.imported.len(),
                            report.errors.len(),
                            report.errors.join("；")
                        )
                    };
                    ui.label(RichText::new(msg).small().color(palette.accent));
                }

                ui.separator();
                let filter = state.filter.trim().to_lowercase();
                egui::ScrollArea::vertical()
                    .scroll_source(SCROLL_SOURCE)
                    .id_salt("cli import list")
                    .max_height((screen.height() - 310.).clamp(160., 420.))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if state.scanning {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(15.).color(palette.accent));
                                ui.label(
                                    RichText::new(format!(
                                        "正在扫描 {} 本机会话…",
                                        state.provider.label()
                                    ))
                                    .color(palette.muted),
                                );
                            });
                            return;
                        }
                        let mut shown = 0usize;
                        for cand in &state.candidates {
                            if !filter.is_empty()
                                && !cand.title.to_lowercase().contains(&filter)
                                && !cand
                                    .cwd
                                    .to_string_lossy()
                                    .to_lowercase()
                                    .contains(&filter)
                            {
                                continue;
                            }
                            shown += 1;
                            let mut checked = state.selected.contains(&cand.native_session_id);
                            egui::Frame::new()
                                .fill(if checked {
                                    palette.tint
                                } else {
                                    palette.canvas
                                })
                                .corner_radius(8)
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if cand.already_imported {
                                            ui.label(
                                                RichText::new(language.text("已导入"))
                                                    .small()
                                                    .color(palette.muted),
                                            );
                                        } else if ui
                                            .add_enabled(
                                                !state.importing,
                                                egui::Checkbox::new(&mut checked, ""),
                                            )
                                            .changed()
                                        {
                                            if checked {
                                                state
                                                    .selected
                                                    .insert(cand.native_session_id.clone());
                                            } else {
                                                state.selected.remove(&cand.native_session_id);
                                            }
                                        }
                                        ui.vertical(|ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(&cand.title)
                                                        .size(13.)
                                                        .strong()
                                                        .color(if cand.already_imported {
                                                            palette.muted
                                                        } else {
                                                            palette.ink
                                                        }),
                                                )
                                                .truncate(),
                                            );
                                            let path_str = cand.cwd.display().to_string();
                                            ui.add(
                                                Label::new(
                                                    RichText::new(&path_str)
                                                        .small()
                                                        .color(palette.muted),
                                                )
                                                .truncate(),
                                            );
                                        });
                                    });
                                });
                            ui.add_space(4.);
                        }
                        if shown == 0 {
                            ui.label(
                                RichText::new(language.text("没有找到可导入的本机 CLI 会话"))
                                    .color(palette.muted),
                            );
                        }
                    });

                ui.add_space(10.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let count = state.selected.len();
                    let label = if state.importing {
                        "正在导入…".to_owned()
                    } else if count > 0 {
                        format!("导入已选 ({count})")
                    } else {
                        "导入已选".to_owned()
                    };
                    if action_dialog_primary(
                        ui,
                        &label,
                        count > 0 && !state.importing && !state.scanning,
                    ) {
                        do_import = true;
                    }
                    if ui
                        .add(
                            Button::new(language.text("关闭"))
                                .min_size(vec2(72., 36.))
                                .corner_radius(10),
                        )
                        .clicked()
                    {
                        close = true;
                    }
                });
            });

        if close || modal.should_close() {
            self.cli_import = None;
            return;
        }
        if let Some(provider) = switch_provider {
            self.scan_cli_import(ctx, provider);
        } else if let Some(provider) = rescan_provider {
            self.scan_cli_import(ctx, provider);
        } else if do_import {
            self.run_cli_import(ctx);
        }
    }
}


const PROJECT_MAX_ROOTS: usize = 16;

fn poll_picked_folder(
    roots: &mut Vec<PathBuf>,
    picking: &mut Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
) {
    let Some(rx) = picking else {
        return;
    };
    match rx.try_recv() {
        Ok(Some(path)) => {
            *picking = None;
            if !roots.contains(&path) && roots.len() < PROJECT_MAX_ROOTS {
                roots.push(path);
            }
        }
        Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            *picking = None;
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => {}
    }
}

/// Editable folder list for a project; the first entry is the primary folder.
fn project_roots_editor(
    ui: &mut Ui,
    palette: Palette,
    language: Language,
    roots: &mut Vec<PathBuf>,
    input: &mut String,
    picking: &mut Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    remote: bool,
) {
    const ROW: f32 = 42.;
    let mut remove = None;
    let mut promote = None;
    egui::Frame::new()
        .fill(palette.canvas)
        .stroke(egui::Stroke::new(1., palette.line))
        .corner_radius(12)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8., 0.);
            ui.set_width(ui.available_width());
            if roots.is_empty() && !remote {
                ui.vertical_centered(|ui| {
                    ui.add_space(21.);
                    let button = Button::new((
                        Icon::Plus.atom(),
                        language.text("添加文件夹"),
                    ))
                    .min_size(vec2(0., 30.))
                    .corner_radius(9)
                    .atom_ui(ui);
                    Icon::Plus.paint_in(ui, &button, palette.muted);
                    if button.response.clicked() {
                        *picking = start_pick_folder(ui.ctx(), None, language.text("添加文件夹"));
                    }
                    ui.add_space(21.);
                });
                return;
            }
            for (index, path) in roots.iter().enumerate() {
                if index > 0 {
                    let y = ui.cursor().top();
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        y,
                        egui::Stroke::new(1., palette.line),
                    );
                }
                let name = path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| path.display().to_string());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ROW),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.add_space(8.);
                        if Icon::Close
                            .button(ui, language.text("移除文件夹"), palette.muted)
                            .clicked()
                        {
                            remove = Some(index);
                        }
                        if index == 0 {
                            let galley = ui.painter().layout_no_wrap(
                                language.text("主要").to_owned(),
                                FontId::proportional(12.),
                                palette.accent,
                            );
                            let (rect, _) = ui.allocate_exact_size(
                                vec2(galley.size().x + 16., 22.),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(rect, 11, palette.tint);
                            ui.painter().galley(
                                rect.center() - galley.size() / 2.,
                                galley,
                                palette.accent,
                            );
                        } else if ui
                            .add(
                                Button::new(
                                    RichText::new(language.text("设为主要"))
                                        .size(13.)
                                        .color(palette.muted),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            promote = Some(index);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add_space(12.);
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(18., 18.), egui::Sense::hover());
                            Icon::Folder.paint(ui.painter(), rect.center(), palette.muted);
                            ui.add(
                                Label::new(RichText::new(name).color(palette.ink)).truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                        });
                    },
                );
            }
            let y = ui.cursor().top();
            if !roots.is_empty() {
                ui.painter()
                    .hline(ui.max_rect().x_range(), y, egui::Stroke::new(1., palette.line));
            }
            let can_add = roots.len() < PROJECT_MAX_ROOTS;
            if remote {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ROW),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.add_space(8.);
                        let path = PathBuf::from(input.trim());
                        let valid = can_add && path.is_absolute() && !roots.contains(&path);
                        if ui
                            .add_enabled(valid, Button::new(language.text("添加文件夹")))
                            .clicked()
                        {
                            roots.push(path);
                            input.clear();
                        }
                        ui.add(
                            TextEdit::singleline(input)
                                .hint_text(input::hint_text(language.text("目标电脑上的文件夹绝对路径")))
                                .desired_width(f32::INFINITY),
                        );
                    },
                );
            } else {
                let (rect, response) = ui.allocate_exact_size(
                    vec2(ui.available_width(), ROW),
                    if can_add { egui::Sense::click() } else { egui::Sense::hover() },
                );
                if can_add && response.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        egui::CornerRadius { sw: 12, se: 12, ..Default::default() },
                        palette.soft,
                    );
                }
                Icon::Plus.paint(
                    ui.painter(),
                    egui::pos2(rect.left() + 21., rect.center().y),
                    palette.muted,
                );
                ui.painter().text(
                    egui::pos2(rect.left() + 40., rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    language.text("添加文件夹"),
                    FontId::proportional(14.),
                    if can_add { palette.ink } else { palette.muted },
                );
                if can_add && picking.is_none() && response.clicked() {
                    *picking = start_pick_folder(
                        ui.ctx(),
                        roots.first().map(PathBuf::as_path),
                        language.text("添加文件夹"),
                    );
                }
            }
        });
    if let Some(index) = promote {
        let path = roots.remove(index);
        roots.insert(0, path);
    }
    if let Some(index) = remove {
        roots.remove(index);
    }
}

fn start_pick_folder(
    ctx: &egui::Context,
    directory: Option<&Path>,
    title: &str,
) -> Option<std::sync::mpsc::Receiver<Option<PathBuf>>> {
    #[cfg(target_os = "macos")]
    {
        crate::desktop::macos::pick_folder(ctx, directory, title)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let title = title.to_owned();
        let directory = directory.filter(|dir| dir.is_dir()).map(Path::to_path_buf);
        std::thread::Builder::new()
            .name("naro-folder-picker".into())
            .spawn(move || {
                let mut picker = rfd::FileDialog::new().set_title(&title);
                if let Some(dir) = directory {
                    picker = picker.set_directory(dir);
                }
                let _ = tx.send(picker.pick_folder());
                ctx.request_repaint();
            })
            .ok()?;
        Some(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_project_button_accepts_name_without_folders() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::English.apply(&ctx);
        let draw = |name: &str, busy, events| {
            let dialog = ActionDialog {
                id: 1,
                epoch: 0,
                body: ActionBody::CreateProject(ProjectDraft {
                    name: name.to_owned(),
                    ..Default::default()
                }),
                pending: busy,
                error: None,
                status: None,
            };
            let mut choice = None;
            let frame = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        choice = action_dialog_footer(ui, &dialog, busy);
                    });
                },
            );
            let button = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Create project" => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap();
            (choice, button)
        };
        for (name, busy, expected) in [
            ("  ", false, false),
            ("Ideas", false, true),
            ("Ideas", true, false),
        ] {
            let (_, button) = draw(name, busy, Vec::new());
            let mut click = vec![egui::Event::PointerMoved(button)];
            click.extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos: button,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            let (choice, _) = draw(name, busy, click);
            assert_eq!(matches!(choice, Some(ActionDialogChoice::CreateProject)), expected);
        }
    }

    #[test]
    fn poll_picked_folder_appends_unique_paths_and_clears_on_cancel() {
        let mut roots = vec![PathBuf::from("/work/naro-link")];
        let (tx, rx) = std::sync::mpsc::channel();
        let mut picking = Some(rx);

        poll_picked_folder(&mut roots, &mut picking);
        assert!(picking.is_some());

        tx.send(Some(PathBuf::from("/work/server-ops"))).unwrap();
        poll_picked_folder(&mut roots, &mut picking);
        assert!(picking.is_none());
        assert_eq!(
            roots,
            vec![
                PathBuf::from("/work/naro-link"),
                PathBuf::from("/work/server-ops"),
            ]
        );

        let (tx, rx) = std::sync::mpsc::channel();
        picking = Some(rx);
        tx.send(Some(PathBuf::from("/work/server-ops"))).unwrap();
        poll_picked_folder(&mut roots, &mut picking);
        assert!(picking.is_none());
        assert_eq!(roots.len(), 2);

        let (tx, rx) = std::sync::mpsc::channel();
        picking = Some(rx);
        tx.send(None).unwrap();
        poll_picked_folder(&mut roots, &mut picking);
        assert!(picking.is_none());
    }
}
