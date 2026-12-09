//! Desktop UI for read-only file previews.
use super::{
    Language, RemoteClient,
    chat_menu::ChatMenu,
    input, markdown,
    remote::image_link_key,
    style::{Icon, Palette, SCROLL_SOURCE, show_side_panel},
    syntax,
    thumbnails::{preview_pixels, preview_size_limit},
};
use crate::{
    engine::attachments::ImageAttachment,
    file_preview::{
        MAX_MARKDOWN_BYTES, TextFile, read_file, regular_file_metadata, supported_image,
    },
};
use eframe::egui::{
    self, Align, Align2, Button, FontId, Label, Layout, Margin, Rect, RichText, Stroke, TextEdit,
    Ui, pos2, vec2,
};
use egui_commonmark::CommonMarkCache;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

const CODE_FONT_SIZE: f32 = 13.;
const CODE_LINE_HEIGHT: f32 = 19.;

pub(super) struct FileViewer {
    preview: Option<Preview>,
    from_tree: bool,
    // Inactive previews remember only how to reopen, never loaded file contents.
    parked: HashMap<String, ParkedPreview>,
    markdown_menu: ChatMenu,
}

impl Default for FileViewer {
    fn default() -> Self {
        Self {
            preview: None,
            from_tree: false,
            parked: HashMap::new(),
            markdown_menu: ChatMenu::new("file preview context menu"),
        }
    }
}

struct ParkedPreview {
    source: PreviewSource,
    raw: bool,
    from_tree: bool,
}

struct Preview {
    source: PreviewSource,
    inbox: Receiver<Result<PreviewContent<egui::ColorImage>, String>>,
    content: Option<Result<PreviewContent<egui::TextureHandle>, String>>,
    raw: bool,
    cache: CommonMarkCache,
}

#[derive(Clone)]
enum PreviewSource {
    Local { path: PathBuf, workspace: PathBuf },
    Remote { client: RemoteClient, key: String },
}

enum PreviewContent<Image> {
    Text(TextPreview),
    Image(Image),
}

struct TextPreview {
    file: TextFile,
    remote_name: Option<String>,
    file_links: BTreeMap<String, String>,
}

impl FileViewer {
    pub(super) fn filter_input(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.markdown_menu.filter_input(ctx, input);
    }

    pub(super) fn hide_menu(&mut self, ctx: &egui::Context) {
        self.markdown_menu.hide(ctx);
    }

    pub(super) fn is_open(&self) -> bool {
        self.preview.is_some()
    }

    pub(super) fn close(&mut self) {
        self.preview = None;
        self.from_tree = false;
    }

    pub(super) fn park_for_conversation(&mut self, id: Option<&str>) {
        let preview = self.preview.take();
        let from_tree = std::mem::take(&mut self.from_tree);
        if let Some(id) = id {
            if let Some(preview) = preview {
                self.parked.insert(
                    id.to_owned(),
                    ParkedPreview {
                        source: preview.source,
                        raw: preview.raw,
                        from_tree,
                    },
                );
            } else {
                self.parked.remove(id);
            }
        }
    }

    pub(super) fn forget_conversation(&mut self, id: &str) {
        self.parked.remove(id);
    }

    pub(super) fn restore_for_conversation(&mut self, ctx: &egui::Context, id: Option<&str>) {
        self.close();
        if let Some(parked) = id.and_then(|id| self.parked.remove(id)) {
            let mut preview = Preview::new(ctx, parked.source);
            preview.raw = parked.raw;
            self.preview = Some(preview);
            self.from_tree = parked.from_tree;
        }
    }

    pub(super) fn open(&mut self, ctx: &egui::Context, path: PathBuf, workspace: &Path) {
        self.from_tree = false;
        self.preview = Some(Preview::new(
            ctx,
            PreviewSource::Local {
                path,
                workspace: workspace.to_owned(),
            },
        ));
    }

    pub(super) fn open_remote(&mut self, ctx: &egui::Context, client: &RemoteClient, key: String) {
        self.from_tree = false;
        self.preview = Some(Preview::new(
            ctx,
            PreviewSource::Remote {
                client: client.clone(),
                key,
            },
        ));
    }

    /// Opens a file picked in the directory tree, with a way back to it.
    pub(super) fn open_from_tree(&mut self, ctx: &egui::Context, path: PathBuf, workspace: &Path) {
        self.open(ctx, path, workspace);
        self.from_tree = true;
    }

