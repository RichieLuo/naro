use super::{CHAT_TAG, Source, preview_page};
use crate::{desktop::remote::RemoteClient, file_preview::read_file};
use eframe::{
    Frame,
    egui::{self, Context, Id, LayerId, Rect, Ui},
};
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;
use platform::NativePreview;

const PREVIEW_HEIGHT: f32 = 320.;

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(left), Self::Local(right)) => left == right,
            (
                Self::Remote { client, key },
                Self::Remote {
                    client: other_client,
                    key: other_key,
                },
            ) => key == other_key && client.same_connection(other_client),
            _ => false,
        }
    }
}

#[derive(Clone)]
struct Request {
    id: Id,
    source: Source,
    layer: LayerId,
    rect: Rect,
    clip: Rect,
}

#[derive(Clone, Default)]
struct FrameState {
    enabled: bool,
    remote_access: Option<(RemoteClient, bool)>,
    requests: Vec<Request>,
    failures: HashMap<Id, Source>,
    scroll: HashMap<Id, f32>,
}

fn frame_state<T>(ctx: &Context, update: impl FnOnce(&mut FrameState) -> T) -> T {
    ctx.data_mut(|data| update(data.get_temp_mut_or_default(Id::new("chat visualization frame"))))
}

pub(in crate::desktop) fn show(ui: &mut Ui, source: Source) -> bool {
    let id = ui.id().with("inline visualization");
    if !ui
        .stack()
        .iter()
        .any(|layer| layer.tags().contains(CHAT_TAG))
        || !frame_state(ui.ctx(), |state| {
            let allowed = match (&source, &state.remote_access) {
                (Source::Remote { client, .. }, Some((owner, false))) => {
                    !client.same_connection(owner)
                }
                _ => true,
            };
            state.enabled && allowed && state.failures.get(&id) != Some(&source)
        })
    {
        return false;
    }
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), PREVIEW_HEIGHT),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0., ui.visuals().panel_fill);
    frame_state(ui.ctx(), |state| {
        state.requests.push(Request {
            id,
            source,
            layer: ui.layer_id(),
            rect,
            clip: rect.intersect(ui.clip_rect()),
        });
    });
    true
}

fn relay_scroll(ctx: &Context, id: Id, message: &str) {
    if let Ok(delta) = message.parse::<f32>()
        && delta.is_finite()
    {
        frame_state(ctx, |state| {
            *state.scroll.entry(id).or_default() -= delta.clamp(-500., 500.);
        });
        ctx.request_repaint();
    }
}

pub(in crate::desktop) fn scroll_chat(ui: &Ui) {
    let delta = frame_state(ui.ctx(), |state| {
        std::mem::take(&mut state.scroll)
            .into_iter()
            .filter(|(id, _)| state.requests.iter().any(|request| request.id == *id))
            .map(|(_, delta)| delta)
            .sum::<f32>()
    });
    if delta != 0. {
        ui.scroll_with_delta(egui::vec2(0., delta));
    }
}

pub(in crate::desktop) struct Previews {
    enabled: bool,
    views: HashMap<Id, (Source, NativePreview)>,
    loading: HashMap<Id, (Source, Receiver<Result<String, String>>)>,
}

impl Previews {
    pub(in crate::desktop) fn new() -> Self {
        Self {
            enabled: platform::available(),
            views: HashMap::new(),
            loading: HashMap::new(),
        }
    }

    pub(in crate::desktop) fn begin_frame(&self, ctx: &Context) {
        frame_state(ctx, |state| {
            state.enabled = self.enabled;
            state.requests.clear();
        });
    }

    pub(in crate::desktop) fn set_remote_access(
        &self,
        ctx: &Context,
        client: &RemoteClient,
        access: bool,
    ) {
        frame_state(ctx, |state| {
            if let Some((owner, previous)) = &state.remote_access
                && owner.same_connection(client)
                && *previous == access
            {
                return;
            }
            state.remote_access = Some((client.clone(), access));
            state.failures.retain(|_, source| {
                !matches!(source, Source::Remote { client: owner, .. } if owner.same_connection(client))
            });
        });
    }

