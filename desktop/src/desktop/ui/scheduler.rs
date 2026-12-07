//! Backend-independent scheduled prompt dialog. The caller owns the task list
//! and handles every emitted action, including folder selection and persistence.

use super::{
    Language, ModelCatalogCache, ModelCatalogScope, ModelSelection, Provider, action_dialog_field,
    action_dialog_primary, provider_logo,
    model_picker::{ModelPicker, ModelPickerChange, ModelPickerMode},
};
use crate::{
    engine::ModelCatalog,
    routing::{RoutingGroup, SessionRoutingMode},
};
use eframe::egui::{self, Align, AtomLayout, Button, Layout, RichText, TextEdit, Ui, vec2};

pub(in crate::desktop) struct ScheduledTask {
    pub id: String,
    pub provider: Provider,
    pub selection: ModelSelection,
    pub permission_mode: Option<String>,
    pub routing_mode: SessionRoutingMode,
    pub routing_group_id: Option<String>,
    pub folder: String,
    pub prompt: String,
    pub interval_minutes: u64,
    pub enabled: bool,
}

pub(in crate::desktop) struct ScheduledTaskDraft {
    pub provider: Provider,
    pub selection: ModelSelection,
    pub permission_mode: Option<String>,
    pub routing_mode: SessionRoutingMode,
    pub routing_group_id: Option<String>,
    pub folder: String,
    pub prompt: String,
    pub interval_minutes: u64,
    pub enabled: bool,
}

pub(in crate::desktop) enum SchedulerAction {
    Create(ScheduledTaskDraft),
    SetEnabled {
        id: String,
        enabled: bool,
    },
    Delete {
        id: String,
    },
    /// Open the host's folder picker and write the result to `state.folder`.
    ChooseFolder,
    RefreshModels,
}

/// Keep this state between frames. After a successful create, call `created`;
/// on failure, leave the draft intact and present the error in the host.
pub(in crate::desktop) struct SchedulerState {
    pub open: bool,
    pub provider: Provider,
    selection: ModelSelection,
    pub permission_mode: Option<String>,
    pub routing_mode: SessionRoutingMode,
    pub routing_group_id: Option<String>,
    pub folder: String,
    pub prompt: String,
    pub interval_minutes: String,
    pub enabled: bool,
    pub error: Option<String>,
    confirm_delete: Option<String>,
}

impl Default for SchedulerState {
    fn default() -> Self {
        Self {
            open: false,
            provider: Provider::Codex,
            selection: ModelSelection::default(),
            permission_mode: None,
            routing_mode: SessionRoutingMode::Inherit,
            routing_group_id: None,
            folder: String::new(),
            prompt: String::new(),
            interval_minutes: "60".into(),
            enabled: true,
            error: None,
            confirm_delete: None,
        }
    }
}

impl SchedulerState {
    pub fn created(&mut self) {
        self.prompt.clear();
    }

