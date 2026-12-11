use crate::{
    routing::{ResolvedSessionRouting, RoutingConfig, RoutingGroup, SessionRoutingMode},
    service::references::ReferenceCandidate,
};

use super::model_picker::{
    ModelPicker, ModelPickerChange, ModelPickerMode, model_row,
};
use super::*;
use crate::desktop::team_workspace::TeamTabId;

impl Desktop {
    pub(super) fn composer(&mut self, ui: &mut Ui, ctx: &egui::Context, editor_max_height: f32) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let editor_id = ui.make_persistent_id(("prompt", self.epoch));
        let member_focused = self.focused_member_dispatch_id();
        self.composer_focus = Some(editor_id);
        if member_focused.is_none() {
            self.follow_up_queue(ui);
            self.composer_agents(ui);
        }
        // Smart Teams / Orchestration banner hidden in this version.
        if self.restore_composer_focus
            && self.action_dialog.is_none()
            && self.reference_picker.is_none()
            && !self.view.helper_authorization.settings_open
            && self.view.helper_authorization.diff_modal.is_none()
        {
            ctx.memory_mut(|memory| memory.request_focus(editor_id));
            self.restore_composer_focus = false;
        }
        let keyboard_enabled = self.action_dialog.is_none()
            && self.reference_picker.is_none()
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
            let member_running = member_focused.as_deref().is_some_and(|id| {
                self.team_workspace
                    .members
                    .get(id)
                    .is_some_and(|member| member.live_run_id().is_some())
            });
            let member_pending = member_focused.as_deref().is_some_and(|id| {
                self.team_workspace
                    .members
                    .get(id)
                    .is_some_and(|member| member.pending_send)
            });
            let busy = if member_focused.is_some() {
                member_pending
            } else {
                self.view.busy()
            };
            let running = if member_focused.is_some() {
                member_running
            } else {
                self.view.run.is_some()
            };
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
            self.compose_editor(
                ui,
                editor_id,
                editor_max_height,
                keyboard_enabled,
                member_focused.as_deref(),
            );
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.scope(|ui| {
                        let spacing = ui.spacing_mut();
                        spacing.item_spacing.x = 2.;
                        spacing.button_padding.x = 8.;
                        self.composer_attachments(ui, editor_id);
                        if self.view.is_new()
                            && composer_tool(ui, Icon::Folder, language.text("工作目录"), palette.composer_text)
                                .on_hover_text(self.folder.to_string_lossy())
                                .clicked()
                        {
                            self.home_playground.dismiss();
                            self.choose_draft_directory();
                        }
                        if let Some(dispatch_id) = member_focused.as_deref() {
                            self.member_permission_settings(ui, dispatch_id);
                            ui.add_space(4.);
                            self.member_composer_chip(ui, dispatch_id);
                        } else {
                            self.permission_settings(ui, busy);
                        }
                        if member_focused.is_none() {
                            self.composer_routing_indicator(ui);
                        }
                        // Smart Teams / Orchestration button hidden in this version.
                    });

                    let has_draft = self.view.has_draft();
                    let member_has_target = member_focused.as_deref().is_some_and(|id| {
                        self.team_workspace
                            .members
                            .get(id)
                            .is_some_and(|member| member.conversation_id.is_some())
                    });
                    let ready = !self.native_pending()
                        && !self.view.stopping
                        && !self.permission_pending
                        && !self.run_command_pending
                        && self.remote_error.is_none()
                        && !self.view.ime_composing
                        && has_draft
                        && if member_focused.is_some() {
                            !member_pending && (member_running || member_has_target)
                        } else {
                            !self.view.pending()
                                && (running || self.view.id.is_some() || self.view.is_new() || self.has_working_directory())
                        };
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if member_focused.is_some() {
                            if member_running && !has_draft && !member_pending {
                                self.compose_member_stop(ui, member_focused.as_deref().unwrap());
                            } else {
                                self.compose_member_send(
                                    ui,
                                    ctx,
                                    ready,
                                    send_shortcut,
                                    member_focused.as_deref().unwrap(),
                                );
                            }
                        } else if running && !has_draft && !self.view.pending() {
                            self.compose_stop(ui);
                        } else {
                            self.compose_send(ui, ctx, ready, send_shortcut);
                        }
                        let model_width = ui.available_width().clamp(68., 285.);
                        ui.allocate_ui_with_layout(
                            vec2(model_width, 34.),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if let Some(dispatch_id) = member_focused.as_deref() {
                                    self.member_model_settings(ui, ctx, dispatch_id);
                                } else {
                                    self.model_settings(ui, ctx);
                                }
                            },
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

