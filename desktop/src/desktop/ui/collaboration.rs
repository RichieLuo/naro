//! Clean, native-feeling Smart Teams UI for Naro Desktop.
use super::*;
use crate::desktop::collaboration::{self as helpers, options};
use serde_json::json;
use std::sync::Arc;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(in crate::desktop) struct HelperForms {
    questions: HashMap<String, QuestionDraft>,
}

struct BarInteraction {
    configure_clicked: bool,
    toggle_clicked: bool,
}

impl Desktop {
    fn active_team_state(&self) -> (Vec<Arc<helpers::Collaboration>>, bool, Vec<helpers::Profile>) {
        let selected = self.collaborations.selected(
            self.view.provider,
            self.view.id.as_deref(),
            self.view.run.as_deref(),
        );
        let session_authorized = selected.iter().any(|run| {
            run.scope == "session"
                && run.authorization.enabled
                && !matches!(run.status.as_str(), "stopped" | "stopping")
        });
        let confirmed = self
            .view
            .helper_authorization
            .confirmed
            .as_ref()
            .is_some_and(|a| a.enabled && !a.profiles.is_empty());
        let active =
            (confirmed || session_authorized) && !self.view.helper_authorization.disable_next_turn;

        let profiles = if let Some(conf) = &self.view.helper_authorization.confirmed {
            conf.profiles.clone()
        } else if let Some(run) = selected
            .iter()
            .rev()
            .find(|r| r.scope == "session" && r.authorization.enabled)
        {
            run.authorization.profiles.clone()
        } else {
            self.collaborations.saved_profiles.clone()
        };
        (selected, active, profiles)
    }

    /// Merge Desktop's live `self.models` catalog (identical to the composer)
    /// with the collaboration API catalog so every engine's models and native
    /// permission modes (including Antigravity's Auto mode) always stay in sync.
    fn merged_catalogs(&self) -> HashMap<String, options::Catalog> {
        let mut out = HashMap::new();
        for (provider, catalog) in &self.models {
            if let Ok(value) = serde_json::to_value(catalog)
                && let Ok(parsed) = serde_json::from_value::<options::Catalog>(value)
            {
                out.insert(options::provider_name(*provider).to_owned(), parsed);
            }
        }
        for (key, result) in &self.collaborations.catalogs {
            let Ok(remote) = result else { continue };
            match out.get_mut(key) {
                None => {
                    out.insert(key.clone(), remote.clone());
                }
                Some(existing) => {
                    if existing.models.is_empty() && !remote.models.is_empty() {
                        existing.models = remote.models.clone();
                    }
                    if remote.permission_modes.len() > existing.permission_modes.len() {
                        existing.permission_modes = remote.permission_modes.clone();
                    } else {
                        for mode in &remote.permission_modes {
                            if !existing.permission_modes.iter().any(|m| m.id == mode.id) {
                                existing.permission_modes.push(mode.clone());
                            }
                        }
                    }
                }
            }
        }
        out
    }

    pub(super) fn composer_collaboration(&mut self, ui: &mut Ui) {
        if self.collaborations.disabled_for(
            self.view.provider,
            self.view.id.as_deref(),
            self.view.run.as_deref(),
        ) {
            self.view.helper_authorization.disable_next_turn = true;
        }
        let (selected, active, active_profiles) = self.active_team_state();
        if !active {
            return;
        }
        let bar = smart_teams_active_strip(
            ui,
            &active_profiles,
            self.collaborations.access_revoked,
        );
        if bar.toggle_clicked && !self.collaborations.access_revoked {
            self.view.helper_authorization.disable();
            for run in &selected {
                self.collaborations
                    .action(ui.ctx(), &run.id, json!({"action": "stop"}));
            }
        } else if bar.configure_clicked && !self.collaborations.access_revoked {
            self.open_team_panel(ui.ctx(), &active_profiles);
        }
        ui.add_space(6.);
    }

    pub(super) fn composer_collaboration_button(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let (_, active, active_profiles) = self.active_team_state();
        let disabled = self.collaborations.access_revoked;
        let clicked = if active {
            let count = active_profiles.len().max(1);
            let label = format!("{count}");
            let galley = ui.fonts_mut(|f| {
                f.layout_no_wrap(label, FontId::proportional(11.5), palette.accent)
            });
            let width = (30. + galley.size().x + 8.).max(44.);
            let (rect, response) =
                ui.allocate_exact_size(vec2(width, 28.), egui::Sense::click());
            let fill = if response.hovered() {
                palette.tint
            } else {
                palette.soft
            };
            ui.painter().rect(
                rect,
                8.,
                fill,
                Stroke::new(1., palette.tint_line),
                StrokeKind::Inside,
            );
            Icon::Agent.paint(
                ui.painter(),
                egui::pos2(rect.left() + 14., rect.center().y),
                palette.accent,
            );
            ui.painter().galley(
                egui::pos2(rect.left() + 26., rect.center().y - galley.size().y * 0.5),
                galley,
                palette.accent,
            );
            response
                .on_hover_text("智能团队已开启 · 点击管理")
                .clicked()
        } else {
            composer_tool(
                ui,
                Icon::Agent,
                if disabled {
                    "智能团队（远程访问已关闭）"
                } else {
                    "智能团队"
                },
                palette.muted,
            )
            .clicked()
        };
        if clicked && !disabled {
            self.open_team_panel(ui.ctx(), &active_profiles);
        }
    }

