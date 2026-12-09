use super::ApiError;
use crate::engine::{
    attachments::{
        HistoryImage, ImageAttachment, ImageFileVersion, InlineImage, MAX_ENCODED_IMAGE_BYTES,
        UserAttachment,
    },
    work::{ReplyPart, StepKind, Work},
};
use crate::file_citation::{
    VISUALIZATION_FRAGMENT, is_html_file, markdown_links, markdown_links_with,
};
use crate::file_preview::{
    MAX_MARKDOWN_BYTES, MAX_REPLY_IMAGE_PREVIEWS, local_file, read_file, reply_image_file,
    reply_image_link, supported_image,
};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd, html};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime},
};
use url::Url;

const MARKDOWN_OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

fn render_markdown_events(
    text: &str,
    mut map: impl for<'a> FnMut(Event<'a>) -> Option<Event<'a>>,
) -> String {
    let mut events = Vec::new();
    let mut code_block: Option<(String, String)> = None;
    for event in Parser::new_ext(text, MARKDOWN_OPTIONS) {
        if let Some((_, buf)) = &mut code_block {
            match event {
                Event::Text(chunk) => buf.push_str(&chunk),
                Event::End(TagEnd::CodeBlock) => {
                    let (lang, content) = code_block.take().unwrap();
                    if let Some(highlighted) = crate::syntax::highlight_html(&content, &lang) {
                        let mut html_block = String::from("<pre><code");
                        let lang_token = lang.split_whitespace().next().unwrap_or_default();
                        if !lang_token.is_empty()
                            && lang_token.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'+')
                            })
                        {
                            html_block.push_str(" class=\"language-");
                            html_block.push_str(lang_token);
                            html_block.push('"');
                        }
                        html_block.push('>');
                        html_block.push_str(&highlighted);
                        html_block.push_str("</code></pre>\n");
                        events.push(Event::Html(html_block.into()));
                    } else {
                        events.push(Event::Start(Tag::CodeBlock(
                            pulldown_cmark::CodeBlockKind::Fenced(lang.into()),
                        )));
                        events.push(Event::Text(content.into()));
                        events.push(Event::End(TagEnd::CodeBlock));
                    }
                }
                _ => {}
            }
            continue;
        }
        let mapped = match event {
            Event::Start(Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(lang)))
                if crate::syntax::resolve_language(&lang).is_some() =>
            {
                code_block = Some((lang.into_string(), String::new()));
                None
            }
            Event::Html(raw) | Event::InlineHtml(raw) => Some(Event::Text(raw)),
            event => map(event),
        };
        if let Some(event) = mapped {
            events.push(event);
        }
    }
    let mut output = String::new();
    html::push_html(&mut output, events.into_iter());
    output
}

pub(super) fn render_read_only_markdown(text: &str) -> String {
    let text = markdown_links(text, MARKDOWN_OPTIONS);
    render_markdown_events(&text, |event| match event {
        Event::Start(Tag::Link { .. } | Tag::Image { .. })
        | Event::End(TagEnd::Link | TagEnd::Image) => None,
        Event::TaskListMarker(checked) => {
            Some(Event::Text(if checked { "☑ " } else { "☐ " }.into()))
        }
        event => Some(event),
    })
}

const MAX_IMAGE_PREVIEWS: usize = 512;
const MAX_DOCUMENT_PREVIEWS: usize = 2048;

#[derive(Serialize)]
pub(super) struct Rendered {
    html: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    previews: Vec<Preview>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sections: Vec<RenderedSection>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    work_steps: BTreeMap<String, String>,
    // Text links keep their bare keys for older clients. Image links carry their preview URL.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    file_links: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    references: Vec<ReferenceSpan>,
}

#[derive(Serialize)]
struct RenderedSection {
    offset: usize,
    rendered: Rendered,
}

#[derive(Serialize)]
struct ReferenceSpan {
    offset: usize,
    source: String,
    markdown: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    visualization: bool,
}

