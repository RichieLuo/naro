use super::*;
use crate::engine::ReasoningChoice;

const MODEL_LABEL_FONT_SIZE: f32 = 12.;
const MODEL_BUTTON_HEIGHT: f32 = 30.;
const EFFORT_TRACK_HEIGHT: f32 = 94.;

/// Renders model controls and reports changes for the caller to apply to its own settings.
pub(super) struct ModelPicker<'a> {
    pub provider: Provider,
    pub available_providers: &'a [Provider],
    pub catalog: Option<&'a ModelCatalog>,
    pub catalog_entry: Option<&'a CachedModelCatalog>,
    pub model: Option<&'a str>,
    pub reasoning_effort: Option<&'a str>,
    pub fast_mode: Option<bool>,
    pub needs_reselect: Option<&'a str>,
    pub mode: ModelPickerMode,
}

#[derive(Clone, Copy)]
pub(super) enum ModelPickerMode {
    Conversation { show_effort_text: bool },
    ScheduledTask,
    DefaultSession,
    /// Renders the configuration panel directly inline (e.g. a team role-edit modal),
    /// with no floating trigger/popup and at the full available width.
    TeamMemberInline,
}

pub(super) enum ModelPickerChange {
    Provider(Provider),
    Model {
        id: Option<String>,
        retained_effort: Option<String>,
    },
    Effort {
        model: String,
        effort: Option<String>,
    },
    Speed {
        model: String,
        fast: bool,
    },
}

#[derive(Default)]
pub(super) struct ModelPickerResponse {
    pub opened: bool,
    pub refresh: bool,
    pub change: Option<ModelPickerChange>,
}