    pub(super) fn paint_collaboration_modal(&mut self, ctx: &egui::Context) {
        if !self.view.helper_authorization.open {
            return;
        }
        self.collaborations.load_options(ctx, false);
        let palette = Palette::from_context(ctx);
        let screen = ctx.content_rect();
        let width = 548.0_f32.min((screen.width() - 32.).max(320.));
        let (selected, active, _) = self.active_team_state();
        let catalogs = self.merged_catalogs();
        let spinning = !self.collaborations.models_pending.is_empty();
        let mut model_requests = Vec::new();
        let mut should_close = false;
        let mut should_save = false;
        let mut should_disable = false;
        let mut refresh_models = false;

        let modal = egui::Modal::new(egui::Id::new("smart team modal"))
            .frame(popup(palette, Margin::same(0)).corner_radius(18))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.;

                // Crisp header matching Naro native dialogs
                egui::Frame::new()
                    .fill(palette.paper)
                    .inner_margin(Margin {
                        left: 22,
                        right: 16,
                        top: 18,
                        bottom: 14,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("智能团队")
                                        .size(18.)
                                        .strong()
                                        .color(palette.ink),
                                );
                                ui.add_space(3.);
                                ui.label(
                                    RichText::new("主 AI 按需分配任务给团队成员，支持并行协作")
                                        .size(12.2)
                                        .color(palette.muted),
                                );
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                ui.spacing_mut().item_spacing.x = 4.;
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("×").size(18.).color(palette.muted),
                                        )
                                        .frame(false)
                                        .min_size(vec2(30., 29.)),
                                    )
                                    .on_hover_text("关闭")
                                    .clicked()
                                {
                                    should_close = true;
                                }
                                if Icon::refresh_button(ui, "刷新模型目录", palette.muted, spinning)
                                    .clicked()
                                {
                                    refresh_models = true;
                                }
                            });
                        });
                    });

                paint_divider(ui, palette.line);

                // Subtle canvas body with pure white member cards
                let max_body_height = (screen.height() - 210.).clamp(240., 540.);
                egui::Frame::new().fill(palette.canvas).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("smart team modal body", self.epoch))
                        .auto_shrink([false, true])
                        .max_height(max_body_height)
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .inner_margin(Margin {
                                    left: 20,
                                    right: 20,
                                    top: 16,
                                    bottom: 16,
                                })
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 12.;

                                    let mut remove_idx = None;
                                    let count = self
                                        .view
                                        .helper_authorization
                                        .authorization
                                        .profiles
                                        .len();
                                    for (idx, profile) in self
                                        .view
                                        .helper_authorization
                                        .authorization
                                        .profiles
                                        .iter_mut()
                                        .enumerate()
                                    {
                                        ui.push_id(&profile.id.clone(), |ui| {
                                            egui::Frame::new()
                                                .fill(palette.paper)
                                                .stroke(Stroke::new(1., palette.line))
                                                .corner_radius(14.)
                                                .inner_margin(Margin::same(16))
                                                .show(ui, |ui| {
                                                    ui.set_width(ui.available_width());
                                                    ui.spacing_mut().item_spacing.y = 11.;

                                                    // Card header: dot + name | mode segmented pill + remove
                                                    ui.horizontal(|ui| {
                                                        let dot_color = engine_color(
                                                            &profile.provider,
                                                            palette,
                                                        );
                                                        let (dot_rect, _) = ui.allocate_exact_size(
                                                            vec2(9., 9.),
                                                            egui::Sense::hover(),
                                                        );
                                                        ui.painter().circle_filled(
                                                            dot_rect.center(),
                                                            4.5,
                                                            dot_color,
                                                        );
                                                        ui.label(
                                                            RichText::new(profile.display_name())
                                                                .size(14.5)
                                                                .strong()
                                                                .color(palette.ink),
                                                        );

                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(
                                                                egui::Align::Center,
                                                            ),
                                                            |ui| {
                                                                ui.spacing_mut().item_spacing.x = 8.;
                                                                if count > 1
                                                                    && ui
                                                                        .add(
                                                                            Button::new(
                                                                                RichText::new("移除")
                                                                                    .size(12.)
                                                                                    .color(
                                                                                        palette
                                                                                            .danger,
                                                                                    ),
                                                                            )
                                                                            .frame(false),
                                                                        )
                                                                        .clicked()
                                                                {
                                                                    remove_idx = Some(idx);
                                                                }
                                                                mode_segmented_toggle(
                                                                    ui,
                                                                    &mut profile.read_only,
                                                                    &mut profile.permission_mode,
                                                                );
                                                            },
                                                        );
                                                    });

                                                    member_editor_fields(
                                                        ui,
                                                        profile,
                                                        &catalogs,
                                                        &mut model_requests,
                                                    );
                                                });
                                        });
                                    }
                                    if let Some(idx) = remove_idx {
                                        self.view
                                            .helper_authorization
                                            .authorization
                                            .profiles
                                            .remove(idx);
                                    }

                                    let add_btn = Button::new(
                                        RichText::new("+ 添加团队成员")
                                            .size(13.)
                                            .color(palette.accent)
                                            .strong(),
                                    )
                                    .min_size(vec2(ui.available_width(), 38.))
                                    .fill(palette.paper)
                                    .stroke(Stroke::new(1., palette.tint_line))
                                    .corner_radius(11.);
                                    if ui.add(add_btn).clicked() {
                                        let used: Vec<_> = self
                                            .view
                                            .helper_authorization
                                            .authorization
                                            .profiles
                                            .iter()
                                            .map(|p| p.provider.as_str())
                                            .collect();
                                        let next = default_next_provider(&used, self.view.provider);
                                        self.view
                                            .helper_authorization
                                            .authorization
                                            .profiles
                                            .push(helpers::Profile::new_for(next));
                                    }

                                    if let Err(err) = self.collaborations.validate(
                                        &self.view.helper_authorization.authorization,
                                        self.view.provider,
                                    ) {
                                        ui.label(
                                            RichText::new(err).small().color(palette.danger),
                                        );
                                    }
                                    if let Some(err) = &self.collaborations.profile_error {
                                        ui.label(
                                            RichText::new(err).small().color(palette.danger),
                                        );
                                    }
                                });
                        });
                });

                paint_divider(ui, palette.line);

                // Pinned Footer on pure white surface
                let valid = self
                    .collaborations
                    .validate(
                        &self.view.helper_authorization.authorization,
                        self.view.provider,
                    )
                    .is_ok();
                egui::Frame::new()
                    .fill(palette.paper)
                    .inner_margin(Margin {
                        left: 22,
                        right: 22,
                        top: 14,
                        bottom: 16,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            // Segmented scope selector
                            egui::Frame::new()
                                .fill(palette.soft)
                                .corner_radius(9.)
                                .inner_margin(Margin::same(3))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.;
                                    for (val, label) in
                                        [("session", "当前会话"), ("turn", "仅本轮")]
                                    {
                                        let is_selected =
                                            self.view.helper_authorization.authorization.scope
                                                == val;
                                        let btn = Button::new(
                                            RichText::new(label).size(12.2).color(if is_selected {
                                                palette.ink
                                            } else {
                                                palette.muted
                                            }),
                                        )
                                        .fill(if is_selected {
                                            palette.paper
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(if is_selected {
                                            Stroke::new(1., palette.line)
                                        } else {
                                            Stroke::NONE
                                        })
                                        .corner_radius(7.)
                                        .min_size(vec2(66., 26.));
                                        if ui.add(btn).clicked() {
                                            self.view.helper_authorization.authorization.scope =
                                                val.into();
                                        }
                                    }
                                });

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.;
                                let save_clicked = solid(
                                    ui,
                                    if valid { palette.accent } else { palette.soft },
                                    if valid {
                                        palette.accent_hover
                                    } else {
                                        palette.soft
                                    },
                                    |ui| {
                                        ui.add_enabled(
                                            valid,
                                            Button::new(
                                                RichText::new("保存并启用")
                                                    .size(13.)
                                                    .strong()
                                                    .color(if valid {
                                                        palette.on_accent
                                                    } else {
                                                        palette.muted
                                                    }),
                                            )
                                            .corner_radius(9.)
                                            .min_size(vec2(98., 34.)),
                                        )
                                    },
                                )
                                .clicked();
                                if save_clicked {
                                    should_save = true;
                                }

                                let cancel_btn = Button::new(
                                    RichText::new("取消").size(13.).color(palette.ink),
                                )
                                .fill(palette.paper)
                                .stroke(Stroke::new(1., palette.line))
                                .corner_radius(9.)
                                .min_size(vec2(66., 34.));
                                if ui.add(cancel_btn).clicked() {
                                    should_close = true;
                                }

                                if active {
                                    let off_btn = Button::new(
                                        RichText::new("关闭协作")
                                            .size(12.5)
                                            .color(palette.danger),
                                    )
                                    .frame(false);
                                    if ui.add(off_btn).clicked() {
                                        should_disable = true;
                                    }
                                }
                            });
                        });
                    });
            });

        if refresh_models {
            self.collaborations.load_options(ctx, true);
            for provider in ["claude", "codex", "antigravity"] {
                self.collaborations.load_models(ctx, provider, true);
            }
        }
        for provider in model_requests {
            self.collaborations.load_models(ctx, &provider, false);
        }

        if should_save {
            let profiles = self.view.helper_authorization.authorization.profiles.clone();
            let scope = self.view.helper_authorization.authorization.scope.clone();
            self.collaborations.sync_profiles(ctx, &profiles);
            self.collaborations.confirm_for(
                self.view.provider,
                self.view.id.as_deref(),
                self.view.run.as_deref(),
            );
            self.view.helper_authorization.enable_with(profiles, scope);
            self.view.helper_authorization.open = false;
            self.restore_composer_focus = true;
        } else if should_disable {
            self.view.helper_authorization.disable();
            for run in &selected {
                self.collaborations
                    .action(ctx, &run.id, json!({"action": "stop"}));
            }
            self.restore_composer_focus = true;
        } else if should_close || modal.should_close() {
            self.view.helper_authorization.open = false;
            self.restore_composer_focus = true;
        }
    }

    fn open_team_panel(&mut self, ctx: &egui::Context, active_profiles: &[helpers::Profile]) {
        self.collaborations.load_options(ctx, false);
        if self.view.helper_authorization.authorization.profiles.is_empty() {
            if !active_profiles.is_empty() {
                self.view.helper_authorization.authorization.profiles = active_profiles.to_vec();
            } else {
                let next = default_next_provider(&[], self.view.provider);
                self.view.helper_authorization.authorization.profiles =
                    vec![helpers::Profile::new_for(next)];
            }
        }
        if self.view.helper_authorization.authorization.scope.is_empty() {
            self.view.helper_authorization.authorization.scope = "session".into();
        }
        self.view.helper_authorization.open = true;
    }

    pub(super) fn conversation_collaboration(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let selected = self.collaborations.selected(
            self.view.provider,
            self.view.id.as_deref(),
            self.view.run.as_deref(),
        );
        let visible_runs: Vec<_> = selected
            .into_iter()
            .filter(|run| !run.helpers.is_empty() || run.error.is_some())
            .collect();
        if visible_runs.is_empty() {
            return;
        }

        for run in visible_runs {
            ui.push_id(("smart team activity", &run.id), |ui| {
                let active_count = run.helpers.iter().filter(|h| h.active()).count();
                ui.horizontal(|ui| {
                    let heading = if active_count > 0 {
                        format!("智能团队 · {active_count} 项进行中")
                    } else {
                        format!("智能团队 · {} 项记录", run.helpers.len())
                    };
                    ui.label(RichText::new(heading).small().strong().color(palette.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if active_count > 0
                            && run.can_stop()
                            && ui
                                .add_enabled(
                                    self.collaborations.can_control(&run.id),
                                    Button::new(
                                        RichText::new("全部停止").small().color(palette.danger),
                                    )
                                    .small(),
                                )
                                .clicked()
                        {
                            self.view.helper_authorization.disable();
                            self.collaborations
                                .action(ui.ctx(), &run.id, json!({"action": "stop"}));
                        }
                    });
                });
                ui.add_space(4.);

                if let Some(error) = &run.error {
                    ui.label(RichText::new(error).small().color(palette.danger));
                }

                for helper in &run.helpers {
                    ui.push_id(&helper.id, |ui| {
                        surface(palette, palette.soft, Margin::same(12)).show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let dot_color = engine_color(&helper.profile.provider, palette);
                                let (dot_rect, _) =
                                    ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
                                ui.painter().circle_filled(dot_rect.center(), 4., dot_color);
                                ui.label(
                                    RichText::new(helper.profile.display_name())
                                        .strong()
                                        .size(13.5)
                                        .color(palette.ink),
                                );
                                let model_text = helper
                                    .reported_model
                                    .as_deref()
                                    .or(helper.profile.model.as_deref())
                                    .unwrap_or_else(|| {
                                        options::provider_label(&helper.profile.provider)
                                    });
                                ui.label(
                                    RichText::new(model_text)
                                        .small()
                                        .color(palette.muted)
                                        .background_color(palette.paper),
                                );
                                let status_color = match helper.status.as_str() {
                                    "completed" => palette.added,
                                    "failed" => palette.danger,
                                    "waiting_approval" | "waiting_question" => palette.approval,
                                    "running" | "starting" => palette.accent,
                                    _ => palette.muted,
                                };
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if helper.active()
                                            && helper.status != "stopping"
                                            && ui
                                                .add_enabled(
                                                    self.collaborations.can_control(&run.id),
                                                    Button::new(
                                                        RichText::new("停止")
                                                            .small()
                                                            .color(palette.danger),
                                                    )
                                                    .small(),
                                                )
                                                .clicked()
                                        {
                                            self.collaborations.action(
                                                ui.ctx(),
                                                &run.id,
                                                json!({"action": "stop_helper", "helper_id": helper.id}),
                                            );
                                        }
                                        ui.label(
                                            RichText::new(helpers::status_label(&helper.status))
                                                .small()
                                                .strong()
                                                .color(status_color),
                                        );
                                    },
                                );
                            });

                            if !helper.goal.is_empty() {
                                ui.add_space(4.);
                                ui.add(
                                    Label::new(RichText::new(&helper.goal).color(palette.ink))
                                        .wrap()
                                        .selectable(true),
                                );
                            }

                            if let Some(error) = &helper.error {
                                ui.add_space(4.);
                                ui.label(RichText::new(error).small().color(palette.danger));
                            }

                            self.helper_pending(ui, &run, helper);

                            if !helper.output.is_empty() {
                                ui.add_space(6.);
                                ui.separator();
                                ui.add_space(4.);
                                ui.add(
                                    Label::new(RichText::new(&helper.output).color(palette.ink))
                                        .wrap()
                                        .selectable(true),
                                );
                            }

                            if let Some(last) = helper.attempts.last()
                                && !last.changes.is_empty()
                            {
                                ui.add_space(6.);
                                egui::CollapsingHeader::new(format!(
                                    "文件改动（{}）",
                                    last.changes.len()
                                ))
                                .id_salt(("helper diffs", &helper.id))
                                .show(ui, |ui| {
                                    for change in &last.changes {
                                        let kind_label = match change.kind.as_str() {
                                            "added" => "新增",
                                            "deleted" => "删除",
                                            _ => "修改",
                                        };
                                        egui::CollapsingHeader::new(format!(
                                            "[{kind_label}] {}",
                                            change.path
                                        ))
                                        .id_salt(("diff", &helper.id, &change.path))
                                        .show(ui, |ui| {
                                            if let Some(before) = &change.before {
                                                ui.label(
                                                    RichText::new("修改前")
                                                        .small()
                                                        .color(palette.muted),
                                                );
                                                ui.add(
                                                    Label::new(RichText::new(before).monospace())
                                                        .wrap()
                                                        .selectable(true),
                                                );
                                            }
                                            if let Some(after) = &change.after {
                                                ui.label(
                                                    RichText::new("修改后")
                                                        .small()
                                                        .color(palette.muted),
                                                );
                                                ui.add(
                                                    Label::new(RichText::new(after).monospace())
                                                        .wrap()
                                                        .selectable(true),
                                                );
                                            }
                                        });
                                    }
                                });
                            }
                        });
                        ui.add_space(6.);
                    });
                }
                ui.add_space(6.);
            });
        }
    }

    fn helper_pending(
        &mut self,
        ui: &mut Ui,
        run: &helpers::Collaboration,
        helper: &helpers::Helper,
    ) {
        let palette = Palette::of(ui);
        let ready = self.collaborations.can_act(&run.id) && !self.collaborations.access_revoked;
        if helper.status == "waiting_approval" && !helper.approval.is_null() {
            if let Ok(approval) = serde_json::from_value::<Approval>(helper.approval.clone()) {
                ui.add_space(6.);
                surface(palette, palette.tint, Margin::same(9)).show(ui, |ui| {
                    ui.strong(format!("需要审批 · {}", approval.title));
                    if !approval.details.is_empty() {
                        ui.add(
                            Label::new(RichText::new(&approval.details).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    }
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        if approval.options.is_empty() {
                            if ui
                                .add_enabled(
                                    ready,
                                    Button::new(RichText::new("允许").color(palette.on_accent))
                                        .fill(palette.accent),
                                )
                                .clicked()
                            {
                                self.collaborations.action(
                                    ui.ctx(),
                                    &run.id,
                                    json!({"action": "approve", "helper_id": helper.id, "approval_id": approval.id, "allow": true}),
                                );
                            }
                            if ui.add_enabled(ready, Button::new("拒绝")).clicked() {
                                self.collaborations.action(
                                    ui.ctx(),
                                    &run.id,
                                    json!({"action": "approve", "helper_id": helper.id, "approval_id": approval.id, "allow": false}),
                                );
                            }
                        } else {
                            for option in &approval.options {
                                let is_reject = matches!(
                                    option.kind.as_str(),
                                    "reject_once" | "reject_always"
                                );
                                let btn = if is_reject {
                                    Button::new(&option.label)
                                } else {
                                    Button::new(
                                        RichText::new(&option.label).color(palette.on_accent),
                                    )
                                    .fill(palette.accent)
                                };
                                if ui.add_enabled(ready, btn).clicked() {
                                    self.collaborations.action(
                                        ui.ctx(),
                                        &run.id,
                                        json!({"action": "approve", "helper_id": helper.id, "approval_id": approval.id, "option_id": option.id}),
                                    );
                                }
                            }
                        }
                    });
                });
            }
        }
        if helper.status == "waiting_question" && !helper.question.is_null() {
            if let Ok(question) =
                serde_json::from_value::<crate::service::QuestionRequest>(helper.question.clone())
            {
                ui.add_space(6.);
                surface(palette, palette.tint, Margin::same(9)).show(ui, |ui| {
                    let mut answers = QuestionAnswers::new();
                    let mut valid = !question.questions.is_empty();
                    for item in &question.questions {
                        let key = format!("{}:{}:{}:{}", run.id, helper.id, question.id, item.id);
                        let mut draft = self
                            .view
                            .helper_forms
                            .questions
                            .remove(&key)
                            .unwrap_or_else(|| QuestionDraft {
                                use_custom: item.options.is_empty() && item.allow_custom,
                                ..Default::default()
                            });
                        ui.push_id((&question.id, &item.id), |ui| draft.show(ui, item));
                        let values = draft.answers(item);
                        valid &= item.accepts(&values);
                        answers.insert(item.id.clone(), values);
                        self.view.helper_forms.questions.insert(key, draft);
                    }
                    if ui
                        .add_enabled(
                            ready && valid,
                            Button::new(RichText::new("提交回答").color(palette.on_accent))
                                .fill(palette.accent),
                        )
                        .clicked()
                    {
                        self.collaborations.action(
                            ui.ctx(),
                            &run.id,
                            json!({"action": "answer", "helper_id": helper.id, "question_id": question.id, "answers": answers}),
                        );
                    }
                });
            }
        }
    }
}

