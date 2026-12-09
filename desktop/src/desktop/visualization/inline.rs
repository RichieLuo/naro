use super::{CHAT_TAG, preview_page};
use crate::file_preview::read_file;
use eframe::{
    Frame,
    egui::{self, Context, Id, LayerId, Rect, Ui},
};
use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    ptr,
};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PERMISSION_STATE_DENY, GetAvailableCoreWebView2BrowserVersionString,
};
use webview2_com::{
    CoTaskMemPWSTR, NavigationStartingEventHandler, PermissionRequestedEventHandler, take_pwstr,
};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn},
};
use wry::{
    NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
    dpi::{PhysicalPosition, PhysicalSize},
};

const PREVIEW_HEIGHT: f32 = 320.;

#[derive(Clone)]
struct Request {
    id: Id,
    path: PathBuf,
    layer: LayerId,
    rect: Rect,
    clip: Rect,
}

#[derive(Clone, Default)]
struct FrameState {
    enabled: bool,
    requests: Vec<Request>,
    failures: HashMap<Id, PathBuf>,
    scroll: HashMap<Id, f32>,
}

fn frame_state<T>(ctx: &Context, update: impl FnOnce(&mut FrameState) -> T) -> T {
    ctx.data_mut(|data| update(data.get_temp_mut_or_default(Id::new("chat visualization frame"))))
}

pub(super) fn show(ui: &mut Ui, path: &Path) -> bool {
    let id = ui.id().with("inline visualization");
    if !ui
        .stack()
        .iter()
        .any(|layer| layer.tags().contains(CHAT_TAG))
        || !frame_state(ui.ctx(), |state| {
            state.enabled && state.failures.get(&id).is_none_or(|failed| failed != path)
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
            path: path.to_owned(),
            layer: ui.layer_id(),
            rect,
            clip: rect.intersect(ui.clip_rect()),
        });
    });
    true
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
    views: HashMap<Id, NativePreview>,
}

impl Previews {
    pub(in crate::desktop) fn new() -> Self {
        let folder = CoTaskMemPWSTR::default();
        let mut version = Default::default();
        let installed = unsafe {
            GetAvailableCoreWebView2BrowserVersionString(*folder.as_ref().as_pcwstr(), &mut version)
        }
        .is_ok();
        drop(CoTaskMemPWSTR::from(version));
        Self {
            enabled: installed,
            views: HashMap::new(),
        }
    }

    pub(in crate::desktop) fn begin_frame(&self, ctx: &Context) {
        frame_state(ctx, |state| {
            state.enabled = self.enabled;
            state.requests.clear();
        });
    }

    pub(in crate::desktop) fn sync(&mut self, ctx: &Context, frame: &Frame, covered: bool) {
        if !self.enabled || ctx.will_discard() {
            return;
        }
        let requests = frame_state(ctx, |state| std::mem::take(&mut state.requests));
        let viewport = ctx.viewport_rect();
        let near_viewport = viewport.expand(viewport.height());
        self.views.retain(|id, view| {
            requests.iter().any(|request| {
                request.id == *id
                    && request.path == view.path
                    && request.rect.intersects(near_viewport)
            })
        });
        let covered = covered
            || egui::Popup::is_any_open(ctx)
            || ctx.memory(|memory| memory.top_modal_layer().is_some());
        let dark = ctx.style().visuals.dark_mode;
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
                if let Some(view) = self.views.get_mut(&request.id) {
                    view.hide();
                }
                continue;
            }
            let scale = ctx.pixels_per_point();
            let bounds = screen_rect(request.rect, scale);
            let clip = screen_rect(clip, scale);
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                if let Some(view) = self.views.get_mut(&request.id) {
                    view.hide();
                }
                continue;
            }
            if !self.views.contains_key(&request.id) {
                let shared = self.views.values().next().map(|view| &view.browser);
                match NativePreview::new(ctx, frame, &request, shared, dark) {
                    Some(view) => {
                        self.views.insert(request.id, view);
                    }
                    None => {
                        frame_state(ctx, |state| state.failures.insert(request.id, request.path));
                        ctx.request_repaint();
                        continue;
                    }
                }
            }
            if let Some(view) = self.views.get_mut(&request.id) {
                view.place(bounds, clip, dark);
            }
        }
    }
}

fn screen_rect(rect: Rect, scale: f32) -> [i32; 4] {
    [rect.left(), rect.top(), rect.right(), rect.bottom()]
        .map(|point| (point * scale).round() as i32)
}

