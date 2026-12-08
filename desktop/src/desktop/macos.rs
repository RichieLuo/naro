use super::notifications::NotificationTarget;
use crate::engine::attachments::{ImageAttachment, MAX_IMAGE_SOURCE_BYTES};
use block2::{DynBlock, RcBlock};
use eframe::egui;
use objc2::{
    MainThreadMarker, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject, AnyProtocol, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSEventModifierFlags, NSEventType, NSMarkedClauseSegmentAttributeName,
    NSModalResponse, NSModalResponseOK, NSOpenPanel, NSPasteboard, NSPasteboardTypePNG,
    NSUnderlineStyleAttributeName,
};
use objc2_foundation::{NSArray, NSAttributedString, NSRange, NSString, NSURL};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex, OnceLock,
        mpsc::{self, Receiver},
    },
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

const UN_AUTH_OPTIONS: usize = (1 << 1) | (1 << 2); // Sound | Alert
const UN_PRESENTATION_OPTIONS: usize = (1 << 1) | (1 << 3) | (1 << 4); // Sound | List | Banner

struct NotificationBridge {
    ctx: egui::Context,
    on_click: mpsc::Sender<NotificationTarget>,
}

static NOTIFICATION_BRIDGE: OnceLock<Mutex<Option<NotificationBridge>>> = OnceLock::new();
static NOTIFICATION_DELEGATE: OnceLock<usize> = OnceLock::new();

/// Opens a non-blocking folder picker attached as a sheet to the active window.
///
/// Using `beginSheetModalForWindow:completionHandler:` avoids running a nested
/// `runModal()` loop inside `eframe`/`winit`'s `RedrawRequested` pass.
pub(super) fn pick_folder(
    ctx: &egui::Context,
    directory: Option<&Path>,
    title: &str,
) -> Option<Receiver<Option<PathBuf>>> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setTitle(Some(&NSString::from_str(title)));
    panel.setMessage(Some(&NSString::from_str(title)));
    panel.setCanChooseFiles(false);
    panel.setCanChooseDirectories(true);
    panel.setCanCreateDirectories(true);
    panel.setAllowsMultipleSelection(false);
    if let Some(dir) = directory.filter(|d| d.is_dir()).and_then(|d| d.to_str()) {
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath_isDirectory(
            &NSString::from_str(dir),
            true,
        )));
    }
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    let panel_for_block = panel.clone();
    let completion = RcBlock::new(move |response: NSModalResponse| {
        let picked = (response == NSModalResponseOK)
            .then(|| {
                panel_for_block
                    .URL()
                    .and_then(|url| url.path())
                    .map(|path| PathBuf::from(path.to_string()))
            })
            .flatten();
        let _ = tx.send(picked);
        ctx.request_repaint();
    });
    let app = NSApplication::sharedApplication(mtm);
    if let Some(window) = app.keyWindow().or_else(|| app.mainWindow()) {
        panel.beginSheetModalForWindow_completionHandler(&window, &completion);
    } else {
        panel.beginWithCompletionHandler(&completion);
    }
    Some(rx)
}

pub(super) fn pick_attachments(directory: &Path, title: &str, add: &str) -> Option<Vec<PathBuf>> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setTitle(Some(&NSString::from_str(title)));
    panel.setPrompt(Some(&NSString::from_str(add)));
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(true);
    panel.setAllowsMultipleSelection(true);
    if let Some(directory) = directory.to_str().filter(|_| directory.is_dir()) {
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath_isDirectory(
            &NSString::from_str(directory),
            true,
        )));
    }
    (panel.runModal() == NSModalResponseOK).then(|| {
        panel
            .URLs()
            .iter()
            .filter_map(|url| url.path().map(|path| PathBuf::from(path.to_string())))
            .collect()
    })
}

