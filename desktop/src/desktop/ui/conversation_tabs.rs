use super::*;

const DIVIDER_SIZE: f32 = 8.;
const TAB_BAR_HEIGHT: f32 = 34.;
const TAB_HEIGHT: f32 = 27.;
const TAB_PADDING: f32 = 9.;
const TAB_CLOSE_WIDTH: f32 = 22.;
const SPLIT_COMMANDS: [(ConversationSide, &str); 4] = [
    (ConversationSide::Left, "向左分屏"),
    (ConversationSide::Right, "向右分屏"),
    (ConversationSide::Top, "向上分屏"),
    (ConversationSide::Bottom, "向下分屏"),
];

impl Desktop {
    pub(super) fn conversation_tabs(&mut self, ui: &mut Ui, group: Option<ConversationTab>) {
        let palette = Palette::of(ui);
        let language = self.language;
        let tabs = self.view.conversation_tabs.open.clone();
        let active = self.view.conversation_tabs.active;
        let can_close = tabs.len() > 1;
        let close_width = if can_close { TAB_CLOSE_WIDTH } else { 0. };
        let available = ui.available_width();
        ui.spacing_mut().item_spacing.x = 4.;
        let routing_title = language.text("路由组");
        let routing_text_width = ui
            .painter()
            .layout_no_wrap(
                routing_title.to_owned(),
                FontId::proportional(12.5),
                palette.ink,
            )
            .size()
            .x;
        let routing_width =
            (routing_text_width + TAB_PADDING * 2. + close_width).min((available * 0.5).max(1.));
        let reserved = match (group, tabs.len()) {
            (None, 2) => routing_width + ui.spacing().item_spacing.x,
            (_, 1) => 38.,
            _ => 0.,
        };
        let title_width = (available - reserved).clamp(1., 420.);

        for tab in tabs
            .iter()
            .copied()
            .filter(|tab| group.is_none_or(|group| group == *tab))
        {
            let title = match tab {
                ConversationTab::Chat => self
                    .view
                    .title
                    .as_deref()
                    .unwrap_or(language.text("聊天记录")),
                ConversationTab::Routing => routing_title,
            }
            .to_owned();
            ui.push_id(("conversation tab", tab == ConversationTab::Chat), |ui| {
                let width = if tab == ConversationTab::Chat {
                    title_width
                } else {
                    routing_width
                };
                let (response, closed) = conversation_tab(
                    ui,
                    &title,
                    width,
                    active == tab,
                    can_close,
                    language.text("关闭标签"),
                );
                response.dnd_set_drag_payload((self.epoch, tab));
                if response.clicked() {
                    self.view.conversation_tabs.active = tab;
                }
                if let Some(source) = response.dnd_hover_payload::<(u64, ConversationTab)>()
                    && source.0 == self.epoch
                    && source.1 != tab
                    && tabs.len() > 1
                {
                    ui.painter().rect_filled(
                        response.rect,
                        4.,
                        palette.accent.gamma_multiply(0.14),
                    );
                    if response
                        .dnd_release_payload::<(u64, ConversationTab)>()
                        .is_some()
                    {
                        self.view.conversation_tabs.move_to_tab(source.1, tab);
                        ui.ctx().request_repaint();
                    }
                }
                conversation_tab_menu(&response, &mut self.view.conversation_tabs, tab, language);
                if closed {
                    self.view.conversation_tabs.close(tab);
                    ui.ctx().request_repaint();
                }
            });
        }
        if tabs.len() == 1 {
            let missing = match tabs[0] {
                ConversationTab::Chat => ConversationTab::Routing,
                ConversationTab::Routing => ConversationTab::Chat,
            };
            let label = language.text(match missing {
                ConversationTab::Chat => "打开聊天标签",
                ConversationTab::Routing => "打开路由组标签",
            });
            if Icon::Plus.button(ui, label, palette.muted).clicked() {
                self.view.reopen_conversation_tab(missing);
            }
        }
    }

