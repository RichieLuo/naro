use super::*;

impl Desktop {
    pub(super) fn composer(&mut self, ui: &mut Ui, ctx: &egui::Context, editor_max_height: f32) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let editor_id = ui.make_persistent_id(("prompt", self.epoch));
        self.composer_focus = Some(editor_id);
        self.follow_up_queue(ui);
        self.composer_agents(ui);
        // Smart Teams / Orchestration banner hidden in this version.
        if self.restore_composer_focus
            && self.action_dialog.is_none()
            && !self.view.helper_authorization.settings_open
            && self.view.helper_authorization.diff_modal.is_none()
        {
            ctx.memory_mut(|memory| memory.request_focus(editor_id));
            self.restore_composer_focus = false;
        }
        let keyboard_enabled = self.action_dialog.is_none()
            && self.view.agent_inspection.is_none()
            && !self.view.helper_authorization.settings_open
            && self.view.helper_authorization.diff_modal.is_none()
            && !self.pair_dialog
            && !self.quota_dialog
            && !self.thumbnails.is_preview_open()
            && self
                .view
                .question_form
                .as_ref()
                .is_none_or(|form| !form.open);
        if keyboard_enabled {
            self.clipboard.editor.set(Some(editor_id));
        }
        for image in self.clipboard.take_images(editor_id) {
            self.add_clipboard_image(image);
        }
        let focused = keyboard_enabled && ctx.memory(|memory| memory.has_focus(editor_id));
        let send_shortcut = if focused {
            ctx.input_mut(|input| {
                input::send_shortcut(&mut input.events, &mut self.view.ime_composing)
            })
        } else {
            self.view.ime_composing = false;
            false
        };
        let frame = surface(palette, palette.paper, Margin::symmetric(11, 9))
            .corner_radius(14)
            .stroke(Stroke::new(1., palette.composer_border));
        frame.show(ui, |ui| {
            let busy = self.view.busy();
            let running = self.view.run.is_some();
            if self.view.editing_withdrawn || !self.view.other_drafts.is_empty() {
                ui.horizontal(|ui| {
                    if self.view.editing_withdrawn {
                        ui.label(
                            RichText::new(language.text("正在修改已撤回的消息"))
                                .color(palette.muted)
                                .size(12.),
                        );
                    }
                    if !self.view.other_drafts.is_empty()
                        && ui
                            .add_enabled(
                                !self.view.pending(),
                                Button::new(language.text("切换草稿")).small(),
                            )
                            .clicked()
                        && let Some(draft) = self.view.other_drafts.pop_front()
                    {
                        self.view.show_draft(draft);
                        ctx.memory_mut(|memory| memory.request_focus(editor_id));
                    }
                });
            }
            if let Some(form) = &mut self.view.question_form
                && !form.open
                && ui.button(language.text("回答问题")).clicked()
            {
                form.open = true;
            }
            self.draft_attachments(ui);
            self.compose_editor(ui, editor_id, editor_max_height);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.scope(|ui| {
                        let spacing = ui.spacing_mut();
                        spacing.item_spacing.x = 2.;
                        spacing.button_padding.x = 8.;
                        self.composer_attachments(ui, editor_id);
                        self.permission_settings(ui, busy);
                        // Smart Teams / Orchestration button hidden in this version.
                    });

                    let has_draft = self.view.has_draft();
                    let ready = !self.view.pending()
                        && !self.native_pending()
                        && !self.view.stopping
                        && !self.permission_pending
                        && !self.run_command_pending
                        && self.remote_error.is_none()
                        && !self.view.ime_composing
                        && has_draft
                        && (running
                            || self.view.id.is_some()
                            || if self.remote.is_some() {
                                !self.folder.to_string_lossy().trim().is_empty()
                            } else {
                                self.folder.is_dir()
                            });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if running && !has_draft && !self.view.pending() {
                            self.compose_stop(ui);
                        } else {
                            self.compose_send(ui, ctx, ready, send_shortcut);
                        }
                        let model_width = ui.available_width().clamp(68., 285.);
                        ui.allocate_ui_with_layout(
                            vec2(model_width, 34.),
                            Layout::right_to_left(Align::Center),
                            |ui| self.model_settings(ui, ctx),
                        );
                    });
                },
            );
            for note in [
                self.remote_error
                    .as_deref()
                    .or_else(|| self.view.run.as_ref().and(self.snapshot_error.as_deref())),
                self.note.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                ui.add(
                    Label::new(
                        RichText::new(language.text(note))
                            .color(palette.warn)
                            .size(12.),
                    )
                    .truncate(),
                )
                .on_hover_text(note);
            }
        });
    }

    pub(super) fn compose_editor(&mut self, ui: &mut Ui, id: egui::Id, max_height: f32) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let mut pasted_image = None;
        let editor = TextEdit::multiline(&mut self.view.draft)
            .hint_text(input::hint_text(language.text("输入消息…")))
            .text_color(palette.composer_text)
            .desired_rows(COMPOSER_MIN_EDITOR_ROWS)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(5, 3))
            .return_key(egui::KeyboardShortcut::new(
                egui::Modifiers::SHIFT,
                egui::Key::Enter,
            ))
            .frame(false);
        let composing = self.view.ime_composing;
        composer_input(ui, id, max_height, composing, |ui| {
            let output = input::text_edit_with_menu(ui, id, editor, false, || {
                pasted_image = input::read_clipboard_image();
                pasted_image.is_some()
            });
            if composing && let Some(range) = output.cursor_range.filter(|range| !range.is_empty())
            {
                let [start, end] = range
                    .sorted_cursors()
                    .map(|cursor| output.galley.layout_from_cursor(cursor));
                let painter = ui.painter().with_clip_rect(output.text_clip_rect);
                for index in start.row..=end.row {
                    let row = &output.galley.rows[index];
                    let left = if index == start.row {
                        row.x_offset(start.column)
                    } else {
                        0.
                    };
                    let right = if index == end.row {
                        row.x_offset(end.column)
                    } else {
                        row.size.x
                    };
                    let origin = output.galley_pos + vec2(row.pos.x, row.rect().bottom() - 1.);
                    if left < right {
                        painter.hline(
                            (origin.x + left)..=(origin.x + right),
                            origin.y,
                            Stroke::new(1., palette.composer_text),
                        );
                    }
                }
            }
        });
        if let Some(image) = pasted_image {
            self.add_clipboard_image(image);
        }
    }

    pub(super) fn composer_attachments(&mut self, ui: &mut Ui, editor_id: egui::Id) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let title = language.text(if self.remote.is_some() {
            "添加图片"
        } else {
            "添加文件或文件夹"
        });
        let trigger = ui
            .add_enabled_ui(!self.view.pending(), |ui| {
                composer_tool(ui, Icon::Plus, title, palette.composer_text)
            })
            .inner;
        if !trigger.clicked() {
            return;
        }
        if self.remote.is_some() {
            if let Some(paths) = rfd::FileDialog::new()
                .set_title(title)
                .add_filter(title, &["png", "jpg", "jpeg", "gif", "webp"])
                .pick_files()
            {
                self.accept_attachments(ui.ctx(), editor_id, paths);
            }
            return;
        }
        let directory = self
            .view
            .session
            .as_ref()
            .map_or(&self.folder, |session| &session.cwd);
        #[cfg(target_os = "macos")]
        if let Some(paths) = macos::pick_attachments(directory, title, language.text("添加")) {
            self.accept_attachments(ui.ctx(), editor_id, paths);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut dialog =
                egui_file_dialog::FileDialog::new().initial_directory(directory.clone());
            dialog.labels_mut().title_select_multiple = title.to_owned();
            dialog.labels_mut().cancel = language.text("取消").to_owned();
            dialog.pick_multiple();
            self.attachment_picker = Some((editor_id, dialog));
        }
    }

    pub(super) fn accept_attachments(
        &mut self,
        ctx: &egui::Context,
        editor_id: egui::Id,
        paths: Vec<PathBuf>,
    ) {
        self.add_files(paths);
        ctx.memory_mut(|memory| memory.request_focus(editor_id));
        ctx.request_repaint();
    }

    pub(super) fn compose_send(&mut self, ui: &mut Ui, ctx: &egui::Context, ready: bool, send_shortcut: bool) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let label = if self.view.pending() {
            language.text("发送中")
        } else {
            language.text("发送")
        };
        let ready_t = ctx.animate_bool_with_time(ui.id().with("send_ready"), ready, 0.14);
        let fill = lerp_color(palette.send_disabled, palette.composer_text, ready_t);
        let text = lerp_color(palette.send_disabled_text, palette.paper, ready_t);
        let action = solid(ui, fill, palette.send_hover, |ui| {
            ui.visuals_mut().disabled_alpha = 1.;
            ui.add_enabled_ui(ready, |ui| {
                let button = Icon::Send
                    .label(RichText::new(label).color(text))
                    .min_size(vec2(84., 34.))
                    .atom_ui(ui);
                Icon::Send.paint_in(ui, &button, text);
                button.response
            })
            .inner
        });
        if action
            .on_hover_text(language.text("Enter 发送 · Shift+Enter 换行"))
            .clicked()
            || (send_shortcut && ready)
        {
            self.submit(ctx);
        }
    }

    pub(super) fn compose_stop(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let label = if self.view.stopping {
            language.text("停止中")
        } else {
            language.text("停止")
        };
        let action = solid(ui, palette.danger_surface, palette.danger_hover, |ui| {
            ui.add_enabled_ui(!self.view.stopping && !self.run_command_pending, |ui| {
                let button = Icon::Stop
                    .label(RichText::new(label).color(palette.danger))
                    .min_size(vec2(84., 34.))
                    .atom_ui(ui);
                Icon::Stop.paint_in(ui, &button, palette.danger);
                button.response
            })
            .inner
        });
        if action.clicked()
            && let Some(id) = &self.view.run
        {
            self.run_command(ui.ctx(), id.clone(), RunCommand::Stop);
        }
    }

    pub(super) fn model_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let provider = self.view.target_provider;
        let catalog = self.models.get(&provider);
        let choices = catalog.map_or(&[][..], |catalog| catalog.models.as_slice());
        let conversation = self.outgoing_conversation();
        let model_id = self.view.selected_model(catalog).map(str::to_owned);
        let entry = self.model_catalog_entry(provider);
        let pending = entry.is_some_and(|entry| entry.request.is_some());
        let manual_pending = entry
            .and_then(|entry| entry.request.as_ref())
            .is_some_and(|request| request.manual);
        let model_error = entry.and_then(|entry| entry.error.clone());
        let selected = choices
            .iter()
            .find(|model| Some(&model.id) == model_id.as_ref());
        let fast_model = selected.filter(|model| model.fast_mode);
        let needs_reselect_label = self.view.needs_model_reselect.clone().or_else(|| {
            (catalog.is_some() && !pending && selected.is_none())
                .then(|| model_id.clone())
                .flatten()
        });
        let speed_button_width = 36.;
        let active_routing_group = self.effective_routing_group().map(|g| g.name.clone());
        let mut summary: Vec<String> = Vec::new();
        if let Some(group_name) = &active_routing_group {
            summary.push(format!("{}: {group_name}", language.text("路由")));
        }
        summary.push(
            selected
                .map(|model| model.label.as_str())
                .or(model_id.as_deref())
                .unwrap_or(if pending && catalog.is_none() {
                    language.text("正在读取模型…")
                } else if self.view.needs_model_reselect.is_some() {
                    language.text("请重新选择模型")
                } else {
                    language.text("选择模型")
                })
                .to_owned(),
        );
        let selected_effort = selected.and_then(|model| {
            let effort = self.conversation_preferences.selected_effort(
                &conversation, &self.view, &model.id, catalog,
            );
            model.reasoning_choice(effort)
        });
        if let Some(effort) = selected_effort {
            summary.push(language.text(&effort.label).to_owned());
        }
        let caption = summary.join(" · ");
        let description = language.format("模型设置 · {summary}", &[("summary", &caption)]);
        let mut atoms = egui::Atoms::new(RichText::new(&caption).color(palette.muted).size(12.5));
        atoms.push_right(Icon::Down.atom());

        let mut trigger_width = ui.available_width();
        if fast_model.is_some() {
            let speed_button_gap = 2.;
            ui.spacing_mut().item_spacing.x = speed_button_gap;
            trigger_width -= speed_button_width + speed_button_gap;
        }
        let trigger = ui
            .allocate_ui(vec2(trigger_width.max(0.), 33.), |ui| {
                let button = Button::new(atoms)
                    .frame_when_inactive(false)
                    .truncate()
                    .min_size(vec2(0., 33.))
                    .atom_ui(ui);
                Icon::Down.paint_in(ui, &button, palette.muted);
                button.response
            })
            .inner;
        trigger.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, trigger.enabled(), &description)
        });
        let trigger = trigger.on_hover_text(description);

        let mut remember_selection = false;
        let mut updated_speed = None;
        let mut updated_effort = None;
        let mut next_provider = None;
        let mut updated_routing: Option<(crate::routing::SessionRoutingMode, Option<String>)> =
            None;
        let mut open_routing = false;
        if let Some(model) = fast_model {
            let fast = model
                .speed_choice(self.selected_fast_mode(catalog))
                .unwrap_or(false);
            let icon = if fast {
                Icon::LightningFilled
            } else {
                Icon::Lightning
            };
            let button = Button::new(icon.atom())
                .frame_when_inactive(false)
                .stroke(Stroke::NONE)
                .min_size(vec2(speed_button_width, 33.))
                .atom_ui(ui);
            icon.paint_in(
                ui,
                &button,
                if fast { palette.accent } else { palette.muted },
            );
            let mut response = button.response;
            let fast = if response.clicked() {
                self.view.selection.model = Some(model.id.clone());
                self.view.selection.fast_mode = Some(!fast);
                self.view.needs_model_reselect = None;
                remember_selection = true;
                updated_speed = Some((model.id.clone(), !fast));
                response.mark_changed();
                !fast
            } else {
                fast
            };
            response.widget_info(|| {
                WidgetInfo::selected(
                    WidgetType::Checkbox,
                    response.enabled(),
                    fast,
                    language.text("快速模式"),
                )
            });
            response.on_hover_text(if fast {
                language.text("快速模式")
            } else {
                language.text("标准速度")
            });
        }
        let mut refresh = false;
        let panel = egui::Popup::menu(&trigger);
        let opening = trigger.clicked() && !panel.is_open();
        let dropdown_id = ui.make_persistent_id("composer-model-dropdown");
        let routing_dropdown_id = ui.make_persistent_id("composer-routing-dropdown");
        if opening || !panel.is_open() {
            ui.data_mut(|d| {
                d.insert_temp(dropdown_id, false);
                d.insert_temp(routing_dropdown_id, false);
            });
        }
        let dropdown_was_open = ui.data(|d| d.get_temp::<bool>(dropdown_id).unwrap_or(false));
        let routing_dropdown_was_open =
            ui.data(|d| d.get_temp::<bool>(routing_dropdown_id).unwrap_or(false));
        let close_behavior = if dropdown_was_open || routing_dropdown_was_open {
            egui::PopupCloseBehavior::IgnoreClicks
        } else {
            egui::PopupCloseBehavior::CloseOnClickOutside
        };
        panel
            .align(egui::RectAlign::TOP_END)
            .gap(7.)
            .frame(popup(palette, Margin::same(12)))
            .close_behavior(close_behavior)
            .show(|ui| {
                ui.set_width(300.);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(language.text("模型设置")).strong().size(15.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        refresh = ui
                            .add_enabled_ui(!manual_pending, |ui| {
                                Icon::refresh_button(
                                    ui,
                                    language.text("刷新模型"),
                                    palette.muted,
                                    manual_pending,
                                )
                            })
                            .inner
                            .clicked();
                    });
                });
                ui.label(
                    RichText::new(language.text("引擎"))
                        .color(palette.muted)
                        .size(12.),
                );
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 2. * ui.spacing().item_spacing.x) / 3.;
                    for option in Provider::ALL {
                        let active = option == provider;
                        let button = ui.add(
                            Button::new(
                                RichText::new(option.label())
                                    .size(12.)
                                    .color(if active { palette.accent } else { palette.ink }),
                            )
                            .min_size(vec2(width, 28.))
                            .selected(active),
                        );
                        if button.clicked() && !active {
                            next_provider = Some(option);
                        }
                    }
                });
                if !pending && let Some(problem) = model_error.as_deref() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(language.text(problem))
                                .color(palette.warn)
                                .size(12.),
                        )
                        .wrap(),
                    );
                }
                if let Some(missing) = needs_reselect_label.as_deref() {
                    let message = language.format(
                        "模型「{model}」当前不可用，请重新选择模型。",
                        &[("model", missing)],
                    );
                    ui.add(
                        egui::Label::new(RichText::new(message).color(palette.warn).size(12.))
                            .wrap(),
                    );
                } else if catalog.is_some()
                    && !pending
                    && !choices.is_empty()
                    && selected.is_none()
                {
                    ui.add(
                        egui::Label::new(
                            RichText::new(language.text("请重新选择模型"))
                                .color(palette.warn)
                                .size(12.),
                        )
                        .wrap(),
                    );
                }
                ui.label(
                    RichText::new(language.text("模型"))
                        .color(palette.muted)
                        .size(12.),
                );
                let selected_label = selected
                    .map(|model| model.label.as_str())
                    .or(model_id.as_deref())
                    .unwrap_or_else(|| language.text("选择模型"));
                let mut dropdown_open = ui.data(|d| d.get_temp::<bool>(dropdown_id).unwrap_or(false));
                if let Some(chosen) = model_dropdown(
                    ui,
                    dropdown_id,
                    &mut dropdown_open,
                    selected_label,
                    model_id.as_deref(),
                    selected.is_none(),
                    choices,
                ) {
                    if model_id.as_deref() != Some(chosen.as_str()) {
                        let effort = selected_effort
                            .filter(|effort| {
                                choices.iter().any(|model| {
                                    model.id == chosen
                                        && model.reasoning_choice(Some(&effort.id)).is_some()
                                })
                            })
                            .map(|effort| effort.id.clone());
                        updated_effort =
                            effort.as_ref().map(|effort| (chosen.clone(), effort.clone()));
                        self.view.selection.reasoning_effort = effort;
                        self.view.selection.fast_mode = None;
                        self.view.preview_model_change = true;
                    }
                    self.view.selection.model = Some(chosen);
                    self.view.needs_model_reselect = None;
                    remember_selection = true;
                }
                ui.data_mut(|d| d.insert_temp(dropdown_id, dropdown_open));
                if let Some(model) = choices
                    .iter()
                    .find(|model| Some(model.id.as_str()) == self.view.selected_model(catalog))
                {
                    if !model.reasoning_efforts.is_empty() {
                        let effort = self.conversation_preferences.selected_effort(
                            &conversation, &self.view, &model.id, catalog,
                        );
                        let selected = model.reasoning_choice(effort);
                        if let Some(effort) = effort_track(ui, &model.reasoning_efforts, selected) {
                            updated_effort = Some((model.id.clone(), effort.id.clone()));
                            self.view.selection.reasoning_effort = Some(effort.id.clone());
                            self.view.selection.model = Some(model.id.clone());
                            self.view.needs_model_reselect = None;
                            remember_selection = true;
                        }
                    }
                }
                ui.add_space(6.);
                ui.separator();
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(language.text("本会话路由组"))
                            .size(12.5)
                            .strong()
                            .color(palette.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::new(RichText::new(language.text("配置路由组")).size(12.)).small())
                            .clicked()
                        {
                            open_routing = true;
                        }
                    });
                });
                ui.add_space(4.);
                let global_active = self.routing_config.active_group();
                let global_label = global_active
                    .map(|g| format!("跟随全局（{}）", g.name))
                    .unwrap_or_else(|| "关闭（跟随全局）".into());
                let current_routing_label = match self.view.routing_mode {
                    crate::routing::SessionRoutingMode::Inherit => global_label.clone(),
                    crate::routing::SessionRoutingMode::Off => {
                        if global_active.is_some() {
                            "本会话关闭".into()
                        } else {
                            global_label.clone()
                        }
                    }
                    crate::routing::SessionRoutingMode::Group => self
                        .view
                        .routing_group_id
                        .as_deref()
                        .and_then(|id| self.routing_config.group(id))
                        .map(|g| format!("专属：{}", g.name))
                        .or_else(|| {
                            self.routing_config
                                .active_group()
                                .or_else(|| self.routing_config.groups.first())
                                .map(|g| format!("专属：{}", g.name))
                        })
                        .unwrap_or_else(|| "专属：未找到路由组".into()),
                };
                let mut routing_dropdown_open =
                    ui.data(|d| d.get_temp::<bool>(routing_dropdown_id).unwrap_or(false));
                if dropdown_open && routing_dropdown_open {
                    routing_dropdown_open = false;
                }
                let mut routing_options: Vec<(
                    String,
                    crate::routing::SessionRoutingMode,
                    Option<String>,
                    bool,
                )> = Vec::new();
                if global_active.is_some() {
                    routing_options.push((
                        global_label.clone(),
                        crate::routing::SessionRoutingMode::Inherit,
                        None,
                        self.view.routing_mode == crate::routing::SessionRoutingMode::Inherit,
                    ));
                    routing_options.push((
                        language.text("本会话关闭").to_owned(),
                        crate::routing::SessionRoutingMode::Off,
                        None,
                        self.view.routing_mode == crate::routing::SessionRoutingMode::Off,
                    ));
                } else {
                    routing_options.push((
                        global_label.clone(),
                        crate::routing::SessionRoutingMode::Inherit,
                        None,
                        self.view.routing_mode != crate::routing::SessionRoutingMode::Group,
                    ));
                }
                let separator_before = routing_options.len();
                for group in &self.routing_config.groups {
                    let selected = self.view.routing_mode
                        == crate::routing::SessionRoutingMode::Group
                        && self.view.routing_group_id.as_deref() == Some(group.id.as_str());
                    let label = format!(
                        "专属：{}（{} 条规则）",
                        group.name,
                        group.rules.iter().filter(|r| r.enabled).count()
                    );
                    routing_options.push((
                        label,
                        crate::routing::SessionRoutingMode::Group,
                        Some(group.id.clone()),
                        selected,
                    ));
                }
                if let Some(chosen) = routing_group_dropdown(
                    ui,
                    routing_dropdown_id,
                    &mut routing_dropdown_open,
                    &current_routing_label,
                    &routing_options,
                    separator_before,
                ) {
                    updated_routing = Some(chosen);
                }
                if routing_dropdown_open {
                    ui.data_mut(|d| d.insert_temp(dropdown_id, false));
                }
                ui.data_mut(|d| d.insert_temp(routing_dropdown_id, routing_dropdown_open));
                ui.add_space(3.);
                let hint = if let crate::routing::ResolvedSessionRouting::Active(group) =
                    self.routing_config.resolve_group(
                        self.view.routing_mode,
                        self.view.routing_group_id.as_deref(),
                    )
                {
                    format!(
                        "当前生效「{}」（{} 条启用规则）；未匹配、失败或不可用时回到上方默认模型。",
                        group.name,
                        group.rules.iter().filter(|r| r.enabled).count()
                    )
                } else {
                    language
                        .text("当前未启用路由，直接使用上方默认引擎与模型。")
                        .to_owned()
                };
                ui.add(
                    egui::Label::new(RichText::new(hint).color(palette.muted).size(11.5)).wrap(),
                );
            });
        if let Some(option) = next_provider {
            ui.data_mut(|d| {
                d.insert_temp(dropdown_id, false);
                d.insert_temp(routing_dropdown_id, false);
            });
            self.select_target_provider(ctx, option);
            return;
        }
        if remember_selection {
            self.view.target_provider_explicit = true;
            let mut preference = self.view.selection.clone();
            if updated_effort.is_none()
                && let Some(previous) = self.model_preferences.get(&provider)
                && previous.model == preference.model
            {
                preference.reasoning_effort.clone_from(&previous.reasoning_effort);
            } else {
                preference.reasoning_effort = self.selected_reasoning_effort(catalog).map(str::to_owned);
            }
            self.model_preferences.insert(provider, preference);
        }
        if let Some((model, effort)) = updated_effort
            && !matches!(conversation.target, OutgoingTarget::New(..))
        {
            self.conversation_preferences.save_effort(conversation, provider, model, effort);
        }
        if let Some((model, fast)) = updated_speed {
            self.view.target_provider_explicit = true;
            self.remember_conversation_speed(model, fast);
        }
        if opening || refresh {
            self.load_models(ctx, provider, refresh);
        }
        if opening {
            self.load_routing_settings(ctx);
        }
        if let Some((mode, group_id)) = updated_routing {
            self.set_session_routing(ctx, mode, group_id);
        }
        if open_routing {
            self.open_routing_settings(ctx);
        }
    }

    pub(super) fn permission_settings(&mut self, ui: &mut Ui, busy: bool) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let provider = self.view.target_provider;
        let Some(catalog) = self
            .models
            .get(&provider)
            .filter(|catalog| !catalog.permission_modes.is_empty())
        else {
            return;
        };
        let category = if provider == Provider::Antigravity {
            language.text("CLI 执行模式")
        } else {
            language.text("权限")
        };
        let choices = &catalog.permission_modes;
        let default = catalog.default_permission_mode;
        let selected = self.view.selected_permission(Some(catalog)).or(default);
        let permission = choices
            .iter()
            .find(|mode| Some(mode.id.as_str()) == selected);
        let running = self
            .view
            .snapshot
            .as_ref()
            .filter(|snapshot| snapshot.status == Status::Running)
            .and_then(|snapshot| snapshot.active_permission_mode.as_ref());
        let running_label = running.map(|mode| {
            language.format(
                "当前回复使用{mode}。",
                &[("mode", language.text(&mode.label))],
            )
        });
        let follows_session = default.is_none() && provider != Provider::Codex;
        let description = if let Some(label) = &running_label {
            label.clone()
        } else if let Some(mode) = permission {
            language.format(
                "{category}：{mode}",
                &[("category", category), ("mode", language.text(&mode.label))],
            )
        } else if follows_session && selected.is_none() {
            language.format(
                "{category}：{mode}",
                &[("category", category), ("mode", language.text("跟随会话"))],
            )
        } else {
            category.to_owned()
        };
        let icon = running
            .or(permission)
            .map_or(Icon::Lock, |mode| Icon::permission(&mode.id));
        let color = if matches!(icon, Icon::Unlock) {
            palette.danger
        } else {
            palette.composer_text
        };
        let trigger = composer_tool(ui, icon, &description, color);
        let mut selection = None;
        egui::Popup::menu(&trigger)
            .align(egui::RectAlign::TOP_START)
            .gap(7.)
            .frame(popup(palette, Margin::same(12)))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(228.);
                ui.label(RichText::new(category).strong().size(15.));
                if let Some(label) = &running_label {
                    ui.label(RichText::new(label).color(palette.muted).size(12.));
                }
                if busy {
                    ui.label(
                        RichText::new(language.text("下条开启新回复的消息使用此设置。"))
                            .color(palette.muted)
                            .size(12.),
                    );
                }
                ui.add_enabled_ui(!self.view.pending() && !self.permission_pending, |ui| {
                    if follows_session
                        && model_row(ui, language.text("跟随会话"), selected.is_none())
                    {
                        selection = Some(None);
                    }
                    for mode in choices {
                        if model_row(
                            ui,
                            language.text(&mode.label),
                            selected == Some(mode.id.as_str()),
                        ) {
                            selection = Some(Some(mode.id.clone()));
                        }
                    }
                });
                if let Some(mode) = permission
                    && !mode.description.is_empty()
                {
                    ui.label(
                        RichText::new(language.text(&mode.description))
                            .color(palette.muted)
                            .size(12.),
                    );
                }
            });
        if let Some(mode) = selection {
            self.save_permission_mode(ui.ctx(), mode);
        }
    }

    pub(super) fn draft_attachments(&mut self, ui: &mut Ui) {
        let language = Language::in_ui(ui);
        if self.view.pending()
            || (self.view.attachments.is_empty() && self.view.local_files.is_empty())
        {
            return;
        }
        let mut remove_image = None;
        let mut remove_file = None;
        egui::ScrollArea::vertical()
            .scroll_source(SCROLL_SOURCE)
            .id_salt("draft attachments")
            .min_scrolled_height(76.)
            .max_height(76.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for image in &self.view.attachments {
                        if ui
                            .push_id(image.id(), |ui| {
                                ui.add(egui::Button::new(format!("{}  ×", image.name())).small())
                                    .on_hover_text(language.format(
                                        "{width} × {height} · 点击移除",
                                        &[
                                            ("width", &image.width().to_string()),
                                            ("height", &image.height().to_string()),
                                        ],
                                    ))
                                    .clicked()
                            })
                            .inner
                        {
                            remove_image = Some(image.id().to_owned());
                        }
                    }
                    for (index, file) in self.view.local_files.iter().enumerate() {
                        if local_file_chip(ui, file, true).clicked() {
                            remove_file = Some(index);
                        }
                    }
                });
            });
        if let Some(id) = remove_image {
            self.view.attachments.retain(|image| image.id() != id);
        }
        if let Some(index) = remove_file {
            self.view.local_files.remove(index);
        }
    }

}

