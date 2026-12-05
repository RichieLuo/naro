use super::*;
use crate::engine::{Model, ReasoningChoice};

/// Renders model controls and reports changes for the caller to apply to its own settings.
pub(super) struct ModelPicker<'a> {
    pub provider: Provider,
    pub catalog: Option<&'a ModelCatalog>,
    pub catalog_entry: Option<&'a CachedModelCatalog>,
    pub model: Option<&'a str>,
    pub reasoning_effort: Option<&'a str>,
    pub fast_mode: Option<bool>,
    pub needs_reselect: Option<&'a str>,
    pub allow_default: bool,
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
        let follows_default = self.allow_default && self.model.is_none();
        let model_id = if follows_default {
            self.catalog
                .and_then(|catalog| catalog.default_model.as_deref())
        } else {
            self.model
        };
        let selected = choices
            .iter()
            .find(|model| Some(model.id.as_str()) == model_id);
        let fast_model = selected.filter(|model| model.fast_mode);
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
                .unwrap_or_else(|| language.text("选择模型"))
                .to_owned()
        };
        let caption = if pending && self.catalog.is_none() && model_id.is_none() {
            language.text("正在读取模型…").to_owned()
        } else if self.needs_reselect.is_some() && model_id.is_none() {
            language.text("请重新选择模型").to_owned()
        } else if let Some(effort) = selected_effort {
            format!("{selected_label} · {}", language.text(&effort.label))
        } else {
            selected_label.clone()
        };
        let trigger = model_picker_button(ui, &caption, fast_model.is_some());
        let mut result = ModelPickerResponse::default();
        if let Some(model) = fast_model {
            let fast = model.speed_choice(self.fast_mode).unwrap_or(false);
            if speed_button(ui, fast) {
                result.change = Some(ModelPickerChange::Speed {
                    model: model.id.clone(),
                    fast: !fast,
                });
            }
        }

        let panel = egui::Popup::menu(&trigger);
        result.opened = trigger.clicked() && !panel.is_open();
        let dropdown_id = trigger.id.with("model-dropdown");
        let mut dropdown_open = ui.data(|d| d.get_temp::<bool>(dropdown_id).unwrap_or(false));
        if result.opened || !panel.is_open() {
            dropdown_open = false;
            *footer_dropdown_open = false;
        }
        let close_behavior = if dropdown_open || *footer_dropdown_open {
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
                if let Some(provider) = provider_buttons(ui, self.provider) {
                    result.change = Some(ModelPickerChange::Provider(provider));
                }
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
                    ui.add(Label::new(RichText::new(message).color(palette.warn).size(12.)).wrap());
                } else if !self.allow_default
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
                        .size(12.),
                );
                if let Some(id) = model_dropdown(
                    ui,
                    dropdown_id,
                    &mut dropdown_open,
                    &selected_label,
                    self.model,
                    choices,
                    self.allow_default.then_some(default_label),
                ) {
                    let retained_effort = selected_effort
                        .filter(|_| !self.allow_default || self.reasoning_effort.is_some())
                        .filter(|effort| {
                            choices.iter().any(|model| {
                                Some(&model.id) == id.as_ref()
                                    && model.reasoning_choice(Some(&effort.id)).is_some()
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
                    if self.allow_default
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
                if dropdown_open {
                    *footer_dropdown_open = false;
                }
                footer(ui, footer_dropdown_open);
                if *footer_dropdown_open {
                    dropdown_open = false;
                }
            });
        if matches!(result.change, Some(ModelPickerChange::Provider(_))) {
            dropdown_open = false;
            *footer_dropdown_open = false;
        }
        ui.data_mut(|d| d.insert_temp(dropdown_id, dropdown_open));
        if result.change.is_some() {
            ui.ctx().request_repaint();
        }
        result
    }
}

const SPEED_BUTTON_WIDTH: f32 = 36.;

fn model_picker_button(ui: &mut Ui, caption: &str, has_speed: bool) -> egui::Response {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let description = language.format("模型设置 · {summary}", &[("summary", caption)]);
    let mut atoms = egui::Atoms::new(RichText::new(caption).color(palette.muted).size(12.5));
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
        .widget_info(|| WidgetInfo::labeled(WidgetType::Button, trigger.enabled(), &description));
    trigger.on_hover_text(description)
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

fn provider_buttons(ui: &mut Ui, provider: Provider) -> Option<Provider> {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    ui.label(
        RichText::new(language.text("引擎"))
            .color(palette.muted)
            .size(12.),
    );
    ui.horizontal(|ui| {
        let count = Provider::ALL.len() as f32;
        let width = (ui.available_width() - (count - 1.) * ui.spacing().item_spacing.x) / count;
        let mut chosen = None;
        for option in Provider::ALL {
            let active = option == provider;
            let button = ui.add(
                Button::new(RichText::new(option.label()).size(12.).color(if active {
                    palette.accent
                } else {
                    palette.ink
                }))
                .min_size(vec2(width, 28.))
                .selected(active),
            );
            if button.clicked() && !active {
                chosen = Some(option);
            }
        }
        chosen
    })
    .inner
}

pub(super) fn model_dropdown(
    ui: &mut Ui,
    id: egui::Id,
    open: &mut bool,
    selected_label: &str,
    model_id: Option<&str>,
    choices: &[Model],
    default_label: Option<&str>,
) -> Option<Option<String>> {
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
        let missing_selected = model_id.filter(|id| !choices.iter().any(|model| model.id == *id));
        let row_count = choices.len()
            + usize::from(missing_selected.is_some())
            + usize::from(default_label.is_some());
        let estimated_height = (row_count as f32 * 33. + 10.).min(200.);
        let space_below = (screen.bottom() - trigger_rect.bottom() - 8.).max(0.);
        let space_above = (trigger_rect.top() - screen.top() - 8.).max(0.);
        let (menu_pos, max_height) =
            if space_below >= estimated_height || space_below >= space_above {
                (
                    egui::pos2(trigger_rect.left(), trigger_rect.bottom() + 4.),
                    space_below.min(200.).max(90.),
                )
            } else {
                let max_h = space_above.min(200.).max(90.);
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
            .constrain_to(screen);
        if ui.layer_id().order == area.layer().order {
            // The menu can overlap the effort track inside the model popup.
            ui.ctx().set_sublayer(ui.layer_id(), area.layer());
        }
        let area = area.show(ui.ctx(), |ui| {
            popup(palette, Margin::same(4))
                .show(ui, |ui| {
                    ui.set_width(menu_width);
                    egui::ScrollArea::vertical()
                        .scroll_source(SCROLL_SOURCE)
                        .max_height(max_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if let Some(label) = default_label
                                && model_row(ui, label, model_id.is_none())
                            {
                                chosen = Some(None);
                                *open = false;
                            }
                            if let Some(id) = missing_selected
                                && model_row(ui, id, true)
                            {
                                *open = false;
                            }
                            for model in choices {
                                let active = model_id == Some(model.id.as_str());
                                if model_row(ui, &model.label, active) {
                                    chosen = Some(Some(model.id.clone()));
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
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|pos| !menu_rect.contains(pos) && !trigger_rect.contains(pos))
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

const EFFORT_PALETTES: [[Color32; 3]; 5] = [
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