impl ModelPicker<'_> {
    pub(super) fn show(self, ui: &mut Ui) -> ModelPickerResponse {
        self.show_with_footer(ui, &mut false, |_, _| {})
    }

    pub(super) fn show_with_footer(
        self,
        ui: &mut Ui,
        footer_dropdown_open: &mut bool,
        footer: impl FnOnce(&mut Ui, &mut bool),
    ) -> ModelPickerResponse {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let choices = self
            .catalog
            .map_or(&[][..], |catalog| catalog.models.as_slice());
        let request = self.catalog_entry.and_then(|entry| entry.request.as_ref());
        let pending = request.is_some();
        let manual_pending = request.is_some_and(|request| request.manual);
        let model_error = self.catalog_entry.and_then(|entry| entry.error.as_deref());
        let scheduled = matches!(self.mode, ModelPickerMode::ScheduledTask);
        let session_defaults = matches!(self.mode, ModelPickerMode::DefaultSession);
        let inline = matches!(self.mode, ModelPickerMode::TeamMemberInline);
        let conversation = matches!(self.mode, ModelPickerMode::Conversation { .. });
        let follows_default = scheduled && self.model.is_none();
        let model_id = if follows_default {
            self.catalog
                .and_then(|catalog| catalog.default_model.as_deref())
        } else {
            self.model
        };
        let selected = choices
            .iter()
            .find(|model| Some(model.id.as_str()) == model_id);
        let needs_reselect = self.needs_reselect.or_else(|| {
            self.model
                .filter(|_| self.catalog.is_some() && !pending && selected.is_none())
        });
        let selected_effort =
            selected.and_then(|model| model.reasoning_choice(self.reasoning_effort));
        let label = selected.map(|model| model.label.as_str()).or(model_id);
        let default_label = language.text("默认模型");
        let selected_label = if follows_default {
            label.map_or_else(
                || default_label.to_owned(),
                |label| format!("{default_label} · {label}"),
            )
        } else {
            label
                .unwrap_or_else(|| {
                    language.text(if session_defaults {
                        "自动选择"
                    } else {
                        "选择模型"
                    })
                })
                .to_owned()
        };
        let heading = language.text(if session_defaults {
            "引擎默认配置"
        } else {
            "模型设置"
        });
        let mut result = ModelPickerResponse::default();

        // Use a stable id for the panel state so it can be read *before* the trigger is
        // built. This lets the trigger caption be frozen while the panel is open, which
        // keeps the popup anchor from moving when the effort track is dragged.
        // `open_bool` (plus the close behaviour below) is the source of truth for the
        // open state; a transiently missing popup response must not reset it.
        let mode_key = match self.mode {
            ModelPickerMode::Conversation { show_effort_text } => {
                ("conversation", show_effort_text)
            }
            ModelPickerMode::ScheduledTask => ("scheduled", false),
            ModelPickerMode::DefaultSession => ("session", false),
            ModelPickerMode::TeamMemberInline => ("team-member-inline", false),
        };
        let picker_id = if session_defaults {
            ui.make_persistent_id("engine-defaults")
        } else {
            ui.make_persistent_id(("model-picker", mode_key))
        };
        let panel_id = picker_id.with("popup");
        let dragging_id = panel_id.with("dragging");
        let dropdown_id = picker_id.with("model-dropdown");
        let model_popup_id = dropdown_id.with("popup");
        let (mut panel_open, mut dropdown_open) = ui
            .data(|data| data.get_temp::<(bool, bool)>(panel_id))
            .unwrap_or_default();

        let trigger = (!session_defaults && !inline).then(|| {
            let loading = pending && self.catalog.is_none() && model_id.is_none();
            let reselect = self.needs_reselect.is_some() && model_id.is_none();
            let caption = if loading {
                language.text("正在读取模型…").to_owned()
            } else if reselect {
                language.text("请重新选择模型").to_owned()
            } else if let Some(effort) = selected_effort {
                format!("{selected_label} · {}", language.text(&effort.label))
            } else {
                selected_label.clone()
            };
            let hide_effort = matches!(
                self.mode,
                ModelPickerMode::Conversation {
                    show_effort_text: false
                }
            );
            let has_effort_caption = !loading && !reselect && selected_effort.is_some();
            // Freeze the caption width while the panel is open: the effort label changes
            // during a drag and would otherwise move the popup anchored to the trigger.
            let visible_caption = if has_effort_caption && (panel_open || hide_effort) {
                &selected_label
            } else {
                &caption
            };
            let fast_model = selected.filter(|model| model.fast_mode);
            let (trigger, speed_clicked) = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                let trigger = model_picker_button(
                    ui,
                    visible_caption,
                    &format!("{heading} · {caption}"),
                    fast_model.is_some(),
                );
                let clicked = if let Some(model) = fast_model {
                    let fast = model.speed_choice(self.fast_mode).unwrap_or(false);
                    speed_button(ui, fast)
                } else {
                    false
                };
                (trigger, clicked)
            })
            .inner;
            let trigger = trigger.on_hover_text(format!("{heading} · {visible_caption}"));
            if speed_clicked
                && let Some(model) = fast_model
            {
                let fast = model.speed_choice(self.fast_mode).unwrap_or(false);
                result.change = Some(ModelPickerChange::Speed {
                    model: model.id.clone(),
                    fast: !fast,
                });
            }
            trigger
        });

        if trigger.as_ref().is_some_and(|trigger| trigger.clicked()) {
            panel_open = !panel_open;
            result.opened = panel_open;
            if panel_open {
                egui::Popup::close_all(ui.ctx());
            }
        }
        if !session_defaults && !inline && (!panel_open || result.opened) {
            dropdown_open = false;
            *footer_dropdown_open = false;
        }
        let sticky_drag = ui
            .data(|data| data.get_temp::<bool>(dragging_id))
            .unwrap_or(false);
        if !panel_open && sticky_drag {
            ui.data_mut(|data| data.insert_temp(dragging_id, false));
        }
        let close_behavior = if dropdown_open
            || *footer_dropdown_open
            || sticky_drag
            || ui.ctx().dragged_id().is_some()
        {
            egui::PopupCloseBehavior::IgnoreClicks
        } else {
            egui::PopupCloseBehavior::CloseOnClickOutside
        };
        let show_panel = |ui: &mut Ui| {
            let panel_width = if session_defaults || inline {
                ui.available_width()
            } else if self.available_providers.is_empty() {
                300.
            } else {
                420.0_f32.min((ui.ctx().content_rect().width() - 32.).max(320.))
            };
            ui.set_width(panel_width);
            ui.horizontal(|ui| {
                ui.label(RichText::new(heading).strong().size(15.));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    result.refresh = ui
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
            if session_defaults {
                ui.add(
                    Label::new(
                        RichText::new(language.text("分别设置每个引擎的模型和思考强度。"))
                            .color(palette.muted)
                            .size(12.),
                    )
                    .wrap(),
                );
                ui.add_space(8.);
            } else {
                ui.add_space(4.);
            }
            if self.available_providers.is_empty() {
                ui.add(
                    Label::new(
                        RichText::new(language.text("未检测到可用 CLI，请在设置中配置 CLI 路径。"))
                            .color(palette.warn)
                            .size(12.),
                    )
                    .wrap(),
                );
                dropdown_open = false;
            } else {
                let rail_width = 132.0_f32;
                let divider_gap = 12.0_f32;
                ui.horizontal_top(|ui| {
                    let left = ui
                        .vertical(|ui| {
                            ui.set_width(rail_width);
                            let next_provider = if session_defaults {
                                let label_height = ui.fonts_mut(|fonts| {
                                    fonts.row_height(&FontId::proportional(MODEL_LABEL_FONT_SIZE))
                                });
                                let height = label_height
                                    + MODEL_BUTTON_HEIGHT
                                    + EFFORT_TRACK_HEIGHT
                                    + 2. * ui.spacing().item_spacing.y;
                                ui.set_height(height);
                                provider_buttons(ui, self.provider, self.available_providers)
                            } else {
                                provider_rail(
                                    ui,
                                    picker_id.with("engine-rail"),
                                    self.provider,
                                    self.available_providers,
                                    240.,
                                )
                            };
                            if let Some(provider) = next_provider {
                                result.change = Some(ModelPickerChange::Provider(provider));
                            }
                        })
                        .response
                        .rect;
                    ui.add_space(divider_gap);
                    let detail_width = if session_defaults {
                        ui.available_width()
                    } else {
                        (panel_width - rail_width - divider_gap).max(176.)
                    };
                    let right = ui
                        .vertical(|ui| {
                            ui.set_width(detail_width);
                            if pending && self.catalog.is_none() {
                                ui.label(
                                    RichText::new(language.text("正在读取模型…"))
                                        .color(palette.muted)
                                        .size(12.),
                                );
                            } else if !pending && let Some(problem) = model_error {
                                ui.add(
                                    Label::new(
                                        RichText::new(language.text(problem))
                                            .color(palette.warn)
                                            .size(12.),
                                    )
                                    .wrap(),
                                );
                            }
                            if let Some(missing) = needs_reselect {
                                let message = language.format(
                                    "模型「{model}」当前不可用，请重新选择模型。",
                                    &[("model", missing)],
                                );
                                ui.add(
                                    Label::new(
                                        RichText::new(message).color(palette.warn).size(12.),
                                    )
                                    .wrap(),
                                );
                            } else if conversation
                                && !pending
                                && !choices.is_empty()
                                && selected.is_none()
                            {
                                ui.add(
                                    Label::new(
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
                                    .size(MODEL_LABEL_FONT_SIZE),
                            );
                            let empty_choice = match self.mode {
                                ModelPickerMode::DefaultSession => Some(language.text("自动选择")),
                                ModelPickerMode::ScheduledTask => Some(default_label),
                                ModelPickerMode::Conversation { .. }
                                | ModelPickerMode::TeamMemberInline => None,
                            };
                            // Fast mode belongs next to the model dropdown in every mode.
                            // Keep both on one row and only reserve room for the lightning
                            // button when the selected model actually supports fast mode.
                            let fast_model = selected.filter(|model| model.fast_mode);
                            let fast = fast_model
                                .map(|model| model.speed_choice(self.fast_mode).unwrap_or(false))
                                .unwrap_or(false);
                            let dropdown_selected = dropdown_open;
                            let (model_trigger, speed_clicked) = ui.horizontal(|ui| {
                                let gap = 2.;
                                ui.spacing_mut().item_spacing.x = gap;
                                let trigger_width = if fast_model.is_some() {
                                    (ui.available_width() - (SPEED_BUTTON_WIDTH + gap)).max(0.)
                                } else {
                                    ui.available_width()
                                };
                                let mut atoms = egui::Atoms::new((
                                    RichText::new(selected_label.as_str()).color(palette.ink),
                                    Atom::grow(),
                                ));
                                atoms.push_right(Icon::Down.atom());
                                let button = Button::new(atoms)
                                    .min_size(vec2(trigger_width, MODEL_BUTTON_HEIGHT))
                                    .corner_radius(8)
                                    .truncate()
                                    .selected(dropdown_selected)
                                    .atom_ui(ui);
                                Icon::Down.paint_in(ui, &button, palette.muted);
                                let trigger = button.response;
                                let clicked = if fast_model.is_some() {
                                    speed_button(ui, fast)
                                } else {
                                    false
                                };
                                (trigger, clicked)
                            })
                            .inner;
                            if speed_clicked
                                && result.change.is_none()
                                && let Some(model) = fast_model
                            {
                                result.change = Some(ModelPickerChange::Speed {
                                    model: model.id.clone(),
                                    fast: !fast,
                                });
                            }
                            if model_trigger.clicked() {
                                dropdown_open = !dropdown_open;
                            }
                            if session_defaults && !model_trigger.interact_rect.is_positive() {
                                dropdown_open = false;
                            }
                            let screen = ui.ctx().content_rect();
                            let space_below =
                                (screen.bottom() - model_trigger.rect.bottom() - 16.).max(0.);
                            let space_above =
                                (model_trigger.rect.top() - screen.top() - 16.).max(0.);
                            let open_up = space_below < 240. && space_above > space_below;
                            let available_space = if open_up { space_above } else { space_below };
                            let menu_height = available_space.clamp(160., 320.);
                            let mut picked_model: Option<Option<String>> = None;
                            if dropdown_open && !session_defaults {
                                ui.ctx().set_sublayer(
                                    ui.layer_id(),
                                    egui::LayerId::new(egui::Order::Foreground, model_popup_id),
                                );
                            }
                            egui::Popup::menu(&model_trigger)
                                .id(model_popup_id)
                                .open_bool(&mut dropdown_open)
                                .align(if open_up {
                                    egui::RectAlign::TOP_START
                                } else {
                                    egui::RectAlign::BOTTOM_START
                                })
                                .gap(4.)
                                .width(model_trigger.rect.width())
                                .frame(popup(palette, Margin::same(6)))
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    ui.set_width((model_trigger.rect.width() - 12.).max(140.));
                                    egui::ScrollArea::vertical()
                                        .id_salt(dropdown_id.with("scroll"))
                                        .max_height(menu_height)
                                        .min_scrolled_height(menu_height)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing.y = 2.;
                                            if let Some(label) = empty_choice
                                                && model_row(ui, label, self.model.is_none())
                                            {
                                                picked_model = Some(None);
                                            }
                                            if let Some(id) =
                                                self.model.filter(|_| selected.is_none())
                                            {
                                                let _ = model_row(ui, id, true);
                                            }
                                            for choice in choices {
                                                let active = self.model == Some(choice.id.as_str());
                                                if model_row(ui, &choice.label, active) {
                                                    picked_model = Some(Some(choice.id.clone()));
                                                }
                                            }
                                        });
                                });
                            if picked_model.is_some() {
                                dropdown_open = false;
                            }
                            if let Some(id) = picked_model
                                .filter(|id| !session_defaults || id.as_deref() != self.model)
                            {
                                let retained_effort = selected_effort
                                    .filter(|_| {
                                        !(scheduled || session_defaults)
                                            || self.reasoning_effort.is_some()
                                    })
                                    .filter(|effort| {
                                        choices.iter().any(|model| {
                                            Some(&model.id) == id.as_ref()
                                                && model
                                                    .reasoning_choice(Some(&effort.id))
                                                    .is_some()
                                        })
                                    })
                                    .map(|effort| effort.id.clone());
                                result.change = Some(ModelPickerChange::Model {
                                    id,
                                    retained_effort,
                                });
                            }
                            if let Some(model) = selected {
                                if let Some(effort) =
                                    effort_track(ui, &model.reasoning_efforts, selected_effort)
                                    && result.change.is_none()
                                {
                                    result.change = Some(ModelPickerChange::Effort {
                                        model: model.id.clone(),
                                        effort: Some(effort.id.clone()),
                                    });
                                }
                                if scheduled
                                    && self.reasoning_effort.is_some()
                                    && ui.button(language.text("使用默认强度")).clicked()
                                    && result.change.is_none()
                                {
                                    result.change = Some(ModelPickerChange::Effort {
                                        model: model.id.clone(),
                                        effort: None,
                                    });
                                }
                            }
                            // The close behaviour is decided before the panel is rendered, so
                            // remember an active effort drag for the following frame as well.
                            // This prevents the drag-stop click from closing the popup.
                            let effort_drag = selected.is_some() && ui.ctx().dragged_id().is_some();
                            ui.data_mut(|data| data.insert_temp(dragging_id, effort_drag));
                        })
                        .response
                        .rect;
                    let divider_x = left.right() + divider_gap * 0.5;
                    let top = left.top().min(right.top());
                    let bottom = left.bottom().max(right.bottom());
                    ui.painter().vline(
                        divider_x,
                        top..=bottom,
                        egui::Stroke::new(1., palette.line),
                    );
                });
            }
            if dropdown_open {
                *footer_dropdown_open = false;
            }
            footer(ui, footer_dropdown_open);
            if *footer_dropdown_open {
                dropdown_open = false;
            }
        };
        if let Some(trigger) = &trigger {
            egui::Popup::menu(trigger)
                .open_bool(&mut panel_open)
                .align(egui::RectAlign::TOP_END)
                .gap(7.)
                .frame(popup(palette, Margin::same(12)))
                .close_behavior(close_behavior)
                .show(show_panel);
        } else {
            show_panel(ui);
        }
        if matches!(result.change, Some(ModelPickerChange::Provider(_))) {
            dropdown_open = false;
            *footer_dropdown_open = false;
        }
        ui.data_mut(|d| d.insert_temp(panel_id, (panel_open, dropdown_open)));
        if result.change.is_some() {
            ui.ctx().request_repaint();
        }
        result
    }
}

