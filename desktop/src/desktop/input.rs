use crate::engine::attachments::ImageAttachment;
use eframe::{
    EframeWinitApplication, UserEvent,
    egui::{
        self, Button, Id, Key as EguiKey, KeyboardShortcut, Modifiers, PointerButton, Response,
        RichText, TextEdit, Ui, ViewportCommand, text_edit::TextEditOutput,
    },
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, ElementState, StartCause, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey},
    window::WindowId,
};

pub(super) fn retain_viewport_size_while_minimized(input: &mut egui::RawInput) {
    // A minimized Windows window can report a small client area.
    // Clearing screen_rect tells egui to reuse the last layout size and preserve panel widths.
    if input.viewport().minimized == Some(true) {
        input.screen_rect = None;
    }
}

type ClipboardImage = Result<ImageAttachment, String>;
pub(super) const CLIPBOARD_IMAGE_NAME: &str = "剪贴板图片.png";

#[derive(Default)]
pub(super) struct ComposerClipboard {
    ctx: OnceCell<egui::Context>,
    pub(super) editor: Cell<Option<egui::Id>>,
    images: RefCell<Vec<(egui::Id, ClipboardImage)>>,
}

impl ComposerClipboard {
    pub(super) fn set_context(&self, ctx: egui::Context) {
        let _ = self.ctx.set(ctx);
    }

    pub(super) fn initialized(&self) -> bool {
        self.ctx.get().is_some()
    }

    pub(super) fn take_images(
        &self,
        editor: egui::Id,
    ) -> impl Iterator<Item = ClipboardImage> + use<> {
        self.images
            .take()
            .into_iter()
            .filter_map(move |(target, image)| (target == editor).then_some(image))
    }

    fn paste(&self) -> bool {
        let (Some(ctx), Some(editor)) = (self.ctx.get(), self.editor.get()) else {
            return false;
        };
        if ctx.memory(|memory| memory.has_focus(editor))
            && let Some(image) = read_clipboard_image()
        {
            self.images.borrow_mut().push((editor, image));
            ctx.request_repaint();
            return true;
        }
        false
    }
}

pub(super) fn read_clipboard_image() -> Option<ClipboardImage> {
    #[cfg(target_os = "macos")]
    if let Some(png) = super::macos::clipboard_png() {
        return Some(png);
    }
    let image = arboard::Clipboard::new().ok()?.get_image().ok()?;
    let dimensions = u32::try_from(image.width)
        .and_then(|width| u32::try_from(image.height).map(|height| (width, height)));
    Some(
        dimensions
            .map_err(|_| "图片尺寸超出限制。".into())
            .and_then(|(width, height)| {
                ImageAttachment::from_rgba(CLIPBOARD_IMAGE_NAME, width, height, &image.bytes)
                    .map_err(|error| error.to_string())
            }),
    )
}

/// Plain egui hints inherit `override_text_color` while being laid out, so the
/// painter's weak fallback never takes effect. Mark hints as weak explicitly.
pub(super) fn hint_text(text: impl Into<String>) -> RichText {
    RichText::new(text).weak()
}

pub(super) fn text_edit(ui: &mut Ui, edit: TextEdit<'_>, password: bool) -> Response {
    text_edit_with_menu(ui, ui.next_auto_id(), edit, password, || false).response
}

pub(super) fn text_edit_with_menu(
    ui: &mut Ui,
    id: Id,
    edit: TextEdit<'_>,
    password: bool,
    handle_paste: impl FnOnce() -> bool,
) -> TextEditOutput {
    show_text_edit_menu(ui, id, edit, password, Some(handle_paste))
}

pub(super) fn read_only_text_edit(ui: &mut Ui, id: Id, edit: TextEdit<'_>) -> TextEditOutput {
    show_text_edit_menu(ui, id, edit, false, None::<fn() -> bool>)
}

