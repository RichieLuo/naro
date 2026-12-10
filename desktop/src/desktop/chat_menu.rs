//! Right-click menu for the conversation panel: copy selected text and file link actions.

use super::{Language, markdown, style::context_menu_layout};
use eframe::egui::{
    self, Align, Button, Id, KeyboardShortcut, LayerId, Layout, Modifiers, Plugin, PointerButton,
    Popup, PopupAnchor, PopupKind, Rect, SetOpenCommand, Ui, ViewportCommand,
    containers::menu::menu_style, text_selection::LabelSelectionState,
};
use std::path::{Path, PathBuf};

/// Written by the patched `egui_commonmark_backend` while a hooked link is hovered.
const HOVERED_LINK: &str = "egui_commonmark_backend hovered link";
const HOVERED_FILE: &str = "chat menu hovered file";
const MENU: &str = "chat context menu";

pub(super) struct ChatMenu {
    id: Id,
    // Use the last drawn area, just like egui's own hit testing.
    target: Option<(Rect, LayerId)>,
    right_down: bool,
    pressed: bool,
    released: bool,
    selection: LabelSelectionState,
    copy_requested: bool,
    file: Option<PathBuf>,
}

impl Default for ChatMenu {
    fn default() -> Self {
        Self::new(MENU)
    }
}

impl ChatMenu {
    pub(super) fn new(id: &str) -> Self {
        Self {
            id: Id::new(id),
            target: None,
            right_down: false,
            pressed: false,
            released: false,
            selection: LabelSelectionState::default(),
            copy_requested: false,
            file: None,
        }
    }

    pub(super) fn filter_input(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        // egui starts a label selection on *any* pointer press over text and clears
        // it on presses elsewhere. Route chat right-clicks to the menu instead.
        for event in &mut input.events {
            match *event {
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: true,
                    ..
                } if self.target.is_some_and(|(rect, layer)| {
                    rect.contains(pos) && ctx.layer_id_at(pos) == Some(layer)
                }) =>
                {
                    self.right_down = true;
                    self.pressed = true;
                    Popup::close_id(ctx, self.id);
                    // Preserve pointer position so the hovered link is still available.
                    *event = egui::Event::PointerMoved(pos);
                }
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: false,
                    ..
                } if self.right_down => {
                    self.right_down = false;
                    self.released = self.target.is_some();
                    *event = egui::Event::PointerMoved(pos);
                }
                egui::Event::WindowFocused(false) => {
                    self.right_down = false;
                    self.pressed = false;
                    self.released = false;
                }
                _ => {}
            }
        }
    }

    pub(super) fn hide(&mut self, ctx: &egui::Context) {
        self.target = None;
        self.pressed = false;
        self.released = false;
        self.copy_requested = false;
        Popup::close_id(ctx, self.id);
    }

    /// Call before drawing selectable Markdown.
    pub(super) fn begin(&mut self, ui: &Ui) {
        let ctx = ui.ctx();
        self.target = Some((ui.max_rect().intersect(ui.clip_rect()), ui.layer_id()));
        ctx.data_mut(|data| {
            data.remove::<String>(Id::new(HOVERED_LINK));
            data.remove::<PathBuf>(Id::new(HOVERED_FILE));
        });
        // egui may clear the live selection on a press on the menu. Restore it
        // before the next paint, or when processing the menu's copy request.
        if std::mem::take(&mut self.copy_requested) || Popup::is_id_open(ctx, self.id) {
            let plugin = ctx.plugin::<LabelSelectionState>();
            let mut live = plugin.lock();
            if !live.has_selection() {
                *live = self.selection.clone();
                // Reset the snapshot's per-pass traversal and copy buffers so
                // selection across multiple labels is rebuilt in paint order.
                live.on_begin_pass(ctx);
            }
        }
    }

    /// Call after drawing selectable Markdown. Returns a local file the user asked to open.
    pub(super) fn show(&mut self, ui: &Ui) -> Option<PathBuf> {
        let ctx = ui.ctx();
        if std::mem::take(&mut self.pressed) {
            self.file = ctx.data(|data| data.get_temp::<PathBuf>(Id::new(HOVERED_FILE)));
        }
        let open = std::mem::take(&mut self.released).then_some(SetOpenCommand::Bool(true));
        if open.is_some() {
            self.selection = ctx.plugin::<LabelSelectionState>().lock().clone();
        }
        let id = self.id;
        let mut action = None;
        Popup::new(id, ctx.clone(), PopupAnchor::PointerFixed, ui.layer_id())
            .kind(PopupKind::Menu)
            .layout(Layout::top_down_justified(Align::Min))
            .style(menu_style)
            .gap(0.)
            .open_memory(open)
            .show(|ui| {
                context_menu_layout(ui);
                let language = Language::in_ui(ui);
                let is_mac = ui.ctx().os().is_mac();
                let modifiers = if is_mac {
                    egui::ModifierNames::SYMBOLS
                } else {
                    egui::ModifierNames::NAMES
                };
                let shortcut = KeyboardShortcut::new(Modifiers::COMMAND, egui::Key::C);
                let copy = Button::new(language.text("复制"))
                    .shortcut_text(shortcut.format(&modifiers, is_mac));
                if ui
                    .add_enabled(self.selection.has_selection(), copy)
                    .clicked()
                {
                    self.copy_requested = true;
                    ui.ctx().send_viewport_cmd(ViewportCommand::RequestCopy);
                    ui.close();
                }
                if let Some(path) = &self.file {
                    ui.separator();
                    if ui.button(language.text("打开文件")).clicked() {
                        action = Some(path.clone());
                        ui.close();
                    }
                    if ui.button(language.text("在文件夹中显示")).clicked() {
                        let path = path.clone();
                        std::thread::spawn(move || markdown::reveal_file(&path));
                        ui.close();
                    }
                    if ui.button(language.text("复制路径")).clicked() {
                        ui.ctx().copy_text(path.display().to_string());
                        ui.close();
                    }
                }
            });
        action
    }
}