const SPEED_BUTTON_WIDTH: f32 = 36.;

fn model_picker_button(
    ui: &mut Ui,
    caption: &str,
    description: &str,
    has_speed: bool,
) -> egui::Response {
    let palette = Palette::of(ui);
    let mut atoms = Atoms::new(RichText::new(caption).color(palette.muted).size(12.5));
    atoms.push_right(Icon::Down.atom());
    let mut width = ui.available_width();
    if has_speed {
        let gap = 2.;
        ui.spacing_mut().item_spacing.x = gap;
        width -= SPEED_BUTTON_WIDTH + gap;
    }
    let trigger = ui
        .allocate_ui(vec2(width.max(0.), 33.), |ui| {
            let button = Button::new(atoms)
                .frame_when_inactive(false)
                .truncate()
                .min_size(vec2(0., 33.))
                .atom_ui(ui);
            Icon::Down.paint_in(ui, &button, palette.muted);
            button.response
        })
        .inner;
    trigger
        .widget_info(|| WidgetInfo::labeled(WidgetType::Button, trigger.enabled(), description));
    trigger
}

fn speed_button(ui: &mut Ui, fast: bool) -> bool {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let icon = if fast {
        Icon::LightningFilled
    } else {
        Icon::Lightning
    };
    let button = Button::new(icon.atom())
        .frame_when_inactive(false)
        .stroke(Stroke::NONE)
        .min_size(vec2(SPEED_BUTTON_WIDTH, 33.))
        .atom_ui(ui);
    icon.paint_in(
        ui,
        &button,
        if fast { palette.accent } else { palette.muted },
    );
    let mut response = button.response;
    let clicked = response.clicked();
    if clicked {
        response.mark_changed();
    }
    let enabled = if clicked { !fast } else { fast };
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::Checkbox,
            response.enabled(),
            enabled,
            language.text("快速模式"),
        )
    });
    response.on_hover_text(language.text(if enabled {
        "快速模式"
    } else {
        "标准速度"
    }));
    clicked
}