pub(super) fn composer_input(
    ui: &mut Ui,
    id: egui::Id,
    max_height: f32,
    composing: bool,
    render: impl FnOnce(&mut Ui),
) {
    let palette = Palette::of(ui);
    ui.scope(|ui| {
        // The bottom panel starts from its previous height. Let the draft measure up to its own cap.
        ui.set_max_height(max_height);
        ui.visuals_mut().text_cursor.stroke.color = palette.composer_text;
        ui.visuals_mut().selection.stroke.color = palette.composer_text;
        ui.visuals_mut().selection.bg_fill = if composing {
            Color32::TRANSPARENT
        } else {
            palette.selection
        };
        egui::ScrollArea::vertical()
            .scroll_source(SCROLL_SOURCE)
            .id_salt(id)
            .max_height(max_height)
            .min_scrolled_height(0.)
            .auto_shrink([false, true])
            .animated(false)
            .show(ui, render);
    });
}

pub(super) fn composer_tool(ui: &mut Ui, icon: Icon, label: &str, color: Color32) -> egui::Response {
    let button = Button::new(icon.atom())
        .frame_when_inactive(false)
        .stroke(Stroke::NONE)
        .min_size(vec2(32., 34.))
        .atom_ui(ui);
    icon.paint_in(ui, &button, color);
    let response = button.response;
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, response.enabled(), label));
    response.on_hover_text(label)
}