pub(super) fn clipboard_png() -> Option<Result<ImageAttachment, String>> {
    autoreleasepool(|_| {
        // arboard's macOS reader only requests TIFF. Screenshots can offer PNG directly.
        let data = NSPasteboard::generalPasteboard().dataForType(unsafe { NSPasteboardTypePNG })?;
        Some(if data.len() > MAX_IMAGE_SOURCE_BYTES {
            Err("图片总大小不能超过 12 MiB。".into())
        } else {
            ImageAttachment::from_bytes(super::input::CLIPBOARD_IMAGE_NAME, &data.to_vec())
                .map_err(|error| error.to_string())
        })
    })
}

// winit 0.30 discards AppKit's insertText calls without marked text. Some input
// methods use such calls for full-width punctuation. Hook only Naro's own view.
pub(super) fn install_ime_workaround(cc: &eframe::CreationContext<'_>) {
    let Ok(handle) = cc.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: eframe provides a live NSView on the AppKit thread.
    let view = unsafe { &*handle.ns_view.cast::<AnyObject>().as_ptr() };
    let superclass = view.class();
    if superclass.name() != c"WinitView" {
        return;
    }
    let Some(mut class) = ClassBuilder::new(c"NaroInputView", superclass) else {
        return;
    };
    // SAFETY: Both methods use the NSTextInputClient signatures. Adding no ivars
    // keeps the subclass layout identical to WinitView's.
    unsafe {
        class.add_method(
            sel!(insertText:replacementRange:),
            insert_text as extern "C-unwind" fn(_, _, _, _),
        );
        class.add_method(
            sel!(validAttributesForMarkedText),
            marked_text_attributes as extern "C-unwind" fn(_, _) -> _,
        );
        AnyObject::set_class(view, class.register());
    }
}

extern "C-unwind" fn marked_text_attributes(_: &AnyObject, _: Sel) -> *mut NSArray<NSString> {
    let attributes = unsafe {
        [
            NSUnderlineStyleAttributeName,
            NSMarkedClauseSegmentAttributeName,
        ]
    };
    Retained::autorelease_return(NSArray::from_slice(&attributes))
}

extern "C-unwind" fn insert_text(
    view: &AnyObject,
    _: Sel,
    value: &AnyObject,
    replacement: NSRange,
) {
    let superclass = AnyClass::get(c"WinitView").expect("NaroInputView base class");
    // SAFETY: The subclass is installed only on WinitView, which implements NSTextInputClient.
    unsafe {
        let marked: Bool = msg_send![view, hasMarkedText];
        if !marked.as_bool()
            && let Some(length) = translated_key_text(value)
        {
            // Give winit a mark and its commit in the same key event. It then delivers
            // the IME's text once and consumes the untranslated keystroke.
            let _: () = msg_send![view, setMarkedText: value, selectedRange: NSRange::new(length, 0), replacementRange: replacement];
        }
        let _: () =
            msg_send![super(view, superclass), insertText: value, replacementRange: replacement];
    }
}

fn translated_key_text(value: &AnyObject) -> Option<usize> {
    let mtm = MainThreadMarker::new()?;
    let event = NSApplication::sharedApplication(mtm).currentEvent()?;
    if event.r#type() != NSEventType::KeyDown
        || event
            .modifierFlags()
            .intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control)
    {
        return None;
    }
    let attributed = value
        .downcast_ref::<NSAttributedString>()
        .map(NSAttributedString::string);
    let text = attributed
        .as_deref()
        .or_else(|| value.downcast_ref::<NSString>())?;
    let raw = event.characters()?;
    if text.length() == 0
        || text.isEqualToString(&raw)
        || text.to_string().chars().any(char::is_control)
    {
        return None;
    }
    Some(text.length())
}

fn has_bundle_identifier() -> bool {
    let Some(bundle_cls) = AnyClass::get(c"NSBundle") else {
        return false;
    };
    // SAFETY: NSBundle.mainBundle and bundleIdentifier are standard Foundation selectors.
    unsafe {
        let bundle: *mut AnyObject = msg_send![bundle_cls, mainBundle];
        if bundle.is_null() {
            return false;
        }
        let identifier: *mut NSString = msg_send![bundle, bundleIdentifier];
        !identifier.is_null()
    }
}