fn theme(dark: bool) -> wry::Theme {
    if dark {
        wry::Theme::Dark
    } else {
        wry::Theme::Light
    }
}

struct NativePreview {
    browser: WebView,
    hwnd: HWND,
    path: PathBuf,
    frame: Option<([i32; 4], [i32; 4])>,
    dark: bool,
    visible: bool,
}

impl NativePreview {
    fn new(
        ctx: &Context,
        frame: &Frame,
        request: &Request,
        shared: Option<&WebView>,
        dark: bool,
    ) -> Option<Self> {
        let file = read_file(&request.path).ok()?;
        let name = request.path.file_name()?.to_string_lossy();
        let page = preview_page(&name, &file.text, true);
        if page.len() > 2 * 1024 * 1024 {
            return None;
        }
        let context = ctx.clone();
        let id = request.id;
        let initial_navigation = Cell::new(true);
        let mut profile =
            wry::WebContext::new(Some(crate::settings::state_dir().ok()?.join("webview")));
        let mut builder = WebViewBuilder::new_with_web_context(&mut profile)
            .with_visible(false)
            .with_focused(false)
            .with_incognito(true)
            .with_devtools(false)
            .with_theme(theme(dark))
            .with_browser_accelerator_keys(false)
            .with_navigation_handler(move |uri| {
                // NavigateToString reports a data URI before committing to about:blank.
                uri == "about:blank"
                    || uri.starts_with("data:text/html") && initial_navigation.replace(false)
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_ipc_handler(move |message| {
                if message.uri() == "about:blank"
                    && let Ok(delta) = message.body().parse::<f32>()
                    && delta.is_finite()
                {
                    frame_state(&context, |state| {
                        *state.scroll.entry(id).or_default() -= delta.clamp(-500., 500.);
                    });
                    context.request_repaint();
                }
            });
        if let Some(shared) = shared {
            builder = builder.with_environment(shared.environment());
        }
        let browser = builder.build_as_child(frame).ok()?;
        let mut hwnd = Default::default();
        // The controller's parent is Wry's child HWND, which we clip to the chat viewport.
        unsafe { browser.controller().ParentWindow(&mut hwnd) }.ok()?;
        Self::isolate(&browser).ok()?;
        browser.load_html(&page).ok()?;
        Some(Self {
            browser,
            hwnd: hwnd.0,
            path: request.path.clone(),
            frame: None,
            dark,
            visible: false,
        })
    }

    fn isolate(browser: &WebView) -> webview2_com::Result<()> {
        let webview = browser.webview();
        let mut token = 0;
        unsafe {
            webview.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        let mut uri = Default::default();
                        args.Uri(&mut uri)?;
                        let uri = take_pwstr(uri);
                        args.SetCancel(!matches!(uri.as_str(), "about:blank" | "about:srcdoc"))?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            webview.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    fn place(&mut self, bounds: [i32; 4], clip: [i32; 4], dark: bool) {
        if self.frame != Some((bounds, clip)) {
            let [left, top, right, bottom] = bounds;
            if self
                .browser
                .set_bounds(wry::Rect {
                    position: PhysicalPosition::new(left, top).into(),
                    size: PhysicalSize::new(right - left, bottom - top).into(),
                })
                .is_err()
            {
                self.hide();
                return;
            }
            // Window regions are relative to the full WebView, so clipped previews keep their layout.
            unsafe {
                let region = if bounds == clip {
                    ptr::null_mut()
                } else {
                    CreateRectRgn(clip[0] - left, clip[1] - top, clip[2] - left, clip[3] - top)
                };
                if SetWindowRgn(self.hwnd, region, 1) == 0 {
                    if !region.is_null() {
                        DeleteObject(region);
                    }
                    self.hide();
                    return;
                }
            }
            self.frame = Some((bounds, clip));
        }
        if self.dark != dark && self.browser.set_theme(theme(dark)).is_ok() {
            self.dark = dark;
        }
        if !self.visible {
            self.visible = self.browser.set_visible(true).is_ok();
        }
    }

    fn hide(&mut self) {
        if self.visible && self.browser.set_visible(false).is_ok() {
            self.visible = false;
        }
    }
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
        assert_eq!(request.path, path);
        assert_eq!(request.rect.height(), PREVIEW_HEIGHT);
        assert!(request.clip.is_positive() && request.clip.bottom() < request.rect.bottom());
        assert!(
            height > PREVIEW_HEIGHT,
            "the message must allocate space for the preview"
        );
        assert!(output.platform_output.commands.is_empty());
    }
}
