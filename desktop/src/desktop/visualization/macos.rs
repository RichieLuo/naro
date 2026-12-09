use super::{Id, relay_scroll};
use eframe::{Frame, egui::Context};
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use wry::{NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtDarwin, WebViewExtMacOS};

pub(super) fn available() -> bool {
    true
}

pub(super) struct NativePreview {
    browser: WebView,
    clipper: Retained<NSView>,
    dark: Option<bool>,
}

impl NativePreview {
    pub(super) fn new(
        ctx: &Context,
        frame: &Frame,
        id: Id,
        page: &str,
        _shared: Option<&Self>,
        dark: bool,
    ) -> Option<Self> {
        let context = ctx.clone();
        let browser = WebViewBuilder::new()
            .with_visible(false)
            .with_focused(false)
            .with_incognito(true)
            .with_devtools(false)
            .with_allow_link_preview(false)
            .with_navigation_handler(|uri| matches!(uri.as_str(), "about:blank" | "about:srcdoc"))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_ipc_handler(move |message| {
                if message.uri() == "about:blank" {
                    relay_scroll(&context, id, message.body());
                }
            })
            .build_as_child(frame)
            .ok()?;
        let view = browser.webview();
        // Wry added the child to the window on the AppKit thread.
        let parent = unsafe { view.superview() }?;
        let clipper = NSView::initWithFrame(MainThreadMarker::new()?.alloc(), NSRect::ZERO);
        clipper.setWantsLayer(true);
        clipper.layer()?.setMasksToBounds(true);
        parent.addSubview(&clipper);
        clipper.addSubview(&view);
        let mut preview = Self {
            browser,
            clipper,
            dark: None,
        };
        preview.set_theme(dark);
        preview.browser.load_html(page).ok()?;
        Some(preview)
    }

    pub(super) fn place(&mut self, bounds: [i32; 4], clip: [i32; 4], dark: bool) {
        let Some(parent) = (unsafe { self.clipper.superview() }) else {
            return;
        };
        let scale = self.browser.ns_window().backingScaleFactor();
        let [left, top, right, bottom] = bounds.map(|point| f64::from(point) / scale);
        let [clip_left, clip_top, clip_right, clip_bottom] =
            clip.map(|point| f64::from(point) / scale);
        let size = NSSize::new(clip_right - clip_left, clip_bottom - clip_top);
        let parent_bounds = parent.bounds();
        let y = if parent.isFlipped() {
            clip_top
        } else {
            parent_bounds.size.height - clip_bottom
        };
        let visible = NSRect::new(
            NSPoint::new(
                parent_bounds.origin.x + clip_left,
                parent_bounds.origin.y + y,
            ),
            size,
        );
        let content = NSRect::new(
            NSPoint::new(left - clip_left, clip_bottom - bottom),
            NSSize::new(right - left, bottom - top),
        );
        if self.clipper.frame() != visible {
            self.clipper.setFrame(visible);
        }
        let view = self.browser.webview();
        if view.frame() != content {
            view.setFrame(content);
        }
        self.set_theme(dark);
        if view.isHidden() {
            let _ = self.browser.set_visible(true);
        }
    }

    pub(super) fn hide(&mut self) {
        let _ = self.browser.set_visible(false);
    }

    fn set_theme(&mut self, dark: bool) {
        if self.dark != Some(dark) {
            let name = unsafe {
                if dark {
                    NSAppearanceNameDarkAqua
                } else {
                    NSAppearanceNameAqua
                }
            };
            self.clipper
                .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
            self.dark = Some(dark);
        }
    }
}

impl Drop for NativePreview {
    fn drop(&mut self) {
        self.clipper.removeFromSuperview();
    }
}