pub(super) fn install_notification_center(
    ctx: egui::Context,
    on_click: mpsc::Sender<NotificationTarget>,
) {
    let bridge = NOTIFICATION_BRIDGE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = bridge.lock() {
        *guard = Some(NotificationBridge { ctx, on_click });
    }
    if !has_bundle_identifier() || MainThreadMarker::new().is_none() {
        return;
    }
    let Some(center_cls) = AnyClass::get(c"UNUserNotificationCenter") else {
        return;
    };
    let delegate_ptr = *NOTIFICATION_DELEGATE.get_or_init(|| {
        let delegate_cls = AnyClass::get(c"NaroNotificationDelegate").unwrap_or_else(|| {
            let superclass = AnyClass::get(c"NSObject").expect("NSObject class");
            let mut builder =
                ClassBuilder::new(c"NaroNotificationDelegate", superclass).expect("delegate class");
            if let Some(protocol) = AnyProtocol::get(c"UNUserNotificationCenterDelegate") {
                builder.add_protocol(protocol);
            }
            // SAFETY: Method signatures match UNUserNotificationCenterDelegate optional methods.
            unsafe {
                builder.add_method(
                    sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:),
                    notification_will_present as extern "C-unwind" fn(_, _, _, _, _),
                );
                builder.add_method(
                    sel!(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:),
                    notification_did_receive as extern "C-unwind" fn(_, _, _, _, _),
                );
            }
            builder.register()
        });
        // SAFETY: Alloc/init an NSObject subclass with no ivars and keep it alive for the app lifetime.
        unsafe {
            let raw: *mut AnyObject = msg_send![delegate_cls, alloc];
            let initialized: *mut AnyObject = msg_send![raw, init];
            initialized as usize
        }
    });
    if delegate_ptr == 0 {
        return;
    }
    // SAFETY: Called on the main thread inside a valid app bundle; delegate stays alive forever.
    unsafe {
        let center: *mut AnyObject = msg_send![center_cls, currentNotificationCenter];
        if !center.is_null() {
            let _: () = msg_send![center, setDelegate: delegate_ptr as *mut AnyObject];
        }
    }
}

extern "C-unwind" fn notification_will_present(
    _: &AnyObject,
    _: Sel,
    _: *mut AnyObject,
    _: *mut AnyObject,
    completion: &DynBlock<dyn Fn(usize)>,
) {
    completion.call((UN_PRESENTATION_OPTIONS,));
}