    /// Returns true when the user asks to go back to the directory tree.
    pub(super) fn show(&mut self, ctx: &egui::Context) -> bool {
        let palette = Palette::from_context(ctx);
        let from_tree = self.from_tree;
        let Some(preview) = &mut self.preview else {
            self.markdown_menu.hide(ctx);
            return false;
        };
        let mut back = false;
        preview.poll(ctx);
        let available = ctx.available_rect().width();
        let chat_width = (available * 0.46).clamp(360., 440.);
        let max_width = (available - chat_width).max(300.);
        let mut close = false;
        let mut refresh = false;
        let mut navigate = None;
        let mut rendered_markdown = false;
        show_side_panel(
            ctx,
            egui::SidePanel::right("file viewer split")
                .default_width((available * 0.54).clamp(300., 820.))
                .width_range(300. ..=max_width)
                .resizable(true)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(palette.paper)),
            |ui| {
                let language = Language::in_ui(ui);
                let bounds = ui.max_rect();
                let content = match &preview.content {
                    Some(Ok(PreviewContent::Text(content))) => Some(content),
                    _ => None,
                };
                let file = content.map(|content| &content.file);
                let can_render =
                    file.is_some_and(|file| file.markdown && file.text.len() <= MAX_MARKDOWN_BYTES);
                let name = match &preview.source {
                    PreviewSource::Local { path, .. } => path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy(),
                    PreviewSource::Remote { .. } => content
                        .and_then(|content| content.remote_name.as_deref())
                        .unwrap_or_else(|| language.text("文件预览"))
                        .into(),
                };
                ui.spacing_mut().item_spacing.y = 0.;
                egui::Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.x = 2.;
                        ui.spacing_mut().button_padding.x = 4.;
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 29.),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                close = Icon::Close
                                    .button(ui, language.text("关闭文件预览"), palette.muted)
                                    .clicked();
                                refresh = Icon::Refresh
                                    .button(ui, language.text("刷新文件"), palette.muted)
                                    .clicked();
                                if let PreviewSource::Local { path, .. } = &preview.source
                                    && Icon::Folder
                                        .button(ui, language.text("在文件夹中显示"), palette.muted)
                                        .clicked()
                                {
                                    let path = path.clone();
                                    std::thread::spawn(move || markdown::reveal_file(&path));
                                }
                                if let Some(file) = file
                                    && Icon::Copy
                                        .button(ui, language.text("复制文件内容"), palette.muted)
                                        .clicked()
                                {
                                    ctx.copy_text(file.text.clone());
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 7.;
                                    if from_tree
                                        && ui
                                            .add(
                                                Button::new(
                                                    RichText::new(format!(
                                                        "‹ {}",
                                                        language.text("文件目录")
                                                    ))
                                                    .size(12.5)
                                                    .color(palette.accent),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text(language.text("返回文件目录"))
                                            .clicked()
                                    {
                                        back = true;
                                    }
                                    let icon = if preview.source.is_image() {
                                        Icon::Image
                                    } else if file.is_some_and(|file| file.markdown) {
                                        Icon::Document
                                    } else {
                                        Icon::Code
                                    };
                                    let (rect, _) = ui
                                        .allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
                                    icon.paint(ui.painter(), rect.center(), palette.accent);
                                    ui.add(
                                        Label::new(
                                            RichText::new(name.as_ref())
                                                .size(13.5)
                                                .color(palette.ink)
                                                .strong(),
                                        )
                                        .truncate(),
                                    );
                                });
                            },
                        );
                    });
                let (location, tooltip) = match &preview.source {
                    PreviewSource::Local { path, workspace } => {
                        let directory = path.parent().unwrap_or(path);
                        let relative_directory = directory
                            .strip_prefix(workspace)
                            .ok()
                            .and_then(|_| workspace.parent())
                            .and_then(|parent| directory.strip_prefix(parent).ok())
                            .unwrap_or(directory);
                        (relative_directory.to_string_lossy(), path.to_string_lossy())
                    }
                    PreviewSource::Remote { client, .. } => {
                        (client.name().into(), client.name().into())
                    }
                };
                let details = egui::Frame::new()
                    .inner_margin(Margin::symmetric(14, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 22.),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if can_render {
                                    ui.spacing_mut().item_spacing.x = 3.;
                                    ui.spacing_mut().button_padding = vec2(7., 2.);
                                    for (raw, label) in [(true, "原始内容"), (false, "预览")]
                                    {
                                        let selected = preview.raw == raw;
                                        let button = Button::new(
                                            RichText::new(language.text(label)).size(11.5).color(
                                                if selected { palette.ink } else { palette.muted },
                                            ),
                                        )
                                        .small()
                                        .selected(selected)
                                        .frame_when_inactive(selected);
                                        if ui.add(button).clicked() {
                                            preview.raw = raw;
                                        }
                                    }
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(location).size(11.5).color(palette.muted),
                                        )
                                        .truncate()
                                        .show_tooltip_when_elided(false),
                                    )
                                    .on_hover_text(tooltip);
                                });
                            },
                        );
                    });
                ui.painter().hline(
                    bounds.x_range(),
                    details.response.rect.bottom() - 0.5,
                    Stroke::new(1., palette.line),
                );
                match &preview.content {
                    None => {
                        egui::Frame::new()
                            .inner_margin(Margin::same(16))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(language.text("正在读取文件…"));
                                });
                            });
                    }
                    Some(Err(error)) => {
                        egui::Frame::new()
                            .inner_margin(Margin::same(16))
                            .show(ui, |ui| {
                                ui.label(RichText::new(language.text(error)).color(palette.warn));
                            });
                    }
                    Some(Ok(PreviewContent::Image(texture))) => {
                        let size = texture.size_vec2();
                        let available = ui.available_size() - vec2(32., 32.);
                        let scale = (available.x.max(1.) / size.x)
                            .min(available.y.max(1.) / size.y)
                            .min(1.);
                        ui.add_space(16.);
                        ui.vertical_centered(|ui| {
                            ui.add(
                                egui::Image::new((texture.id(), size * scale))
                                    .alt_text(name.as_ref()),
                            );
                        });
                    }
                    Some(Ok(PreviewContent::Text(content))) => {
                        let file = &content.file;
                        if file.markdown && !can_render {
                            egui::Frame::new()
                                .fill(palette.canvas)
                                .inner_margin(Margin::symmetric(14, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(language.text("文件较大，仅显示原始内容。"))
                                            .size(12.)
                                            .color(palette.muted),
                                    );
                                });
                        }
                        let raw = !can_render || preview.raw;
                        let file_id = match &preview.source {
                            PreviewSource::Local { path, .. } => egui::Id::new(path),
                            PreviewSource::Remote { key, .. } => egui::Id::new(key),
                        };
                        ui.push_id((file_id, raw), |ui| {
                            ui.set_clip_rect(
                                ui.clip_rect().intersect(ui.available_rect_before_wrap()),
                            );
                            if raw {
                                render_source(ui, file);
                            } else {
                                rendered_markdown = true;
                                self.markdown_menu.begin(ui);
                                egui::ScrollArea::both()
                                    .scroll_source(SCROLL_SOURCE)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 7.;
                                        egui::Frame::new()
                                            .inner_margin(Margin::symmetric(24, 17))
                                            .show(ui, |ui| {
                                                let text = file.text.trim_start_matches('\u{feff}');
                                                navigate = match &preview.source {
                                                    PreviewSource::Local { path, workspace } => {
                                                        markdown::render(
                                                            ui,
                                                            &mut preview.cache,
                                                            text,
                                                            path.parent().unwrap_or(path),
                                                        )
                                                        .map(|path| PreviewSource::Local {
                                                            path,
                                                            workspace: workspace.clone(),
                                                        })
                                                    }
                                                    PreviewSource::Remote { client, .. } => {
                                                        markdown::render_remote(
                                                            ui,
                                                            &mut preview.cache,
                                                            text,
                                                            &content.file_links,
                                                            None,
                                                        )
                                                        .map(|key| PreviewSource::Remote {
                                                            client: client.clone(),
                                                            key,
                                                        })
                                                    }
                                                };
                                            });
                                    });
                                if let Some(path) = self.markdown_menu.show(ui)
                                    && let PreviewSource::Local { workspace, .. } = &preview.source
                                {
                                    navigate = Some(PreviewSource::Local {
                                        path,
                                        workspace: workspace.clone(),
                                    });
                                }
                            }
                        });
                    }
                }
                ui.painter().vline(
                    bounds.left() + 0.5,
                    bounds.y_range(),
                    Stroke::new(1., palette.line),
                );
            },
        );
        if !rendered_markdown || close || navigate.is_some() || refresh || back {
            self.markdown_menu.hide(ctx);
        }
        if close {
            self.close();
        } else if let Some(source) = navigate {
            self.preview = Some(Preview::new(ctx, source));
        } else if refresh {
            // Replacing the receiver discards any stale result from the previous load.
            let mut next = Preview::new(ctx, preview.source.clone());
            next.raw = preview.raw;
            self.preview = Some(next);
        }
        back
    }
}