fn mode_segmented_toggle(
    ui: &mut Ui,
    read_only: &mut bool,
    permission_mode: &mut Option<String>,
) {
    let palette = Palette::of(ui);
    egui::Frame::new()
        .fill(palette.soft)
        .corner_radius(8.)
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            for (is_ro, label) in [(false, "可读写"), (true, "仅审查")] {
                let selected = *read_only == is_ro;
                let btn = Button::new(RichText::new(label).size(11.5).color(if selected {
                    palette.ink
                } else {
                    palette.muted
                }))
                .fill(if selected {
                    palette.paper
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(if selected {
                    Stroke::new(1., palette.line)
                } else {
                    Stroke::NONE
                })
                .corner_radius(6.)
                .min_size(vec2(48., 22.));
                if ui.add(btn).clicked() && *read_only != is_ro {
                    *read_only = is_ro;
                    if is_ro {
                        *permission_mode = None;
                    }
                }
            }
        });
}

fn paint_divider(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0., color);
}

fn default_next_provider(used: &[&str], current: Provider) -> &'static str {
    let current_name = options::provider_name(current);
    let order = ["claude", "codex", "antigravity"];
    order
        .iter()
        .copied()
        .find(|&p| p != current_name && !used.contains(&p))
        .or_else(|| order.iter().copied().find(|&p| p != current_name))
        .unwrap_or("claude")
}