    fn composer_routing_indicator(&self, ui: &mut Ui) {
        let label = Language::in_ui(ui).text("路由组");
        let description = match self.routing_config.resolve_group(
            self.view.routing_mode,
            self.view.routing_group_id.as_deref(),
        ) {
            ResolvedSessionRouting::Disabled => return,
            ResolvedSessionRouting::Active(group) => format!("{label} · {}", group.name),
            ResolvedSessionRouting::MissingGroup { .. } => label.to_owned(),
        };
        let (rect, response) = ui.allocate_exact_size(vec2(28., 34.), egui::Sense::hover());
        Icon::Routing.paint(ui.painter(), rect.center(), Palette::of(ui).accent);
        response.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Image, response.enabled(), &description)
        });
        response.on_hover_text(description);
    }

    fn compose_editor(
        &mut self,
        ui: &mut Ui,
        id: egui::Id,
        max_height: f32,
        keyboard_enabled: bool,
        member_focused: Option<&str>,
    ) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let mut pasted_image = None;
        let composing = self.view.ime_composing;
        let pulse = if keyboard_enabled && self.view.is_new() {
            ui.input(|input| {
                typing_pulse_intensity(&input.events, composing)
                    .map(|intensity| (input.time, intensity))
            })
        } else {
            None
        };
        let hint = member_focused
            .and_then(|dispatch_id| self.team_workspace.members.get(dispatch_id))
            .map(|member| {
                language.format(
                    "对「{name}」发言 · 完成后自动汇报 Master",
                    &[("name", member.member_name.as_str())],
                )
            })
            .unwrap_or_else(|| language.text("输入消息…").to_owned());
        let previous_len = self.view.draft.len();
        let editor = TextEdit::multiline(&mut self.view.draft)
            .hint_text(input::hint_text(hint))
            .text_color(palette.composer_text)
            .desired_rows(COMPOSER_MIN_EDITOR_ROWS)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(5, 3))
            .return_key(egui::KeyboardShortcut::new(
                egui::Modifiers::SHIFT,
                egui::Key::Enter,
            ))
            .frame(false);
        let (rect, changed) = composer_input(ui, id, max_height, composing, |ui| {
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
            (output.response.rect, output.response.changed())
        });
        self.home_playground.observe_edit(changed, composing);
        self.effort_wave.set_prompt_rect(rect);
        if changed
            && let Some((time, intensity)) = pulse
            && (intensity > 0. || self.view.draft.len() < previous_len)
            && self.effort_wave.trigger_typing_pulse(&self.view, time, intensity)
        {
            ui.ctx().request_repaint();
        }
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
                composer_tool(ui, Icon::Plus, language.text("附件"), palette.composer_text)
            })
            .inner;
        let mut attach_files = false;
        let mut reference = false;
        egui::Popup::menu(&trigger)
            .align(egui::RectAlign::TOP_START)
            .gap(7.)
            .frame(popup(palette, Margin::same(8)))
            .show(|ui| {
                ui.set_width(170.);
                attach_files = action_menu_row(ui, title);
                reference = ui.add_enabled_ui(
                    self.view.references.len() < crate::service::references::MAX_REFERENCES,
                    |ui| action_menu_row(ui, "引用会话"),
                ).inner;
                if attach_files || reference {
                    ui.close();
                }
            });
        if reference {
            self.open_reference_picker(ui.ctx());
        }
        if !attach_files {
            return;
        }
        self.home_playground.dismiss();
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
            self.home_playground.dismiss();
            if self.view.is_new() && !self.has_working_directory() {
                self.choose_draft_directory();
            } else {
                self.submit(ctx);
            }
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

    fn member_composer_chip(&mut self, ui: &mut Ui, dispatch_id: &str) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let Some((provider, name)) = self
            .team_workspace
            .members
            .get(dispatch_id)
            .map(|member| (member.provider, member.member_name.clone()))
        else {
            return;
        };
        let label = language.format("对「{name}」", &[("name", name.as_str())]);
        let tooltip = language.format(
            "正在对「{name}」发言 · 完成后自动汇报 Master · 点击切回 Master",
            &[("name", name.as_str())],
        );
        let text_galley = ui.painter().layout_no_wrap(
            label.clone(),
            FontId::proportional(12.),
            palette.ink,
        );
        let close_galley = ui.painter().layout_no_wrap(
            "×".to_owned(),
            FontId::proportional(13.),
            palette.muted,
        );
        let text_w = text_galley.size().x;
        let close_w = close_galley.size().x;
        let logo_w = 14.;
        let gap = 5.;
        let pad_x = 9.;
        let width = pad_x + logo_w + gap + text_w + gap + close_w + pad_x;
        let (rect, response) = ui.allocate_exact_size(vec2(width, 26.), egui::Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &tooltip));
        if ui.is_rect_visible(rect) {
            let hovered = response.hovered() || response.has_focus();
            let fill = if hovered {
                palette.accent_soft
            } else {
                palette.tint
            };
            ui.painter().rect(
                rect,
                8.,
                fill,
                Stroke::new(1., palette.tint_line),
                StrokeKind::Inside,
            );
            let mut x = rect.left() + pad_x;
            let logo_rect = Rect::from_center_size(
                egui::pos2(x + logo_w * 0.5, rect.center().y),
                vec2(logo_w, logo_w),
            );
            paint_provider_logo(ui, provider, logo_rect);
            x += logo_w + gap;
            ui.painter().galley(
                egui::pos2(x, rect.center().y - text_galley.size().y * 0.5),
                text_galley,
                palette.ink,
            );
            x += text_w + gap;
            let close_color = if hovered { palette.ink } else { palette.muted };
            ui.painter().galley(
                egui::pos2(x, rect.center().y - close_galley.size().y * 0.5 - 0.5),
                close_galley,
                close_color,
            );
        }
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tooltip)
            .clicked()
        {
            self.team_workspace.focus(TeamTabId::Manager);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn compose_member_send(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        ready: bool,
        send_shortcut: bool,
        dispatch_id: &str,
    ) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let pending = self
            .team_workspace
            .members
            .get(dispatch_id)
            .is_some_and(|member| member.pending_send);
        let label = if pending {
            language.text("发送中")
        } else {
            language.text("发送")
        };
        let ready_t = ctx.animate_bool_with_time(ui.id().with("member_send_ready"), ready, 0.14);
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
            self.home_playground.dismiss();
            self.send_to_team_member(ctx, dispatch_id.to_owned());
        }
    }

    pub(super) fn compose_member_stop(&mut self, ui: &mut Ui, dispatch_id: &str) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let label = language.text("停止");
        let action = solid(ui, palette.danger_surface, palette.danger_hover, |ui| {
            ui.add_enabled_ui(!self.run_command_pending, |ui| {
                let button = Icon::Stop
                    .label(RichText::new(label).color(palette.danger))
                    .min_size(vec2(84., 34.))
                    .atom_ui(ui);
                Icon::Stop.paint_in(ui, &button, palette.danger);
                button.response
            })
            .inner
        });
        if action.clicked() {
            self.stop_team_member(ui.ctx(), dispatch_id);
        }
    }

    pub(super) fn member_model_settings(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        dispatch_id: &str,
    ) {
        let (provider, model_id, reasoning_effort, fast_mode) = {
            let Some(member) = self.team_workspace.members.get(dispatch_id) else {
                return;
            };
            (
                member.provider,
                member.selection.model.clone(),
                member.selection.reasoning_effort.clone(),
                member.selection.fast_mode,
            )
        };
        let catalog = self.models.get(&provider);
        let catalog_entry = self.model_catalog_entry(provider);
        let available_providers = [provider];
        let picker = ModelPicker {
            provider,
            available_providers: &available_providers,
            catalog,
            catalog_entry,
            model: model_id.as_deref(),
            reasoning_effort: reasoning_effort.as_deref(),
            fast_mode,
            needs_reselect: None,
            mode: ModelPickerMode::Conversation {
                show_effort_text: self.show_effort_text,
            },
        }
        .show(ui);
        if let Some(change) = picker.change {
            if let Some(member) = self.team_workspace.members.get_mut(dispatch_id) {
                member.user_model_overridden = true;
                match change {
                    ModelPickerChange::Provider(next) => {
                        member.provider = next;
                        member.selection = ModelSelection::default();
                    }
                    ModelPickerChange::Model {
                        id,
                        retained_effort,
                    } => {
                        member.selection.model = id;
                        member.selection.reasoning_effort = retained_effort;
                        member.selection.fast_mode = None;
                    }
                    ModelPickerChange::Effort { model, effort } => {
                        member.selection.model = Some(model);
                        member.selection.reasoning_effort = effort;
                    }
                    ModelPickerChange::Speed { model, fast } => {
                        member.selection.model = Some(model);
                        member.selection.fast_mode = Some(fast);
                    }
                }
            }
        }
        if picker.opened || picker.refresh {
            self.load_models(ctx, provider, picker.refresh);
        }
    }

    pub(super) fn member_permission_settings(&mut self, ui: &mut Ui, dispatch_id: &str) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let (provider, permission_mode) = {
            let Some(member) = self.team_workspace.members.get(dispatch_id) else {
                return;
            };
            (member.provider, member.permission_mode.clone())
        };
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
        let default: Option<&str> = catalog.default_permission_mode;
        let selected: Option<&str> = permission_mode
            .as_deref()
            .filter(|id| choices.iter().any(|mode| mode.id == *id))
            .or(default);
        let permission = choices
            .iter()
            .find(|mode| Some(mode.id.as_str()) == selected.as_deref());
        let description = if let Some(mode) = permission {
            language.format(
                "{category}：{mode}",
                &[("category", category), ("mode", language.text(&mode.label))],
            )
        } else {
            category.to_owned()
        };
        let icon = permission.map_or(Icon::Lock, |mode| Icon::permission(&mode.id));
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
            .frame(popup(palette, Margin::same(10)))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(296.);
                ui.spacing_mut().item_spacing.y = 5.;
                ui.horizontal(|ui| {
                    ui.add_space(4.);
                    ui.label(
                        RichText::new(category)
                            .color(palette.muted)
                            .strong()
                            .size(13.),
                    );
                });
                let line_rect = ui.allocate_space(vec2(ui.available_width(), 1.)).1;
                ui.painter().hline(
                    line_rect.x_range(),
                    line_rect.center().y,
                    egui::Stroke::new(1., palette.line),
                );
                for mode in choices {
                    let mode_icon = Icon::permission(&mode.id);
                    let desc = (!mode.description.is_empty())
                        .then(|| language.text(&mode.description));
                    if permission_row(
                        ui,
                        mode_icon,
                        language.text(&mode.label),
                        desc,
                        selected == Some(mode.id.as_str()),
                        matches!(mode_icon, Icon::Unlock),
                    ) {
                        selection = Some(Some(mode.id.clone()));
                    }
                }
            });
        if let Some(mode) = selection
            && let Some(member) = self.team_workspace.members.get_mut(dispatch_id)
        {
            member.permission_mode = mode;
            member.user_permission_overridden = true;
        }
    }

    pub(super) fn model_settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let provider = self.view.target_provider;
        let catalog = self.models.get(&provider);
        let conversation = self.outgoing_conversation();
        let model_id = self.view.selected_model(catalog);
        let routing_dropdown_id = ui.make_persistent_id("composer-routing-dropdown");
        let mut routing_dropdown_open =
            ui.data(|d| d.get_temp::<bool>(routing_dropdown_id).unwrap_or(false));
        let routing_dropdown_was_open = routing_dropdown_open;
        let mut updated_routing = None;
        let mut open_routing = false;
        let available_providers = self.available_engines();
        let picker = ModelPicker {
            provider,
            available_providers: &available_providers,
            catalog,
            catalog_entry: self.model_catalog_entry(provider),
            model: model_id,
            reasoning_effort: model_id.and_then(|model| {
                self.conversation_preferences
                    .selected_effort(&conversation, &self.view, model, catalog)
            }),
            fast_mode: self.selected_fast_mode(catalog),
            needs_reselect: self.view.needs_model_reselect.as_deref(),
            mode: ModelPickerMode::Conversation {
                show_effort_text: self.show_effort_text,
            },
        }
        .show_with_footer(ui, &mut routing_dropdown_open, |_ui, _dropdown_open| {
            // 会话模型面板中的路由组入口暂时屏蔽
            /*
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
                    open_routing = ui
                        .add(Button::new(RichText::new(language.text("配置路由组")).size(12.)).small())
                        .clicked();
                });
            });
            ui.add_space(4.);
            updated_routing = routing_group_dropdown(
                ui,
                routing_dropdown_id,
                dropdown_open,
                &self.routing_config,
                self.view.routing_mode,
                self.view.routing_group_id.as_deref(),
            );
            */
        });
        ui.data_mut(|d| d.insert_temp(routing_dropdown_id, routing_dropdown_open));
        let routing_dropdown_opened =
            routing_dropdown_open && (!routing_dropdown_was_open || picker.opened);

        if let Some(change) = picker.change {
            let mut updated_effort = None;
            let mut updated_speed = None;
            match change {
                ModelPickerChange::Provider(next) => {
                    self.select_target_provider(ctx, next);
                    return;
                }
                ModelPickerChange::Model {
                    id,
                    retained_effort,
                } => {
                    if model_id != id.as_deref() {
                        updated_effort = id.clone().zip(retained_effort.clone());
                        self.view.selection.reasoning_effort = retained_effort;
                        self.view.selection.fast_mode = None;
                        self.view.preview_model_change = true;
                    }
                    self.view.selection.model = id;
                }
                ModelPickerChange::Effort { model, effort } => {
                    self.view.selection.model = Some(model.clone());
                    self.view.selection.reasoning_effort = effort.clone();
                    updated_effort = effort.map(|effort| (model, effort));
                }
                ModelPickerChange::Speed { model, fast } => {
                    self.view.selection.model = Some(model.clone());
                    self.view.selection.fast_mode = Some(fast);
                    updated_speed = Some((model, fast));
                }
            }
            self.view.needs_model_reselect = None;
            self.view.target_provider_explicit = true;
            let mut preference = self.view.selection.clone();
            if updated_effort.is_none()
                && let Some(previous) = self.model_preferences.get(&provider)
                && previous.model == preference.model
            {
                preference.reasoning_effort.clone_from(&previous.reasoning_effort);
            } else {
                preference.reasoning_effort =
                    self.selected_reasoning_effort(catalog).map(str::to_owned);
            }
            self.model_preferences.insert(provider, preference);
            if let Some((model, effort)) = updated_effort
                && !matches!(conversation.target, OutgoingTarget::New(..))
            {
                self.conversation_preferences
                    .save_effort(conversation, provider, model, effort);
            }
            if let Some((model, fast)) = updated_speed {
                self.remember_conversation_speed(model, fast);
            }
        }
        if picker.opened || picker.refresh {
            self.load_models(ctx, provider, picker.refresh);
        }
        if self.remote.is_none() && (picker.opened || routing_dropdown_opened) {
            if let Ok(config) = crate::settings::task_routing_config()
                && self.routing_config != config
            {
                self.routing_config = config;
                ctx.request_repaint();
            }
        } else if picker.opened {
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
            .frame(popup(palette, Margin::same(10)))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(296.);
                ui.spacing_mut().item_spacing.y = 5.;
                ui.horizontal(|ui| {
                    ui.add_space(4.);
                    ui.label(
                        RichText::new(category)
                            .color(palette.muted)
                            .strong()
                            .size(13.),
                    );
                });
                let line_rect = ui.allocate_space(vec2(ui.available_width(), 1.)).1;
                ui.painter().hline(
                    line_rect.x_range(),
                    line_rect.center().y,
                    egui::Stroke::new(1., palette.line),
                );
                if running_label.is_some() || busy {
                    egui::Frame::new()
                        .fill(palette.soft)
                        .corner_radius(8.)
                        .inner_margin(Margin::symmetric(9, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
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
                        });
                }
                ui.add_enabled_ui(!self.view.pending() && !self.permission_pending, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    if follows_session
                        && permission_row(
                            ui,
                            Icon::Sliders,
                            language.text("跟随会话"),
                            None,
                            selected.is_none(),
                            false,
                        )
                    {
                        selection = Some(None);
                    }
                    for mode in choices {
                        let mode_icon = Icon::permission(&mode.id);
                        let desc = (!mode.description.is_empty())
                            .then(|| language.text(&mode.description));
                        if permission_row(
                            ui,
                            mode_icon,
                            language.text(&mode.label),
                            desc,
                            selected == Some(mode.id.as_str()),
                            matches!(mode_icon, Icon::Unlock),
                        ) {
                            selection = Some(Some(mode.id.clone()));
                        }
                    }
                });
            });
        if let Some(mode) = selection {
            self.save_permission_mode(ui.ctx(), mode);
        }
    }

    pub(super) fn draft_attachments(&mut self, ui: &mut Ui) {
        let language = Language::in_ui(ui);
        if self.view.pending()
            || (self.view.attachments.is_empty() && self.view.local_files.is_empty() && self.view.references.is_empty())
        {
            return;
        }
        let mut remove_image = None;
        let mut remove_file = None;
        let mut remove_reference = None;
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
                    for (index, reference) in self.view.references.iter().enumerate() {
                        if draft_reference_chip(ui, reference).clicked() {
                            remove_reference = Some(index);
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
        if let Some(index) = remove_reference {
            self.view.references.remove(index);
            self.restore_composer_focus = true;
        }
    }

    pub(super) fn paint_reference_picker(&mut self, ctx: &egui::Context) {
        if let Some(reference) = self.view.reference_to_open.take() {
            self.open_reference(ctx, reference);
        }
        let current_id = match self.team_workspace.focused_member_id() {
            Some(id) => self
                .team_workspace
                .members
                .get(id)
                .and_then(|member| member.conversation_id.as_deref()),
            None => self.view.id.as_deref(),
        };
        let Some(picker) = &mut self.reference_picker else {
            return;
        };
        let current_project = self.view.project_id.as_deref().or_else(|| {
            // A draft opened from a folder can have a project even before its first send.
            let mut owners = self.projects.iter().filter(|project| {
                self.folder == project.root_path || project.extra_roots.contains(&self.folder)
            });
            let project = owners.next()?;
            owners.next().is_none().then_some(project.id.as_str())
        });
        let current_project = current_project.map(|id| {
            (
                id,
                self.projects
                    .iter()
                    .find(|project| project.id == id)
                    .map_or("", |project| project.name.as_str()),
            )
        });
        let current = picker.source == 0;
        let source_id = picker.devices.get(picker.source).map(|device| device.id.as_str());
        let selected_on_device: Vec<_> = self.view.references.iter().filter_map(|reference| {
            if current && reference.device_id.is_none() {
                return Some(reference.clone());
            }
            if !current && reference.device_id.as_deref() == source_id {
                return Some(ConversationReference::local(reference.conversation_id.clone()?, reference.title.clone()));
            }
            None
        }).collect();
        let modal = show_reference_picker(
            ctx,
            picker,
            current_id.filter(|_| current),
            current_project.filter(|_| current),
            &selected_on_device,
        );

        let dismissed = modal.should_close();
        let (close, selected) = modal.inner;
        if close || dismissed {
            self.reference_picker = None;
            self.restore_composer_focus = true;
        } else if let Some(source) = picker.next_source.take() {
            self.load_reference_candidates(ctx, source);
        } else if let Some(reference) = selected {
            if current {
                self.view.references.push(reference);
                self.reference_picker = None;
                self.restore_composer_focus = true;
            } else {
                self.pick_remote_reference(ctx, reference);
            }
        }
    }
}

pub(super) fn show_reference_picker(
    ctx: &egui::Context,
    picker: &mut ReferencePicker,
    current_id: Option<&str>,
    current_project: Option<(&str, &str)>,
    selected: &[ConversationReference],
) -> egui::ModalResponse<(bool, Option<ConversationReference>)> {
    let palette = Palette::from_context(ctx);
    let screen = ctx.content_rect();
    let width = (screen.width() - 72.).clamp(1., 700.);
    let height = (screen.height() * 0.84 - 36.).clamp(1., 604.);
    egui::Modal::new(egui::Id::new("conversation reference picker"))
        .frame(popup(palette, Margin::same(18)).corner_radius(18))
        .backdrop_color(palette.backdrop)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.set_max_height(height);
            ui.set_min_height(height);
            reference_picker_contents(ui, picker, current_id, current_project, selected)
        })
}