pub(super) fn model_dropdown(
    ui: &mut Ui,
    id: egui::Id,
    open: &mut bool,
    selected_label: &str,
    model_id: Option<&str>,
    missing_selected: bool,
    choices: &[crate::engine::Model],
) -> Option<String> {
    let palette = Palette::of(ui);
    let mut atoms = egui::Atoms::new((
        RichText::new(selected_label).color(palette.ink).strong(),
        Atom::grow(),
    ));
    atoms.push_right(Icon::Down.atom());
    let trigger = Button::new(atoms)
        .min_size(vec2(ui.available_width(), 32.))
        .truncate()
        .fill(palette.tint)
        .stroke(Stroke::new(1., palette.tint_line))
        .corner_radius(8)
        .atom_ui(ui);
    Icon::Down.paint_in(ui, &trigger, palette.accent);
    let trigger_rect = trigger.response.rect;
    let toggled = trigger.response.on_hover_text(selected_label).clicked();
    if toggled {
        *open = !*open;
    }

    let mut chosen = None;
    if *open {
        let screen = ui.ctx().content_rect();
        let row_count = choices.len() + usize::from(missing_selected && model_id.is_some());
        let estimated_height = (row_count as f32 * 33. + 10.).min(200.);
        let space_below = (screen.bottom() - trigger_rect.bottom() - 8.).max(0.);
        let space_above = (trigger_rect.top() - screen.top() - 8.).max(0.);
        let (menu_pos, max_height) = if space_below >= estimated_height || space_below >= space_above {
            (
                egui::pos2(trigger_rect.left(), trigger_rect.bottom() + 4.),
                space_below.min(200.).max(90.),
            )
        } else {
            let max_h = space_above.min(200.).max(90.);
            let height = estimated_height.min(max_h);
            (
                egui::pos2(trigger_rect.left(), (trigger_rect.top() - height - 4.).max(screen.top() + 4.)),
                max_h,
            )
        };
        let menu_width = (trigger_rect.width() - 8.).max(0.);
        let area = egui::Area::new(id.with("menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(menu_pos)
            .constrain_to(screen)
            .show(ui.ctx(), |ui| {
                popup(palette, Margin::same(4))
                    .show(ui, |ui| {
                        ui.set_width(menu_width);
                        egui::ScrollArea::vertical()
                            .scroll_source(SCROLL_SOURCE)
                            .max_height(max_height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if missing_selected
                                    && let Some(id) = model_id
                                    && model_row(ui, id, true)
                                {
                                    *open = false;
                                }
                                for model in choices {
                                    let active = model_id == Some(model.id.as_str());
                                    if model_row(ui, &model.label, active) {
                                        chosen = Some(model.id.clone());
                                        *open = false;
                                    }
                                }
                            });
                    })
                    .response
            });
        let menu_rect = area.response.rect;
        if !toggled && *open {
            let escape = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
            let clicked_outside = ui.ctx().input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|pos| {
                        !menu_rect.contains(pos) && !trigger_rect.contains(pos)
                    })
            });
            if escape || clicked_outside {
                *open = false;
            }
        }
    }
    chosen
}