fn engine_color(provider: &str, palette: Palette) -> Color32 {
    match provider {
        "claude" => Color32::from_rgb(217, 119, 87),
        "codex" => Color32::from_rgb(16, 163, 127),
        "antigravity" => Color32::from_rgb(66, 133, 244),
        _ => palette.accent,
    }
}

fn smart_teams_active_strip(
    ui: &mut Ui,
    profiles: &[helpers::Profile],
    disabled: bool,
) -> BarInteraction {
    let palette = Palette::of(ui);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.), egui::Sense::click());
    let close_rect = Rect::from_center_size(
        rect.right_center() - vec2(15., 0.),
        vec2(20., 20.),
    );
    let close_hit = close_rect.expand(4.);
    let click_pos = response.interact_pointer_pos();
    let toggle_clicked = response.clicked() && click_pos.is_some_and(|pos| close_hit.contains(pos));
    let configure_clicked = response.clicked() && !toggle_clicked;

    let border = if response.hovered() {
        palette.accent
    } else {
        palette.tint_line
    };
    ui.painter()
        .rect(rect, 9., palette.tint, Stroke::new(1., border), StrokeKind::Inside);

    Icon::Agent.paint(
        ui.painter(),
        rect.left_center() + vec2(15., 0.),
        palette.accent,
    );

    let title_x = rect.left() + 28.;
    let title_galley = ui.fonts_mut(|f| {
        f.layout_no_wrap("智能团队".into(), FontId::proportional(12.), palette.accent)
    });
    ui.painter().galley(
        egui::pos2(title_x, rect.center().y - title_galley.size().y * 0.5),
        title_galley.clone(),
        palette.accent,
    );

    // Right: "管理" + close ×
    let hover_close = response
        .hover_pos()
        .is_some_and(|pos| close_hit.contains(pos));
    if hover_close && !disabled {
        ui.painter().rect_filled(close_rect, 6., palette.soft);
    }
    let close_color = if disabled {
        palette.line
    } else if hover_close {
        palette.ink
    } else {
        palette.muted
    };
    let c = close_rect.center();
    let d = 3.5;
    ui.painter().line_segment(
        [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
        Stroke::new(1.3, close_color),
    );
    ui.painter().line_segment(
        [egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)],
        Stroke::new(1.3, close_color),
    );

    let manage_pos = egui::pos2(close_rect.left() - 8., rect.center().y);
    ui.painter().text(
        manage_pos,
        egui::Align2::RIGHT_CENTER,
        "管理",
        FontId::proportional(11.5),
        palette.accent,
    );

    let mut cursor_x = title_x + title_galley.size().x + 8.;
    let right_limit = close_rect.left() - 42.;
    for (i, p) in profiles.iter().take(4).enumerate() {
        let label = p.display_name();
        let galley = ui.fonts_mut(|f| {
            f.layout_no_wrap(label.into(), FontId::proportional(11.), palette.ink)
        });
        let pill_w = galley.size().x + 20.;
        if cursor_x + pill_w > right_limit {
            break;
        }
        let pill_rect = Rect::from_center_size(
            egui::pos2(cursor_x + pill_w * 0.5, rect.center().y),
            vec2(pill_w, 20.),
        );
        ui.painter().rect(
            pill_rect,
            10.,
            palette.paper,
            Stroke::new(1., palette.tint_line),
            StrokeKind::Inside,
        );
        ui.painter().circle_filled(
            egui::pos2(pill_rect.left() + 8., pill_rect.center().y),
            3.,
            engine_color(&p.provider, palette),
        );
        ui.painter().galley(
            egui::pos2(
                pill_rect.left() + 14.,
                pill_rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            palette.ink,
        );
        cursor_x += pill_w + 5.;
        if i == 3 && profiles.len() > 4 && cursor_x + 24. <= right_limit {
            ui.painter().text(
                egui::pos2(cursor_x + 2., rect.center().y),
                egui::Align2::LEFT_CENTER,
                format!("+{}", profiles.len() - 4),
                FontId::proportional(11.),
                palette.muted,
            );
        }
    }

    BarInteraction {
        configure_clicked,
        toggle_clicked,
    }
}