    fn model_settings(&mut self, ui: &mut Ui, model_catalogs: &ModelCatalogCache) -> bool {
        let entry = model_catalogs.entry(&ModelCatalogScope::Local, self.provider);
        let picker = ModelPicker {
            provider: self.provider,
            catalog: entry.and_then(|entry| entry.catalog.as_ref()),
            catalog_entry: entry,
            model: self.selection.model.as_deref(),
            reasoning_effort: self.selection.reasoning_effort.as_deref(),
            fast_mode: self.selection.fast_mode,
            needs_reselect: None,
            mode: ModelPickerMode::ScheduledTask,
        };
        ui.label(Language::in_ui(ui).text("模型设置"));
        let picked = ui
            .horizontal(|ui| {
                ui.label(self.provider.label());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width().min(285.), 34.),
                    Layout::right_to_left(Align::Center),
                    |ui| picker.show(ui),
                )
                .inner
            })
            .inner;
        if let Some(change) = picked.change {
            self.apply_model_change(change);
        }
        picked.refresh
    }

    fn apply_model_change(&mut self, change: ModelPickerChange) {
        match change {
            ModelPickerChange::Provider(provider) => {
                self.provider = provider;
                self.selection = ModelSelection::default();
                self.permission_mode = None;
            }
            ModelPickerChange::Model {
                id,
                retained_effort,
            } => {
                if id != self.selection.model {
                    self.selection.reasoning_effort = retained_effort;
                    self.selection.fast_mode = None;
                }
                self.selection.model = id;
            }
            ModelPickerChange::Effort { model, effort } => {
                self.selection.model = Some(model);
                self.selection.reasoning_effort = effort;
            }
            ModelPickerChange::Speed { model, fast } => {
                self.selection.model = Some(model);
                self.selection.fast_mode = Some(fast);
            }
        }
    }

    fn draft(&self) -> Option<ScheduledTaskDraft> {
        let interval_minutes = self.interval_minutes.trim().parse::<u64>().ok()?;
        if interval_minutes == 0
            || self.folder.trim().is_empty()
            || self.prompt.trim().is_empty()
            || (self.routing_mode == SessionRoutingMode::Group && self.routing_group_id.is_none())
        {
            return None;
        }
        Some(ScheduledTaskDraft {
            provider: self.provider,
            selection: self.selection.clone(),
            permission_mode: self.permission_mode.clone(),
            routing_mode: self.routing_mode,
            routing_group_id: if self.routing_mode == SessionRoutingMode::Group {
                self.routing_group_id.clone()
            } else {
                None
            },
            folder: self.folder.trim().to_owned(),
            prompt: self.prompt.clone(),
            interval_minutes,
            enabled: self.enabled,
        })
    }
}