#[derive(Clone, Serialize)]
struct Preview {
    url: String,
    name: String,
}

#[derive(Serialize)]
pub(super) struct AttachmentPreview {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Serialize)]
pub(super) struct FilePreview {
    name: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    html: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code_html: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    file_links: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub(super) struct VisualizationPreview {
    html: String,
}

#[derive(Clone)]
enum PreviewSource {
    File {
        path: PathBuf,
        root: PathBuf,
    },
    Text {
        path: PathBuf,
        root: PathBuf,
        visualization: bool,
    },
    Inline(InlineImage),
}

impl PreviewSource {
    fn encoded_len(&self) -> usize {
        match self {
            Self::File { .. } | Self::Text { .. } => 0,
            Self::Inline(image) => image.encoded_len(),
        }
    }
}

struct PreviewEntry {
    source: PreviewSource,
    touched: Instant,
}

#[derive(Default)]
struct PreviewCache {
    entries: HashMap<String, PreviewEntry>,
    encoded_bytes: usize,
}

impl PreviewCache {
    fn source(&mut self, key: &str) -> Option<PreviewSource> {
        let entry = self.entries.get_mut(key)?;
        entry.touched = Instant::now();
        Some(entry.source.clone())
    }
}

#[derive(Default)]
pub(super) struct Previews {
    nonce: uuid::Uuid,
    generation: AtomicU64,
    cache: Mutex<PreviewCache>,
    documents: Mutex<PreviewCache>,
}

impl Previews {
    pub fn new() -> Self {
        Self {
            nonce: uuid::Uuid::new_v4(),
            ..Self::default()
        }
    }

    pub(super) fn revision(&self, revision: Option<String>) -> Option<String> {
        revision.map(|revision| {
            let generation = self.generation.load(Ordering::Relaxed);
            format!("{}-{generation}-{revision}", self.nonce.simple())
        })
    }

    pub(super) fn for_workspace(&self, cwd: &Path) -> ReplyRenderer<'_> {
        ReplyRenderer {
            store: self,
            workspace: cwd.canonicalize().ok(),
            cwd: cwd.to_owned(),
        }
    }

    fn register(&self, root: &Path, path: PathBuf) -> Option<Preview> {
        if !supported_image(&path) {
            return None;
        }
        let version = ImageFileVersion::read(&path)?;
        let mut hash = self.path_hash(root, &path);
        let (sign, modified) = match version.modified.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(duration) => (1, duration),
            Err(error) => (0, error.duration()),
        };
        hash.update([0, sign]);
        hash.update(modified.as_nanos().to_be_bytes());
        hash.update(version.size.to_be_bytes());