pub(super) fn provider_rail(
    ui: &mut Ui,
    scroll_id: egui::Id,
    provider: Provider,
    available_providers: &[Provider],
    max_height: f32,
) -> Option<Provider> {
    egui::ScrollArea::vertical()
        .id_salt(scroll_id)
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| provider_buttons(ui, provider, available_providers))
        .inner
}

fn provider_buttons(
    ui: &mut Ui,
    provider: Provider,
    available_providers: &[Provider],
) -> Option<Provider> {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let width = ui.available_width();
    ui.spacing_mut().item_spacing.y = 4.;
    if !available_providers.contains(&provider) {
        let text = RichText::new(format!("{} ({})", provider.label(), language.text("不可用")))
            .size(12.5)
            .color(palette.muted);
        let atoms = egui::Atoms::new((provider_logo(ui, provider), text, Atom::grow()));
        ui.add_enabled(
            false,
            Button::new(atoms)
                .min_size(vec2(width, 30.))
                .corner_radius(8)
                .truncate()
                .selected(true),
        );
    }
    let mut chosen = None;
    for &option in available_providers {
        let active = option == provider;
        let text = RichText::new(option.label()).size(12.5).color(if active {
            palette.accent
        } else {
            palette.ink
        });
        let atoms = egui::Atoms::new((provider_logo(ui, option), text, Atom::grow()));
        let button = ui.add(
            Button::new(atoms)
                .min_size(vec2(width, 30.))
                .corner_radius(8)
                .truncate()
                .selected(active),
        );
        if button.clicked() && !active {
            chosen = Some(option);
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

pub(super) const EFFORT_PALETTES: [[Color32; 3]; 7] = [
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
    [
        Color32::from_rgb(134, 51, 0),
        Color32::from_rgb(232, 117, 24),
        Color32::from_rgb(255, 196, 128),
    ],
    [
        Color32::from_rgb(137, 13, 60),
        Color32::from_rgb(223, 56, 89),
        Color32::from_rgb(255, 154, 159),
    ],
];

pub(super) fn effort_palette_index(id: &str, index: usize, count: usize) -> usize {
    match id {
        "none" | "minimal" | "low" => 0,
        "medium" => 1,
        "high" => 2,
        "xhigh" => 3,
        "max" => 4,
        "ultra" => 5,
        "ultracode" => 6,
        _ => {
            let last_choice = count.saturating_sub(1);
            let position = index.min(last_choice) as f32 / last_choice.max(1) as f32;
            (position * (EFFORT_PALETTES.len() - 1) as f32).round() as usize
        }
    }
}

fn paint_effort_capsule(painter: &egui::Painter, rect: Rect, colors: [Color32; 3]) {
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

fn paint_effort_particles(ui: &Ui, id: egui::Id, fill: Rect) {
    const SPACING: f32 = 14.;
    const PATTERN_COUNT: usize = 22;
    let width = fill.width();
    let speed = 24. + 48. * (width / 300.).min(1.);
    let now = ui.input(|input| input.time);
    let distance = ui.data_mut(|data| {
        let (last_time, distance) = data.get_temp_mut_or(id, (now, 0.0_f32));
        let elapsed = (now - *last_time).clamp(0., 0.1) as f32;
        *last_time = now;
        *distance = (*distance + elapsed * speed) % (SPACING * PATTERN_COUNT as f32);
        *distance
    });
    let offset = distance % SPACING;
    let first_index = (distance / SPACING) as usize;
    let capsule_radius = fill.height().min(width) / 2.;
    let painter = ui.painter();
    for slot in 1..=((width + offset) / SPACING) as usize {
        let index = (first_index + slot) % PATTERN_COUNT;
        let x = slot as f32 * SPACING - offset;
        let center = egui::pos2(
            fill.left() + x,
            fill.top() + fill.height() * (0.18 + (index * 37 % 65) as f32 * 0.01),
        );
        let radius = if index % 5 == 0 { 1.4 } else { 0.75 };
        let capsule_center = egui::pos2(
            center
                .x
                .max(fill.left() + capsule_radius)
                .min(fill.right() - capsule_radius),
            fill.center().y,
        );
        if center.distance(capsule_center) + radius < capsule_radius - 0.5 {
            let alpha = ((x / 14.).min((width - x) / 10.).min(1.) * 215.) as u8;
            painter.circle_filled(center, radius + 1.2, Color32::from_white_alpha(alpha / 8));
            painter.circle_filled(center, radius, Color32::from_white_alpha(alpha));
        }
    }
    ui.ctx().request_repaint_after(Duration::from_millis(33));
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
    let (id, rect) = ui.allocate_space(vec2(ui.available_width(), EFFORT_TRACK_HEIGHT));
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
    let last_palette = EFFORT_PALETTES.len() - 1;
    let from = (gradient.floor() as usize).min(last_palette);
    let to = (from + 1).min(last_palette);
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
            if ui.is_rect_visible(fill) {
                paint_effort_particles(ui, id.with("effort_particles"), fill);
            }
        }
        let center = egui::pos2(thumb_x, track.center().y);
        painter.circle_filled(center, 16., colors[1].gamma_multiply(0.09));
        painter.circle_filled(center + vec2(0., 2.), 13., Color32::from_black_alpha(18));
        painter.circle(center, 13., palette.paper, Stroke::new(1., palette.line));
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