extern "C-unwind" fn notification_did_receive(
    _: &AnyObject,
    _: Sel,
    _: *mut AnyObject,
    response: *mut AnyObject,
    completion: &DynBlock<dyn Fn()>,
) {
    if let Some(mtm) = MainThreadMarker::new() {
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
    if !response.is_null() {
        // SAFETY: response is a UNNotificationResponse with notification.request.identifier.
        let identifier = unsafe {
            let notification: *mut AnyObject = msg_send![response, notification];
            let request: *mut AnyObject = if notification.is_null() {
                std::ptr::null_mut()
            } else {
                msg_send![notification, request]
            };
            let id: *mut NSString = if request.is_null() {
                std::ptr::null_mut()
            } else {
                msg_send![request, identifier]
            };
            (!id.is_null()).then(|| (*id).to_string())
        };
        if let Some(identifier) = identifier
            && let Some(target) = super::notifications::decode_notification_identifier(&identifier)
            && let Some(bridge) = NOTIFICATION_BRIDGE.get()
            && let Ok(guard) = bridge.lock()
            && let Some(bridge) = guard.as_ref()
        {
            let _ = bridge.on_click.send(target);
            bridge.ctx.request_repaint();
        }
    }
    completion.call(());
}

fn send_osascript_notification(title: String, subtitle: String, body: String) {
    let _ = std::thread::Builder::new()
        .name("naro-notify".into())
        .spawn(move || {
            let script = if subtitle.is_empty() {
                "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv) sound name \"default\"\nend run"
            } else {
                "on run argv\ndisplay notification (item 3 of argv) with title (item 1 of argv) subtitle (item 2 of argv) sound name \"default\"\nend run"
            };
            let mut command = Command::new("osascript");
            command.arg("-e").arg(script).arg("--").arg(&title);
            if !subtitle.is_empty() {
                command.arg(&subtitle);
            }
            command.arg(&body);
            let _ = command.output();
        });
}

pub(super) fn send_notification(identifier: &str, title: &str, subtitle: &str, body: &str) {
    if has_bundle_identifier()
        && let Some(center_cls) = AnyClass::get(c"UNUserNotificationCenter")
    {
        let identifier = identifier.to_owned();
        let title = title.to_owned();
        let subtitle = subtitle.to_owned();
        let body = body.to_owned();
        let completion = RcBlock::new(move |granted: Bool, error: *mut AnyObject| {
            if !granted.as_bool() {
                if !error.is_null() {
                    send_osascript_notification(title.clone(), subtitle.clone(), body.clone());
                }
                return;
            }
            autoreleasepool(|_| {
                let Some(content_cls) = AnyClass::get(c"UNMutableNotificationContent") else {
                    return;
                };
                let Some(sound_cls) = AnyClass::get(c"UNNotificationSound") else {
                    return;
                };
                let Some(request_cls) = AnyClass::get(c"UNNotificationRequest") else {
                    return;
                };
                let Some(center_cls) = AnyClass::get(c"UNUserNotificationCenter") else {
                    return;
                };
                // SAFETY: Standard UserNotifications API calls with valid NSString arguments.
                unsafe {
                    let content_alloc: *mut AnyObject = msg_send![content_cls, alloc];
                    let content: *mut AnyObject = msg_send![content_alloc, init];
                    if content.is_null() {
                        return;
                    }
                    let ns_title = NSString::from_str(&title);
                    let _: () = msg_send![content, setTitle: &*ns_title];
                    if !subtitle.is_empty() {
                        let ns_subtitle = NSString::from_str(&subtitle);
                        let _: () = msg_send![content, setSubtitle: &*ns_subtitle];
                    }
                    let ns_body = NSString::from_str(&body);
                    let _: () = msg_send![content, setBody: &*ns_body];
                    let sound: *mut AnyObject = msg_send![sound_cls, defaultSound];
                    if !sound.is_null() {
                        let _: () = msg_send![content, setSound: sound];
                    }
                    let ns_id = NSString::from_str(&identifier);
                    let trigger: *mut AnyObject = std::ptr::null_mut();
                    let request: *mut AnyObject = msg_send![
                        request_cls,
                        requestWithIdentifier: &*ns_id,
                        content: content,
                        trigger: trigger
                    ];
                    let _: () = msg_send![content, release];
                    if !request.is_null() {
                        let center: *mut AnyObject = msg_send![center_cls, currentNotificationCenter];
                        if !center.is_null() {
                            let fb_title = title.clone();
                            let fb_subtitle = subtitle.clone();
                            let fb_body = body.clone();
                            let add_handler = RcBlock::new(move |add_error: *mut AnyObject| {
                                if !add_error.is_null() {
                                    send_osascript_notification(
                                        fb_title.clone(),
                                        fb_subtitle.clone(),
                                        fb_body.clone(),
                                    );
                                }
                            });
                            let _: () = msg_send![
                                center,
                                addNotificationRequest: request,
                                withCompletionHandler: &*add_handler
                            ];
                        }
                    }
                }
            });
        });
        // SAFETY: Requesting authorization and passing a valid RcBlock completion handler.
        unsafe {
            let center: *mut AnyObject = msg_send![center_cls, currentNotificationCenter];
            if !center.is_null() {
                let _: () = msg_send![
                    center,
                    requestAuthorizationWithOptions: UN_AUTH_OPTIONS,
                    completionHandler: &*completion
                ];
            }
        }
        return;
    }

    // Fallback when running outside a .app bundle (e.g. `cargo run`).
    send_osascript_notification(title.to_owned(), subtitle.to_owned(), body.to_owned());
}