fn styled_text_input(ui: &mut Ui, value: &mut String, hint: &str, width: f32) {
    let palette = Palette::of(ui);
    input::text_edit(
        ui,
        TextEdit::singleline(value)
            .font(FontId::proportional(13.))
            .hint_text(hint)
            .background_color(palette.canvas)
            .margin(Margin::symmetric(10, 7))
            .min_size(vec2(width, 34.))
            .desired_width(width),
        false,
    );
}

fn member_editor_fields(
    ui: &mut Ui,
    profile: &mut helpers::Profile,
    catalogs: &HashMap<String, options::Catalog>,
    requests: &mut Vec<String>,
) {
    let palette = Palette::of(ui);
    let before = profile.provider.clone();
    if !profile.provider.is_empty() && !catalogs.contains_key(&profile.provider) {
        requests.push(profile.provider.clone());
    }

    let col_width = ((ui.available_width() - 12.) * 0.5).max(140.);
    // Match exact 34px control height & 13pt typography across ComboBox and TextEdit
    ui.style_mut().spacing.interact_size.y = 34.;
    ui.style_mut().spacing.button_padding = vec2(10., 7.);
    ui.style_mut().spacing.combo_height = 240.;
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = palette.canvas;
    ui.style_mut().visuals.widgets.inactive.bg_stroke = Stroke::new(1., palette.line);
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = palette.soft;

    // Row 1: Engine & Model
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.;
        ui.vertical(|ui| {
            ui.set_width(col_width);
            ui.label(RichText::new("引擎").size(11.5).color(palette.muted));
            ui.add_space(4.);
            egui::ComboBox::from_id_salt("team provider")
                .width(col_width)
                .height(220.)
                .selected_text(
                    RichText::new(if profile.provider.is_empty() {
                        "选择引擎"
                    } else {
                        options::provider_label(&profile.provider)
                    })
                    .size(13.),
                )
                .show_ui(ui, |ui| {
                    for id in ["claude", "codex", "antigravity"] {
                        ui.selectable_value(
                            &mut profile.provider,
                            id.into(),
                            options::provider_label(id),
                        );
                    }
                });
        });

        if profile.provider != before {
            profile.clear_options();
            if !catalogs.contains_key(&profile.provider) {
                requests.push(profile.provider.clone());
            }
        }
        let catalog = catalogs.get(&profile.provider);

        ui.vertical(|ui| {
            ui.set_width(col_width);
            ui.label(RichText::new("模型").size(11.5).color(palette.muted));
            ui.add_space(4.);
            let prev_model = profile.model.clone();
            let model_text = profile
                .model
                .as_deref()
                .and_then(|id| {
                    catalog?
                        .models
                        .iter()
                        .find(|m| m.id == id)
                        .map(|m| m.label.as_str())
                })
                .or(profile.model.as_deref())
                .unwrap_or("CLI 默认");
            egui::ComboBox::from_id_salt("team model")
                .width(col_width)
                .selected_text(RichText::new(model_text).size(13.))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut profile.model, None, "CLI 默认");
                    if let Some(catalog) = catalog {
                        for model in &catalog.models {
                            ui.selectable_value(
                                &mut profile.model,
                                Some(model.id.clone()),
                                &model.label,
                            );
                        }
                    }
                });
            if profile.model != prev_model {
                profile.reasoning_effort = None;
                profile.fast_mode = None;
            }
        });
    });

    let catalog = catalogs.get(&profile.provider);

    // Row 2: Member Name & Permission Mode (identical 34px height)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.;
        ui.vertical(|ui| {
            ui.set_width(col_width);
            ui.label(RichText::new("成员名称").size(11.5).color(palette.muted));
            ui.add_space(4.);
            styled_text_input(ui, &mut profile.name, "如：后端开发 / 代码审查", col_width);
        });
        ui.vertical(|ui| {
            ui.set_width(col_width);
            ui.label(
                RichText::new(if profile.provider == "antigravity" {
                    "CLI 执行模式"
                } else {
                    "权限模式"
                })
                .size(11.5)
                .color(palette.muted),
            );
            ui.add_space(4.);
            if profile.read_only {
                let (rect, _) = ui.allocate_exact_size(vec2(col_width, 34.), egui::Sense::hover());
                ui.painter().rect(
                    rect,
                    8.,
                    palette.canvas,
                    Stroke::new(1., palette.line),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    egui::pos2(rect.left() + 10., rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    "原生只读 / Plan 模式",
                    FontId::proportional(13.),
                    palette.muted,
                );
            } else {
                let current_label = profile
                    .permission_mode
                    .as_deref()
                    .and_then(|id| {
                        catalog?
                            .permission_modes
                            .iter()
                            .find(|m| m.id == id)
                            .map(|m| m.label.as_str())
                    })
                    .or(profile.permission_mode.as_deref())
                    .unwrap_or("跟随 CLI 默认");
                egui::ComboBox::from_id_salt("team permission")
                    .width(col_width)
                    .selected_text(RichText::new(current_label).size(13.))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut profile.permission_mode, None, "跟随 CLI 默认");
                        if let Some(catalog) = catalog {
                            for mode in &catalog.permission_modes {
                                ui.selectable_value(
                                    &mut profile.permission_mode,
                                    Some(mode.id.clone()),
                                    &mode.label,
                                )
                                .on_hover_text(&mode.description);
                            }
                        }
                    });
            }
        });
    });

    // Row 3: Purpose (full width, same 34px height)
    let full_w = ui.available_width();
    ui.vertical(|ui| {
        ui.label(RichText::new("擅长 / 职责（可选）").size(11.5).color(palette.muted));
        ui.add_space(4.);
        styled_text_input(
            ui,
            &mut profile.purpose,
            "例如：独立审查改动、负责前端页面或排查边界问题",
            full_w,
        );
    });

    // Row 4: Reasoning Effort track & Lightning Fast Mode toggle — exact same style as composer!
    let effective_model = profile
        .model
        .as_deref()
        .or_else(|| catalog.and_then(|c| c.default_model.as_deref()))
        .and_then(|id| catalog?.models.iter().find(|m| m.id == id));

    if let Some(model) = effective_model {
        if !model.reasoning_efforts.is_empty() {
            let choices: Vec<engine::ReasoningChoice> = model
                .reasoning_efforts
                .iter()
                .map(|c| engine::ReasoningChoice {
                    id: c.id.clone(),
                    label: c.label.clone(),
                })
                .collect();
            let selected = profile
                .reasoning_effort
                .as_deref()
                .and_then(|id| choices.iter().find(|c| c.id == id));
            if let Some(picked) = effort_track(ui, &choices, selected) {
                profile.reasoning_effort = Some(picked.id.clone());
            }
        }
        if model.fast_mode {
            let fast = profile.fast_mode.unwrap_or(false);
            let icon = if fast {
                Icon::LightningFilled
            } else {
                Icon::Lightning
            };
            ui.horizontal(|ui| {
                let btn = Button::new((
                    icon.atom(),
                    RichText::new(if fast { "快速模式：已开启" } else { "快速模式：标准速度" })
                        .size(12.5)
                        .color(if fast { palette.accent } else { palette.muted }),
                ))
                .fill(if fast { palette.tint } else { palette.canvas })
                .stroke(Stroke::new(
                    1.,
                    if fast { palette.tint_line } else { palette.line },
                ))
                .corner_radius(9.)
                .min_size(vec2(148., 32.))
                .atom_ui(ui);
                icon.paint_in(ui, &btn, if fast { palette.accent } else { palette.muted });
                if btn.response.clicked() {
                    profile.fast_mode = Some(!fast);
                }
                if profile.fast_mode.is_some()
                    && ui
                        .add(
                            Button::new(RichText::new("恢复默认").size(11.5).color(palette.muted))
                                .frame(false),
                        )
                        .clicked()
                {
                    profile.fast_mode = None;
                }
            });
        }
    }
}