fn tr(language: Language, zh: &'static str, en: &'static str, ja: &'static str) -> &'static str {
    match language {
        Language::Chinese => zh,
        Language::English => en,
        Language::Japanese => ja,
    }
}

/// Render one frame. The caller refreshes `tasks` after handling actions. A
/// pending backend request should be tracked by the caller to prevent retries.
pub(in crate::desktop) fn show_scheduler(
    ctx: &egui::Context,
    state: &mut SchedulerState,
    tasks: &[ScheduledTask],
    model_catalogs: &ModelCatalogCache,
    routing_groups: &[RoutingGroup],
) -> Vec<SchedulerAction> {
    if !state.open {
        return Vec::new();
    }
    let language = ctx
        .data(|data| data.get_temp::<Language>(egui::Id::new("interface language")))
        .unwrap_or_default();
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let mut actions = Vec::new();
    let mut open = state.open;
    egui::Window::new(t("定时提示词任务", "Scheduled prompts", "定期プロンプト"))
        .id(egui::Id::new("scheduler dialog"))
        .open(&mut open)
        .default_width(560.0)
        .resizable(true)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(600.0)
                .show(ui, |ui| {
                    ui.label(t("仅在本机 Naro 运行时执行；首次执行在一个间隔后，离线期间错过的任务不会补跑。执行可能需要手动授权。", "Runs only while Naro is open on this computer. The first run is after one interval; missed runs are skipped. Execution may require approval.", "この端末で Naro の実行中のみ動作します。最初の実行は 1 間隔後で、停止中の実行は省略されます。承認が必要な場合があります。"));
                    if let Some(error) = &state.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    ui.heading(t("任务列表", "Tasks", "タスク一覧"));
                    if tasks.is_empty() {
                        ui.label(t(
                            "暂无定时任务",
                            "No scheduled tasks yet",
                            "定期タスクはありません",
                        ));
                    }
                    for task in tasks {
                        ui.group(|ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.add(AtomLayout::new((
                                    provider_logo(ui, task.provider),
                                    RichText::new(task.provider.label()).strong(),
                                )));
                                ui.label(format!(
                                    "{} {}",
                                    task.interval_minutes,
                                    t("分钟", "min", "分")
                                ));
                                let mut enabled = task.enabled;
                                if ui
                                    .checkbox(&mut enabled, t("启用", "Enabled", "有効"))
                                    .changed()
                                {
                                    actions.push(SchedulerAction::SetEnabled {
                                        id: task.id.clone(),
                                        enabled,
                                    });
                                }
                            });
                            ui.label(RichText::new(&task.folder).weak());
                            let route = match task.routing_mode {
                                SessionRoutingMode::Inherit => t("继承全局", "Follow global", "全体設定に従う").to_owned(),
                                SessionRoutingMode::Off => t("关闭", "Off", "オフ").to_owned(),
                                SessionRoutingMode::Group => task.routing_group_id.as_ref().map(|id| routing_groups.iter().find(|g| &g.id == id).map(|g| g.name.clone()).unwrap_or_else(|| id.clone())).unwrap_or_default(),
                            };
                            let catalog = model_catalogs
                                .entry(&ModelCatalogScope::Local, task.provider)
                                .and_then(|entry| entry.catalog.as_ref());
                            ui.label(RichText::new(task_settings_summary(language, task, catalog, &route)).weak());
                            ui.label(&task.prompt);
                            if state.confirm_delete.as_deref() == Some(&task.id) {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t(
                                        "确定删除？",
                                        "Delete this task?",
                                        "このタスクを削除しますか？",
                                    ));
                                    if ui
                                        .button(t("确认删除", "Confirm delete", "削除する"))
                                        .clicked()
                                    {
                                        actions.push(SchedulerAction::Delete {
                                            id: task.id.clone(),
                                        });
                                        state.confirm_delete = None;
                                    }
                                    if ui.button(t("取消", "Cancel", "キャンセル")).clicked()
                                    {
                                        state.confirm_delete = None;
                                    }
                                });
                            } else if ui.button(t("删除", "Delete", "削除")).clicked() {
                                state.confirm_delete = Some(task.id.clone());
                            }
                        });
                    }
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.heading(t("新建任务", "New task", "新しいタスク"));
                    if state.model_settings(ui, model_catalogs) {
                        actions.push(SchedulerAction::RefreshModels);
                    }
                    let default = language.text("默认");
                    let catalog = model_catalogs
                        .entry(&ModelCatalogScope::Local, state.provider)
                        .and_then(|entry| entry.catalog.as_ref());
                    ui.label(permission_category(language, state.provider));
                    let permission_label = permission_label(language, catalog, state.permission_mode.as_deref()).unwrap_or(default);
                    egui::ComboBox::from_id_salt("scheduler permission").selected_text(permission_label).show_ui(ui, |ui| {
                        ui.selectable_value(&mut state.permission_mode, None, default);
                        if let Some(catalog) = catalog {
                            for permission in &catalog.permission_modes {
                                ui.selectable_value(&mut state.permission_mode, Some(permission.id.clone()), language.text(&permission.label)).on_hover_text(language.text(&permission.description));
                            }
                        }
                    });
                    ui.label(RichText::new(t("权限可能允许任务自动修改文件或执行命令，请按需选择。", "Permissions may allow automatic file changes or command execution; choose carefully.", "権限によってファイル変更やコマンドの自動実行が許可される場合があります。")).weak());
                    ui.label(t("路由", "Routing", "ルーティング"));
                    let route_label = match state.routing_mode {
                        SessionRoutingMode::Inherit => t("继承全局", "Follow global", "全体設定に従う"),
                        SessionRoutingMode::Off => t("关闭", "Off", "オフ"),
                        SessionRoutingMode::Group => t("指定路由组", "Specific group", "グループを指定"),
                    };
                    egui::ComboBox::from_id_salt("scheduler routing").selected_text(route_label).show_ui(ui, |ui| {
                        ui.selectable_value(&mut state.routing_mode, SessionRoutingMode::Inherit, t("继承全局", "Follow global", "全体設定に従う"));
                        ui.selectable_value(&mut state.routing_mode, SessionRoutingMode::Off, t("关闭", "Off", "オフ"));
                        ui.selectable_value(&mut state.routing_mode, SessionRoutingMode::Group, t("指定路由组", "Specific group", "グループを指定"));
                    });
                    if state.routing_mode == SessionRoutingMode::Group {
                        if state.routing_group_id.as_ref().is_some_and(|id| !routing_groups.iter().any(|g| &g.id == id)) { state.routing_group_id = None; }
                        let label = state.routing_group_id.as_ref().and_then(|id| routing_groups.iter().find(|g| &g.id == id)).map(|g| g.name.as_str()).unwrap_or(t("请选择路由组", "Select a group", "グループを選択"));
                        egui::ComboBox::from_id_salt("scheduler routing group").selected_text(label).show_ui(ui, |ui| {
                            for group in routing_groups { ui.selectable_value(&mut state.routing_group_id, Some(group.id.clone()), &group.name); }
                        });
                    } else { state.routing_group_id = None; }
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            action_dialog_field(
                                ui,
                                t("文件夹", "Folder", "フォルダー"),
                                TextEdit::singleline(&mut state.folder),
                            );
                        });
                    });
                    if ui
                        .add(Button::new(t(
                            "选择文件夹…",
                            "Choose folder…",
                            "フォルダーを選択…",
                        )))
                        .clicked()
                    {
                        actions.push(SchedulerAction::ChooseFolder);
                    }
                    action_dialog_field(
                        ui,
                        t("提示词", "Prompt", "プロンプト"),
                        TextEdit::multiline(&mut state.prompt).desired_rows(4),
                    );
                    action_dialog_field(
                        ui,
                        t("间隔（分钟）", "Interval (minutes)", "間隔（分）"),
                        TextEdit::singleline(&mut state.interval_minutes),
                    );
                    ui.label(
                        RichText::new(t(
                            "请输入大于 0 的整数",
                            "Enter a whole number greater than 0",
                            "1 以上の整数を入力してください",
                        ))
                        .weak(),
                    );
                    ui.checkbox(
                        &mut state.enabled,
                        t("创建后启用", "Enable on creation", "作成後に有効化"),
                    );
                    let draft = state.draft();
                    if action_dialog_primary(
                        ui,
                        t("创建任务", "Create task", "タスクを作成"),
                        draft.is_some(),
                    ) {
                        if let Some(draft) = draft {
                            actions.push(SchedulerAction::Create(draft));
                        }
                    }
                });
        });
    state.open = open;
    actions
}

