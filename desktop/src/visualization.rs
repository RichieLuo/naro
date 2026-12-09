use crate::syntax::push_escaped_html;

pub(crate) const VIEWER_PATH: &str = "/visualization-frame.html";
pub(crate) const CONTENT_POLICY: &str = include_str!("../../web/visualization-csp.txt");

const FRAME_STYLE: &str = r#"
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

pub(crate) fn frame_document(fragment: &str) -> String {
    let mut html = String::from(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"",
    );
    push_escaped_html(&mut html, CONTENT_POLICY.trim());
    html.push_str("\">");
    html.push_str(FRAME_STYLE);
    html.push_str(fragment);
    html
}