pub(super) fn reference_title<'a>(ui: &Ui, reference: &'a ConversationReference) -> &'a str {
    if reference.title.trim().is_empty() {
        Language::in_ui(ui).text("未命名会话")
    } else {
        &reference.title
    }
}

pub(super) fn draft_reference_chip(
    ui: &mut Ui,
    reference: &ConversationReference,
) -> egui::Response {
    let palette = Palette::of(ui);
    let title = reference_title(ui, reference);
    let label_width = ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(
                title.chars().take(120).collect(),
                FontId::proportional(12.5),
                palette.ink,
            )
            .size()
            .x
    });
    let max_width = ui.max_rect().width().clamp(1., 290.);
    let (rect, _) = ui.allocate_exact_size(
        vec2((label_width.ceil() + 62.).min(max_width), 29.),
        egui::Sense::hover(),
    );
    let remove = Rect::from_center_size(
        egui::pos2(rect.right() - 15., rect.center().y),
        vec2(25., 25.),
    );
    let base = ui.make_persistent_id(("draft reference", &reference.id));
    let response = ui.interact(remove, base.with("remove"), egui::Sense::click());
    let title_hit = Rect::from_min_max(rect.min, egui::pos2(remove.left(), rect.bottom()));
    let tooltip = reference.device_name.as_ref().map_or_else(|| title.to_owned(), |name| format!("{title} · {name}"));
    ui.interact(title_hit, base.with("title"), egui::Sense::hover())
        .on_hover_text(tooltip);
    let language = Language::in_ui(ui);
    let remove_label = language.format("移除 {name}", &[("name", title)]);
    response
        .widget_info(|| WidgetInfo::labeled(WidgetType::Button, response.enabled(), &remove_label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 9, palette.soft);
        if response.hovered() || response.has_focus() {
            painter.rect_filled(remove, 7, palette.accent_soft);
        }
        Icon::Chat.paint(
            painter,
            egui::pos2(rect.left() + 15., rect.center().y),
            palette.accent,
        );
        let x = rect.left() + 29.;
        paint_line(
            ui,
            egui::pos2(x, rect.center().y - 8.),
            title,
            12.5,
            palette.ink,
            (remove.left() - x - 4.).max(1.),
        );
        Icon::Close.paint(painter, remove.center(), palette.muted);
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(remove_label)
}