    pub(super) fn paint_conversation_panes(
        &mut self,
        ctx: &egui::Context,
        tabs_available: bool,
        background: Option<egui::Shape>,
    ) -> bool {
        let palette = Palette::from_context(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(palette.conversation))
            .show(ctx, |ui| {
                let bounds = ui.max_rect();
                if let Some(background) = background {
                    ui.painter().with_clip_rect(bounds).add(background);
                }
                let (active, routing_side) =
                    self.view.conversation_tabs.visible_panes(tabs_available);
                let (visible, groups) = if let Some(side) = routing_side {
                    let (first, second) = split_panes(
                        ui,
                        bounds,
                        side.horizontal(),
                        self.view.conversation_tabs.split_ratio(side),
                    );
                    let (chat, route) = if side.at_start() {
                        (second, first)
                    } else {
                        (first, second)
                    };
                    let visible =
                        self.paint_conversation_pane(ui, chat, ConversationTab::Chat, true);
                    self.paint_conversation_pane(ui, route, ConversationTab::Routing, true);
                    (visible, Some((chat, route)))
                } else {
                    if active == ConversationTab::Routing {
                        self.chat_menu.hide(ctx);
                    }
                    (
                        self.paint_conversation_pane(ui, bounds, active, false),
                        None,
                    )
                };
                if tabs_available {
                    self.drop_conversation_tab(ui, bounds, groups);
                }
                visible
            })
            .inner
    }

    fn paint_conversation_pane(
        &mut self,
        ui: &mut Ui,
        bounds: Rect,
        tab: ConversationTab,
        split: bool,
    ) -> bool {
        let palette = Palette::of(ui);
        let mut pane = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
        pane.set_clip_rect(bounds);
        if split {
            let bar = bounds.with_max_y((bounds.top() + TAB_BAR_HEIGHT).min(bounds.bottom()));
            pane.painter().hline(
                bar.x_range(),
                bar.bottom() - 0.5,
                Stroke::new(1., palette.line),
            );
            let mut tab_ui = pane.new_child(
                egui::UiBuilder::new()
                    .max_rect(bar.shrink2(vec2(10., 0.)))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            self.conversation_tabs(&mut tab_ui, Some(tab));
        }
        let mut content = bounds.shrink2(vec2(if split { 12. } else { 20. }, 0.));
        if split {
            content.min.y = (content.min.y + TAB_BAR_HEIGHT).min(content.max.y);
        }
        // Keep widget and scroll state when the same pane moves to another group.
        let mut content_ui = pane.new_child(
            egui::UiBuilder::new()
                .id((
                    "conversation tab content",
                    self.epoch,
                    tab == ConversationTab::Chat,
                ))
                .max_rect(content),
        );
        content_ui.set_clip_rect(bounds);
        match tab {
            ConversationTab::Chat => self.chat_pane(&mut content_ui, ui.ctx()),
            ConversationTab::Routing => {
                self.routing_pane(&mut content_ui);
                false
            }
        }
    }

    fn drop_conversation_tab(&mut self, ui: &Ui, bounds: Rect, groups: Option<(Rect, Rect)>) {
        let ctx = ui.ctx();
        let Some(payload) = egui::DragAndDrop::payload::<(u64, ConversationTab)>(ctx) else {
            return;
        };
        if payload.0 != self.epoch || self.view.conversation_tabs.open.len() < 2 {
            return;
        }
        let Some(pointer) = ctx
            .pointer_latest_pos()
            .filter(|point| bounds.contains(*point))
        else {
            return;
        };
        let tab = payload.1;
        let edge = [
            (ConversationSide::Left, pointer.x - bounds.left()),
            (ConversationSide::Right, bounds.right() - pointer.x),
            (ConversationSide::Top, pointer.y - bounds.top()),
            (ConversationSide::Bottom, bounds.bottom() - pointer.y),
        ]
        .into_iter()
        .filter(|(side, distance)| {
            let size = if side.horizontal() {
                bounds.width()
            } else {
                bounds.height()
            };
            size >= if side.horizontal() { 320. } else { 210. }
                && *distance < (size * 0.22).min(82.)
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(side, _)| side);
        let other = if tab == ConversationTab::Chat {
            ConversationTab::Routing
        } else {
            ConversationTab::Chat
        };
        let merge = groups
            .map(|(chat, route)| {
                if other == ConversationTab::Chat {
                    chat
                } else {
                    route
                }
            })
            .filter(|group| group.contains(pointer));
        let highlight = edge
            .map(|side| match side {
                ConversationSide::Left => bounds.with_max_x(bounds.center().x),
                ConversationSide::Right => bounds.with_min_x(bounds.center().x),
                ConversationSide::Top => bounds.with_max_y(bounds.center().y),
                ConversationSide::Bottom => bounds.with_min_y(bounds.center().y),
            })
            .or(merge);
        if let Some(rect) = highlight {
            let accent = Palette::of(ui).accent;
            ui.painter().rect(
                rect.shrink(2.),
                5.,
                accent.gamma_multiply(0.13),
                Stroke::new(1., accent),
                StrokeKind::Inside,
            );
            if ctx.input(|input| input.pointer.any_released()) {
                egui::DragAndDrop::take_payload::<(u64, ConversationTab)>(ctx);
                if let Some(side) = edge {
                    self.view.conversation_tabs.dock(tab, side);
                } else {
                    self.view.conversation_tabs.move_to_tab(tab, other);
                }
                ctx.request_repaint();
            }
        }
    }
}

fn conversation_tab_menu(
    response: &egui::Response,
    tabs: &mut ConversationTabs,
    tab: ConversationTab,
    language: Language,
) {
    if tabs.open.len() < 2 {
        return;
    }
    let split = tabs.routing_side.is_some();
    response.context_menu(|ui| {
        context_menu_layout(ui);
        for (side, name) in SPLIT_COMMANDS {
            if ui.button(language.text(name)).clicked() {
                tabs.dock(tab, side);
                ui.close();
            }
        }
        if split && ui.button(language.text("合并标签")).clicked() {
            tabs.active = tab;
            tabs.routing_side = None;
            ui.close();
        }
    });
}

fn conversation_tab(
    ui: &mut Ui,
    title: &str,
    max_width: f32,
    selected: bool,
    can_close: bool,
    close_label: &str,
) -> (egui::Response, bool) {
    let palette = Palette::of(ui);
    let pad = TAB_PADDING.min(max_width * 0.15);
    let close_width = if can_close {
        TAB_CLOSE_WIDTH.min(max_width * 0.4)
    } else {
        0.
    };
    let color = if selected { palette.ink } else { palette.muted };
    let galley = layout_single_line(ui, title, 12.5, color, max_width - 2. * pad - close_width);
    let width = (galley.size().x + 2. * pad + close_width).min(max_width);
    let (rect, _) = ui.allocate_exact_size(vec2(width, TAB_HEIGHT), egui::Sense::hover());
    let title_rect = rect.with_max_x(rect.right() - close_width);
    let response = ui
        .interact(
            title_rect,
            ui.id().with("title"),
            egui::Sense::click_and_drag(),
        )
        .on_hover_text(title)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, title));
    let hovered = ui.rect_contains_pointer(rect);
    if selected || hovered {
        ui.painter().rect_filled(
            rect,
            5.,
            if selected {
                palette.soft
            } else {
                palette.canvas
            },
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            5.,
            Stroke::new(1., palette.tint_line),
            StrokeKind::Inside,
        );
    }
    let text_pos = egui::pos2(rect.left() + pad, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, color);
    if !can_close {
        return (response, false);
    }
    let close_rect = rect.with_min_x(title_rect.right());
    let close = ui
        .interact(close_rect, ui.id().with("close"), egui::Sense::click())
        .on_hover_text(close_label);
    close.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, close_label));
    if hovered || selected || close.has_focus() {
        if close.hovered() || close.has_focus() {
            ui.painter()
                .rect_filled(close_rect.shrink(3.), 4., palette.line);
        }
        let center = close_rect.center();
        let span = (close_rect.width() * 0.18).min(3.);
        for dy in [-span, span] {
            ui.painter().line_segment(
                [center - vec2(span, dy), center + vec2(span, dy)],
                Stroke::new(
                    1.,
                    if close.hovered() {
                        palette.ink
                    } else {
                        palette.placeholder
                    },
                ),
            );
        }
    }
    (response, close.clicked())
}

