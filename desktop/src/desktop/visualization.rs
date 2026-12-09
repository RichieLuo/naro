use crate::{file_preview::read_file, syntax::push_escaped_html};
use eframe::egui::{Context, Id, OpenUrl, Ui};
use std::{collections::VecDeque, io::Write, path::Path, sync::Arc};
use tempfile::TempPath;
use url::Url;

#[cfg(target_os = "windows")]
pub(super) mod inline;

pub(super) const CHAT_TAG: &str = "chat visualization previews";

const FRAME_HEAD: &str = r#"<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' https://cdnjs.cloudflare.com https://esm.sh https://cdn.jsdelivr.net https://unpkg.com https://persistent.oaistatic.com/plugins/visualize/; style-src 'unsafe-inline' https://cdnjs.cloudflare.com https://cdn.jsdelivr.net https://unpkg.com https://fonts.googleapis.com https://fonts.bunny.net; font-src https://fonts.gstatic.com https://fonts.bunny.net; img-src data:; base-uri 'none'; form-action 'none'">
<style>
:root {
  color-scheme: light dark;
  --font-size-base: 1rem;
  --background: Canvas;
  --foreground: CanvasText;
  --muted: ButtonFace;
  --muted-foreground: GrayText;
  --card: Canvas;
  --card-foreground: CanvasText;
  --border: ButtonBorder;
  --accent: Highlight;
  --accent-foreground: HighlightText;
}
body { margin: 0 auto; max-width: 64rem; padding: 1.25rem; background: Canvas; color: CanvasText; font-family: system-ui, sans-serif; }
.text-small { font-size: .875rem; }
button, input, select { font: inherit; }
</style>
"#;

const WHEEL_RELAY: &str = r#"
<script>
addEventListener('message', event => {
  if (event.source !== document.querySelector('iframe')?.contentWindow) return;
  const delta = event.data?.naroScroll;
  if (Number.isFinite(delta)) window.ipc.postMessage(String(delta));
});
</script>
"#;

const FRAME_WHEEL: &str = r#"
<script>
addEventListener('wheel', event => {
  if (!event.isTrusted || event.defaultPrevented || event.ctrlKey || !event.deltaY) return;
  const scrolls = element => event.deltaY < 0
    ? element.scrollTop > 0
    : element.scrollTop + element.clientHeight < element.scrollHeight - 1;
  for (let element = event.target; element instanceof Element; element = element.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(element).overflowY) && scrolls(element)) return;
  }
  if (document.scrollingElement && scrolls(document.scrollingElement)) return;
  const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? innerHeight : 1;
  parent.postMessage({naroScroll: event.deltaY * unit}, '*');
  event.preventDefault();
}, {passive: false});
</script>
"#;

fn preview_page(name: &str, fragment: &str, inline: bool) -> String {
    let mut page = String::from(
        r#"<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
html, body { height: 100%; margin: 0; color-scheme: light dark; background: Canvas; }
iframe { display: block; width: 100%; height: 100%; border: 0; }
</style>
<title>"#,
    );
    push_escaped_html(&mut page, name);
    page.push_str("</title>\n");
    if inline {
        page.push_str(WHEEL_RELAY);
    }
    page.push_str("<iframe sandbox=\"allow-scripts\" title=\"");
    push_escaped_html(&mut page, name);
    page.push_str("\" srcdoc=\"");
    // Keep fragment scripts in an opaque-origin frame, separate from local files and Naro's web UI.
    push_escaped_html(&mut page, FRAME_HEAD);
    if inline {
        push_escaped_html(&mut page, FRAME_WHEEL);
    }
    push_escaped_html(&mut page, fragment);
    page.push_str("\"></iframe>\n");
    page
}

pub(super) fn show_inline(ui: &mut Ui, path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        inline::show(ui, path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (ui, path);
        false
    }
}

pub(super) fn open(ctx: &Context, path: &Path) -> Option<()> {
    let file = read_file(path).ok()?;
    let name = path.file_name()?.to_string_lossy();
    let mut preview = tempfile::Builder::new()
        .prefix("naro-preview-")
        .suffix(".html")
        .tempfile()
        .ok()?;
    preview
        .write_all(preview_page(&name, &file.text, false).as_bytes())
        .ok()?;
    let preview = Arc::new(preview.into_temp_path());
    let url = Url::from_file_path(&**preview).ok()?;
    ctx.data_mut(|data| {
        let recent = data.get_temp_mut_or_default::<VecDeque<Arc<TempPath>>>(Id::new(
            "recent visualization previews",
        ));
        recent.push_back(preview);
        if recent.len() > 8 {
            recent.pop_front();
        }
    });
    ctx.open_url(OpenUrl::new_tab(url));
    Some(())
}
