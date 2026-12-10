//! Orca-inspired Orchestration UI for Naro Desktop:
//! - Floating Worker Dock (Pill + expandable live Worker list) right above the composer
//! - Worker Approval & Question Stack pinned above the Dock (never steals focus)
//! - Sidebar Worker Lineage (indented child workers under Coordinator conversations)
//! - Zero-config Orchestration Settings Popover + Worktree Diff Preview
use super::*;
use crate::orchestration::{RunSnapshot, WorkerDispatch};
use serde_json::json;

#[derive(Default)]
pub(in crate::desktop) struct HelperForms {
    pub(super) questions: HashMap<String, QuestionDraft>,
}

const EXAMPLE_PROMPTS: [(&str, &str, &str); 3] = [
    (
        "并行分工协作",
        "拆分为多个互不干扰的子任务并行执行，完成后自动汇总结果",
        "请使用 Naro 智能编排，将这个需求拆分为多个独立的子任务并行派发给 Worker 执行，并汇总最终结果与改动文件：",
    ),
    (
        "跨引擎独立审查",
        "让另一个引擎（如 Codex / Claude）独立审查当前改动并回报",
        "请使用 Naro 智能编排，派发一个独立 Worker 审查当前项目的代码改动、潜在 Bug 和边界条件，完成后向我汇报：",
    ),
    (
        "独立 Worktree 分支实现",
        "为每个并行改代码的任务创建独立 Git Worktree，互不覆盖",
        "请使用 Naro 智能编排，为以下子模块分别创建独立 Git Worktree 分支并行开发，完成后逐项汇报 Diff 供我合并：",
    ),
];

impl Desktop {
    fn current_orchestration_runs(&self) -> Vec<std::sync::Arc<RunSnapshot>> {
        self.collaborations.runs_for(
            self.view.provider,
            self.view.id.as_deref(),
            self.view.run.as_deref(),
        )
    }

    fn current_worker_dispatch(&self) -> Option<(std::sync::Arc<RunSnapshot>, WorkerDispatch)> {
        let sid = self.view.id.as_deref();
        let rid = self.view.run.as_deref();
        for snap in &self.collaborations.runs {
            for d in &snap.dispatches {
                let match_sess = sid.is_some_and(|id| {
                    d.provider == self.view.provider && d.worker_session_id.as_deref() == Some(id)
                });
                let match_run = rid.is_some_and(|id| d.worker_run_id.as_deref() == Some(id));
                if match_sess || match_run {
                    return Some((snap.clone(), d.clone()));
                }
            }
        }
        None
    }

    /// Open a dispatched Worker directly as a first-class live conversation in Naro.
    pub(super) fn open_worker_dispatch(
        &mut self,
        ctx: &egui::Context,
        _snap: &RunSnapshot,
        d: &WorkerDispatch,
    ) {
        if let Some(ref rid) = d.worker_run_id {
            self.open_run(
                ctx,
                RunSummary {
                    id: rid.clone(),
                    client_message_id: None,
                    conversation_id: d.worker_session_id.clone().unwrap_or_default(),
                    project_id: String::new(),
                    provider: d.provider,
                    title: d.title.clone(),
                    model: d.reported_model.clone().or_else(|| d.model.clone()),
                    routing: None,
                },
            );
        }
    }

    fn open_coordinator_of(&mut self, ctx: &egui::Context, snap: &RunSnapshot) {
        let Some(ref sid) = snap.run.coordinator_session_id else {
            return;
        };
        if let Some(existing) = self
            .conversations
            .iter()
            .find(|c| c.id == *sid)
            .cloned()
        {
            self.open(ctx, existing);
        }
    }