pub(super) fn reference_picker_contents(
    ui: &mut Ui,
    picker: &mut ReferencePicker,
    current_id: Option<&str>,
    current_project: Option<(&str, &str)>,
    selected: &[ConversationReference],
) -> (bool, Option<ConversationReference>) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let close = ui
        .horizontal(|ui| {
            ui.label(
                RichText::new(language.text("引用会话"))
                    .size(18.)
                    .strong()
                    .color(palette.ink),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                Icon::Close
                    .button(ui, language.text("关闭"), palette.muted)
                    .clicked()
            })
            .inner
        })
        .inner;

    ui.add_space(5.);
    if picker.devices.len() > 1 {
        egui::ScrollArea::horizontal()
            .id_salt("reference devices")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (index, device) in picker.devices.iter().enumerate() {
                        let response = ui.add_enabled(
                            !picker.linking,
                            egui::Button::selectable(index == picker.source, &device.name),
                        );
                        if response.clicked() && index != picker.source {
                            picker.next_source = Some(index);
                        }
                    }
                });
            });
        ui.add_space(8.);
    }
    let search_id = ui.make_persistent_id("reference query");
    if std::mem::take(&mut picker.focus_search) {
        ui.memory_mut(|memory| memory.request_focus(search_id));
    }
    let search_focused = ui.memory(|memory| memory.has_focus(search_id));
    let query_changed = surface(palette, palette.soft, Margin::symmetric(10, 4))
        .corner_radius(10)
        .stroke(Stroke::new(
            1.,
            if search_focused {
                palette.tint_line
            } else {
                palette.line
            },
        ))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (icon, _) = ui.allocate_exact_size(vec2(17., 24.), egui::Sense::hover());
                Icon::Search.paint(ui.painter(), icon.center(), palette.muted);
                let has_query = !picker.query.is_empty();
                let width = ui.available_width() - if has_query { 34. } else { 0. };
                let editor = TextEdit::singleline(&mut picker.query)
                    .hint_text(input::hint_text(language.text("搜索会话或项目")))
                    .font(FontId::proportional(14.))
                    .frame(false)
                    .margin(Margin::ZERO)
                    .vertical_align(Align::Center)
                    .min_size(vec2(0., 29.))
                    .desired_width(width.max(1.));
                let response =
                    input::text_edit_with_menu(ui, search_id, editor, false, || false).response;
                if has_query
                    && Icon::Close
                        .button(ui, language.text("清空搜索"), palette.muted)
                        .clicked()
                {
                    picker.query.clear();
                    ui.memory_mut(|memory| memory.request_focus(search_id));
                    return true;
                }
                response.changed()
            })
            .inner
        })
        .inner;

    ui.add_space(8.);
    if query_changed {
        picker.search_project_expansion.clear();
    }
    if picker.linking {
        reference_picker_status(ui, language.text("正在添加会话引用…"), palette.muted, true);
        return (close, None);
    }
    if let Some(error) = &picker.link_error {
        ui.colored_label(palette.danger, language.text(error));
    }
    let mut choice = None;
    match &picker.result {
        None => reference_picker_status(ui, language.text("正在加载会话…"), palette.muted, true),
        Some(Err(error)) => {
            reference_picker_status(ui, language.text(error), palette.danger, false)
        }
        Some(Ok(candidates)) => {
            let query = picker.query.trim().to_lowercase();
            let groups =
                reference_project_groups(candidates, current_id, current_project, selected, &query);
            if groups.is_empty() {
                let text = if query.is_empty() {
                    "没有可引用的会话"
                } else {
                    "没有匹配的会话"
                };
                reference_picker_status(ui, language.text(text), palette.muted, false);
            } else {
                let searching = !query.is_empty();
                let expansion = if searching {
                    &mut picker.search_project_expansion
                } else {
                    &mut picker.project_expansion
                };
                let rows: Vec<_> = groups
                    .iter()
                    .enumerate()
                    .flat_map(|(index, group)| {
                        let open = expansion
                            .get(&group.id)
                            .copied()
                            .unwrap_or(searching || index == 0);
                        std::iter::once(ReferencePickerRow::Project(group, open)).chain(
                            group
                                .sessions
                                .iter()
                                .copied()
                                .take(if open { group.sessions.len() } else { 0 })
                                .map(ReferencePickerRow::Session),
                        )
                    })
                    .collect();
                let height = ui.available_height().max(1.);
                let mut list = egui::ScrollArea::vertical()
                    .id_salt(("reference results", picker.request))
                    .scroll_source(SCROLL_SOURCE)
                    .min_scrolled_height(height)
                    .max_height(height)
                    .auto_shrink([false, false]);
                if query_changed {
                    list = list.vertical_scroll_offset(0.);
                }
                list.show_rows(ui, REFERENCE_ROW_HEIGHT, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        match row {
                            ReferencePickerRow::Project(group, open) => {
                                if reference_project_heading(ui, group, *open).clicked() {
                                    expansion.insert(group.id, !open);
                                    ui.ctx().request_repaint();
                                }
                            }
                            ReferencePickerRow::Session(item)
                                if reference_picker_row(ui, item).clicked() =>
                            {
                                choice = Some(item.reference.clone());
                            }
                            ReferencePickerRow::Session(_) => {}
                        }
                    }
                });
            }
        }
    }
    (close, choice)
}