        let name = path.file_name()?.to_string_lossy().into_owned();
        let url = self.insert(
            format!("{:x}", hash.finalize()),
            PreviewSource::File {
                path,
                root: root.to_owned(),
            },
        );
        Some(Preview { url, name })
    }

    fn path_hash(&self, root: &Path, path: &Path) -> Sha256 {
        let mut hash = Sha256::new();
        hash.update(self.nonce.as_bytes());
        hash.update(root.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(path.as_os_str().as_encoded_bytes());
        hash
    }

    fn insert(&self, key: String, source: PreviewSource) -> String {
        let now = Instant::now();
        let (cache, max_entries, route) = if matches!(&source, PreviewSource::Text { .. }) {
            (&self.documents, MAX_DOCUMENT_PREVIEWS, "/api/file-previews")
        } else {
            (&self.cache, MAX_IMAGE_PREVIEWS, "/api/previews")
        };
        let mut cache = cache.lock().unwrap();
        if let Some(entry) = cache.entries.get_mut(&key) {
            entry.touched = now;
        } else {
            let size = source.encoded_len();
            while cache.entries.len() >= max_entries
                || cache.encoded_bytes + size > 2 * MAX_ENCODED_IMAGE_BYTES
            {
                let Some(oldest) = cache
                    .entries
                    .iter()
                    .filter(|(_, entry)| {
                        cache.entries.len() >= max_entries || entry.source.encoded_len() > 0
                    })
                    .min_by_key(|(_, entry)| entry.touched)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                cache.encoded_bytes -= cache.entries.remove(&oldest).unwrap().source.encoded_len();
                // A subsequent history check can re-register previews for unchanged messages.
                self.generation.fetch_add(1, Ordering::Relaxed);
            }
            cache.encoded_bytes += size;
            cache.entries.insert(
                key.clone(),
                PreviewEntry {
                    source,
                    touched: now,
                },
            );
        }
        format!("{route}/{key}")
    }

    pub(super) fn user_attachment(&self, attachment: &UserAttachment) -> AttachmentPreview {
        let url = attachment.image.as_ref().and_then(|image| match image {
            HistoryImage::Local(path) => {
                // An explicit Codex input may be outside the project, such as a photo sent from a phone.
                if !supported_image(path)
                    || !path.symlink_metadata().is_ok_and(|meta| meta.is_file())
                {
                    return None;
                }
                let path = path.canonicalize().ok()?;
                let parent = path.parent()?.to_owned();
                self.register(&parent, path).map(|preview| preview.url)
            }
            HistoryImage::Inline(image) => {
                let mut hash = Sha256::new();
                hash.update(self.nonce.as_bytes());
                hash.update(image.id());
                Some(self.insert(
                    format!("inline-{:x}", hash.finalize()),
                    PreviewSource::Inline(image.clone()),
                ))
            }
            HistoryImage::Remote(_) => None,
        });
        AttachmentPreview {
            name: attachment.name.clone(),
            url,
        }
    }

    pub(super) fn image(
        &self,
        key: &str,
        allow_files: bool,
    ) -> Result<Option<ImageAttachment>, ApiError> {
        let Some(source) = self.cache.lock().unwrap().source(key) else {
            return Ok(None);
        };
        let image = match source {
            PreviewSource::File { .. } if !allow_files => {
                return Err(ApiError::RemoteFileAccessDisabled);
            }
            PreviewSource::File { path, root } => path
                .canonicalize()
                .ok()
                .filter(|resolved| {
                    *resolved == path
                        && resolved.starts_with(&root)
                        && supported_image(resolved)
                        && ImageFileVersion::read(resolved).is_some()
                })
                .and_then(|resolved| ImageAttachment::preview_file(resolved).ok()),
            PreviewSource::Inline(image) => image.decode().ok(),
            PreviewSource::Text { .. } => None,
        };
        Ok(image)
    }

    fn document(&self, key: &str) -> Option<(PathBuf, PathBuf, bool)> {
        let PreviewSource::Text {
            path,
            root,
            visualization,
        } = self.documents.lock().unwrap().source(key)?
        else {
            return None;
        };
        // A path registered for a reply must still refer to a file in the same workspace.
        if !path.starts_with(&root) || path.canonicalize().ok().as_ref() != Some(&path) {
            return None;
        }
        Some((path, root, visualization))
    }

    pub(super) fn visualization(
        &self,
        key: &str,
    ) -> Option<Result<VisualizationPreview, &'static str>> {
        let (path, _, visualization) = self.document(key)?;
        if !visualization || !is_html_file(&path) {
            return None;
        }
        Some(read_file(&path).map(|file| VisualizationPreview {
            html: crate::visualization::frame_document(&file.text),
        }))
    }

    pub(super) fn file(&self, key: &str) -> Option<Result<FilePreview, &'static str>> {
        let (path, root, _) = self.document(key)?;
        let name = path.file_name()?.to_string_lossy().into_owned();
        let file = read_file(&path).map(|file| {
            let rendered = (file.markdown && file.text.len() <= MAX_MARKDOWN_BYTES).then(|| {
                ReplyRenderer {
                    store: self,
                    workspace: Some(root),
                    cwd: path.parent().unwrap_or(&path).to_owned(),
                }
                .render(file.text.trim_start_matches('\u{feff}'), &[])
            });
            let (html, file_links) = rendered
                .map(|rendered| (Some(rendered.html), rendered.file_links))
                .unwrap_or_default();
            let code_html = crate::syntax::highlight_html(&file.text, &file.syntax);
            FilePreview {
                name,
                text: file.text,
                html,
                code_html,
                file_links,
            }
        });
        Some(file)
    }
}