    /// Floating Worker Approval Stack + Worker Dock directly above the composer.
    pub(super) fn composer_collaboration(&mut self, ui: &mut Ui) {
        // Transfer any newly loaded diff into the modal view state.
        if let Some(diff) = self.collaborations.pending_diff.take() {
            self.view.helper_authorization.diff_modal = Some(diff);
        }

        let runs = self.current_orchestration_runs();
        if runs.is_empty() {
            return;
        }

        let dispatches: Vec<(std::sync::Arc<RunSnapshot>, WorkerDispatch)> = runs
            .iter()
            .flat_map(|s| {
                s.dispatches
                    .iter()
                    .filter(|d| !d.cleared)
                    .map(move |d| (s.clone(), d.clone()))
            })
            .collect();

        if dispatches.is_empty() {
            return;
        }

        let palette = Palette::of(ui);
        let mut jump_to: Option<(std::sync::Arc<RunSnapshot>, WorkerDispatch)> = None;

        // 1. Pinned Worker Approval & Question Stack (never steals composer focus).
        for (snap, d) in &dispatches {
            if let Some(ref approval) = d.approval {
                surface(palette, palette.tint, Margin::symmetric(12, 9))
                    .corner_radius(11)
                    .stroke(Stroke::new(1., palette.accent))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.painter().circle_filled(
                                ui.cursor().min + vec2(5., 8.),
                                4.,
                                Color32::from_rgb(217, 119, 6),
                            );
                            ui.add_space(12.);
                            ui.label(
                                RichText::new(format!(
                                    "{} · 需要审批：{}",
                                    d.title, approval.title
                                ))
                                .strong()
                                .size(12.5)
                                .color(palette.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("查看会话")
                                                .size(11.5)
                                                .color(palette.accent),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    jump_to = Some((snap.clone(), d.clone()));
                                }
                            });
                        });
                        if !approval.details.is_empty() {
                            ui.add_space(4.);
                            ui.add(
                                Label::new(
                                    RichText::new(&approval.details)
                                        .monospace()
                                        .size(11.5)
                                        .color(palette.muted),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        }
                        ui.add_space(6.);
                        let busy = self
                            .collaborations
                            .writing
                            .contains(&format!("approve:{}", d.id));
                        ui.horizontal_wrapped(|ui| {
                            if approval.options.is_empty() {
                                if ui
                                    .add_enabled(
                                        !busy,
                                        Button::new(
                                            RichText::new("允许").color(palette.on_accent),
                                        )
                                        .fill(palette.accent)
                                        .corner_radius(7.),
                                    )
                                    .clicked()
                                {
                                    self.collaborations.action(
                                        ui.ctx(),
                                        format!("approve:{}", d.id),
                                        json!({
                                            "action": "approve",
                                            "dispatch_id": d.id,
                                            "approval_id": approval.id,
                                            "allow": true
                                        }),
                                    );
                                }
                                if ui
                                    .add_enabled(!busy, Button::new("拒绝").corner_radius(7.))
                                    .clicked()
                                {
                                    self.collaborations.action(
                                        ui.ctx(),
                                        format!("approve:{}", d.id),
                                        json!({
                                            "action": "approve",
                                            "dispatch_id": d.id,
                                            "approval_id": approval.id,
                                            "allow": false
                                        }),
                                    );
                                }
                            } else {
                                for opt in &approval.options {
                                    let reject = matches!(
                                        opt.kind.as_str(),
                                        "reject_once" | "reject_always"
                                    );
                                    let btn = if reject {
                                        Button::new(&opt.label).corner_radius(7.)
                                    } else {
                                        Button::new(
                                            RichText::new(&opt.label).color(palette.on_accent),
                                        )
                                        .fill(palette.accent)
                                        .corner_radius(7.)
                                    };
                                    if ui.add_enabled(!busy, btn).clicked() {
                                        self.collaborations.action(
                                            ui.ctx(),
                                            format!("approve:{}", d.id),
                                            json!({
                                                "action": "approve",
                                                "dispatch_id": d.id,
                                                "approval_id": approval.id,
                                                "option_id": opt.id
                                            }),
                                        );
                                    }
                                }
                            }
                        });
                    });
                ui.add_space(6.);
            }
            if let Some(ref question) = d.question {
                surface(palette, palette.tint, Margin::symmetric(12, 9))
                    .corner_radius(11)
                    .stroke(Stroke::new(1., palette.accent))
                    .show(ui, |ui| {
                        ui.strong(format!("{} · 等待你回答", d.title));
                        let mut answers = QuestionAnswers::new();
                        let mut valid = !question.questions.is_empty();
                        for item in &question.questions {
                            let key = format!("orch:{}:{}:{}", d.id, question.id, item.id);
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
                                valid,
                                Button::new(RichText::new("提交回答").color(palette.on_accent))
                                    .fill(palette.accent)
                                    .corner_radius(7.),
                            )
                            .clicked()
                        {
                            self.collaborations.action(
                                ui.ctx(),
                                format!("answer:{}", d.id),
                                json!({
                                    "action": "answer_question",
                                    "dispatch_id": d.id,
                                    "question_id": question.id,
                                    "answers": answers
                                }),
                            );
                        }
                    });
                ui.add_space(6.);
            }
        }

        // 2. Expanded Worker Dock Drawer (opens right above the Pill).
        let live_count = dispatches.iter().filter(|(_, d)| d.is_live()).count();
        let attention_count = dispatches.iter().filter(|(_, d)| d.needs_attention()).count();
        let total = dispatches.len();

        if self.view.helper_authorization.dock_expanded {
            surface(palette, palette.paper, Margin::symmetric(10, 8))
                .corner_radius(12)
                .stroke(Stroke::new(1., palette.line))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("智能编排 · {total} 个 Worker"))
                                .strong()
                                .size(12.2)
                                .color(palette.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("收起").size(11.5).color(palette.muted),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.view.helper_authorization.dock_expanded = false;
                            }
                            if live_count > 0
                                && ui
                                    .add(
                                        Button::new(
                                            RichText::new("全部停止")
                                                .size(11.5)
                                                .color(palette.danger),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                            {
                                for snap in &runs {
                                    self.collaborations.action(
                                        ui.ctx(),
                                        format!("stop_run:{}", snap.run.id),
                                        json!({"action": "stop_run", "run_id": snap.run.id}),
                                    );
                                }
                            }
                        });
                    });
                    ui.add_space(4.);
                    paint_divider(ui, palette.line);
                    ui.add_space(4.);

                    egui::ScrollArea::vertical()
                        .scroll_source(SCROLL_SOURCE)
                        .id_salt("naro worker dock list")
                        .max_height(240.)
                        .show(ui, |ui| {
                            for (snap, d) in &dispatches {
                                ui.push_id(&d.id, |ui| {
                                    self.paint_worker_dock_row(ui, snap, d, &mut jump_to);
                                });
                            }
                        });
                });
            ui.add_space(4.);
        }

        // 3. Compact Floating Worker Dock Pill.
        let pill_text = if attention_count > 0 {
            format!("{attention_count} 项待处理 · {total} 个 Worker")
        } else if live_count > 0 {
            format!("{live_count} 运行中 · {total} 个 Worker")
        } else {
            format!("{total} 项编排任务已完成")
        };
        let dot_color = if attention_count > 0 {
            palette.danger
        } else if live_count > 0 {
            palette.accent
        } else {
            Color32::from_rgb(34, 160, 107)
        };
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 28.), egui::Sense::click());
        let bg = if response.hovered() || self.view.helper_authorization.dock_expanded {
            palette.soft
        } else {
            palette.paper
        };
        ui.painter().rect(
            rect,
            9.,
            bg,
            Stroke::new(
                1.,
                if attention_count > 0 {
                    palette.danger
                } else {
                    palette.line
                },
            ),
            StrokeKind::Inside,
        );
        if live_count > 0 && attention_count == 0 {
            egui::Spinner::new().color(palette.accent).paint_at(
                ui,
                Rect::from_center_size(rect.left_center() + vec2(15., 0.), vec2(12., 12.)),
            );
        } else {
            ui.painter()
                .circle_filled(rect.left_center() + vec2(15., 0.), 4., dot_color);
        }
        ui.painter().text(
            rect.left_center() + vec2(27., 0.),
            egui::Align2::LEFT_CENTER,
            pill_text,
            FontId::proportional(12.),
            palette.ink,
        );
        let arrow = if self.view.helper_authorization.dock_expanded {
            "▾"
        } else {
            "▴"
        };
        ui.painter().text(
            rect.right_center() - vec2(12., 0.),
            egui::Align2::RIGHT_CENTER,
            arrow,
            FontId::proportional(12.),
            palette.muted,
        );
        if response.clicked() {
            self.view.helper_authorization.dock_expanded =
                !self.view.helper_authorization.dock_expanded;
        }
        ui.add_space(6.);

        if let Some((snap, d)) = jump_to {
            self.open_worker_dispatch(ui.ctx(), &snap, &d);
        }
    }

    fn paint_worker_dock_row(
        &mut self,
        ui: &mut Ui,
        snap: &std::sync::Arc<RunSnapshot>,
        d: &WorkerDispatch,
        jump_to: &mut Option<(std::sync::Arc<RunSnapshot>, WorkerDispatch)>,
    ) {
        let palette = Palette::of(ui);
        let is_live = d.is_live();
        let row_bg = if d.needs_attention() {
            palette.tint
        } else {
            Color32::TRANSPARENT
        };
        egui::Frame::new()
            .fill(row_bg)
            .corner_radius(8.)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Engine color dot + live spinner or status dot
                    let (dot_rect, _) = ui.allocate_exact_size(vec2(12., 16.), egui::Sense::hover());
                    if is_live && !d.needs_attention() {
                        egui::Spinner::new()
                            .color(provider_color(d.provider, palette))
                            .paint_at(ui, Rect::from_center_size(dot_rect.center(), vec2(11., 11.)));
                    } else {
                        ui.painter().circle_filled(
                            dot_rect.center(),
                            4.,
                            status_color(&d.status, palette),
                        );
                    }

                    // Clickable title jumps straight into Worker live session!
                    let title_btn = ui.add(
                        Button::new(
                            RichText::new(&d.title)
                                .strong()
                                .size(12.2)
                                .color(palette.ink),
                        )
                        .frame(false)
                        .truncate(),
                    );
                    if title_btn
                        .on_hover_text("点击直接进入该 Worker 的实时对话")
                        .clicked()
                    {
                        *jump_to = Some((snap.clone(), d.clone()));
                    }

                    // Engine pill
                    egui::Frame::new()
                        .fill(palette.soft)
                        .corner_radius(6.)
                        .inner_margin(Margin::symmetric(5, 1))
                        .show(ui, |ui| {
                            ui.add(AtomLayout::new((
                                provider_logo(ui, d.provider),
                                RichText::new(d.provider.label())
                                    .size(10.5)
                                    .color(provider_color(d.provider, palette)),
                            )));
                        });

                    if let Some(ref branch) = d.worktree_branch {
                        egui::Frame::new()
                            .fill(palette.soft)
                            .corner_radius(6.)
                            .inner_margin(Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(branch)
                                        .monospace()
                                        .size(10.5)
                                        .color(palette.muted),
                                );
                            });
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        if is_live {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("停止").size(11.).color(palette.danger),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.collaborations.action(
                                    ui.ctx(),
                                    format!("stop:{}", d.id),
                                    json!({"action": "stop_worker", "dispatch_id": d.id}),
                                );
                            }
                        } else {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("清除").size(11.).color(palette.muted),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.collaborations.action(
                                    ui.ctx(),
                                    format!("clear:{}", d.id),
                                    json!({"action": "clear_worker", "dispatch_id": d.id}),
                                );
                            }
                            if d.worktree_branch.is_some() {
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("清理").size(11.).color(palette.muted),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.collaborations.action(
                                        ui.ctx(),
                                        format!("cleanup:{}", d.id),
                                        json!({
                                            "action": "cleanup_worktree",
                                            "dispatch_id": d.id,
                                            "delete_branch": true
                                        }),
                                    );
                                }
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("合并").size(11.).color(palette.accent),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.collaborations.action(
                                        ui.ctx(),
                                        format!("merge:{}", d.id),
                                        json!({"action": "merge_worktree", "dispatch_id": d.id}),
                                    );
                                }
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("Diff").size(11.).color(palette.ink),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.collaborations.load_diff(
                                        ui.ctx(),
                                        d.id.clone(),
                                        d.title.clone(),
                                    );
                                }
                            }
                            if !d.summary.is_empty() {
                                let open = self
                                    .view
                                    .helper_authorization
                                    .expanded_reports
                                    .contains(&d.id);
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new(if open { "收起" } else { "报告" })
                                                .size(11.)
                                                .color(palette.accent),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    if open {
                                        self.view
                                            .helper_authorization
                                            .expanded_reports
                                            .remove(&d.id);
                                    } else {
                                        self.view
                                            .helper_authorization
                                            .expanded_reports
                                            .insert(d.id.clone());
                                    }
                                }
                            }
                        }
                        ui.label(
                            RichText::new(format_age(d.updated_at))
                                .size(10.8)
                                .color(palette.muted),
                        );
                    });
                });

                // Second line: live progress note OR non-running status / error.
                let detail = if let Some(ref err) = d.error {
                    Some((err.as_str(), palette.danger))
                } else if let Some(ref note) = d.progress_note {
                    Some((note.as_str(), palette.muted))
                } else if d.status != "running" {
                    Some((status_label(&d.status), status_color(&d.status, palette)))
                } else {
                    None
                };
                if let Some((text, color)) = detail {
                    ui.horizontal(|ui| {
                        ui.add_space(18.);
                        ui.add(Label::new(RichText::new(text).size(11.2).color(color)).truncate());
                    });
                }

                // Optional expanded report summary.
                if self
                    .view
                    .helper_authorization
                    .expanded_reports
                    .contains(&d.id)
                    && !d.summary.is_empty()
                {
                    ui.add_space(4.);
                    surface(palette, palette.soft, Margin::symmetric(8, 6))
                        .corner_radius(7)
                        .show(ui, |ui| {
                            ui.add(
                                Label::new(RichText::new(&d.summary).size(11.5).color(palette.ink))
                                    .wrap()
                                    .selectable(true),
                            );
                            if !d.files_modified.is_empty() {
                                ui.add_space(3.);
                                ui.label(
                                    RichText::new(format!(
                                        "改动文件：{}",
                                        d.files_modified.join("、")
                                    ))
                                    .size(11.)
                                    .color(palette.muted),
                                );
                            }
                        });
                }
            });
    }

    /// Toolbar button inside the composer: zero-config Orchestration toggle & guide popover.
    pub(super) fn composer_collaboration_button(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let disabled = self.collaborations.access_revoked;
        let enabled = self
            .collaborations
            .is_enabled_for(self.view.helper_authorization.session_override);
        let clicked = if enabled {
            let label = "编排";
            let galley = ui.fonts_mut(|f| {
                f.layout_no_wrap(label.into(), FontId::proportional(11.5), palette.accent)
            });
            let width = (28. + galley.size().x + 10.).max(54.);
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
                .on_hover_text("智能编排已就绪 · 点击设置或插入示例")
                .clicked()
        } else {
            composer_tool(
                ui,
                Icon::Agent,
                if disabled {
                    "智能编排（远程访问已关闭）"
                } else {
                    "智能编排（已关闭）"
                },
                palette.muted,
            )
            .clicked()
        };
        if clicked && !disabled {
            self.view.helper_authorization.settings_open = true;
            self.collaborations.refresh_settings(ui.ctx());
        }
    }

    /// Inside conversation stream: when viewing a Worker session, show parent coordinator jump bar.
    pub(super) fn conversation_collaboration(&mut self, ui: &mut Ui) {
        let Some((snap, d)) = self.current_worker_dispatch() else {
            return;
        };
        let palette = Palette::of(ui);
        ui.add_space(6.);
        surface(palette, palette.soft, Margin::symmetric(12, 8))
            .corner_radius(10)
            .stroke(Stroke::new(1., palette.line))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("编排 Worker · {}", status_label(&d.status)))
                            .strong()
                            .size(12.)
                            .color(status_color(&d.status, palette)),
                    );
                    if let Some(ref branch) = d.worktree_branch {
                        ui.label(
                            RichText::new(format!("分支：{branch}"))
                                .monospace()
                                .size(11.5)
                                .color(palette.muted),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                Button::new(
                                    RichText::new("← 返回主协调会话")
                                        .size(11.5)
                                        .color(palette.accent),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            self.open_coordinator_of(ui.ctx(), &snap);
                        }
                        if d.worktree_branch.is_some() && !d.is_live() {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("合并分支")
                                            .size(11.5)
                                            .color(palette.accent),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.collaborations.action(
                                    ui.ctx(),
                                    format!("merge:{}", d.id),
                                    json!({"action": "merge_worktree", "dispatch_id": d.id}),
                                );
                            }
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("查看 Diff").size(11.5).color(palette.ink),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                self.collaborations
                                    .load_diff(ui.ctx(), d.id.clone(), d.title.clone());
                            }
                        }
                    });
                });
            });
    }

    /// Sidebar Lineage: render child workers nested cleanly beneath a Coordinator row.
    pub(super) fn sidebar_worker_children(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        provider: Provider,
        session_id: &str,
    ) {
        let children = self.collaborations.children_of(provider, session_id);
        if children.is_empty() {
            return;
        }
        let palette = Palette::of(ui);
        let runs = self.collaborations.runs_for(provider, Some(session_id), None);
        let Some(snap) = runs.first().cloned() else {
            return;
        };
        for d in children {
            let selected = d
                .worker_session_id
                .as_deref()
                .is_some_and(|sid| self.view.provider == d.provider && self.view.id.as_deref() == Some(sid))
                || d.worker_run_id
                    .as_deref()
                    .is_some_and(|rid| self.view.run.as_deref() == Some(rid));
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 25.), egui::Sense::click());
            let fill = if selected {
                palette.tint
            } else if response.hovered() {
                palette.soft
            } else {
                Color32::TRANSPARENT
            };
            if fill != Color32::TRANSPARENT {
                ui.painter().rect_filled(rect, 7., fill);
            }
            // Subtle tree branch line
            let line_x = rect.left() + 24.;
            ui.painter().line_segment(
                [
                    egui::pos2(line_x, rect.top() + 3.),
                    egui::pos2(line_x, rect.bottom() - 3.),
                ],
                Stroke::new(1., palette.line),
            );
            let dot_center = egui::pos2(rect.left() + 34., rect.center().y);
            if d.is_live() && !d.needs_attention() {
                egui::Spinner::new()
                    .color(provider_color(d.provider, palette))
                    .paint_at(ui, Rect::from_center_size(dot_center, vec2(10., 10.)));
            } else {
                ui.painter()
                    .circle_filled(dot_center, 3.2, status_color(&d.status, palette));
            }
            let text_left = rect.left() + 44.;
            let text_max = (rect.right() - text_left - 8.).max(20.);
            let galley = ui.fonts_mut(|f| {
                f.layout(
                    d.title.clone(),
                    FontId::proportional(11.8),
                    if selected { palette.ink } else { palette.muted },
                    text_max,
                )
            });
            ui.painter().galley(
                egui::pos2(text_left, rect.center().y - galley.size().y * 0.5),
                galley,
                palette.ink,
            );
            if response
                .on_hover_text(format!(
                    "{} · {} ({})",
                    d.provider.label(),
                    status_label(&d.status),
                    d.progress_note.as_deref().unwrap_or(&d.title)
                ))
                .clicked()
            {
                self.open_worker_dispatch(ctx, &snap, &d);
            }
        }
    }

    /// Clean Orchestration Settings modal & Worktree Diff preview modal.
    pub(super) fn paint_collaboration_modal(&mut self, ctx: &egui::Context) {
        self.paint_orchestration_settings_modal(ctx);
        self.paint_worktree_diff_modal(ctx);
    }

    fn paint_orchestration_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.view.helper_authorization.settings_open {
            return;
        }
        let palette = Palette::from_context(ctx);
        let screen = ctx.content_rect();
        let width = 500.0_f32.min((screen.width() - 32.).max(320.));
        let mut should_close = false;
        let mut insert_prompt: Option<String> = None;

        let modal = egui::Modal::new(egui::Id::new("naro orchestration settings"))
            .frame(popup(palette, Margin::same(0)).corner_radius(16))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.;

                egui::Frame::new()
                    .fill(palette.paper)
                    .inner_margin(Margin {
                        left: 20,
                        right: 14,
                        top: 16,
                        bottom: 12,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("智能编排")
                                        .size(17.)
                                        .strong()
                                        .color(palette.ink),
                                );
                                ui.add_space(2.);
                                ui.label(
                                    RichText::new(
                                        "零配置异步多 Agent 编排：派发后主 AI 自动挂起等待唤醒，支持并行与独立 Worktree",
                                    )
                                    .size(11.8)
                                    .color(palette.muted),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("×").size(18.).color(palette.muted),
                                        )
                                        .frame(false)
                                        .min_size(vec2(28., 28.)),
                                    )
                                    .clicked()
                                {
                                    should_close = true;
                                }
                            });
                        });
                    });

                paint_divider(ui, palette.line);

                egui::Frame::new()
                    .fill(palette.paper)
                    .inner_margin(Margin::symmetric(20, 14))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 12.;

                        // Global switch + concurrency
                        let mut enabled = self.collaborations.settings.enabled;
                        let mut max_c = self.collaborations.settings.max_concurrent_workers;
                        let mut changed = false;

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("开启智能编排").strong().color(palette.ink));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.checkbox(&mut enabled, "").changed() {
                                    changed = true;
                                }
                            });
                        });

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("最大并行 Worker 数").color(palette.ink));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(egui::DragValue::new(&mut max_c).range(1..=8))
                                    .changed()
                                {
                                    changed = true;
                                }
                            });
                        });

                        if changed {
                            let mut next = self.collaborations.settings.clone();
                            next.enabled = enabled;
                            next.max_concurrent_workers = max_c;
                            self.collaborations.settings = next.clone();
                            self.collaborations.action(
                                ui.ctx(),
                                "settings",
                                json!({"action": "update_settings", "settings": next}),
                            );
                        }

                        // Available engines
                        if !self.collaborations.engines.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("可调度引擎：")
                                        .size(11.8)
                                        .color(palette.muted),
                                );
                                for eng in &self.collaborations.engines {
                                    egui::Frame::new()
                                        .fill(palette.soft)
                                        .corner_radius(7.)
                                        .inner_margin(Margin::symmetric(7, 2))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(&eng.label)
                                                    .size(11.5)
                                                    .color(provider_color(eng.id, palette)),
                                            );
                                        });
                                }
                            });
                        }

                        paint_divider(ui, palette.line);

                        ui.label(
                            RichText::new("直接这样下达任务（点击填入输入框）")
                                .size(12.)
                                .strong()
                                .color(palette.muted),
                        );

                        for (title, desc, prompt) in EXAMPLE_PROMPTS {
                            let resp = surface(palette, palette.soft, Margin::symmetric(10, 8))
                                .corner_radius(9)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(title).strong().size(12.2).color(palette.ink),
                                    );
                                    ui.label(
                                        RichText::new(desc).size(11.3).color(palette.muted),
                                    );
                                })
                                .response
                                .interact(egui::Sense::click());
                            if resp.clicked() {
                                insert_prompt = Some(prompt.to_owned());
                                should_close = true;
                            }
                        }

                        if let Some(ref err) = self.collaborations.error {
                            ui.label(RichText::new(err).size(11.5).color(palette.danger));
                        }
                    });
            });

        if should_close || modal.should_close() {
            self.view.helper_authorization.settings_open = false;
        }
        if let Some(prompt) = insert_prompt {
            self.view.draft = prompt;
            self.restore_composer_focus = true;
        }
    }

    pub(super) fn paint_worktree_diff_modal(&mut self, ctx: &egui::Context) {
        let Some((dispatch_id, title, diff)) = self.view.helper_authorization.diff_modal.clone()
        else {
            return;
        };
        let palette = Palette::from_context(ctx);
        let screen = ctx.content_rect();
        let width = 720.0_f32.min((screen.width() - 40.).max(360.));
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("naro worktree diff"))
            .frame(popup(palette, Margin::same(0)).corner_radius(16))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                ui.set_width(width);
                egui::Frame::new()
                    .fill(palette.paper)
                    .inner_margin(Margin::symmetric(18, 14))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Worktree Diff · {title} (+{} / -{})",
                                    diff.added, diff.removed
                                ))
                                .strong()
                                .size(15.)
                                .color(palette.ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("关闭").clicked() {
                                    close = true;
                                }
                                if ui
                                    .add(
                                        Button::new(
                                            RichText::new("合并到主分支")
                                                .color(palette.on_accent),
                                        )
                                        .fill(palette.accent),
                                    )
                                    .clicked()
                                {
                                    self.collaborations.action(
                                        ui.ctx(),
                                        format!("merge:{dispatch_id}"),
                                        json!({"action": "merge_worktree", "dispatch_id": dispatch_id}),
                                    );
                                    close = true;
                                }
                            });
                        });
                        if !diff.files.is_empty() {
                            ui.add_space(4.);
                            ui.label(
                                RichText::new(format!("文件：{}", diff.files.join("、")))
                                    .size(11.5)
                                    .color(palette.muted),
                            );
                        }
                        ui.add_space(8.);
                        egui::ScrollArea::both()
                            .scroll_source(SCROLL_SOURCE)
                            .max_height((screen.height() - 180.).max(220.))
                            .show(ui, |ui| {
                                let body = if diff.diff.is_empty() {
                                    "当前 Worktree 无文本差异。".to_owned()
                                } else {
                                    diff.diff.clone()
                                };
                                ui.add(
                                    Label::new(
                                        RichText::new(body).monospace().size(11.5).color(palette.ink),
                                    )
                                    .selectable(true),
                                );
                            });
                    });
            });
        if close || modal.should_close() {
            self.view.helper_authorization.diff_modal = None;
        }
    }
}