impl Preview {
    fn new(ctx: &egui::Context, source: PreviewSource) -> Self {
        let (outbox, inbox) = mpsc::channel();
        let source_to_load = source.clone();
        let image_size = preview_size_limit(ctx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = outbox.send(source_to_load.load(image_size));
            ctx.request_repaint();
        });
        Self {
            source,
            inbox,
            content: None,
            raw: false,
            cache: CommonMarkCache::default(),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        match self.inbox.try_recv() {
            Ok(result) => {
                self.content = Some(result.map(|content| match content {
                    PreviewContent::Text(text) => PreviewContent::Text(text),
                    PreviewContent::Image(image) => PreviewContent::Image(ctx.load_texture(
                        "file preview image",
                        image,
                        egui::TextureOptions::default(),
                    )),
                }));
            }
            Err(mpsc::TryRecvError::Disconnected) if self.content.is_none() => {
                self.content = Some(Err("无法读取文件，请刷新重试。".into()));
            }
            _ => {}
        }
    }
}

impl PreviewSource {
    fn is_image(&self) -> bool {
        match self {
            Self::Local { path, .. } => supported_image(path),
            Self::Remote { key, .. } => image_link_key(key).is_some(),
        }
    }

    fn load(self, image_size: [u32; 2]) -> Result<PreviewContent<egui::ColorImage>, String> {
        let image = match self {
            Self::Local { path, .. } if supported_image(&path) => {
                regular_file_metadata(&path)?;
                ImageAttachment::preview_file(path)
            }
            Self::Local { path, .. } => {
                return Ok(PreviewContent::Text(TextPreview::local(read_file(&path)?)));
            }
            Self::Remote { client, key } => {
                if let Some(key) = image_link_key(&key) {
                    ImageAttachment::preview_bytes("image", &client.preview(key)?)
                } else {
                    let preview = client.file_preview(&key)?;
                    return Ok(PreviewContent::Text(TextPreview {
                        file: TextFile::from_text(preview.text, Path::new(&preview.name)),
                        remote_name: Some(preview.name),
                        file_links: preview.file_links,
                    }));
                }
            }
        };
        image
            .and_then(|image| Ok(preview_pixels(&image, image_size)?))
            .map(PreviewContent::Image)
            .map_err(|_| "原图不存在或暂时无法预览".into())
    }
}

