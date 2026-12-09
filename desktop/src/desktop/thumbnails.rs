use super::{
    Language,
    remote::{REMOTE_FILE_ACCESS_DENIED, RemoteClient},
    style::*,
};
use crate::engine::{
    Role,
    attachments::{HistoryImage, ImageAttachment, ImageFileVersion, InlineImage},
};
use eframe::egui::{self, ColorImage, Rect, TextureHandle, Ui, Vec2, vec2};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

const TILE: Vec2 = vec2(88., 72.);
const MAX_THUMBNAILS: usize = 96;
const MAX_PREVIEW_EDGE: u32 = 2560;
const MAX_PREVIEWS: usize = 12;
const MAX_PREVIEW_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct PromptImage<'a> {
    pub name: &'a str,
    pub source: Option<ThumbnailSource<'a>>,
}

pub(super) enum ThumbnailSource<'a> {
    Local(&'a Path),
    Inline(&'a InlineImage),
    Sent(ImageAttachment),
    Remote(&'a RemoteClient, RemoteImage<'a>),
}

#[derive(Clone, Copy)]
pub(super) enum RemoteImage<'a> {
    Run(&'a str, usize),
    Preview(&'a str),
}

#[derive(Clone, PartialEq, Eq)]
enum ImageKey {
    Local(PathBuf, Option<ImageFileVersion>),
    Inline([u8; 32]),
    Sent(String),
    RemoteRun(String, String, usize),
    RemotePreview(String, String),
}

impl ImageKey {
    fn is_remote_file(&self) -> bool {
        matches!(self, Self::RemotePreview(_, key) if !key.starts_with("inline-"))
    }
}

#[derive(Clone, Copy, Debug)]
enum ImageLoadError {
    Unavailable,
    RemoteFileAccessDenied,
}

type ImageLoad<T> = Result<T, ImageLoadError>;
type ImageLoader = Box<dyn FnOnce() -> ImageLoad<ImageAttachment> + Send>;

impl<'a> ThumbnailSource<'a> {
    pub(super) fn history(
        image: &'a HistoryImage,
        client: Option<&'a RemoteClient>,
    ) -> Option<Self> {
        match (image, client) {
            (HistoryImage::Remote(key), Some(client)) => {
                Some(Self::Remote(client, RemoteImage::Preview(key)))
            }
            (HistoryImage::Local(path), None) => Some(Self::Local(path)),
            (HistoryImage::Inline(image), None) => Some(Self::Inline(image)),
            _ => None,
        }
    }

    fn key(&self) -> ImageKey {
        match self {
            Self::Local(path) => ImageKey::Local(path.to_path_buf(), ImageFileVersion::read(path)),
            Self::Inline(image) => ImageKey::Inline(image.id()),
            Self::Sent(image) => ImageKey::Sent(image.id().to_owned()),
            Self::Remote(client, RemoteImage::Run(id, index)) => {
                ImageKey::RemoteRun(client.address().to_owned(), (*id).to_owned(), *index)
            }
            Self::Remote(client, RemoteImage::Preview(key)) => {
                ImageKey::RemotePreview(client.address().to_owned(), (*key).to_owned())
            }
        }
    }

    fn load(&self) -> ImageLoader {
        match self {
            Self::Local(path) => {
                let path = path.to_path_buf();
                Box::new(move || {
                    // Only an explicit image from local conversation history can reach this path.
                    if !path.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
                        return Err(ImageLoadError::Unavailable);
                    }
                    ImageAttachment::preview_file(path).map_err(|_| ImageLoadError::Unavailable)
                })
            }
            Self::Inline(image) => {
                let image = (*image).clone();
                Box::new(move || image.decode().map_err(|_| ImageLoadError::Unavailable))
            }
            Self::Sent(image) => {
                let image = image.clone();
                Box::new(move || Ok(image))
            }
            Self::Remote(client, RemoteImage::Run(id, index)) => {
                let (client, id, index) = ((*client).clone(), (*id).to_owned(), *index);
                Box::new(move || decode_remote_image(client.image(&id, index)))
            }
            Self::Remote(client, RemoteImage::Preview(key)) => {
                let (client, key) = ((*client).clone(), (*key).to_owned());
                Box::new(move || decode_remote_image(client.preview(&key)))
            }
        }
    }
}

fn decode_remote_image(bytes: Result<Vec<u8>, String>) -> ImageLoad<ImageAttachment> {
    let bytes = bytes.map_err(|error| match error.as_str() {
        REMOTE_FILE_ACCESS_DENIED => ImageLoadError::RemoteFileAccessDenied,
        _ => ImageLoadError::Unavailable,
    })?;
    ImageAttachment::preview_bytes("image", &bytes).map_err(|_| ImageLoadError::Unavailable)
}

#[derive(Default)]
pub(super) struct Thumbnails {
    cached: VecDeque<(ImageKey, ImageLoad<TextureHandle>)>,
    pending: Option<(ImageKey, Receiver<ImageLoad<ColorImage>>)>,
    cached_previews: VecDeque<(ImageKey, TextureHandle)>,
    pending_preview: Option<(ImageKey, Receiver<ImageLoad<ColorImage>>)>,
    preview: Option<ImagePreview>,
    remote_file_access: Option<bool>,
}

struct ImagePreview {
    key: ImageKey,
    name: String,
    state: PreviewState,
}

enum PreviewState {
    Loading(Option<([u32; 2], ImageLoader)>),
    Ready(TextureHandle),
    Unavailable(ImageLoadError),
}

impl Thumbnails {
    pub fn is_preview_open(&self) -> bool {
        self.preview.is_some()
    }

    pub fn set_remote_file_access(&mut self, enabled: Option<bool>) {
        if self.remote_file_access == enabled {
            return;
        }
        self.remote_file_access = enabled;
        if enabled == Some(false) {
            self.cached.retain(|(key, _)| !key.is_remote_file());
            self.cached_previews
                .retain(|(key, _)| !key.is_remote_file());
            if self
                .pending
                .as_ref()
                .is_some_and(|(key, _)| key.is_remote_file())
            {
                self.pending = None;
            }
            if self
                .pending_preview
                .as_ref()
                .is_some_and(|(key, _)| key.is_remote_file())
            {
                self.pending_preview = None;
            }
            if let Some(preview) = &mut self.preview
                && preview.key.is_remote_file()
            {
                preview.state = PreviewState::Unavailable(ImageLoadError::RemoteFileAccessDenied);
            }
        } else {
            self.cached.retain(|(key, texture)| {
                !key.is_remote_file()
                    || !matches!(texture, Err(ImageLoadError::RemoteFileAccessDenied))
            });
        }
    }

    fn cache_preview(&mut self, key: ImageKey, texture: TextureHandle) {
        let mut bytes = texture.byte_size()
            + self
                .cached_previews
                .iter()
                .map(|(_, texture)| texture.byte_size())
                .sum::<usize>();
        while self.cached_previews.len() >= MAX_PREVIEWS || bytes > MAX_PREVIEW_BYTES {
            let Some((_, oldest)) = self.cached_previews.pop_front() else {
                return;
            };
            bytes -= oldest.byte_size();
        }
        self.cached_previews.push_back((key, texture));
    }

    fn open_preview(&mut self, ui: &Ui, name: &str, source: &ThumbnailSource<'_>, key: ImageKey) {
        let state = if self.remote_file_access == Some(false) && key.is_remote_file() {
            PreviewState::Unavailable(ImageLoadError::RemoteFileAccessDenied)
        } else if let Some(index) = self
            .cached_previews
            .iter()
            .position(|(cached, _)| cached == &key)
        {
            let entry = self.cached_previews.remove(index).unwrap();
            let ready = PreviewState::Ready(entry.1.clone());
            self.cached_previews.push_back(entry);
            ready
        } else if self
            .pending_preview
            .as_ref()
            .is_some_and(|(pending, _)| pending == &key)
        {
            PreviewState::Loading(None)
        } else {
            PreviewState::Loading(Some((preview_size_limit(ui.ctx()), source.load())))
        };
        self.preview = Some(ImagePreview {
            key,
            name: name.to_owned(),
            state,
        });
    }

    pub fn show_preview(&mut self, ctx: &egui::Context, top_inset: f32) {
        let ready = self
            .pending_preview
            .as_ref()
            .and_then(|(_, inbox)| poll_texture(ctx, inbox));
        if let Some(texture) = ready {
            let (key, _) = self.pending_preview.take().unwrap();
            if let Some(preview) = &mut self.preview
                && preview.key == key
            {
                preview.state = match &texture {
                    Ok(texture) => PreviewState::Ready(texture.clone()),
                    Err(error) => PreviewState::Unavailable(*error),
                };
            }
            if let Ok(texture) = texture {
                self.cache_preview(key, texture);
            }
        }
        let palette = Palette::from_context(ctx);
        let Some(preview) = &mut self.preview else {
            return;
        };
        if self.pending_preview.is_none()
            && let PreviewState::Loading(waiting) = &mut preview.state
            && let Some((size, load)) = waiting.take()
        {
            self.pending_preview = Some((preview.key.clone(), load_image(ctx, load, size)));
        }

        let viewport = ctx.content_rect();
        let max_width = (viewport.width() - 100.).max(1.);
        let max_height = (viewport.height() - 132.).max(1.);
        let modal = egui::Modal::new(egui::Id::new("sent image preview"))
            .frame(popup(palette, egui::Margin::same(16)))
            .backdrop_color(egui::Color32::from_black_alpha(150))
            .show(ctx, |ui| {
                let language = Language::in_ui(ui);
                let image_size = match &preview.state {
                    PreviewState::Ready(texture) => {
                        let size = texture.size_vec2();
                        size * (max_width / size.x).min(max_height / size.y).min(1.)
                    }
                    _ => vec2(max_width.min(320.), 132.),
                };
                ui.set_width(image_size.x.max(max_width.min(250.)));
                ui.add(egui::Label::new(&preview.name).truncate())
                    .on_hover_text(&preview.name);
                ui.add_space(8.);
                ui.vertical_centered(|ui| match &preview.state {
                    PreviewState::Ready(texture) => {
                        ui.add(
                            egui::Image::new((texture.id(), image_size)).alt_text(&preview.name),
                        );
                    }
                    PreviewState::Loading(_) => {
                        ui.add_space(42.);
                        ui.add(egui::Spinner::new().size(24.).color(palette.accent));
                        ui.add_space(42.);
                    }
                    PreviewState::Unavailable(error) => {
                        ui.add_space(42.);
                        let message = match error {
                            ImageLoadError::RemoteFileAccessDenied => {
                                language.text(REMOTE_FILE_ACCESS_DENIED).to_owned()
                            }
                            ImageLoadError::Unavailable => language
                                .format("{name} · 暂不可预览", &[("name", preview.name.as_str())]),
                        };
                        ui.label(message);
                        ui.add_space(42.);
                    }
                });
                preview_close_button(ui, viewport, top_inset, language.text("关闭")).clicked()
            });
        if modal.inner || modal.should_close() {
            self.preview = None;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, images: &[PromptImage<'_>], role: Role) {
        let ready = self
            .pending
            .as_ref()
            .and_then(|(_, inbox)| poll_texture(ui.ctx(), inbox));
        if let Some(texture) = ready {
            let (key, _) = self.pending.take().unwrap();
            if self.cached.len() == MAX_THUMBNAILS {
                self.cached.pop_front();
            }
            self.cached.push_back((key, texture));
        }

        let gap = ui.spacing().item_spacing.x;
        let width = (ui.available_width() * 0.82).max(TILE.x);
        let columns = ((width + gap) / (TILE.x + gap)).floor() as usize;
        let layout = match role {
            Role::User => egui::Layout::right_to_left(egui::Align::Min),
            Role::Assistant => egui::Layout::left_to_right(egui::Align::Min),
        };
        for row in images.chunks(columns) {
            ui.with_layout(layout, |ui| match role {
                Role::User => {
                    for image in row.iter().rev() {
                        self.tile(ui, image, role);
                    }
                }
                Role::Assistant => {
                    for image in row {
                        self.tile(ui, image, role);
                    }
                }
            });
        }
    }

    fn tile(&mut self, ui: &mut Ui, image: &PromptImage<'_>, role: Role) {
        let palette = Palette::of(ui);
        let (rect, response) = ui.allocate_exact_size(TILE, egui::Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }

        let cached = image.source.as_ref().and_then(|source| {
            let key = source.key();
            if self.remote_file_access == Some(false) && key.is_remote_file() {
                return Some(Err(ImageLoadError::RemoteFileAccessDenied));
            }
            if let Some(index) = self.cached.iter().position(|(cached, _)| cached == &key) {
                let entry = self.cached.remove(index).unwrap();
                let texture = entry.1.clone();
                self.cached.push_back(entry);
                Some(texture)
            } else {
                if self.pending.is_none() {
                    let size = [TILE.x as u32 * 2, TILE.y as u32 * 2];
                    self.pending = Some((key, load_image(ui.ctx(), source.load(), size)));
                }
                None
            }
        });
        if let Some(Ok(texture)) = &cached {
            let size = texture.size_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let left = match role {
                Role::User => rect.right() - size.x * scale,
                Role::Assistant => rect.left(),
            };
            let fitted = Rect::from_min_size(
                egui::pos2(left, rect.center().y - size.y * scale / 2.),
                size * scale,
            );
            egui::Image::new((texture.id(), fitted.size()))
                .corner_radius(7)
                .paint_at(ui, fitted);
        } else {
            ui.painter().rect_filled(rect, 7., palette.soft);
            Icon::Image.paint(ui.painter(), rect.center(), palette.muted);
        }

        let language = Language::in_ui(ui);
        let (response, description, widget_type) = if let Some(source) = &image.source
            && !matches!(cached, Some(Err(ImageLoadError::Unavailable)))
        {
            let access_denied = matches!(cached, Some(Err(ImageLoadError::RemoteFileAccessDenied)));
            let response = response
                .interact(egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                let key = source.key();
                if access_denied {
                    self.cached.retain(|(cached, _)| cached != &key);
                }
                self.open_preview(ui, image.name, source, key);
            }
            (
                response,
                if access_denied {
                    language.text(REMOTE_FILE_ACCESS_DENIED).to_owned()
                } else {
                    language.format("{name} · 查看大图", &[("name", image.name)])
                },
                egui::WidgetType::Button,
            )
        } else {
            (
                response,
                language.format("{name} · 暂不可预览", &[("name", image.name)]),
                egui::WidgetType::Image,
            )
        };
        response.widget_info(|| egui::WidgetInfo::labeled(widget_type, true, &description));
        response.on_hover_text(description);
    }
}

fn preview_close_button(ui: &mut Ui, viewport: Rect, top_inset: f32, name: &str) -> egui::Response {
    let palette = Palette::of(ui);
    const SIZE: f32 = 44.;
    const INSET: f32 = 16.;
    let bounds = Rect::from_min_size(
        viewport.right_top() + vec2(-INSET - SIZE, INSET + top_inset),
        Vec2::splat(SIZE),
    );
    // Keep the control on the modal layer without affecting the image panel's layout.
    let mut overlay = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
    overlay.set_clip_rect(viewport);
    let response = overlay
        .interact(
            bounds,
            egui::Id::new("close sent image preview"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    let (fill, stroke) = if response.hovered() || response.has_focus() {
        (palette.tint, palette.tint_line)
    } else {
        (palette.paper, palette.line)
    };
    let painter = overlay.painter();
    painter.circle(
        bounds.center(),
        SIZE / 2.,
        fill,
        egui::Stroke::new(1., stroke),
    );
    Icon::Close.paint(painter, bounds.center(), palette.ink);
    response.on_hover_text(name)
}

fn poll_texture(
    ctx: &egui::Context,
    inbox: &Receiver<ImageLoad<ColorImage>>,
) -> Option<ImageLoad<TextureHandle>> {
    match inbox.try_recv() {
        Ok(image) => {
            Some(image.map(|image| ctx.load_texture("prompt image", image, Default::default())))
        }
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err(ImageLoadError::Unavailable)),
    }
}

fn load_image(
    ctx: &egui::Context,
    load: ImageLoader,
    size: [u32; 2],
) -> Receiver<ImageLoad<ColorImage>> {
    let ctx = ctx.clone();
    let (outbox, inbox) = mpsc::channel();
    std::thread::spawn(move || {
        let image = load().and_then(|image| {
            preview_pixels(&image, size).map_err(|_| ImageLoadError::Unavailable)
        });
        let _ = outbox.send(image);
        ctx.request_repaint();
    });
    inbox
}

pub(super) fn preview_size_limit(ctx: &egui::Context) -> [u32; 2] {
    let edge = ctx
        .input(|input| input.max_texture_side as u32)
        .min(MAX_PREVIEW_EDGE);
    [edge, edge]
}

pub(super) fn preview_pixels(
    image: &ImageAttachment,
    [width, height]: [u32; 2],
) -> image::ImageResult<ColorImage> {
    let decoded = image::load_from_memory_with_format(image.png_bytes(), image::ImageFormat::Png)?;
    let pixels = if decoded.width() > width || decoded.height() > height {
        decoded.thumbnail(width, height)
    } else {
        decoded
    }
    .into_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied(
        [pixels.width() as usize, pixels.height() as usize],
        pixels.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2};
    use std::time::{Duration, Instant};

    fn click(position: Pos2) -> Vec<Event> {
        let mut events = vec![Event::PointerMoved(position)];
        events.extend([true, false].map(|pressed| Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }));
        events
    }

    #[test]
    fn preview_close_stays_in_the_window_corner_and_handles_clicks() {
        const TOP_INSET: f32 = 38.;
        let ctx = egui::Context::default();
        let (outbox, inbox) = mpsc::channel();
        let key = ImageKey::RemotePreview("host".into(), "file".into());
        let mut thumbnails = Thumbnails {
            pending_preview: Some((key.clone(), inbox)),
            preview: Some(ImagePreview {
                key,
                name: "photo.png".into(),
                state: PreviewState::Loading(None),
            }),
            ..Default::default()
        };
        let frame = |thumbnails: &mut Thumbnails, width, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 700.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    Language::English.apply(ctx);
                    thumbnails.show_preview(ctx, TOP_INSET);
                },
            )
        };
        let close_id = egui::Id::new("close sent image preview");
        frame(&mut thumbnails, 1000., vec![]);
        let expected = Rect::from_min_size(egui::pos2(940., 16. + TOP_INSET), vec2(44., 44.));
        assert_eq!(ctx.read_response(close_id).unwrap().rect, expected);

        outbox
            .send(Err(ImageLoadError::RemoteFileAccessDenied))
            .unwrap();
        let denied = frame(&mut thumbnails, 1000., vec![]);
        let instruction = Language::English.text(REMOTE_FILE_ACCESS_DENIED);
        assert!(denied.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text() == instruction)
        }));

        for size in [[80, 56], [740, 490]] {
            let texture = ctx.load_texture(
                "test photo",
                ColorImage::filled(size, Palette::LIGHT.ink),
                Default::default(),
            );
            thumbnails.preview.as_mut().unwrap().state = PreviewState::Ready(texture);
            let rendered = frame(&mut thumbnails, 1000., vec![]);
            assert_eq!(ctx.read_response(close_id).unwrap().rect, expected);
            assert!(rendered.shapes.iter().any(|clipped| {
                matches!(&clipped.shape, egui::Shape::Circle(circle)
                    if circle.center == expected.center() && clipped.clip_rect.contains_rect(expected))
            }));
        }

        let rendered = frame(&mut thumbnails, 760., vec![]);
        let resized = Rect::from_min_size(egui::pos2(700., 16. + TOP_INSET), vec2(44., 44.));
        assert_eq!(ctx.content_rect().width(), 760.);
        assert!(rendered.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Circle(circle)
                if circle.center == resized.center())
        }));
        frame(&mut thumbnails, 760., vec![]);
        assert_eq!(ctx.read_response(close_id).unwrap().rect, resized);
        let clicked = frame(&mut thumbnails, 760., click(resized.center()));
        assert!(clicked.platform_output.events.iter().any(|event| {
            matches!(event, egui::output::OutputEvent::Clicked(info) if info.label.as_deref() == Some("Close"))
        }));
        assert!(!thumbnails.is_preview_open());
    }

    #[test]
    fn portrait_thumbnails_follow_the_message_side_and_keep_image_order() {
        let ctx = egui::Context::default();
        let mut thumbnails = Thumbnails::default();
        let sent = ["first", "second", "third"]
            .map(|name| ImageAttachment::from_rgba(name, 32, 64, &vec![127; 32 * 64 * 4]).unwrap());
        let images = sent.each_ref().map(|image| PromptImage {
            name: image.name(),
            source: Some(ThumbnailSource::Sent(image.clone())),
        });
        let textures = images.each_ref().map(|image| {
            let texture = ctx.load_texture(
                image.name,
                ColorImage::filled([32, 64], Palette::LIGHT.ink),
                Default::default(),
            );
            let id = texture.id();
            thumbnails
                .cached
                .push_back((image.source.as_ref().unwrap().key(), Ok(texture)));
            id
        });

        for role in [Role::Assistant, Role::User] {
            let mut column = Rect::NOTHING;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(260., 300.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        column = ui.available_rect_before_wrap();
                        thumbnails.show(ui, &images, role);
                    });
                },
            );
            let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
            let [first, second, third] = textures.map(|texture| {
                meshes
                    .iter()
                    .find_map(|clipped| match &clipped.primitive {
                        egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture => {
                            Some(mesh.calc_bounds())
                        }
                        _ => None,
                    })
                    .expect("thumbnail was rendered")
            });
            assert!(first.left() < second.left(), "image order on the first row");
            assert!(third.top() > first.bottom(), "the third image wraps");
            match role {
                Role::Assistant => {
                    assert!((first.left() - column.left()).abs() < 1.);
                    assert!((third.left() - column.left()).abs() < 1.);
                }
                Role::User => {
                    assert!((second.right() - column.right()).abs() < 1.);
                    assert!((third.right() - column.right()).abs() < 1.);
                }
            }
        }
    }

    #[test]
    fn sent_thumbnail_opens_a_larger_image_and_retains_it_across_conversations() {
        let sent =
            ImageAttachment::from_rgba("photo.png", 640, 320, &vec![255; 640 * 320 * 4]).unwrap();
        let images = [PromptImage {
            name: sent.name(),
            source: Some(ThumbnailSource::Sent(sent.clone())),
        }];
        let ctx = egui::Context::default();
        let mut thumbnails = Thumbnails::default();
        let mut position = Pos2::ZERO;
        let frame = |thumbnails: &mut Thumbnails, position: &mut Pos2, visible, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        *position = ui.available_rect_before_wrap().right_top()
                            + vec2(-TILE.x / 2., TILE.y / 2.);
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if visible {
                                thumbnails.show(ui, &images, Role::User);
                            }
                        });
                    });
                    thumbnails.show_preview(ctx, 0.);
                },
            )
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while thumbnails.cached.is_empty() {
            assert!(Instant::now() < deadline, "thumbnail did not load");
            frame(&mut thumbnails, &mut position, true, vec![]);
            std::thread::sleep(Duration::from_millis(1));
        }
        let thumbnail = thumbnails.cached[0].1.as_ref().unwrap();
        assert_eq!(thumbnail.size(), [176, 88]);
        let thumbnail_id = thumbnail.id();

        let click_position = position;
        frame(&mut thumbnails, &mut position, true, click(click_position));
        assert!(
            thumbnails.is_preview_open(),
            "thumbnail click did not open a preview"
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        let preview_id = loop {
            let rendered = frame(&mut thumbnails, &mut position, true, vec![]);
            match &thumbnails.preview.as_ref().unwrap().state {
                PreviewState::Ready(texture) => {
                    assert_eq!(texture.size(), [640, 320]);
                    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.));
                    assert!(
                        ctx.tessellate(rendered.shapes, rendered.pixels_per_point)
                            .iter()
                            .any(|clipped| {
                                matches!(&clipped.primitive, egui::epaint::Primitive::Mesh(mesh)
                                    if mesh.texture_id == texture.id()
                                        && screen.intersect(clipped.clip_rect).contains_rect(mesh.calc_bounds()))
                            }),
                        "the full-size image was clipped or missing"
                    );
                    break texture.id();
                }
                PreviewState::Loading(_) => {
                    assert!(Instant::now() < deadline, "preview did not load");
                    std::thread::sleep(Duration::from_millis(1));
                }
                PreviewState::Unavailable(error) => panic!("preview was unavailable: {error:?}"),
            }
        };

        frame(
            &mut thumbnails,
            &mut position,
            true,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!thumbnails.is_preview_open());

        frame(&mut thumbnails, &mut position, false, vec![]);
        frame(&mut thumbnails, &mut position, true, vec![]);
        assert_eq!(thumbnails.cached[0].1.as_ref().unwrap().id(), thumbnail_id);
        frame(&mut thumbnails, &mut position, true, click(click_position));
        assert!(matches!(
            &thumbnails.preview.as_ref().unwrap().state,
            PreviewState::Ready(texture) if texture.id() == preview_id
        ));
        assert!(thumbnails.pending_preview.is_none());
    }

    #[test]
    fn remote_file_revocation_discards_loaded_and_pending_file_images() {
        let ctx = egui::Context::default();
        let mut thumbnails = Thumbnails::default();
        let file = ImageKey::RemotePreview("host".into(), "file".into());
        let inline = ImageKey::RemotePreview("host".into(), "inline-attachment".into());
        let texture = ctx.load_texture(
            "photo",
            ColorImage::filled([8, 8], Palette::LIGHT.ink),
            Default::default(),
        );
        for key in [&file, &inline] {
            thumbnails
                .cached
                .push_back((key.clone(), Ok(texture.clone())));
            thumbnails.cache_preview(key.clone(), texture.clone());
        }
        let (outbox, inbox) = mpsc::channel();
        thumbnails.pending_preview = Some((file.clone(), inbox));
        thumbnails.preview = Some(ImagePreview {
            key: file,
            name: "photo".into(),
            state: PreviewState::Ready(texture),
        });

        thumbnails.set_remote_file_access(Some(false));

        assert_eq!(thumbnails.cached.len(), 1);
        assert!(thumbnails.cached[0].0 == inline);
        assert_eq!(thumbnails.cached_previews.len(), 1);
        assert!(thumbnails.cached_previews[0].0 == inline);
        assert!(outbox.send(Err(ImageLoadError::Unavailable)).is_err());
        assert!(matches!(
            thumbnails.preview.unwrap().state,
            PreviewState::Unavailable(ImageLoadError::RemoteFileAccessDenied)
        ));
    }
}