pub(super) struct ReplyRenderer<'a> {
    store: &'a Previews,
    workspace: Option<PathBuf>,
    cwd: PathBuf,
}

impl ReplyRenderer<'_> {
    pub(super) fn render_reply(&self, text: &str, work: &Work) -> Rendered {
        let mut rendered = self.render_with_references(text, &work.images, true);
        for step in work
            .steps
            .iter()
            .filter(|step| step.kind.is_thinking() || step.kind == StepKind::Note)
            .filter(|step| !step.text.trim().is_empty())
        {
            let mut document = self.render(&step.text, &[]);
            rendered.file_links.append(&mut document.file_links);
            if step.kind.is_thinking() {
                rendered.work_steps.insert(step.id.clone(), document.html);
            }
        }
        if work
            .steps
            .iter()
            .any(|step| step.text_offset.is_some_and(|offset| offset > 0))
            || work
                .agent_activity
                .iter()
                .any(|event| event.text_offset.is_some_and(|offset| offset > 0))
        {
            for part in work.reply_parts(text) {
                if let ReplyPart::Text { offset, text } = part {
                    let mut section = self.render(text, &[]);
                    rendered.file_links.append(&mut section.file_links);
                    rendered.sections.push(RenderedSection {
                        offset,
                        rendered: section,
                    });
                }
            }
        }
        rendered
    }

    pub(super) fn render(&self, text: &str, generated: &[PathBuf]) -> Rendered {
        self.render_with_references(text, generated, false)
    }

    fn render_with_references(
        &self,
        text: &str,
        generated: &[PathBuf],
        reference_spans: bool,
    ) -> Rendered {
        let mut rendered = Rendered {
            html: String::new(),
            previews: Vec::new(),
            sections: Vec::new(),
            work_steps: BTreeMap::new(),
            file_links: BTreeMap::new(),
            references: Vec::new(),
        };
        let mut references = Vec::new();
        let mut byte_offset = 0;
        let mut scalar_offset = 0;
        let markdown = if reference_spans {
            markdown_links_with(text, MARKDOWN_OPTIONS, |range, reference| {
                scalar_offset += text[byte_offset..range.start].chars().count();
                let source = &text[range.clone()];
                let standalone = text[..range.start]
                    .rsplit('\n')
                    .next()
                    .is_some_and(|line| line.trim().is_empty())
                    && text[range.end..]
                        .split('\n')
                        .next()
                        .is_some_and(|line| line.trim().is_empty());
                let visualization =
                    standalone && reference.target.ends_with(VISUALIZATION_FRAGMENT);
                references.push((
                    scalar_offset,
                    source,
                    reference.markdown.clone(),
                    reference.label.clone(),
                    reference.target.clone(),
                    visualization,
                ));
                scalar_offset += source.chars().count();
                byte_offset = range.end;
            })
        } else {
            markdown_links(text, MARKDOWN_OPTIONS)
        };
        let mut links = Vec::new();
        rendered.html = render_markdown_events(&markdown, |event| match event {
            Event::Start(Tag::Link {
                dest_url,
                title,
                id,
                link_type,
            }) => {
                let href = self.link(&dest_url, &mut rendered, true);
                links.push(href.is_some());
                href.map(|href| {
                    Event::Start(Tag::Link {
                        dest_url: href.into(),
                        title,
                        id,
                        link_type,
                    })
                })
            }
            Event::Start(Tag::Image {
                dest_url,
                title,
                id,
                ..
            }) => {
                let href = self
                    .link(&dest_url, &mut rendered, false)
                    .filter(|_| !links.contains(&true));
                links.push(href.is_some());
                href.map(|href| {
                    Event::Start(Tag::Link {
                        dest_url: href.into(),
                        title,
                        id,
                        link_type: LinkType::Inline,
                    })
                })
            }
            Event::End(TagEnd::Link | TagEnd::Image) => links
                .pop()
                .unwrap_or(false)
                .then_some(Event::End(TagEnd::Link)),
            event => Some(event),
        });
        rendered.references = references
            .into_iter()
            .map(|(offset, source, markdown, label, target, visualization)| {
                let url = rendered.file_links.get(&target).map(|key| {
                    if key.starts_with('/') {
                        key.clone()
                    } else {
                        format!("/api/file-previews/{key}")
                    }
                });
                ReferenceSpan {
                    offset,
                    source: source.to_owned(),
                    markdown,
                    label,
                    url,
                    visualization,
                }
            })
            .collect();
        for path in generated {
            if let Some(preview) = self.local_image(path)
                && rendered.previews.len() < MAX_REPLY_IMAGE_PREVIEWS
            {
                add_preview(&mut rendered.previews, preview);
            }
        }
        rendered
    }

    fn link(&self, target: &str, rendered: &mut Rendered, allow_text: bool) -> Option<String> {
        if target.len() > 4096 {
            return None;
        }
        if let Ok(url) = Url::parse(target) {
            if matches!(url.scheme(), "http" | "https")
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
            {
                return Some(url.into());
            }
        }
        if let Some(url) = self.image_link(target, &mut rendered.previews) {
            rendered.file_links.insert(target.to_owned(), url.clone());
            return Some(url);
        }
        if !allow_text {
            return None;
        }
        let path = local_file(target, &self.cwd)?.canonicalize().ok()?;
        let root = self.workspace.as_deref()?;
        if !path.starts_with(root) || supported_image(&path) || !path.is_file() {
            return None;
        }
        let visualization = target.ends_with(VISUALIZATION_FRAGMENT) && is_html_file(&path);
        let mut hash = self.store.path_hash(root, &path);
        if visualization {
            hash.update([0, b'v']);
        }
        let key = format!("{:x}", hash.finalize());
        rendered.file_links.insert(target.to_owned(), key.clone());
        Some(self.store.insert(
            key,
            PreviewSource::Text {
                path,
                root: root.to_owned(),
                visualization,
            },
        ))
    }

    fn image_link(&self, target: &str, previews: &mut Vec<Preview>) -> Option<String> {
        if previews.len() >= MAX_REPLY_IMAGE_PREVIEWS {
            return None;
        }
        let (path, root) = reply_image_link(target, &self.cwd, self.workspace.as_deref())?;
        let preview = self.store.register(&root, path)?;
        let url = preview.url.clone();
        add_preview(previews, preview);
        Some(url)
    }

    fn local_image(&self, path: &Path) -> Option<Preview> {
        let (path, root) = reply_image_file(path, self.workspace.as_deref())?;
        self.store.register(&root, path)
    }
}

