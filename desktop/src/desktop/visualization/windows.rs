use super::{Id, relay_scroll};
use eframe::{Frame, egui::Context};
use std::{cell::Cell, ptr};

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

pub(super) fn available() -> bool {
    let folder = CoTaskMemPWSTR::default();
    let mut version = Default::default();
    let installed = unsafe {
        GetAvailableCoreWebView2BrowserVersionString(*folder.as_ref().as_pcwstr(), &mut version)
    }
    .is_ok();
    drop(CoTaskMemPWSTR::from(version));
    installed
}

fn theme(dark: bool) -> wry::Theme {
    if dark {
        wry::Theme::Dark
    } else {
        wry::Theme::Light
    }
}

pub(super) struct NativePreview {
    browser: WebView,
    hwnd: HWND,
    frame: Option<([i32; 4], [i32; 4])>,
    dark: bool,
    visible: bool,
}

impl NativePreview {
    pub(super) fn new(
        ctx: &Context,
        frame: &Frame,
        id: Id,
        page: &str,
        shared: Option<&Self>,
        dark: bool,
    ) -> Option<Self> {
        let context = ctx.clone();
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
                matches!(uri.as_str(), "about:blank" | "about:srcdoc")
                    || uri.starts_with("data:text/html") && initial_navigation.replace(false)
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_ipc_handler(move |message| {
                if message.uri() == "about:blank" {
                    relay_scroll(&context, id, message.body());
                }
            });
        if let Some(shared) = shared {
            builder = builder.with_environment(shared.browser.environment());
        }
        let browser = builder.build_as_child(frame).ok()?;
        let mut hwnd = Default::default();
        // The controller's parent is Wry's child HWND, which we clip to the chat viewport.
        unsafe { browser.controller().ParentWindow(&mut hwnd) }.ok()?;
        Self::isolate(&browser).ok()?;
        browser.load_html(page).ok()?;
        Some(Self {
            browser,
            hwnd: hwnd.0,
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

    pub(super) fn place(&mut self, bounds: [i32; 4], clip: [i32; 4], dark: bool) {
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

    pub(super) fn hide(&mut self) {
        if self.visible && self.browser.set_visible(false).is_ok() {
            self.visible = false;
        }
    }
}