fn reference_picker_status(ui: &mut Ui, text: &str, color: Color32, loading: bool) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 56.),
        Layout::top_down(Align::Center),
        |ui| {
            ui.add_space(15.);
            ui.horizontal(|ui| {
                if loading {
                    ui.add(egui::Spinner::new().size(13.).color(color));
                }
                ui.label(RichText::new(text).size(13.).color(color));
            });
        },
    );
}

pub(super) struct ReferenceProjectGroup<'a> {
    id: egui::Id,
    pub(super) name: &'a str,
    pub(super) current: bool,
    pub(super) sessions: Vec<&'a ReferenceCandidate>,
}

pub(super) fn reference_project_groups<'a>(
    candidates: &'a [ReferenceCandidate],
    current_id: Option<&str>,
    current_project: Option<(&str, &str)>,
    selected: &[ConversationReference],
    query: &str,
) -> Vec<ReferenceProjectGroup<'a>> {
    let mut groups = Vec::<ReferenceProjectGroup>::new();
    let mut indices = HashMap::new();
    for item in candidates {
        if current_id == Some(item.reference.id.as_str())
            || selected
                .iter()
                .any(|reference| reference.id == item.reference.id)
            || !(query.is_empty()
                || item.reference.title.to_lowercase().contains(query)
                || item.project.to_lowercase().contains(query))
        {
            continue;
        }
        let project_id = item.project_id.as_str();
        // Older remote hosts only return project names.
        let legacy = project_id.is_empty();
        let key = (
            legacy,
            if legacy {
                item.project.as_str()
            } else {
                project_id
            },
        );
        let index = *indices.entry(key).or_insert_with(|| {
            let index = groups.len();
            groups.push(ReferenceProjectGroup {
                id: egui::Id::new(key),
                name: &item.project,
                current: current_project.is_some_and(|(id, name)| {
                    if legacy {
                        !name.is_empty() && name == item.project
                    } else {
                        id == project_id
                    }
                }),
                sessions: Vec::new(),
            });
            index
        });
        groups[index].sessions.push(item);
    }
    if let Some(index) = groups.iter().position(|group| group.current) {
        groups[..=index].rotate_right(1);
    }
    groups
}