fn routing_group_dropdown(
    ui: &mut Ui,
    id: egui::Id,
    open: &mut bool,
    selected_label: &str,
    options: &[(
        String,
        crate::routing::SessionRoutingMode,
        Option<String>,
        bool,
    )],
    separator_before: usize,
) -> Option<(crate::routing::SessionRoutingMode, Option<String>)> {
    let palette = Palette::of(ui);
    let mut atoms = egui::Atoms::new((
        RichText::new(selected_label).color(palette.ink),
        Atom::grow(),
    ));
    atoms.push_right(Icon::Down.atom());
    let trigger = Button::new(atoms)
        .min_size(vec2(ui.available_width(), 32.))
        .truncate()
        .fill(palette.soft)
        .stroke(Stroke::new(1., palette.line))
        .corner_radius(8)
        .atom_ui(ui);
    Icon::Down.paint_in(ui, &trigger, palette.muted);
    let trigger_rect = trigger.response.rect;
    let toggled = trigger.response.on_hover_text(selected_label).clicked();
    if toggled {
        *open = !*open;
    }

    let mut chosen = None;
    if *open {
        let screen = ui.ctx().content_rect();
        let estimated_height = (options.len() as f32 * 33. + 18.).min(220.);
        let space_below = (screen.bottom() - trigger_rect.bottom() - 8.).max(0.);
        let space_above = (trigger_rect.top() - screen.top() - 8.).max(0.);
        let (menu_pos, max_height) = if space_below >= estimated_height || space_below >= space_above
        {
            (
                egui::pos2(trigger_rect.left(), trigger_rect.bottom() + 4.),
                space_below.min(220.).max(90.),
            )
        } else {
            let max_h = space_above.min(220.).max(90.);
            let height = estimated_height.min(max_h);
            (
                egui::pos2(
                    trigger_rect.left(),
                    (trigger_rect.top() - height - 4.).max(screen.top() + 4.),
                ),
                max_h,
            )
        };
        let menu_width = (trigger_rect.width() - 8.).max(0.);
        let area = egui::Area::new(id.with("menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(menu_pos)
            .constrain_to(screen)
            .show(ui.ctx(), |ui| {
                popup(palette, Margin::same(4))
                    .show(ui, |ui| {
                        ui.set_width(menu_width);
                        egui::ScrollArea::vertical()
                            .scroll_source(SCROLL_SOURCE)
                            .max_height(max_height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (idx, (label, mode, group_id, active)) in
                                    options.iter().enumerate()
                                {
                                    if idx == separator_before && idx > 0 {
                                        ui.separator();
                                    }
                                    if model_row(ui, label, *active) {
                                        chosen = Some((*mode, group_id.clone()));
                                        *open = false;
                                    }
                                }
                            });
                    })
                    .response
            });
        let menu_rect = area.response.rect;
        if !toggled && *open {
            let escape = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
            let clicked_outside = ui.ctx().input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|pos| {
                        !menu_rect.contains(pos) && !trigger_rect.contains(pos)
                    })
            });
            if escape || clicked_outside {
                *open = false;
            }
        }
    }
    chosen
}