fn split_panes(
    ui: &mut Ui,
    bounds: Rect,
    horizontal: bool,
    saved_ratio: &mut Option<f32>,
) -> (Rect, Rect) {
    let id = egui::Id::new(("conversation divider", horizontal));
    let ratio = saved_ratio
        // Older versions saved one shared width for each orientation.
        .or_else(|| ui.data_mut(|data| data.get_persisted::<f32>(id)))
        .filter(|ratio| ratio.is_finite())
        .unwrap_or(0.5);
    let length = if horizontal {
        bounds.width()
    } else {
        bounds.height()
    };
    let start = if horizontal {
        bounds.left()
    } else {
        bounds.top()
    };
    let extent = (length - DIVIDER_SIZE).max(1.);
    let minimum = (extent * 0.42).min(if horizontal { 225. } else { 110. });
    let position = |ratio: f32| start + (ratio * extent).clamp(minimum, extent - minimum);
    let handle_rect = |at| {
        if horizontal {
            Rect::from_x_y_ranges(at..=(at + DIVIDER_SIZE), bounds.y_range())
        } else {
            Rect::from_x_y_ranges(bounds.x_range(), at..=(at + DIVIDER_SIZE))
        }
    };
    let divider = ui
        .interact(handle_rect(position(ratio)), id, egui::Sense::drag())
        .on_hover_and_drag_cursor(if horizontal {
            egui::CursorIcon::ResizeHorizontal
        } else {
            egui::CursorIcon::ResizeVertical
        });
    let mut at = position(ratio);
    if divider.dragged()
        && let Some(pointer) = divider.interact_pointer_pos()
    {
        let coordinate = if horizontal { pointer.x } else { pointer.y };
        at = position((coordinate - start - DIVIDER_SIZE / 2.) / extent);
        *saved_ratio = Some((at - start) / extent);
    } else if saved_ratio.is_none() {
        *saved_ratio = Some(ratio);
    }
    let handle = handle_rect(at);
    let palette = Palette::of(ui);
    let stroke = Stroke::new(
        1.,
        if divider.hovered() || divider.dragged() {
            palette.accent
        } else {
            palette.line
        },
    );
    if horizontal {
        ui.painter()
            .vline(handle.center().x, handle.y_range(), stroke);
        (
            bounds.with_max_x(handle.left()),
            bounds.with_min_x(handle.right()),
        )
    } else {
        ui.painter()
            .hline(handle.x_range(), handle.center().y, stroke);
        (
            bounds.with_max_y(handle.top()),
            bounds.with_min_y(handle.bottom()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_tab_menu_stays_closed_with_one_tab_and_fits_after_reopening() {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut tabs = ConversationTabs::default();
        tabs.close(ConversationTab::Routing);
        let render = |tabs: &mut ConversationTabs, events, seed_empty_popup| {
            let mut tab = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 480.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let (response, _) = conversation_tab(
                            ui,
                            "会话",
                            200.,
                            true,
                            tabs.open.len() > 1,
                            "关闭标签",
                        );
                        if seed_empty_popup {
                            // Simulate a cached area size from an earlier empty menu.
                            egui::Popup::menu(&response).open(true).show(|_| {});
                        }
                        conversation_tab_menu(
                            &response,
                            tabs,
                            ConversationTab::Chat,
                            Language::Chinese,
                        );
                        tab = Some(response);
                    });
                },
            );
            (output, tab.unwrap())
        };
        let (_, tab) = render(&mut tabs, vec![], true);
        let click = tab.rect.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: click,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let right_click = |tabs: &mut ConversationTabs| {
            render(tabs, vec![egui::Event::PointerMoved(click)], false);
            render(tabs, vec![button(true)], false);
            let (_, tab) = render(tabs, vec![button(false)], false);
            assert!(tab.secondary_clicked());
            tab.context_menu_opened()
        };

        assert!(!right_click(&mut tabs));
        tabs.reopen(ConversationTab::Routing);
        render(&mut tabs, vec![], false);
        assert!(right_click(&mut tabs));
        let (output, _) = render(&mut tabs, vec![], false);
        for (_, label) in SPLIT_COMMANDS {
            let text = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text),
                _ => None,
            });
            let text = text.unwrap_or_else(|| panic!("missing menu item {label:?}"));
            assert_eq!(text.galley.rows.len(), 1, "{label} should fit on one line");
            assert!(!text.galley.elided, "{label} should not be truncated");
        }
    }

    #[test]
    fn conversation_divider_uses_the_saved_width_for_each_session() {
        let ctx = egui::Context::default();
        let mut first = ConversationTabs::default();
        let mut second = ConversationTabs::default();
        let side = ConversationSide::Right;
        let paint = |tabs: &mut ConversationTabs, events| {
            let mut split = None;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200., 640.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let bounds = ui.max_rect();
                        let (left, right) = split_panes(ui, bounds, true, tabs.split_ratio(side));
                        split = Some((left, right));
                    });
                },
            );
            split.unwrap()
        };
        let (left, right) = paint(&mut first, vec![]);
        let handle = egui::pos2((left.right() + right.left()) / 2., left.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        paint(
            &mut first,
            vec![egui::Event::PointerMoved(handle), button(handle, true)],
        );
        let moved = handle + vec2(140., 0.);
        let (resized, _) = paint(&mut first, vec![egui::Event::PointerMoved(moved)]);
        paint(&mut first, vec![button(moved, false)]);
        assert!(resized.width() > left.width() + 100.);
        assert_eq!(paint(&mut second, vec![]).0.width(), left.width());
        assert_eq!(paint(&mut first, vec![]).0.width(), resized.width());
    }
}