enum ReferencePickerRow<'a> {
    Project(&'a ReferenceProjectGroup<'a>, bool),
    Session(&'a ReferenceCandidate),
}

fn reference_project_heading(
    ui: &mut Ui,
    group: &ReferenceProjectGroup<'_>,
    open: bool,
) -> egui::Response {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let name = if group.name.is_empty() {
        language.text("项目")
    } else {
        group.name
    };
    let badge = group.current.then(|| language.text("当前项目"));
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), REFERENCE_ROW_HEIGHT),
        egui::Sense::hover(),
    );
    let heading = rect.shrink2(vec2(0., 4.));
    let response = ui.interact(
        heading,
        ui.make_persistent_id(group.id),
        egui::Sense::click(),
    );
    let action = if open {
        "收起 {name}"
    } else {
        "展开 {name}"
    };
    let label = language.format(action, &[("name", name)]);
    response.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::CollapsingHeader,
            response.enabled(),
            badge.map_or_else(|| label.clone(), |badge| format!("{label} · {badge}")),
        )
    });
    let painter = ui.painter();
    painter.rect_filled(
        heading,
        8,
        if response.hovered() || response.has_focus() {
            palette.accent_soft
        } else if group.current {
            palette.tint
        } else {
            palette.soft
        },
    );
    if response.has_focus() {
        painter.rect_stroke(
            heading,
            8,
            Stroke::new(1., palette.tint_line),
            StrokeKind::Inside,
        );
    }
    let origin = egui::pos2(heading.left() + 13., heading.center().y);
    let color = if group.current {
        palette.accent
    } else {
        palette.muted
    };
    let chevron = if open { Icon::Down } else { Icon::Right };
    chevron.paint(painter, origin, color);
    Icon::Folder.paint(painter, origin + vec2(20., 0.), color);
    let badge_width = badge.map_or(0., |badge| {
        let font = FontId::proportional(11.5);
        let width = ui.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(badge.to_owned(), font.clone(), color)
                .size()
                .x
        }) + 18.;
        let pill = Rect::from_center_size(
            egui::pos2(heading.right() - 10. - width / 2., origin.y),
            vec2(width, 22.),
        );
        painter.rect_filled(pill, 7, palette.accent_soft);
        painter.text(
            pill.center(),
            egui::Align2::CENTER_CENTER,
            badge,
            font,
            color,
        );
        width + 8.
    });
    paint_line(
        ui,
        origin + vec2(38., -9.),
        name,
        14.,
        palette.ink,
        (heading.width() - 63. - badge_width).max(1.),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

const REFERENCE_ROW_HEIGHT: f32 = 42.;

pub(super) fn reference_picker_row(ui: &mut Ui, item: &ReferenceCandidate) -> egui::Response {
    let palette = Palette::of(ui);
    let title = reference_title(ui, &item.reference);
    let accessible_label = if item.project.is_empty() {
        title.to_owned()
    } else {
        format!("{title} · {}", item.project)
    };
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), REFERENCE_ROW_HEIGHT),
        egui::Sense::hover(),
    );
    let response = ui.interact(
        rect,
        ui.make_persistent_id(&item.reference.id),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, response.enabled(), &accessible_label)
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() || response.has_focus() {
            painter.rect_filled(rect, 10, palette.tint);
        }
        if response.has_focus() {
            painter.rect_stroke(
                rect,
                10,
                Stroke::new(1., palette.tint_line),
                StrokeKind::Inside,
            );
        }

        let tile = Rect::from_center_size(
            egui::pos2(rect.left() + 25., rect.center().y),
            vec2(32., 32.),
        );
        painter.rect_filled(tile, 9, palette.soft);
        paint_provider_logo(
            ui,
            item.provider,
            Rect::from_center_size(tile.center(), vec2(17., 17.)),
        );

        let x = tile.right() + 10.;
        let width = (rect.right() - x - 36.).max(1.);
        paint_line(
            ui,
            egui::pos2(x, rect.center().y - 9.),
            title,
            14.,
            palette.ink,
            width,
        );
        if response.hovered() || response.has_focus() {
            Icon::Plus.paint(
                painter,
                egui::pos2(rect.right() - 17., rect.center().y),
                palette.accent,
            );
        }
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(accessible_label)
}