pub(super) fn model_row(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let palette = Palette::of(ui);
    let text = RichText::new(label).color(palette.ink);
    let mut atoms = egui::Atoms::new((text, Atom::grow()));
    if selected {
        atoms.push_right(Icon::Check.atom());
    }
    let button = Button::new(atoms)
        .min_size(vec2(ui.available_width(), 29.))
        .truncate()
        .selected(selected)
        .frame_when_inactive(selected)
        .atom_ui(ui);
    Icon::Check.paint_in(ui, &button, palette.accent);
    button.response.on_hover_text(label).clicked()
}

pub(super) const EFFORT_PALETTES: [[Color32; 3]; 5] = [
    [
        Color32::from_rgb(13, 100, 93),
        Color32::from_rgb(33, 167, 141),
        Color32::from_rgb(131, 230, 195),
    ],
    [
        Color32::from_rgb(22, 75, 145),
        Color32::from_rgb(52, 132, 229),
        Color32::from_rgb(145, 202, 250),
    ],
    [
        Color32::from_rgb(50, 33, 115),
        Color32::from_rgb(100, 80, 214),
        Color32::from_rgb(171, 156, 244),
    ],
    [
        Color32::from_rgb(76, 22, 135),
        Color32::from_rgb(142, 43, 228),
        Color32::from_rgb(194, 144, 249),
    ],
    [
        Color32::from_rgb(104, 21, 128),
        Color32::from_rgb(175, 45, 235),
        Color32::from_rgb(224, 160, 251),
    ],
];