fn show_text_edit_menu(
    ui: &mut Ui,
    id: Id,
    edit: TextEdit<'_>,
    password: bool,
    handle_paste: Option<impl FnOnce() -> bool>,
) -> TextEditOutput {
    let right_press = ui.input(|input| input.pointer.button_pressed(PointerButton::Secondary));
    let selection = right_press
        .then(|| TextEdit::load_state(ui.ctx(), id)?.cursor.char_range())
        .flatten();
    let mut editor = edit.id(id).password(password).show(ui);
    let response = &editor.response;
    // TextEdit moves the cursor on mouse down, including when opening the menu.
    if let Some(range) = selection
        && response.hovered()
        && !range.is_empty()
    {
        editor.state.cursor.set_char_range(Some(range));
        editor.state.clone().store(ui.ctx(), id);
    }

    response.context_menu(|ui| {
        super::style::context_menu_layout(ui);
        let language = super::Language::in_ui(ui);
        let is_mac = ui.ctx().os().is_mac();
        let modifiers = if is_mac {
            egui::ModifierNames::SYMBOLS
        } else {
            egui::ModifierNames::NAMES
        };
        let item = |label, key| {
            let shortcut = KeyboardShortcut::new(Modifiers::COMMAND, key);
            Button::new(language.text(label)).shortcut_text(shortcut.format(&modifiers, is_mac))
        };
        let selected = editor
            .state
            .cursor
            .char_range()
            .is_some_and(|range| !range.is_empty());
        if handle_paste.is_some()
            && ui
                .add_enabled(selected && !password, item("剪切", EguiKey::X))
                .clicked()
        {
            response.request_focus();
            ui.ctx().send_viewport_cmd(ViewportCommand::RequestCut);
            ui.close();
        }
        if ui
            .add_enabled(selected && !password, item("复制", EguiKey::C))
            .clicked()
        {
            response.request_focus();
            ui.ctx().send_viewport_cmd(ViewportCommand::RequestCopy);
            ui.close();
        }
        if let Some(handle_paste) = handle_paste
            && ui.add(item("粘贴", EguiKey::V)).clicked()
        {
            response.request_focus();
            if !handle_paste() {
                ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            ui.close();
        }
        if ui
            .add_enabled(!editor.galley.is_empty(), item("全选", EguiKey::A))
            .clicked()
        {
            response.request_focus();
            let range = egui::text::CCursorRange::select_all(&editor.galley);
            editor.state.cursor.set_char_range(Some(range));
            editor.state.clone().store(ui.ctx(), id);
            ui.close();
        }
    });
    editor
}

// egui-winit consumes the paste keystroke before it reaches egui and only reads text.
pub(super) struct NativeApp<'a> {
    app: EframeWinitApplication<'a>,
    clipboard: Rc<ComposerClipboard>,
    modifiers: ModifiersState,
}

impl<'a> NativeApp<'a> {
    pub(super) fn new(app: EframeWinitApplication<'a>, clipboard: Rc<ComposerClipboard>) -> Self {
        Self {
            app,
            clipboard,
            modifiers: ModifiersState::empty(),
        }
    }
}

impl ApplicationHandler<UserEvent> for NativeApp<'_> {
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::Focused(false) => self.modifiers = ModifiersState::empty(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed
                && is_paste(&event.logical_key, event.physical_key, self.modifiers)
                && self.clipboard.paste() =>
            {
                return;
            }
            _ => {}
        }
        self.app.window_event(event_loop, id, event);
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.app.new_events(event_loop, cause);
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.app.resumed(event_loop);
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.app.suspended(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.app.user_event(event_loop, event);
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.app.device_event(event_loop, id, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.app.about_to_wait(event_loop);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.app.exiting(event_loop);
    }

    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        self.app.memory_warning(event_loop);
    }
}

fn is_paste(key: &Key, physical_key: PhysicalKey, modifiers: ModifiersState) -> bool {
    if *key == Key::Named(NamedKey::Paste) {
        return true;
    }
    let command = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    let is_v = match key.as_ref() {
        Key::Character(value) if value.is_ascii() => value.eq_ignore_ascii_case("v"),
        _ => physical_key == PhysicalKey::Code(KeyCode::KeyV),
    };
    (modifiers == command && is_v)
        || (cfg!(target_os = "windows")
            && modifiers == ModifiersState::SHIFT
            && *key == Key::Named(NamedKey::Insert))
}