pub(super) fn typing_pulse_intensity(events: &[egui::Event], composing: bool) -> Option<f32> {
    use egui::{Event, ImeEvent, Key, Modifiers};

    let inserts_characters = |text: &str| !text.is_empty() && text != "\n" && text != "\r";
    if events
        .iter()
        .any(|event| matches!(event, Event::Ime(ImeEvent::Commit(text)) if inserts_characters(text)))
    {
        return Some(1.);
    }
    // A preedit can mutate the text buffer, including when the candidate is cleared.
    if composing
        || events.iter().any(|event| {
            matches!(event, Event::Ime(ImeEvent::Preedit(_) | ImeEvent::Commit(_)))
        })
    {
        return None;
    }
    events.iter().find_map(|event| match event {
        Event::Text(text) if inserts_characters(text) => Some(1.),
        Event::Paste(text) if !text.is_empty() => Some(1.),
        Event::Cut => Some(-0.35),
        Event::Key {
            key: Key::Backspace | Key::Delete,
            pressed: true,
            ..
        } => Some(-0.35),
        Event::Key {
            key: Key::Enter,
            pressed: true,
            modifiers,
            ..
        } if *modifiers == Modifiers::SHIFT => Some(1.),
        _ => None,
    })
}

pub(super) fn composer_input<R>(
    ui: &mut Ui,
    id: egui::Id,
    max_height: f32,
    composing: bool,
    render: impl FnOnce(&mut Ui) -> R,
) -> R {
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
            .show(ui, render)
            .inner
    })
    .inner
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