fn permission_category(language: Language, provider: Provider) -> &'static str {
    language.text(if provider == Provider::Antigravity {
        "CLI 执行模式"
    } else {
        "权限"
    })
}

fn permission_label<'a>(
    language: Language,
    catalog: Option<&'a ModelCatalog>,
    id: Option<&'a str>,
) -> Option<&'a str> {
    let id = id?;
    let choice =
        catalog.and_then(|catalog| catalog.permission_modes.iter().find(|mode| mode.id == id));
    Some(choice.map_or(id, |mode| language.text(&mode.label)))
}

fn task_settings_summary(
    language: Language,
    task: &ScheduledTask,
    catalog: Option<&ModelCatalog>,
    route: &str,
) -> String {
    let default = language.text("默认");
    let model_id = task.selection.model.as_deref();
    let model = catalog.and_then(|catalog| {
        let id = model_id.or(catalog.default_model.as_deref())?;
        catalog.models.iter().find(|model| model.id == id)
    });
    let model_label = model_id.map_or(default, |id| model.map_or(id, |model| model.label.as_str()));
    let effort_label = task
        .selection
        .reasoning_effort
        .as_deref()
        .map_or(default, |id| {
            model
                .and_then(|model| model.reasoning_choice(Some(id)))
                .map_or(id, |effort| language.text(&effort.label))
        });
    let permission =
        permission_label(language, catalog, task.permission_mode.as_deref()).unwrap_or(default);
    let mut summary = [
        (language.text("模型"), model_label),
        (language.text("思考强度"), effort_label),
        (permission_category(language, task.provider), permission),
        (tr(language, "路由", "Routing", "ルーティング"), route),
    ]
    .map(|(category, mode)| {
        language.format(
            "{category}：{mode}",
            &[("category", category), ("mode", mode)],
        )
    })
    .join(" · ");
    if let Some(fast) = task.selection.fast_mode {
        summary.push_str(" · ");
        summary.push_str(language.text(if fast { "快速模式" } else { "标准速度" }));
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Model, ReasoningChoice};

    #[test]
    fn validates_draft_without_losing_prompt_whitespace() {
        let mut state = SchedulerState {
            folder: " /tmp ".into(),
            prompt: " hello\n".into(),
            ..Default::default()
        };
        state.apply_model_change(ModelPickerChange::Effort {
            model: "model-a".into(),
            effort: Some("high".into()),
        });
        state.apply_model_change(ModelPickerChange::Speed {
            model: "model-a".into(),
            fast: true,
        });
        state.permission_mode = Some("default".into());
        state.routing_mode = SessionRoutingMode::Group;
        assert!(state.draft().is_none());
        state.routing_group_id = Some("group-a".into());
        let draft = state.draft().unwrap();
        assert_eq!(draft.selection.model.as_deref(), Some("model-a"));
        assert_eq!(draft.selection.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(draft.selection.fast_mode, Some(true));
        assert_eq!(draft.permission_mode.as_deref(), Some("default"));
        assert_eq!(draft.routing_mode, SessionRoutingMode::Group);
        assert_eq!(draft.routing_group_id.as_deref(), Some("group-a"));
        assert_eq!(draft.folder, "/tmp");
        assert_eq!(draft.prompt, " hello\n");
        state.interval_minutes = "0".into();
        assert!(state.draft().is_none());
        state.interval_minutes = "1.5".into();
        assert!(state.draft().is_none());
    }

    #[test]
    fn schedule_model_picker_selects_model_and_effort_and_restores_default() {
        let ctx = egui::Context::default();
        super::super::setup(&ctx);
        Language::English.apply(&ctx);
        let mut catalogs = ModelCatalogCache::default();
        let scope = ModelCatalogScope::Local;
        let provider = Provider::Codex;
        let id = catalogs.start(&scope, provider, false).unwrap();
        let catalog = ModelCatalog {
            models: ["Local first", "Local second"]
                .map(|name| Model {
                    id: name.into(),
                    label: name.into(),
                    reasoning_efforts: vec![
                        ReasoningChoice::from("Low"),
                        ReasoningChoice::from("High"),
                    ],
                    default_reasoning_effort: Some("Low".into()),
                    fast_mode: false,
                    default_fast_mode: None,
                })
                .into(),
            default_model: Some("Local first".into()),
            ..Default::default()
        };
        catalogs.complete(&scope, provider, id, Ok(catalog));
        let mut state = SchedulerState {
            open: true,
            folder: "test-folder".into(),
            prompt: "scheduled prompt".into(),
            ..Default::default()
        };

        let draw = |state: &mut SchedulerState, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1000., 800.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    show_scheduler(ctx, state, &[], &catalogs, &[]);
                },
            )
        };
        let click = |state: &mut SchedulerState, label: &str| {
            let _ = draw(state, vec![]);
            let frame = draw(state, vec![]);
            let pos = frame
                .shapes
                .iter()
                .rev()
                .find_map(|clipped| {
                    let egui::Shape::Text(text) = &clipped.shape else {
                        return None;
                    };
                    let center = text.visual_bounding_rect().center();
                    (text.galley.text() == label && clipped.clip_rect.contains(center))
                        .then_some(center)
                })
                .unwrap_or_else(|| panic!("missing visible label: {label}"));
            let mut events = vec![egui::Event::PointerMoved(pos)];
            events.extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            let _ = draw(state, events);
        };

        click(&mut state, "Default model · Local first · Low");
        click(&mut state, "Default model · Local first");
        click(&mut state, "Local second");
        click(&mut state, "High");
        let draft = state.draft().unwrap();
        assert_eq!(draft.selection.model.as_deref(), Some("Local second"));
        assert_eq!(draft.selection.reasoning_effort.as_deref(), Some("High"));

        click(&mut state, "Use default effort");
        assert!(state.selection.reasoning_effort.is_none());
        click(&mut state, "Local second");
        click(&mut state, "Default model");
        let draft = state.draft().unwrap();
        assert_eq!(draft.selection.model, None);
        assert!(draft.selection.reasoning_effort.is_none());
    }
}