pub(super) fn send_shortcut(events: &mut Vec<egui::Event>, composing: &mut bool) -> bool {
    use egui::{Event, ImeEvent, Key};
    let mut ime_used = *composing;
    for event in events.iter() {
        match event {
            Event::Ime(ImeEvent::Preedit(text)) => {
                *composing = !text.is_empty();
                ime_used |= *composing;
            }
            Event::Ime(ImeEvent::Commit(_)) => {
                *composing = false;
                ime_used = true;
            }
            Event::Ime(ImeEvent::Disabled) | Event::WindowFocused(false) => *composing = false,
            _ => {}
        }
    }
    let mut send = false;
    events.retain(|event| {
        if let Event::Key {
            key: Key::Enter,
            pressed: true,
            repeat,
            modifiers,
            ..
        } = event
        {
            send |= !ime_used && !repeat && modifiers.is_none();
            return !ime_used && *modifiers == egui::Modifiers::SHIFT;
        }
        true
    });
    send
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, ImeEvent, Key, Modifiers};

    #[test]
    fn minimized_viewport_preserves_sidebar_width() {
        use egui::{Pos2, Rect, containers::panel::PanelState, vec2};

        let ctx = egui::Context::default();
        let sidebar = Id::new("sidebar");
        let window_size = vec2(1160., 792.);
        let resized_width = 360.;
        ctx.data_mut(|data| {
            data.insert_persisted(
                sidebar,
                PanelState {
                    rect: Rect::from_min_size(Pos2::ZERO, vec2(resized_width, window_size.y)),
                },
            );
        });

        let render = |size, minimized| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&input.viewport_id)
                .unwrap()
                .minimized = Some(minimized);
            retain_viewport_size_while_minimized(&mut input);
            let _ = ctx.run(input, |ctx| {
                egui::SidePanel::left(sidebar).show(ctx, |ui| ui.take_available_width());
            });
            PanelState::load(&ctx, sidebar).unwrap().rect.width()
        };

        assert_eq!(render(window_size, false), resized_width);
        render(vec2(160., 28.), true);
        assert_eq!(render(window_size, false), resized_width);
        assert_eq!(render(vec2(300., window_size.y), false), 300.);
    }

    fn enter(modifiers: Modifiers, repeat: bool) -> Event {
        Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        }
    }

    #[test]
    fn input_hints_stay_muted_and_entered_text_keeps_its_color() {
        use super::super::style::{Palette, setup};
        use egui::{Color32, Pos2, Rect, vec2};

        let ctx = egui::Context::default();
        setup(&ctx);
        for theme in [egui::ThemePreference::Light, egui::ThemePreference::Dark] {
            ctx.set_theme(theme);
            let palette = Palette::from_context(&ctx);
            for multiline in [false, true] {
                for framed in [false, true] {
                    for focused in [false, true] {
                        for value in ["", "用户输入 User input"] {
                            let hint = if multiline {
                                "输入消息…"
                            } else {
                                "搜索会话或项目"
                            };
                            let entered_color = if multiline {
                                palette.composer_text
                            } else {
                                palette.ink
                            };
                            let expected_text = if value.is_empty() { hint } else { value };
                            let expected_color = if value.is_empty() {
                                palette.placeholder
                            } else {
                                entered_color
                            };
                            let mut text = value.to_owned();
                            let id = Id::new("placeholder color regression");
                            if focused {
                                ctx.memory_mut(|memory| memory.request_focus(id));
                            } else {
                                ctx.memory_mut(|memory| memory.surrender_focus(id));
                            }
                            let output = ctx.run(
                                egui::RawInput {
                                    screen_rect: Some(Rect::from_min_size(
                                        Pos2::ZERO,
                                        vec2(700., 400.),
                                    )),
                                    ..Default::default()
                                },
                                |ctx| {
                                    egui::CentralPanel::default().show(ctx, |ui| {
                                        // Keep the global override that used to force hints to ink.
                                        assert_eq!(
                                            ui.visuals().override_text_color,
                                            Some(palette.ink)
                                        );
                                        let edit = if multiline {
                                            TextEdit::multiline(&mut text)
                                        } else {
                                            TextEdit::singleline(&mut text)
                                        };
                                        text_edit_with_menu(
                                            ui,
                                            id,
                                            edit.hint_text(hint_text(hint))
                                                .text_color(entered_color)
                                                .frame(framed),
                                            false,
                                            || false,
                                        );
                                    });
                                },
                            );
                            let rendered = output
                                .shapes
                                .iter()
                                .find_map(|clipped| match &clipped.shape {
                                    egui::Shape::Text(shape)
                                        if shape.galley.text() == expected_text =>
                                    {
                                        Some(shape)
                                    }
                                    _ => None,
                                })
                                .unwrap_or_else(|| {
                                    panic!("missing rendered text {expected_text:?}")
                                });
                            for section in &rendered.galley.job.sections {
                                let color = rendered.override_text_color.unwrap_or_else(|| {
                                    if section.format.color == Color32::PLACEHOLDER {
                                        rendered.fallback_color
                                    } else {
                                        section.format.color
                                    }
                                });
                                assert_eq!(
                                    color, expected_color,
                                    "{theme:?}, multiline={multiline}, framed={framed}, focused={focused}, value={value:?}"
                                );
                            }
                            assert_eq!(text, value, "rendering must not change the input value");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn composer_return_distinguishes_send_newline_and_ime_confirmation() {
        let mut composing = false;
        let mut preedit = vec![Event::Ime(ImeEvent::Preedit("nihao".into()))];
        assert!(!send_shortcut(&mut preedit, &mut composing));
        assert!(composing);

        let mut commit = vec![
            Event::Ime(ImeEvent::Commit("你好，".into())),
            enter(Modifiers::NONE, false),
        ];
        assert!(!send_shortcut(&mut commit, &mut composing));
        assert!(!composing);
        assert_eq!(commit, [Event::Ime(ImeEvent::Commit("你好，".into()))]);

        let newline = enter(Modifiers::SHIFT, false);
        let mut events = vec![newline.clone(), enter(Modifiers::NONE, true)];
        assert!(!send_shortcut(&mut events, &mut composing));
        assert_eq!(events, [newline]);

        let mut events = vec![enter(Modifiers::NONE, false)];
        assert!(send_shortcut(&mut events, &mut composing));
        assert!(events.is_empty());
    }
}