fn add_preview(previews: &mut Vec<Preview>, preview: Preview) {
    if !previews.iter().any(|existing| existing.url == preview.url) {
        previews.push(preview);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_file_citations_use_the_existing_workspace_preview() {
        let workspace = tempfile::tempdir().unwrap();
        let report = workspace.path().join("11 月对账 #1.csv");
        std::fs::write(&report, "name,amount\norder,25").unwrap();
        let path = report.to_str().unwrap().replace('\\', "/");
        let citation = format!(
            r#":codex-file-citation{{path="{path}" artifact_kind="workbook" purpose="source"}}"#
        );
        let previews = Previews::new();
        let rendered = previews
            .for_workspace(workspace.path())
            .render(&citation, &[]);
        let key = rendered
            .file_links
            .values()
            .next()
            .expect("a registered file preview");
        assert!(rendered.html.contains(&format!(
            r#"href="/api/file-previews/{key}">11 月对账 #1.csv</a>"#
        )));
        assert_eq!(
            previews.file(key).unwrap().unwrap().text,
            "name,amount\norder,25"
        );
        assert_eq!(
            render_read_only_markdown(&citation),
            "<p>11 月对账 #1.csv</p>\n"
        );
    }

    #[test]
    fn visualization_references_use_scoped_file_preview_links() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("animation.html");
        let fragment = "<canvas></canvas><script>console.log('animation');</script>";
        std::fs::write(&path, fragment).unwrap();
        let marker = format!(
            "\u{e200}visualize\u{e202}{}\u{e201}",
            serde_json::json!({ "path": path }),
        );
        let previews = Previews::new();
        let renderer = previews.for_workspace(workspace.path());
        let prefix = "🧑🏽‍💻 Before\n\n";
        let rendered = renderer.render_reply(
            &format!("{prefix}{marker}\n\nAfter\n\n`{marker}`"),
            &Work::default(),
        );
        let key = rendered.file_links.values().next().unwrap();
        assert!(rendered.html.contains(&format!(
            r#"href="/api/file-previews/{key}">animation.html</a>"#
        )));
        assert_eq!(previews.file(key).unwrap().unwrap().text, fragment);
        let [reference] = rendered.references.as_slice() else {
            panic!("only the standalone marker should be registered");
        };
        assert_eq!(reference.offset, prefix.chars().count());
        assert_eq!(reference.source, marker);
        assert!(reference.visualization);
        assert_eq!(
            reference.url.as_deref(),
            Some(format!("/api/file-previews/{key}").as_str())
        );
        let html = previews.visualization(key).unwrap().unwrap().html;
        assert!(html.contains("Content-Security-Policy"));
        assert!(html.ends_with(fragment));

        let plain = renderer.render("[HTML source](animation.html)", &[]);
        let ordinary_key = plain.file_links.values().next().unwrap();
        assert_ne!(key, ordinary_key);
        assert!(previews.visualization(ordinary_key).is_none());
        let inline = renderer.render_reply(&format!("See {marker}."), &Work::default());
        assert!(!inline.references[0].visualization);

        let outside = tempfile::tempdir().unwrap();
        let rendered = previews.for_workspace(outside.path()).render(&marker, &[]);
        assert!(rendered.file_links.is_empty());
        assert_eq!(rendered.html, "<p>animation.html</p>\n");
    }

    #[test]
    fn task_share_markdown_keeps_formatting_without_actions_or_resource_urls() {
        let html = render_read_only_markdown(concat!(
            "## Result\n\n**Bold** [report](file:///private/report.txt) ",
            "![chart](https://example.invalid/chart.png)\n\n",
            "- [x] Done\n\n<table onclick=\"no\">\n\n",
            "| A | B |\n| - | - |\n| 1 | 2 |\n\n```rust\nlet x = 1;\n```",
        ));
        for expected in [
            "<h2>Result</h2>",
            "<strong>Bold</strong> report chart",
            "☑ Done",
            "<table>",
            "<pre><code",
            "&lt;table",
        ] {
            assert!(html.contains(expected), "Missing {expected}: {html}");
        }
        for forbidden in [
            "href=",
            "src=",
            "<a ",
            "<input",
            "<img",
            "example.invalid",
            "file:///",
        ] {
            assert!(!html.contains(forbidden), "Unexpected {forbidden}: {html}");
        }
    }

    #[test]
    fn repeated_inline_history_has_a_stable_scoped_preview_url() {
        let previews = Previews::new();
        let attachment = |data: &str| UserAttachment {
            name: "image.png".into(),
            image: InlineImage::from_base64("image/png", data, &mut 100).map(HistoryImage::Inline),
        };
        let image = previews.user_attachment(&attachment("encoded-image")).url;
        assert!(image.as_ref().unwrap().starts_with("/api/previews/inline-"));
        assert_eq!(
            image,
            previews.user_attachment(&attachment("encoded-image")).url
        );
        assert_ne!(
            image,
            previews.user_attachment(&attachment("other-image")).url
        );
        assert_ne!(
            image,
            Previews::new()
                .user_attachment(&attachment("encoded-image"))
                .url
        );
    }

    #[test]
    fn edited_files_get_new_preview_urls_when_rendered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.png");
        std::fs::write(&path, b"first").unwrap();
        let previews = Previews::new();
        let url = || previews.register(dir.path(), path.clone()).unwrap().url;
        let first = url();
        assert_eq!(first, url());
        std::fs::write(&path, b"second").unwrap();
        assert_ne!(first, url());
    }

    #[test]
    fn sandbox_links_use_scoped_image_and_document_previews() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let artifact =
            |path: &Path| format!("sandbox:{}", Url::from_file_path(path).unwrap().path());
        let image = workspace.path().join("图 片 #1.png");
        let document = workspace.path().join("report.md");
        let outside_image = outside.path().join("outside.png");
        let outside_document = outside.path().join("outside.md");
        for path in [&image, &document, &outside_image, &outside_document] {
            std::fs::write(path, b"test").unwrap();
        }
        let image_link = artifact(&image);
        let document_link = artifact(&document);
        let previews = Previews::new();
        let renderer = previews.for_workspace(workspace.path());
        let rendered = renderer.render(
            &format!(
                "[Download]({image_link}) ![Screenshot]({image_link}) [Report]({document_link}) \
                 ![Outside image]({}) [Outside document]({}) \
                 [Missing]({}) [Foreign](sandbox://other-host/report.md) [Relative](sandbox:report.md)",
                artifact(&outside_image),
                artifact(&outside_document),
                artifact(&workspace.path().join("missing.png")),
            ),
            &[],
        );
        assert_eq!(rendered.previews.len(), 1);
        let preview = &rendered.previews[0];
        assert_eq!(preview.name, "图 片 #1.png");
        assert_eq!(rendered.html.matches(&preview.url).count(), 2);
        let key = preview.url.strip_prefix("/api/previews/").unwrap();
        assert!(matches!(
            previews.image(key, false),
            Err(ApiError::RemoteFileAccessDisabled)
        ));
        assert_eq!(rendered.file_links.len(), 2);
        assert_eq!(rendered.file_links[&image_link], preview.url);
        let key = &rendered.file_links[&document_link];
        assert!(rendered.html.contains(&format!("/api/file-previews/{key}")));
        assert_eq!(previews.file(key).unwrap().unwrap().text, "test");
        assert_eq!(rendered.html.matches("href=").count(), 3);
        assert!(!rendered.html.contains("sandbox:"));
    }

    #[test]
    fn transcript_revision_tracks_eviction_in_both_preview_registries() {
        let previews = Previews::new();
        let revision = || previews.revision(Some("history".to_owned()));
        let root = PathBuf::from("workspace");
        let sources = [
            (
                MAX_IMAGE_PREVIEWS,
                PreviewSource::File {
                    path: root.join("preview.png"),
                    root: root.clone(),
                },
            ),
            (
                MAX_DOCUMENT_PREVIEWS,
                PreviewSource::Text {
                    path: root.join("details.md"),
                    root,
                    visualization: false,
                },
            ),
        ];
        for (limit, source) in sources {
            let initial = revision();
            for index in 0..limit {
                previews.insert(index.to_string(), source.clone());
            }
            previews.insert("0".to_owned(), source.clone());
            assert_eq!(revision(), initial);

            previews.insert(limit.to_string(), source);
            assert_ne!(revision(), initial);
        }
    }
}