/// Remember which local file link, if any, is under the pointer in this frame.
pub(super) fn publish_hovered_file<'a>(
    ctx: &egui::Context,
    mut files: impl Iterator<Item = (&'a str, &'a Path)>,
) {
    let link = ctx.data(|data| data.get_temp::<String>(Id::new(HOVERED_LINK)));
    if let Some(link) = link
        && let Some((_, path)) = files.find(|(target, _)| *target == link)
    {
        ctx.data_mut(|data| data.insert_temp(Id::new(HOVERED_FILE), path.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_commonmark::CommonMarkCache;

    fn button(pos: egui::Pos2, button: PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn copying_inline_code_does_not_copy_the_following_unselected_label() {
        let ctx = egui::Context::default();
        let mut cache = CommonMarkCache::default();
        let mut menu = ChatMenu::default();
        let path = "/api/order-management/delivery/place-express-order";
        let suffix = " 时，可以在请求体传 ";
        let markdown = format!("调用 `POST` `{path}`{suffix}`expressProductTypeId`。");
        let mut frame = |events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 300.),
                )),
                events,
                ..Default::default()
            };
            menu.filter_input(&ctx, &mut input);
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    menu.begin(ui);
                    markdown::render(ui, &mut cache, &markdown, Path::new("."));
                    menu.show(ui);
                });
            })
        };
        let first = frame(Vec::new());
        let find = |output: &egui::FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{label:?} was not painted"))
        };
        let start_of_label = |text: egui::epaint::TextShape| {
            text.pos
                + text
                    .galley
                    .pos_from_cursor(text.galley.begin())
                    .center()
                    .to_vec2()
                + egui::vec2(0.5, 0.)
        };
        let start = start_of_label(find(&first, path));
        let end = start_of_label(find(&first, suffix));
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, PointerButton::Primary, true)]);
        frame(vec![egui::Event::PointerMoved(end)]);
        frame(vec![button(end, PointerButton::Primary, false)]);

        // The release is over the following label, but before its first character.
        // Right-click within the highlighted endpoint and activate the menu item.
        let click = find(&first, path).visual_bounding_rect().center();
        frame(vec![egui::Event::PointerMoved(click)]);
        frame(vec![button(click, PointerButton::Secondary, true)]);
        frame(vec![button(click, PointerButton::Secondary, false)]);
        let shown = frame(Vec::new());
        let copy = find(&shown, "复制").visual_bounding_rect().center();
        frame(vec![egui::Event::PointerMoved(copy)]);
        frame(vec![button(copy, PointerButton::Primary, true)]);
        let clicked = frame(vec![button(copy, PointerButton::Primary, false)]);
        assert!(
            clicked
                .viewport_output
                .values()
                .any(|viewport| { viewport.commands.contains(&ViewportCommand::RequestCopy) })
        );
        let copied = frame(vec![egui::Event::Copy]);
        assert_eq!(
            copied.platform_output.commands,
            [egui::OutputCommand::CopyText(path.into())]
        );
    }

    #[test]
    fn wrapped_selection_colors_the_last_glyph_of_each_selected_row() {
        let ctx = egui::Context::default();
        super::super::style::setup(&ctx);
        let mut cache = CommonMarkCache::default();
        let text = "自动换行时，整行被选中，行尾的最后一个字也应该显示为选中色。";
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(220., 240.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        markdown::render(ui, &mut cache, text, Path::new("."));
                    });
                },
            )
        };
        let find_text = |output: egui::FullOutput| {
            output
                .shapes
                .into_iter()
                .find_map(|shape| match shape.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == text => Some(shape),
                    _ => None,
                })
                .expect("wrapped paragraph was not painted")
        };
        let painted = find_text(frame(Vec::new()));
        assert!(painted.galley.rows.len() > 1);
        let cursor_pos = |cursor, dx| {
            painted.pos
                + painted.galley.pos_from_cursor(cursor).center().to_vec2()
                + egui::vec2(dx, 0.)
        };
        let start = cursor_pos(painted.galley.begin(), 0.5);
        let end = cursor_pos(painted.galley.end(), -0.5);
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, PointerButton::Primary, true)]);
        frame(vec![egui::Event::PointerMoved(end)]);
        let selected = find_text(frame(vec![button(end, PointerButton::Primary, false)]));
        let selected_color = ctx.style().visuals.selection.stroke.color;
        for row in &selected.galley.rows {
            let last = row.glyphs.last().unwrap().first_vertex as usize;
            let glyph_vertices =
                &row.visuals.mesh.vertices[last..row.visuals.glyph_vertex_range.end];
            assert!(!glyph_vertices.is_empty());
            assert!(
                glyph_vertices
                    .iter()
                    .all(|vertex| vertex.color == selected_color),
                "the last glyph of a selected row should also use the selection color"
            );
        }
    }

    #[test]
    fn right_click_keeps_selection_and_offers_file_actions() {
        #[cfg(windows)]
        let cwd = Path::new("C:/project");
        #[cfg(not(windows))]
        let cwd = Path::new("/project");
        let document = cwd.join("docs/readme.md");
        let ctx = egui::Context::default();
        let mut cache = CommonMarkCache::default();
        let mut menu = ChatMenu::default();
        let mut opened = None;
        let mut frame = |events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 400.),
                )),
                events,
                ..Default::default()
            };
            input.focused = true;
            menu.filter_input(&ctx, &mut input);
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    menu.begin(ui);
                    markdown::render(
                        ui,
                        &mut cache,
                        "Select this text\n\nand also this paragraph\n\n[open doc](docs/readme.md)",
                        cwd,
                    );
                    if let Some(path) = menu.show(ui) {
                        opened = Some(path);
                    }
                });
            })
        };
        let find = |output: &egui::FullOutput, needle: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == needle
                            || (needle.is_ascii() && text.galley.text().contains(needle)) =>
                    {
                        Some(text.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{needle} was not painted"))
        };
        let selection_color = ctx.style().visuals.selection.bg_fill;
        let selection_vertices = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text),
                    _ => None,
                })
                .flat_map(|text| {
                    text.galley.rows.iter().flat_map(move |row| {
                        row.visuals
                            .mesh
                            .vertices
                            .iter()
                            .filter(move |vertex| {
                                vertex.color == selection_color
                                    && vertex.uv == egui::epaint::WHITE_UV
                            })
                            .map(move |vertex| text.pos + row.pos.to_vec2() + vertex.pos.to_vec2())
                    })
                })
                .collect::<Vec<_>>()
        };
        let first = frame(Vec::new());
        let text = find(&first, "Select this");
        let link = find(&first, "open doc").center();

        // Select with the left button.
        let start = text.left_center() + egui::vec2(14., 0.);
        let end = find(&first, "and also this paragraph").center();
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, PointerButton::Primary, true)]);
        frame(vec![egui::Event::PointerMoved(end)]);
        frame(vec![egui::Event::PointerMoved(end + egui::vec2(10., 0.))]);
        let selected = frame(vec![button(end, PointerButton::Primary, false)]);
        let highlight = selection_vertices(&selected);
        assert!(!highlight.is_empty());
        let expected_copy = frame(vec![egui::Event::Copy]).platform_output.commands;
        assert!(expected_copy.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text.contains("this text\n") && text.contains("and also"))
        }));

        // Right-click the selected label, a file link, and empty space. Neither
        // pressing nor opening the menu should collapse or change the highlight.
        let right_click = |frame: &mut dyn FnMut(Vec<egui::Event>) -> egui::FullOutput, pos| {
            frame(vec![egui::Event::PointerMoved(pos)]);
            let pressed = frame(vec![button(pos, PointerButton::Secondary, true)]);
            assert_eq!(selection_vertices(&pressed), highlight, "right press");
            let released = frame(vec![button(pos, PointerButton::Secondary, false)]);
            assert_eq!(selection_vertices(&released), highlight, "right release");
            assert!(Popup::is_id_open(&ctx, Id::new(MENU)));
            let shown = frame(Vec::new());
            assert_eq!(selection_vertices(&shown), highlight, "menu open");
            shown
        };
        right_click(&mut frame, start + egui::vec2(20., 0.));
        right_click(&mut frame, egui::pos2(350., 120.));
        let shown = right_click(&mut frame, link);
        let copy = find(&shown, "复制").center();
        let open = find(&shown, "打开文件").center();
        find(&shown, "在文件夹中显示");
        find(&shown, "复制路径");

        // The highlight also survives pressing the copy button before releasing it.
        frame(vec![egui::Event::PointerMoved(copy)]);
        let pressed = frame(vec![button(copy, PointerButton::Primary, true)]);
        assert_eq!(selection_vertices(&pressed), highlight);
        assert_eq!(selection_vertices(&frame(Vec::new())), highlight);
        let clicked = frame(vec![button(copy, PointerButton::Primary, false)]);
        assert!(
            clicked
                .viewport_output
                .values()
                .any(|viewport| viewport.commands.contains(&ViewportCommand::RequestCopy))
        );
        let copied = frame(vec![egui::Event::Copy]);
        assert_eq!(copied.platform_output.commands, expected_copy);
        assert_eq!(selection_vertices(&copied), highlight);

        // An ordinary click outside the menu still closes it and deselects.
        right_click(&mut frame, egui::pos2(250., 100.));
        let outside = egui::pos2(500., 320.);
        frame(vec![egui::Event::PointerMoved(outside)]);
        frame(vec![
            button(outside, PointerButton::Primary, true),
            button(outside, PointerButton::Primary, false),
        ]);
        assert!(!Popup::is_id_open(&ctx, Id::new(MENU)));
        assert!(selection_vertices(&frame(Vec::new())).is_empty());

        // Open the file from a fresh menu.
        frame(vec![egui::Event::PointerMoved(link)]);
        frame(vec![button(link, PointerButton::Secondary, true)]);
        frame(vec![button(link, PointerButton::Secondary, false)]);
        frame(vec![egui::Event::PointerMoved(open)]);
        frame(vec![
            button(open, PointerButton::Primary, true),
            button(open, PointerButton::Primary, false),
        ]);
        assert_eq!(opened, Some(document));
    }

    #[test]
    fn dragging_selection_past_top_auto_scrolls_and_copies_offscreen_text() {
        let ctx = egui::Context::default();
        let paragraphs: Vec<String> = (0..36)
            .map(|i| format!("Line {i:02} alpha beta gamma delta"))
            .collect();
        let mut time = 0.0_f64;

        let mut frame = |events: Vec<egui::Event>| -> (egui::FullOutput, f32, Rect) {
            time += 1.0 / 60.0;
            let mut offset_y = 0.0_f32;
            let mut viewport = Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(520., 320.),
                )),
                time: Some(time),
                predicted_dt: 1.0 / 60.0,
                events,
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::TopBottomPanel::top("header")
                    .exact_height(60.)
                    .show(ctx, |ui| {
                        ui.label("Header");
                    });
                egui::TopBottomPanel::bottom("composer")
                    .exact_height(60.)
                    .show(ctx, |ui| {
                        ui.label("Composer");
                    });
                egui::CentralPanel::default().show(ctx, |ui| {
                    let scroll = egui::ScrollArea::vertical()
                        .id_salt("chat auto scroll up test")
                        .scroll_source(super::super::style::SCROLL_SOURCE)
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for line in &paragraphs {
                                ui.add(egui::Label::new(line).selectable(true));
                                ui.add_space(4.);
                            }
                        });
                    offset_y = scroll.state.offset.y;
                    viewport = scroll.inner_rect;
                });
            });
            (output, offset_y, viewport)
        };

        // Warm up two frames so stick_to_bottom settles at the bottom.
        frame(Vec::new());
        let (settled, initial_offset_y, viewport) = frame(Vec::new());
        assert!(
            initial_offset_y > 200.,
            "expected scrollable content, got offset {initial_offset_y}"
        );

        let find = |output: &egui::FullOutput, needle: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().contains(needle) => {
                        Some(Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
        };

        let start_rect = find(&settled, "Line 35").expect("bottom line should be visible");
        let start = start_rect.right_center() - egui::vec2(4., 0.);
        let above_viewport = egui::pos2(start_rect.left() + 8., viewport.top() - 36.);

        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, PointerButton::Primary, true)]);
        frame(vec![egui::Event::PointerMoved(above_viewport)]);

        // Hold pointer above the viewport for multiple frames to auto-scroll up.
        let mut last_offset_y = initial_offset_y;
        for _ in 0..90 {
            let (_, offset_y, _) = frame(Vec::new());
            last_offset_y = offset_y;
            if last_offset_y <= 1.0 {
                break;
            }
        }

        assert!(
            last_offset_y < initial_offset_y - 150.,
            "expected upward auto-scroll, initial={initial_offset_y}, after={last_offset_y}"
        );
        assert!(
            ctx.plugin::<LabelSelectionState>().lock().has_selection(),
            "selection must survive after the anchor scrolls offscreen"
        );

        let (after_release, _, _) =
            frame(vec![button(above_viewport, PointerButton::Primary, false)]);
        assert!(
            find(&after_release, "Line 35").is_none(),
            "anchor line should have scrolled below the viewport"
        );
        assert!(
            find(&after_release, "Line 00").is_some(),
            "top line should have scrolled into view"
        );

        let (copied, _, _) = frame(vec![egui::Event::Copy]);
        let copied_text = copied
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
            .expect("expected CopyText command");

        assert!(
            copied_text.contains("Line 00"),
            "missing top line in {copied_text:?}"
        );
        assert!(
            copied_text.contains("Line 18"),
            "missing middle offscreen line in {copied_text:?}"
        );
        assert!(
            copied_text.contains("Line 35"),
            "missing anchor offscreen line in {copied_text:?}"
        );
    }

    #[test]
    fn dragging_selection_past_bottom_auto_scrolls_and_copies_offscreen_text() {
        let ctx = egui::Context::default();
        let paragraphs: Vec<String> = (0..36)
            .map(|i| format!("Row {i:02} lorem ipsum dolor sit amet"))
            .collect();
        let mut time = 0.0_f64;

        let mut frame = |events: Vec<egui::Event>| -> (egui::FullOutput, f32, Rect) {
            time += 1.0 / 60.0;
            let mut offset_y = 0.0_f32;
            let mut viewport = Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(520., 320.),
                )),
                time: Some(time),
                predicted_dt: 1.0 / 60.0,
                events,
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::TopBottomPanel::top("header")
                    .exact_height(60.)
                    .show(ctx, |ui| {
                        ui.label("Header");
                    });
                egui::TopBottomPanel::bottom("composer")
                    .exact_height(60.)
                    .show(ctx, |ui| {
                        ui.label("Composer");
                    });
                egui::CentralPanel::default().show(ctx, |ui| {
                    let scroll = egui::ScrollArea::vertical()
                        .id_salt("chat auto scroll down test")
                        .scroll_source(super::super::style::SCROLL_SOURCE)
                        .stick_to_bottom(false)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for line in &paragraphs {
                                ui.add(egui::Label::new(line).selectable(true));
                                ui.add_space(4.);
                            }
                        });
                    offset_y = scroll.state.offset.y;
                    viewport = scroll.inner_rect;
                });
            });
            (output, offset_y, viewport)
        };

        let (first, initial_offset_y, viewport) = frame(Vec::new());
        assert_eq!(initial_offset_y, 0.0);

        let find = |output: &egui::FullOutput, needle: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().contains(needle) => {
                        Some(Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
        };

        let start_rect = find(&first, "Row 00").expect("top line should be visible");
        let start = start_rect.left_center() + egui::vec2(2., 0.);
        let below_viewport = egui::pos2(start_rect.left() + 8., viewport.bottom() + 36.);

        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, PointerButton::Primary, true)]);
        frame(vec![egui::Event::PointerMoved(below_viewport)]);

        let mut last_offset_y = 0.0_f32;
        for _ in 0..90 {
            let (_, offset_y, _) = frame(Vec::new());
            last_offset_y = offset_y;
        }

        assert!(
            last_offset_y > 150.,
            "expected downward auto-scroll, got offset {last_offset_y}"
        );
        assert!(
            ctx.plugin::<LabelSelectionState>().lock().has_selection(),
            "selection must survive after the anchor scrolls above the viewport"
        );

        let (after_release, _, _) =
            frame(vec![button(below_viewport, PointerButton::Primary, false)]);
        assert!(
            find(&after_release, "Row 00").is_none(),
            "anchor line should have scrolled above the viewport"
        );
        assert!(
            find(&after_release, "Row 35").is_some(),
            "bottom line should have scrolled into view"
        );

        let (copied, _, _) = frame(vec![egui::Event::Copy]);
        let copied_text = copied
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
            .expect("expected CopyText command");

        assert!(
            copied_text.contains("Row 00"),
            "missing anchor offscreen line in {copied_text:?}"
        );
        assert!(
            copied_text.contains("Row 18"),
            "missing middle offscreen line in {copied_text:?}"
        );
        assert!(
            copied_text.contains("Row 35"),
            "missing bottom line in {copied_text:?}"
        );
    }
}