pub(super) fn routing_group_dropdown(
    ui: &mut Ui,
    id: egui::Id,
    open: &mut bool,
    config: &RoutingConfig,
    mode: SessionRoutingMode,
    group_id: Option<&str>,
) -> Option<(SessionRoutingMode, Option<String>)> {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let global_group = config.active_group();
    let inherit_label = global_group.map_or_else(
        || language.text("关闭（跟随全局）").to_owned(),
        |group| language.format("跟随全局（{group}）", &[("group", &group.name)]),
    );
    let off_label = language.text("本会话关闭");
    let off_selected = mode == SessionRoutingMode::Off && global_group.is_some();
    let inherit_selected = mode != SessionRoutingMode::Group && !off_selected;
    let (dedicated_group, missing_label) = if mode == SessionRoutingMode::Group {
        match config.resolve_group(mode, group_id) {
            ResolvedSessionRouting::Active(group) => (Some(group), None),
            ResolvedSessionRouting::MissingGroup { group_id } => (
                None,
                Some(language.format("{group}（已删除）", &[("group", &group_id)])),
            ),
            ResolvedSessionRouting::Disabled => {
                (None, Some(language.text("未找到路由组").to_owned()))
            }
        }
    } else {
        (None, None)
    };
    let selected_label = if let Some(group) = dedicated_group {
        routing_group_label(language, group)
    } else if let Some(label) = &missing_label {
        label.clone()
    } else if off_selected {
        off_label.to_owned()
    } else {
        inherit_label.clone()
    };
    let mut atoms = egui::Atoms::new((
        RichText::new(&selected_label).color(palette.ink),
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
        let max_menu_height = 220.;
        let choices = config.groups.len()
            + 1
            + usize::from(global_group.is_some())
            + usize::from(missing_label.is_some());
        let estimated_height = (choices as f32 * 33. + 14.).min(max_menu_height);
        let space_below = (screen.bottom() - trigger_rect.bottom() - 12.).max(0.);
        let space_above = (trigger_rect.top() - screen.top() - 12.).max(0.);
        let (menu_pos, pivot, space) = if space_below >= estimated_height || space_below >= space_above
        {
            (
                trigger_rect.left_bottom() + vec2(0., 4.),
                egui::Align2::LEFT_TOP,
                space_below,
            )
        } else {
            (
                trigger_rect.left_top() - vec2(0., 4.),
                egui::Align2::LEFT_BOTTOM,
                space_above,
            )
        };
        let menu_width = (trigger_rect.width() - 8.).max(0.);
        let area = egui::Area::new(id.with("menu"))
            .order(egui::Order::Foreground)
            .pivot(pivot)
            .fixed_pos(menu_pos)
            .constrain_to(screen)
            .show(ui.ctx(), |ui| {
                popup(palette, Margin::same(4))
                    .show(ui, |ui| {
                        ui.set_width(menu_width);
                        egui::ScrollArea::vertical()
                            .scroll_source(SCROLL_SOURCE)
                            .max_height(space.clamp(38., max_menu_height))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if model_row(ui, &inherit_label, inherit_selected) {
                                    chosen = Some((SessionRoutingMode::Inherit, None));
                                    *open = false;
                                }
                                if global_group.is_some() && model_row(ui, off_label, off_selected)
                                {
                                    chosen = Some((SessionRoutingMode::Off, None));
                                    *open = false;
                                }
                                if !config.groups.is_empty() || missing_label.is_some() {
                                    ui.separator();
                                }
                                for group in &config.groups {
                                    let label = routing_group_label(language, group);
                                    let selected = dedicated_group
                                        .is_some_and(|current| current.id == group.id);
                                    if model_row(ui, &label, selected) {
                                        chosen =
                                            Some((SessionRoutingMode::Group, Some(group.id.clone())));
                                        *open = false;
                                    }
                                }
                                if let Some(label) = &missing_label && model_row(ui, label, true) {
                                    *open = false;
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

fn routing_group_label(language: Language, group: &RoutingGroup) -> String {
    let count = group.rules.iter().filter(|rule| rule.enabled).count();
    language.format(
        "{group}（{count} 条规则）",
        &[("group", &group.name), ("count", &count.to_string())],
    )
}

fn permission_row(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    description: Option<&str>,
    selected: bool,
    high_risk: bool,
) -> bool {
    let palette = Palette::of(ui);
    let bg_idx = ui.painter().add(egui::Shape::Noop);
    let badge_bg = if high_risk && selected {
        palette.danger.gamma_multiply(0.14)
    } else if selected {
        palette.accent.gamma_multiply(0.14)
    } else {
        palette.soft
    };
    let icon_color = if high_risk {
        palette.danger
    } else if selected {
        palette.accent
    } else {
        palette.muted
    };
    let check_color = if high_risk {
        palette.danger
    } else {
        palette.accent
    };

    let inner = egui::Frame::new()
        .inner_margin(Margin::symmetric(9, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.;
                let (badge_rect, _) = ui.allocate_exact_size(vec2(26., 26.), egui::Sense::hover());
                ui.painter().rect_filled(badge_rect, 7., badge_bg);
                icon.paint(ui.painter(), badge_rect.center(), icon_color);

                let text_width = (ui.available_width() - if selected { 24. } else { 4. }).max(60.);
                ui.allocate_ui_with_layout(
                    vec2(text_width, 0.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 2.;
                        let mut title = RichText::new(label).color(palette.ink).size(13.5);
                        if selected {
                            title = title.strong();
                        }
                        ui.add(egui::Label::new(title).wrap());
                        if let Some(desc) = description {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(desc).color(palette.muted).size(11.5),
                                )
                                .wrap(),
                            );
                        }
                    },
                );

                if selected {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let (check_rect, _) =
                            ui.allocate_exact_size(vec2(16., 18.), egui::Sense::hover());
                        Icon::Check.paint(ui.painter(), check_rect.center(), check_color);
                    });
                }
            });
        });

    let rect = inner.response.rect;
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("permission_row", label)),
        egui::Sense::click(),
    );
    let hovered = response.hovered() || response.has_focus();
    let (fill, stroke) = if selected && high_risk {
        (
            palette.danger_surface,
            egui::Stroke::new(1., palette.danger.gamma_multiply(0.32)),
        )
    } else if selected {
        (palette.tint, egui::Stroke::new(1., palette.tint_line))
    } else if hovered {
        (palette.soft, egui::Stroke::NONE)
    } else {
        (Color32::TRANSPARENT, egui::Stroke::NONE)
    };
    ui.painter().set(
        bg_idx,
        egui::Shape::rect_filled(rect, 10., fill),
    );
    if stroke != egui::Stroke::NONE {
        ui.painter().rect_stroke(
            rect,
            10.,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}