impl TextPreview {
    fn local(file: TextFile) -> Self {
        Self {
            file,
            remote_name: None,
            file_links: BTreeMap::new(),
        }
    }
}

fn scroll_selection_at_edge(ui: &Ui, viewport: Rect, content_size: egui::Vec2, gutter: f32) {
    const EDGE: f32 = 24.;
    let (pointer, dt) = ui.input(|i| (i.pointer.interact_pos(), i.stable_dt.min(0.05)));
    let Some(pointer) = pointer else { return };
    let pos = pointer - ui.max_rect().min;
    let edge_speed = |axis: usize, inset: f32| {
        let min = viewport.min[axis] + inset;
        let max = viewport.max[axis];
        let edge = EDGE.min((max - min) / 2.);
        let distance = if pos[axis] < min + edge && viewport.min[axis] > 0. {
            pos[axis] - (min + edge)
        } else if pos[axis] > max - edge && max < content_size[axis] {
            pos[axis] - (max - edge)
        } else {
            0.
        };
        (distance * 18.).clamp(-900., 900.)
    };
    let delta = vec2(edge_speed(0, gutter), edge_speed(1, 0.)) * dt;
    if delta != egui::Vec2::ZERO {
        ui.scroll_with_delta(-delta);
    }
}

fn render_source(ui: &mut Ui, file: &TextFile) -> egui::Response {
    let palette = Palette::of(ui);
    let gutter_left = ui.available_rect_before_wrap().left();
    let gutter_width = ((file.lines.ilog10() + 1).max(2) * 8 + 24) as i8;
    let gutter_right = gutter_left + f32::from(gutter_width);
    egui::ScrollArea::both()
        .scroll_source(SCROLL_SOURCE)
        .id_salt("source viewport")
        .auto_shrink([false, false])
        .animated(false)
        .show_viewport(ui, |ui, viewport| {
            let clip = ui.clip_rect();
            ui.set_clip_rect(clip.with_min_x(gutter_right));
            let font = FontId::monospace(CODE_FONT_SIZE);
            let dark_mode = ui.visuals().dark_mode;
            let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, _: f32| {
                let job = syntax::highlight_job(
                    ui.ctx(),
                    buffer.as_str(),
                    &file.syntax,
                    CODE_FONT_SIZE,
                    CODE_LINE_HEIGHT,
                    dark_mode,
                );
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            };
            // The immutable buffer keeps text selection and copying available.
            let mut text = file.text.as_str();
            let id = ui.make_persistent_id("file source");
            let edit = TextEdit::multiline(&mut text)
                .code_editor()
                .lock_focus(false)
                .frame(false)
                .font(font)
                .margin(Margin {
                    left: gutter_width + 14,
                    right: 16,
                    top: 13,
                    bottom: 13,
                })
                .desired_width(ui.available_width())
                .desired_rows(1)
                .layouter(&mut layouter);
            let output = input::read_only_text_edit(ui, id, edit);
            ui.set_clip_rect(clip);
            if output.response.dragged_by(egui::PointerButton::Primary) {
                // The line-number gutter is fixed and isn't part of the selectable viewport.
                scroll_selection_at_edge(ui, viewport, ui.min_size(), f32::from(gutter_width));
            }
            let gutter = Rect::from_x_y_ranges(gutter_left..=gutter_right, clip.y_range());
            let painter = ui.painter().with_clip_rect(clip.intersect(gutter));
            painter.rect_filled(gutter, 0., palette.canvas);
            painter.vline(
                gutter_right - 0.5,
                gutter.y_range(),
                Stroke::new(1., palette.line),
            );

            // Use the text layout's row positions so scrolling, blank lines, and CJK stay aligned.
            let top = clip.top() - output.galley_pos.y;
            let bottom = clip.bottom() - output.galley_pos.y;
            let rows = &output.galley.rows;
            let first = rows.partition_point(|row| row.rect().bottom() <= top);
            for (line, row) in rows
                .iter()
                .enumerate()
                .skip(first)
                .take_while(|(_, row)| row.pos.y < bottom)
            {
                painter.text(
                    pos2(
                        gutter_right - 10.,
                        output.galley_pos.y + row.rect().center().y,
                    ),
                    Align2::RIGHT_CENTER,
                    (line + 1).to_string(),
                    FontId::monospace(12.),
                    palette.muted,
                );
            }
            output.response
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_preview::{LoadResult, tests::TestDirectory};
    use egui::{Event, Pos2, Rect, vec2};
    use std::time::{Duration, Instant};

    fn loaded_viewer(path: PathBuf, result: LoadResult) -> FileViewer {
        let (_, inbox) = mpsc::channel();
        FileViewer {
            preview: Some(Preview {
                source: PreviewSource::Local {
                    path,
                    workspace: PathBuf::new(),
                },
                inbox,
                content: Some(
                    result
                        .map(|file| PreviewContent::Text(TextPreview::local(file)))
                        .map_err(str::to_owned),
                ),
                raw: false,
                cache: CommonMarkCache::default(),
            }),
            ..FileViewer::default()
        }
    }

    fn frame(ctx: &egui::Context, viewer: &mut FileViewer, events: Vec<Event>) -> egui::FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.))),
            events,
            ..Default::default()
        };
        viewer.filter_input(ctx, &mut input);
        ctx.run(input, |ctx| {
            Language::English.apply(ctx);
            viewer.show(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("Chat stays visible");
            });
        })
    }

    fn text_position(output: &egui::FullOutput, label: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() / 2.)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label:?}"))
    }

    fn wait_for_preview(ctx: &egui::Context, preview: &mut Preview) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while preview.content.is_none() {
            preview.poll(ctx);
            assert!(Instant::now() < deadline, "file preview did not load");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn button(pos: Pos2, button: egui::PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn click(position: Pos2) -> Vec<Event> {
        vec![
            Event::PointerMoved(position),
            button(position, egui::PointerButton::Primary, true),
            button(position, egui::PointerButton::Primary, false),
        ]
    }

    fn copied_text(output: &egui::FullOutput) -> Option<&str> {
        output
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
    }

    #[test]
    fn file_preview_right_click_copies_existing_selection() {
        use egui::PointerButton::{Primary, Secondary};
        let dir = TestDirectory::new();
        for (name, text, label) in [
            (
                "plain.txt",
                "Select just this line\nDo not copy this line",
                "Select just this line\nDo not copy this line",
            ),
            (
                "readme.md",
                "Select just this line\n\nDo not copy this paragraph",
                "Select just this line",
            ),
        ] {
            let path = dir.file(name, text);
            let mut viewer = loaded_viewer(path.clone(), read_file(&path));
            let ctx = egui::Context::default();
            let mut draw = |events| frame(&ctx, &mut viewer, events);
            draw(vec![]);
            let shown = draw(vec![]);
            let shape = shown
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == label => Some(shape),
                    _ => None,
                })
                .unwrap();
            let line = shape.galley.rows[0].rect().translate(shape.pos.to_vec2());
            let start = line.left_center() + vec2(1., 0.);
            let end = line.right_center() - vec2(1., 0.);
            draw(vec![Event::PointerMoved(start)]);
            draw(vec![button(start, Primary, true)]);
            draw(vec![Event::PointerMoved(end)]);
            draw(vec![button(end, Primary, false)]);
            let keyboard_copy = draw(vec![Event::Copy]);
            let expected = copied_text(&keyboard_copy).unwrap();
            assert_eq!(expected, "Select just this line", "{name}");

            let pos = line.center();
            draw(vec![Event::PointerMoved(pos)]);
            draw(vec![button(pos, Secondary, true)]);
            draw(vec![button(pos, Secondary, false)]);
            let menu = draw(vec![]);
            let copy = text_position(&menu, "Copy");
            if name.ends_with(".txt") {
                text_position(&menu, "Select all");
                assert!(!menu.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(text) if matches!(text.galley.text(), "Cut" | "Paste"))
                }));
            }
            draw(vec![Event::PointerMoved(copy)]);
            draw(vec![button(copy, Primary, true)]);
            let clicked = draw(vec![button(copy, Primary, false)]);
            assert!(
                clicked.viewport_output.values().any(|viewport| {
                    viewport
                        .commands
                        .contains(&egui::ViewportCommand::RequestCopy)
                }),
                "{name}"
            );
            assert_eq!(
                copied_text(&draw(vec![Event::Copy])),
                Some(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn dragging_source_at_viewport_edges_extends_selection_and_stops_on_release() {
        use egui::PointerButton::Primary;
        let ctx = egui::Context::default();
        let dir = TestDirectory::new();
        let text: String = (0..160).map(|n| format!("Line {n:03}\n")).collect();
        let path = dir.file("long.txt", &text);
        let mut viewer = loaded_viewer(path.clone(), read_file(&path));
        let mut draw = |events| frame(&ctx, &mut viewer, events);
        let code = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(shape_text) if shape_text.galley.text() == text => {
                        Some((shape_text.pos, shape.clip_rect))
                    }
                    _ => None,
                })
                .unwrap()
        };
        draw(vec![]);
        let (origin, clip) = code(&draw(vec![]));
        let start = origin + vec2(1., 9.);
        let bottom = pos2(clip.center().x, clip.bottom() - 4.);
        draw(vec![Event::PointerMoved(start)]);
        draw(vec![button(start, Primary, true)]);
        let (first, _) = code(&draw(vec![Event::PointerMoved(bottom)]));
        let mut last = first;
        for _ in 0..12 {
            last = code(&draw(vec![])).0;
        }
        assert!(
            last.y < first.y - 20.,
            "stationary pointer should keep scrolling down"
        );
        draw(vec![button(bottom, Primary, false)]);
        let settled = code(&draw(vec![])).0;
        assert_eq!(settled, code(&draw(vec![])).0);
        let copied = draw(vec![Event::Copy]);
        let selected = copied_text(&copied).unwrap();
        assert!(selected.starts_with("Line 000\n"));
        assert!(
            selected.lines().count() > ((clip.bottom() - origin.y) / CODE_LINE_HEIGHT) as usize
        );

        let start = pos2(origin.x + 1., clip.center().y);
        let top = pos2(start.x, clip.top() + 4.);
        draw(vec![Event::PointerMoved(start)]);
        draw(vec![button(start, Primary, true)]);
        let (first, _) = code(&draw(vec![Event::PointerMoved(top)]));
        let mut last = first;
        for _ in 0..12 {
            last = code(&draw(vec![])).0;
        }
        assert!(
            last.y > first.y + 20.,
            "stationary pointer should keep scrolling up"
        );
    }

    #[test]
    fn file_preview_stays_with_its_conversation() {
        let dir = TestDirectory::new();
        let first = dir.file("first.md", "# First file");
        let second = dir.file("second.md", "# Second file");
        let ctx = egui::Context::default();
        let mut viewer = loaded_viewer(first.clone(), read_file(&first));
        viewer.from_tree = true;
        viewer.preview.as_mut().unwrap().raw = true;

        viewer.park_for_conversation(Some("first"));
        viewer.restore_for_conversation(&ctx, Some("second"));
        assert!(!viewer.is_open());

        viewer.open(&ctx, second.clone(), &dir.0);
        viewer.park_for_conversation(Some("second"));
        viewer.restore_for_conversation(&ctx, Some("first"));
        let restored = viewer.preview.as_ref().unwrap();
        assert!(matches!(&restored.source, PreviewSource::Local { path, .. } if path == &first));
        assert!(restored.content.is_none(), "the file should be read again");
        assert!(restored.raw);
        assert!(viewer.from_tree);

        viewer.close();
        viewer.park_for_conversation(Some("first"));
        viewer.restore_for_conversation(&ctx, Some("second"));
        assert!(matches!(
            &viewer.preview.as_ref().unwrap().source,
            PreviewSource::Local { path, .. } if path == &second
        ));
        assert!(!viewer.from_tree);
        viewer.park_for_conversation(Some("second"));
        viewer.restore_for_conversation(&ctx, Some("first"));
        assert!(
            !viewer.is_open(),
            "closing a preview should stick when returning"
        );

        viewer.open(&ctx, first, &dir.0);
        viewer.park_for_conversation(None);
        assert!(
            !viewer.is_open(),
            "a new, unsaved conversation should not leak its preview"
        );
    }

    #[test]
    fn markdown_preview_toggles_source_and_follows_relative_links() {
        for (source, target) in [
            (
                "# Preview title\n\n**bold text**\n\n[Next file](other.md)\n",
                "other.md",
            ),
            (
                "# Preview title\n\n> | Link | Status |\n> | --- | --- |\n> | [Next file][doc] | Pending |\n\n[doc]: a&amp;b.md",
                "a&b.md",
            ),
        ] {
            check_markdown_preview_navigation(source, target);
        }
    }

    #[test]
    fn clicking_a_markdown_image_link_shows_the_image_in_the_side_panel() {
        let dir = TestDirectory::new();
        let image = dir.0.join("preview image.PNG");
        image::RgbaImage::from_pixel(720, 360, image::Rgba([23, 67, 95, 255]))
            .save_with_format(&image, image::ImageFormat::Png)
            .unwrap();
        let url = url::Url::from_file_path(image).unwrap();
        let reply = format!("[Open full image]({url})");
        let ctx = egui::Context::default();
        let mut viewer = FileViewer::default();
        let mut cache = CommonMarkCache::default();
        let mut chat = |viewer: &mut FileViewer, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        if let Some(path) = markdown::render(ui, &mut cache, &reply, &dir.0) {
                            viewer.open(ctx, path, &dir.0);
                        }
                    });
                },
            )
        };
        let _ = chat(&mut viewer, vec![]);
        let painted = chat(&mut viewer, vec![]);
        let _ = chat(
            &mut viewer,
            click(text_position(&painted, "Open full image")),
        );
        let preview = viewer
            .preview
            .as_mut()
            .expect("image link opens the preview");
        wait_for_preview(&ctx, preview);
        let Some(Ok(PreviewContent::Image(texture))) = &preview.content else {
            panic!("preview should load the file as an image");
        };
        assert_eq!(texture.size(), [720, 360]);
        let id = texture.id();
        let output = frame(&ctx, &mut viewer, vec![]);
        text_position(&output, "preview image.PNG");
        text_position(&output, "Chat stays visible");
        let bounds = ctx
            .tessellate(output.shapes, output.pixels_per_point)
            .iter()
            .find_map(|shape| match &shape.primitive {
                egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == id => {
                    let bounds = mesh.calc_bounds();
                    assert!(shape.clip_rect.contains_rect(bounds));
                    Some(bounds)
                }
                _ => None,
            })
            .expect("side panel paints the image");
        assert!(bounds.width() > 300.);
        assert!(
            (bounds.width() - 2. * bounds.height()).abs() <= 2.,
            "image aspect ratio should survive pixel rounding: {bounds:?}"
        );
    }

    fn check_markdown_preview_navigation(source: &str, target: &str) {
        let dir = TestDirectory::new();
        let path = dir.file("notes.md", source);
        let mut viewer = loaded_viewer(path.clone(), read_file(&path));
        let ctx = egui::Context::default();
        let _ = frame(&ctx, &mut viewer, vec![]);
        let rendered = frame(&ctx, &mut viewer, vec![]);
        text_position(&rendered, "Preview title");
        text_position(&rendered, "Chat stays visible");
        let position = text_position(&rendered, "Source");
        let _ = frame(&ctx, &mut viewer, click(position));
        assert!(viewer.preview.as_ref().unwrap().raw);
        let raw = frame(&ctx, &mut viewer, vec![]);
        assert!(raw.shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == source)
        ));
        let _ = frame(&ctx, &mut viewer, click(text_position(&raw, "Preview")));
        assert!(!viewer.preview.as_ref().unwrap().raw);
        let rendered = frame(&ctx, &mut viewer, vec![]);
        let next = text_position(&rendered, "Next file");
        let _ = frame(&ctx, &mut viewer, click(next));
        assert!(matches!(
            &viewer.preview.as_ref().unwrap().source,
            PreviewSource::Local { path, .. } if path == &dir.0.join(target)
        ));
        // A missing target still stays inside Naro with an error, never an OS open.
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    }

    #[test]
    fn source_buffer_is_read_only_and_copy_keeps_markdown_syntax() {
        let ctx = egui::Context::default();
        let source = "# Title\n\n**unchanged**\n";
        let file = TextFile {
            text: source.into(),
            markdown: true,
            syntax: "md".into(),
            lines: 4,
        };
        let mut id = None;
        {
            let mut draw = |events: Vec<Event>| {
                ctx.run(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            id = Some(render_source(ui, &file).id);
                        });
                    },
                )
            };
            let initial = draw(vec![]);
            let position = text_position(&initial, source);
            let _ = draw(click(position));
            let changed = draw(vec![
                Event::Text("do not write".into()),
                Event::Paste("or paste".into()),
            ]);
            assert_eq!(file.text, source);
            assert!(changed.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == source)
            ));
        }
        ctx.memory_mut(|memory| memory.request_focus(id.unwrap()));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
                modifiers: egui::Modifiers::COMMAND,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| render_source(ui, &file));
            },
        );
        let copied = ctx.run(
            egui::RawInput {
                events: vec![Event::Copy],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| render_source(ui, &file));
            },
        );
        assert!(
            copied.platform_output.commands.iter().any(
                |command| matches!(command, egui::OutputCommand::CopyText(text) if text == source)
            ),
            "copy output: {:?}; focus: {:?}; source id: {:?}; cursor: {:?}",
            copied.platform_output.commands,
            ctx.memory(|m| m.focused()),
            id,
            TextEdit::load_state(&ctx, id.unwrap()).map(|s| s.cursor.char_range())
        );
    }

    #[test]
    fn source_gutter_aligns_with_rows_and_long_code_keeps_chat_visible() {
        let ctx = egui::Context::default();
        super::super::style::setup(&ctx);
        let source = format!("// {}\r\n\r\nfn main() {{}}\n", "long line ".repeat(100));
        let dir = TestDirectory::new();
        let path = dir.file("main.rs", &source);
        let mut viewer = loaded_viewer(path.clone(), read_file(&path));
        let _ = frame(&ctx, &mut viewer, vec![]);
        let output = frame(&ctx, &mut viewer, vec![]);
        let chat = text_position(&output, "Chat stays visible");
        let first = text_position(&output, "1");
        let last = text_position(&output, "4");
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "1")
                && shape.clip_rect.contains(first)
        }));
        let code = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == source => Some(text),
                _ => None,
            })
            .unwrap();
        assert_eq!(code.galley.rows.len(), 4);
        assert!(chat.x < first.x && first.x < code.pos.x);
        assert!((first.y - code.pos.y - code.galley.rows[0].rect().center().y).abs() < 2.);
        assert!((last.y - code.pos.y - code.galley.rows[3].rect().center().y).abs() < 2.);
    }

    #[test]
    fn large_markdown_uses_source_and_errors_are_translated() {
        let ctx = egui::Context::default();
        let mut viewer = loaded_viewer(
            PathBuf::from("large.md"),
            Ok(TextFile {
                text: "# Large\n".repeat(MAX_MARKDOWN_BYTES / 8 + 1),
                markdown: true,
                syntax: "md".into(),
                lines: MAX_MARKDOWN_BYTES / 8 + 2,
            }),
        );
        let output = frame(&ctx, &mut viewer, vec![]);
        text_position(&output, "This file is large. Showing source only.");
        viewer = loaded_viewer(PathBuf::from("missing.md"), Err("文件不存在或已被移动。"));
        let output = frame(&ctx, &mut viewer, vec![]);
        text_position(&output, "The file does not exist or has been moved.");
    }

    #[test]
    fn replacing_or_closing_preview_discards_old_background_results() {
        let ctx = egui::Context::default();
        let dir = TestDirectory::new();
        let old = dir.file("old.md", "# Old");
        let next = dir.file("next.txt", "new source");
        let mut viewer = FileViewer::default();
        viewer.open(&ctx, old, &dir.0);
        viewer.open(&ctx, next.clone(), &dir.0);
        let preview = viewer.preview.as_mut().unwrap();
        wait_for_preview(&ctx, preview);
        preview.poll(&ctx);
        assert!(matches!(&preview.source, PreviewSource::Local { path, .. } if path == &next));
        let Some(Ok(PreviewContent::Text(content))) = &preview.content else {
            panic!("replacement preview should show the new text file");
        };
        assert_eq!(content.file.text, "new source");
        viewer.preview = None;
        assert!(!viewer.is_open());
        frame(&ctx, &mut viewer, vec![]);
    }

    #[test]
    fn source_viewer_applies_distinct_syntax_colors_in_light_and_dark_themes() {
        use std::collections::HashSet;

        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let ctx = egui::Context::default();
            super::super::style::setup(&ctx);
            ctx.set_theme(theme);
            for (name, source) in [
                (
                    "app.ts",
                    "export interface User { id: number; name: string }\n// comment\nconst active = true;\n",
                ),
                (
                    "Cargo.toml",
                    "[package]\nname = \"narolink\"\nversion = \"0.0.0\"\n# comment\nstrip = true\n",
                ),
                (
                    "main.rs",
                    "pub fn main() {\n    // hello\n    let count: usize = 42;\n    println!(\"{count}\");\n}\n",
                ),
            ] {
                let dir = TestDirectory::new();
                let path = dir.file(name, source);
                let mut viewer = loaded_viewer(path.clone(), read_file(&path));
                let _ = frame(&ctx, &mut viewer, vec![]);
                let output = frame(&ctx, &mut viewer, vec![]);
                let code = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == source => Some(text),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing rendered source for {name}"));
                let colors: HashSet<_> = code
                    .galley
                    .job
                    .sections
                    .iter()
                    .map(|section| section.format.color)
                    .collect();
                assert!(
                    colors.len() >= 4,
                    "expected syntax colors for {name} in {theme:?}, got {colors:?}"
                );
            }
        }
    }
}