pub(super) fn effort_palette_index(id: &str, index: usize, count: usize) -> usize {
    match id {
        "none" | "minimal" | "low" => 0,
        "medium" => 1,
        "high" => 2,
        "xhigh" => 3,
        "max" => 4,
        _ => (index as f32 / count.saturating_sub(1).max(1) as f32 * 4.).round() as usize,
    }
}

pub(super) fn paint_effort_capsule(painter: &egui::Painter, rect: Rect, colors: [Color32; 3]) {
    let radius = rect.height().min(rect.width()) * 0.5;
    let mut mesh = egui::epaint::Mesh::default();
    for index in 0..=96 {
        let t = index as f32 / 96.;
        let x = rect.left() + rect.width() * t;
        let edge = (x - (rect.left() + radius).max(x.min(rect.right() - radius))).abs();
        let half = (radius * radius - edge * edge).max(0.).sqrt();
        let color = if t < 0.58 {
            lerp_color(colors[0], colors[1], t / 0.58)
        } else {
            lerp_color(colors[1], colors[2], (t - 0.58) / 0.42)
        };
        mesh.colored_vertex(egui::pos2(x, rect.center().y - half), color);
        mesh.colored_vertex(egui::pos2(x, rect.center().y + half), color);
        if index > 0 {
            let start = (index * 2) as u32;
            mesh.add_triangle(start - 2, start - 1, start);
            mesh.add_triangle(start - 1, start + 1, start);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(0.6, Color32::from_white_alpha(50)),
        StrokeKind::Inside,
    );
}

pub(super) fn effort_track<'a>(
    ui: &mut Ui,
    choices: &'a [ReasoningChoice],
    selected: Option<&ReasoningChoice>,
) -> Option<&'a ReasoningChoice> {
    let palette = Palette::of(ui);
    if choices.is_empty() {
        return None;
    }
    let language = Language::in_ui(ui);
    let (id, rect) = ui.allocate_space(vec2(ui.available_width(), 94.));
    let slot = rect.width() / choices.len() as f32;
    let selected_index = choices
        .iter()
        .position(|choice| selected.is_some_and(|selected| selected.id == choice.id));
    let last_index = choices.len() - 1;
    let painter = ui.painter();
    let palette_index = selected_index.map_or(0, |index| {
        effort_palette_index(&choices[index].id, index, choices.len())
    });
    let gradient = ui
        .ctx()
        .animate_value_with_time(id.with("palette"), palette_index as f32, 0.28);
    let from = (gradient.floor() as usize).min(4);
    let to = (from + 1).min(4);
    let colors = std::array::from_fn(|index| {
        lerp_color(
            EFFORT_PALETTES[from][index],
            EFFORT_PALETTES[to][index],
            gradient.fract(),
        )
    });
    painter.text(
        rect.min + vec2(6., 10.),
        egui::Align2::LEFT_CENTER,
        language.text("思考强度"),
        FontId::proportional(12.),
        palette.muted,
    );
    painter.text(
        rect.right_top() + vec2(-6., 10.),
        egui::Align2::RIGHT_CENTER,
        selected.map_or("—", |choice| language.text(&choice.label)),
        FontId::proportional(12.),
        colors[1],
    );
    let track = Rect::from_min_size(rect.min + vec2(2., 30.), vec2(rect.width() - 4., 22.));
    painter.rect_filled(track, 11., lerp_color(palette.soft, colors[1], 0.08));
    if let Some(index) = selected_index {
        let position =
            ui.ctx()
                .animate_value_with_time(id.with("effort_index"), index as f32, 0.28);
        let progress = if last_index > 0 {
            position / last_index as f32
        } else {
            1.
        };
        let fill_right = track.left() + track.width() * progress.clamp(0., 1.);
        let thumb_x = fill_right.clamp(rect.left() + 13., rect.right() - 13.);
        let fill = Rect::from_min_max(track.min, egui::pos2(fill_right, track.bottom()));
        if fill.width() > 0.5 {
            paint_effort_capsule(painter, fill, colors);
        }
        let time = ui.input(|input| input.time);
        let duration = 5.6 - f64::from(gradient) * 0.6;
        for index in 0..22 {
            let phase = (index as f64 / 22. - time / duration).rem_euclid(1.) as f32;
            let center = egui::pos2(
                fill.left() + fill.width() * phase,
                fill.top() + fill.height() * (0.18 + (index * 37 % 65) as f32 * 0.01),
            );
            let radius = if index % 5 == 0 { 1.4 } else { 0.75 };
            let capsule_center = egui::pos2(
                center
                    .x
                    .clamp(fill.left() + 11., fill.right().max(fill.left() + 22.) - 11.),
                fill.center().y,
            );
            if center.distance(capsule_center) + radius < 10.5 {
                let alpha = ((phase / 0.12).min((1. - phase) / 0.2).min(1.) * 215.) as u8;
                painter.circle_filled(center, radius + 1.2, Color32::from_white_alpha(alpha / 8));
                painter.circle_filled(center, radius, Color32::from_white_alpha(alpha));
            }
        }
        let center = egui::pos2(thumb_x, track.center().y);
        painter.circle_filled(center, 16., colors[1].gamma_multiply(0.09));
        painter.circle_filled(center + vec2(0., 2.), 13., Color32::from_black_alpha(18));
        painter.circle(center, 13., palette.paper, Stroke::new(1., palette.line));
        if ui.is_rect_visible(rect) {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }
    let mut picked = None;
    for (index, choice) in choices.iter().enumerate() {
        let target =
            Rect::from_min_size(rect.min + vec2(index as f32 * slot, 25.), vec2(slot, 69.));
        let active = selected_index == Some(index);
        let label = language.text(&choice.label);
        let response = ui
            .interact(target, id.with(&choice.id), egui::Sense::click_and_drag())
            .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, response.enabled(), active, label)
        });
        if response.has_focus() {
            if !response.hovered() && !response.dragged() {
                painter.rect_stroke(
                    target.shrink(1.),
                    6.,
                    Stroke::new(1., colors[1]),
                    StrokeKind::Inside,
                );
            }
            let next = ui.input(|input| {
                if input.key_pressed(egui::Key::Home) {
                    Some(0)
                } else if input.key_pressed(egui::Key::End) {
                    Some(last_index)
                } else if input.key_pressed(egui::Key::ArrowLeft)
                    || input.key_pressed(egui::Key::ArrowDown)
                {
                    Some(index.saturating_sub(1))
                } else if input.key_pressed(egui::Key::ArrowRight)
                    || input.key_pressed(egui::Key::ArrowUp)
                {
                    Some((index + 1).min(last_index))
                } else {
                    None
                }
            });
            if let Some(next) = next {
                picked = Some(&choices[next]);
                ui.memory_mut(|memory| memory.request_focus(id.with(&choices[next].id)));
            }
        }
        let label_t = ui.ctx().animate_bool_with_time(
            id.with(("effort_label", &choice.id)),
            active || response.hovered(),
            0.14,
        );
        painter.text(
            egui::pos2(target.center().x, rect.top() + 74.),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(12.),
            lerp_color(palette.muted, colors[1], label_t),
        );
        if (response.dragged_by(egui::PointerButton::Primary)
            || response.drag_stopped_by(egui::PointerButton::Primary))
            && let Some(pos) = response.interact_pointer_pos()
        {
            let rail = ui
                .input(|input| input.pointer.press_origin())
                .is_some_and(|origin| origin.y < rect.top() + 60.);
            let next = if rail {
                (((pos.x - track.left()) / track.width() * last_index as f32)
                    .round()
                    .max(0.) as usize)
                    .min(last_index)
            } else {
                (((pos.x - rect.left()) / slot).max(0.) as usize).min(last_index)
            };
            picked = Some(&choices[next]);
        } else if response.clicked() {
            let next = response
                .interact_pointer_pos()
                .filter(|pos| pos.y < rect.top() + 60.)
                .map(|pos| {
                    (((pos.x - track.left()) / track.width() * last_index as f32)
                        .round()
                        .max(0.) as usize)
                        .min(last_index)
                })
                .unwrap_or(index);
            picked = Some(&choices[next]);
        }
        response.on_hover_text(label);
    }
    picked
}