    pub(in crate::desktop) fn sync(&mut self, ctx: &Context, frame: &Frame, covered: bool) {
        if !self.enabled || ctx.will_discard() {
            return;
        }
        let requests = frame_state(ctx, |state| std::mem::take(&mut state.requests));
        let viewport = ctx.viewport_rect();
        let near_viewport = viewport.expand(viewport.height());
        let in_range = |id: &Id, source: &Source| {
            requests.iter().any(|request| {
                request.id == *id
                    && request.source == *source
                    && request.rect.intersects(near_viewport)
            })
        };
        self.views.retain(|id, (source, _)| in_range(id, source));
        self.loading.retain(|id, (source, _)| in_range(id, source));
        let covered = covered
            || egui::Popup::is_any_open(ctx)
            || ctx.memory(|memory| memory.top_modal_layer().is_some());
        let dark = ctx.style().visuals.dark_mode;
        let scale = ctx.pixels_per_point();
        for request in requests {
            let clip = request.clip.intersect(viewport);
            let sample = clip.shrink(clip.size().min_elem().clamp(0., 2.) / 4.);
            if covered
                || !clip.is_positive()
                || [sample.center(), sample.left_top(), sample.right_bottom()]
                    .into_iter()
                    .any(|point| {
                        ctx.layer_id_at(point)
                            .is_some_and(|layer| layer != request.layer)
                    })
            {
                if let Some((_, view)) = self.views.get_mut(&request.id) {
                    view.hide();
                }
                continue;
            }
            let bounds = screen_rect(request.rect, scale);
            let clip = screen_rect(clip, scale);
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                if let Some((_, view)) = self.views.get_mut(&request.id) {
                    view.hide();
                }
                continue;
            }
            if !self.views.contains_key(&request.id) {
                let Some(page) = self.page(ctx, &request) else {
                    continue;
                };
                let shared = self.views.values().next().map(|(_, view)| view);
                let view = (page.len() <= 2 * 1024 * 1024)
                    .then(|| NativePreview::new(ctx, frame, request.id, &page, shared, dark))
                    .flatten();
                if let Some(view) = view {
                    self.views.insert(request.id, (request.source, view));
                } else {
                    mark_failed(ctx, &request);
                    continue;
                }
            }
            if let Some((_, view)) = self.views.get_mut(&request.id) {
                view.place(bounds, clip, dark);
            }
        }
    }

    fn page(&mut self, ctx: &Context, request: &Request) -> Option<String> {
        match &request.source {
            Source::Local(path) => match read_file(path) {
                Ok(file) => {
                    let title = path.file_name()?.to_string_lossy();
                    let document = crate::visualization::frame_document(&file.text);
                    Some(preview_page(&title, &document, true))
                }
                Err(_) => {
                    mark_failed(ctx, request);
                    None
                }
            },
            Source::Remote { client, key } => {
                let (_, result) = self.loading.entry(request.id).or_insert_with(|| {
                    let (send, receive) = mpsc::sync_channel(1);
                    let (client, key, ctx) = (client.clone(), key.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let _ = send.send(client.visualization(&key));
                        ctx.request_repaint();
                    });
                    (request.source.clone(), receive)
                });
                match result.try_recv() {
                    Ok(Ok(document)) => {
                        self.loading.remove(&request.id);
                        Some(preview_page("Naro", &document, true))
                    }
                    Err(TryRecvError::Empty) => None,
                    Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                        self.loading.remove(&request.id);
                        mark_failed(ctx, request);
                        None
                    }
                }
            }
        }
    }
}

fn mark_failed(ctx: &Context, request: &Request) {
    frame_state(ctx, |state| {
        state.failures.insert(request.id, request.source.clone());
    });
    ctx.request_repaint();
}

fn screen_rect(rect: Rect, scale: f32) -> [i32; 4] {
    [rect.left(), rect.top(), rect.right(), rect.bottom()]
        .map(|point| (point * scale).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::markdown;

    #[test]
    fn chat_visualization_occupies_its_message_slot_and_respects_the_scroll_clip() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("animation.html");
        let reply = format!(
            "Before the visualization.\n\n\u{e200}visualize\u{e202}{}\u{e201}\n\nAfter the visualization.",
            serde_json::json!({ "path": path })
        );
        let context = Context::default();
        let previews = Previews {
            enabled: true,
            views: HashMap::new(),
            loading: HashMap::new(),
        };
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut height = 0.;
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 260.),
                )),
                ..Default::default()
            },
            |ctx| {
                previews.begin_frame(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    height = egui::ScrollArea::vertical()
                        .show(ui, |ui| {
                            let tag = egui::UiStackInfo::default().with_tag(CHAT_TAG);
                            ui.scope_builder(egui::UiBuilder::new().ui_stack_info(tag), |ui| {
                                assert_eq!(
                                    markdown::render(ui, &mut cache, &reply, workspace.path()),
                                    None
                                );
                            });
                        })
                        .content_size
                        .y;
                });
            },
        );
        let requests = frame_state(&context, |state| std::mem::take(&mut state.requests));
        let [request] = requests.as_slice() else {
            panic!("expected one inline preview")
        };
        assert!(matches!(&request.source, Source::Local(file) if file == &path));
        assert_eq!(request.rect.height(), PREVIEW_HEIGHT);
        assert!(request.clip.is_positive() && request.clip.bottom() < request.rect.bottom());
        assert!(
            height > PREVIEW_HEIGHT,
            "the message must allocate space for the preview"
        );
        assert!(output.platform_output.commands.is_empty());
    }
}