fn paint_divider(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0., color);
}

fn provider_color(provider: Provider, _palette: Palette) -> Color32 {
    match provider {
        Provider::Claude => Color32::from_rgb(217, 119, 87),
        Provider::Codex => Color32::from_rgb(16, 163, 127),
        Provider::Antigravity => Color32::from_rgb(66, 133, 244),
        Provider::Grok => Color32::from_rgb(137, 114, 190),
        Provider::DeepSeek => Color32::from_rgb(77, 107, 254),
        Provider::Muse => Color32::from_rgb(0, 130, 251),
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "starting" => "启动中",
        "running" => "工作中",
        "waiting_approval" => "等待审批",
        "waiting_answer" => "等待协调者回复",
        "waiting_user" => "等待回答",
        "completed" => "已完成",
        "failed" => "执行失败",
        "circuit_broken" => "多次失败已熔断",
        "stopped" => "已停止",
        _ => "未知状态",
    }
}

fn status_color(status: &str, palette: Palette) -> Color32 {
    match status {
        "waiting_approval" | "waiting_user" => Color32::from_rgb(217, 119, 6),
        "failed" | "circuit_broken" => palette.danger,
        "completed" => Color32::from_rgb(34, 160, 107),
        "starting" | "running" | "waiting_answer" => palette.accent,
        _ => palette.muted,
    }
}

fn format_age(unix_ts: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(unix_ts);
    let diff = (now - unix_ts).max(0);
    if diff < 60 {
        format!("{diff}s")
    } else if diff < 3600 {
        format!("{}m", diff / 60)
    } else {
        format!("{}h", diff / 3600)
    }
}
