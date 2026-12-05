use super::{GitCommand, GitPanel, SelectedDiff};
use crate::{
    desktop::{
        Language,
        style::{SCROLL_SOURCE, Palette, popup},
    },
    git::{ConflictResolution, ConflictSide, GitAction},
};
use eframe::egui::{self, Button, Id, Label, Margin, RichText, ScrollArea, TextEdit};

impl GitPanel {
    pub(super) fn open_conflict(&mut self, selection: SelectedDiff) -> GitCommand {
        let request = selection.to_request(false);
        self.selected_diff = Some(selection);
        self.diff = None;
        self.diff_error = None;
        self.conflict_text = None;
        self.error = None;
        self.diff_modal.close();
        GitCommand::LoadDiff(request)
    }

    pub(super) fn show_conflict(&mut self, ctx: &egui::Context) -> Option<GitCommand> {
        let Some(SelectedDiff::Conflict(path)) = &self.selected_diff else {
            return None;
        };
        let path = path.clone();
        let palette = Palette::from_context(ctx);
        let viewport = ctx.content_rect();
        let mut command = None;
        let mut close = false;
        let modal = egui::Modal::new(Id::new("git conflict editor"))
            .frame(popup(palette, Margin::same(16)))
            .show(ctx, |ui| {
                let language = Language::in_ui(ui);
                ui.set_width((viewport.width() - 72.).clamp(280., 1100.));
                ui.heading(language.text("解决冲突"));
                ui.add(Label::new(RichText::new(&path).monospace()).truncate())
                    .on_hover_text(&path);
                if let Some(error) = self.diff_error.as_ref().or(self.error.as_ref()) {
                    ui.add(
                        Label::new(RichText::new(language.text(error)).color(palette.danger))
                            .wrap(),
                    );
                }
                if self.diff_loading {
                    ui.spinner();
                }
                if !self.diff_loading
                    && let Some(conflict) =
                        self.diff.as_ref().and_then(|diff| diff.conflict.as_ref())
                {
                    let busy = self.action_pending;
                    let mut choice = None;
                    let side_height = (viewport.height() * 0.22).clamp(55., 210.);
                    ui.columns(2, |columns| {
                        let sides = [
                            (
                                &conflict.ours,
                                "当前版本",
                                "采用当前版本",
                                ConflictResolution::Ours,
                            ),
                            (
                                &conflict.theirs,
                                "传入版本",
                                "采用传入版本",
                                ConflictResolution::Theirs,
                            ),
                        ];
                        for (ui, (side, title, adopt, resolution)) in columns.iter_mut().zip(sides)
                        {
                            if show_version(
                                ui,
                                language,
                                side.as_ref(),
                                title,
                                adopt,
                                side_height,
                                busy,
                            ) {
                                choice = Some(resolution);
                            }
                        }
                    });
                    ui.separator();
                    if let Some(edited) = &mut self.conflict_text {
                        ui.label(RichText::new(language.text("解决结果")).strong());
                        let markers = contains_conflict_marker(edited);
                        let editor_height = (viewport.height() * 0.20).clamp(48., 240.);
                        ScrollArea::both()
                            .scroll_source(SCROLL_SOURCE)
                            .id_salt(("conflict result", &path))
                            .max_height(editor_height)
                            .min_scrolled_height(0.)
                            .show(ui, |ui| {
                                ui.add_enabled(
                                    !busy,
                                    TextEdit::multiline(edited)
                                        .code_editor()
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(4)
                                        .lock_focus(false),
                                );
                            });
                        if markers {
                            ui.label(
                                RichText::new(language.text("编辑结果仍有冲突标记。"))
                                    .color(palette.warn),
                            );
                        }
                        if ui
                            .add_enabled(
                                !busy && !markers,
                                Button::new(language.text("保存并暂存")),
                            )
                            .clicked()
                        {
                            choice = Some(ConflictResolution::Edited {
                                text: edited.clone(),
                            });
                        }
                    } else if ui
                        .add_enabled(!busy, Button::new(language.text("暂存工作区版本")))
                        .clicked()
                    {
                        choice = Some(ConflictResolution::WorkingTree);
                    }
                    if let Some(resolution) = choice {
                        command = Some(GitCommand::RunAction(GitAction::ResolveConflict {
                            path: path.clone(),
                            revision: conflict.revision.clone(),
                            resolution,
                        }));
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    close = ui.button(language.text("关闭")).clicked();
                    if ui
                        .add_enabled(
                            !self.action_pending && !self.diff_loading,
                            Button::new(language.text("刷新差异")),
                        )
                        .clicked()
                    {
                        command = Some(self.open_conflict(SelectedDiff::Conflict(path.clone())));
                    }
                });
            });
        if close || modal.should_close() {
            self.selected_diff = None;
            self.diff = None;
            self.diff_serial += 1;
            self.diff_loading = false;
            self.diff_error = None;
            self.conflict_text = None;
            return None;
        }
        command
    }
}

fn show_version(
    ui: &mut egui::Ui,
    language: Language,
    side: Option<&ConflictSide>,
    title: &str,
    adopt: &str,
    height: f32,
    busy: bool,
) -> bool {
    ui.label(RichText::new(language.text(title)).strong());
    ScrollArea::both()
        .scroll_source(SCROLL_SOURCE)
        .id_salt(title)
        .max_height(height)
        .min_scrolled_height(0.)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(text) = side.and_then(|side| side.text.as_deref()) {
                ui.add(
                    Label::new(RichText::new(text).monospace())
                        .extend()
                        .selectable(true),
                );
            } else {
                let label = if side.is_none() {
                    "该版本删除了文件"
                } else {
                    "此版本无法预览文本。"
                };
                ui.label(language.text(label));
            }
        });
    let label = if side.is_none() {
        "接受删除"
    } else {
        adopt
    };
    ui.add_enabled(
        !busy && side.is_none_or(|side| side.selectable),
        Button::new(language.text(label)),
    )
    .clicked()
}

fn contains_conflict_marker(text: &str) -> bool {
    text.lines().any(|line| {
        let marker = line.as_bytes().first().copied();
        matches!(marker, Some(b'<' | b'>' | b'|' | b'='))
            && line
                .bytes()
                .take_while(|&byte| Some(byte) == marker)
                .count()
                >= 7
    })
}
