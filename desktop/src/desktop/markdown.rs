use super::{
    Language,
    remote::RemoteClient,
    style::{SCROLL_SOURCE, Icon, Palette, copy_feedback_active, copy_with_feedback, surface},
    syntax, visualization,
};
use crate::file_citation::{VISUALIZATION_FRAGMENT, is_html_file};
use crate::file_preview::{
    MAX_REPLY_IMAGE_PREVIEWS, local_file, reply_image_file, reply_image_link,
};
use eframe::egui::{self, Align, Label, Layout, Margin, RichText, Stroke, Ui, vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use pulldown_cmark::{Alignment, CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt::Write,
    ops::Range,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::Arc,
};
use url::Url;

/// Render a document and return a clicked local link to the application's file viewer.
pub(super) fn render(
    ui: &mut Ui,
    cache: &mut CommonMarkCache,
    text: &str,
    cwd: &Path,
) -> Option<PathBuf> {
    match render_markdown(ui, cache, text, FileLinks::Local(cwd))? {
        FileLink::Local(path) => Some(path),
        FileLink::Visualization(path) => visualization::open(ui.ctx(), &path)
            .is_none()
            .then_some(path),
        FileLink::Remote(_) => None,
    }
}

pub(super) fn render_remote(
    ui: &mut Ui,
    cache: &mut CommonMarkCache,
    text: &str,
    links: &BTreeMap<String, String>,
    client: Option<&RemoteClient>,
) -> Option<String> {
    match render_markdown(ui, cache, text, FileLinks::Remote(links, client))? {
        FileLink::Local(_) | FileLink::Visualization(_) => None,
        FileLink::Remote(key) => Some(key.to_owned()),
    }
}

#[derive(Clone, Copy)]
enum FileLinks<'a> {
    Local(&'a Path),
    Remote(&'a BTreeMap<String, String>, Option<&'a RemoteClient>),
}

enum FileLink<'a> {
    Local(PathBuf),
    Visualization(PathBuf),
    Remote(&'a str),
}

// Kept in sync with the patched egui_commonmark_backend.
pub(super) const CHAT_LINE_HEIGHT_TAG: &str = "naro chat line height";

fn parser_options() -> Options {
    // Match the viewer's parser options so source ranges retain their meaning.
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST
}

fn web_link(target: &str) -> bool {
    Url::parse(target).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

struct PreparedMarkdown {
    markdown: String,
    marker: String,
    blocks: Vec<(Range<usize>, Block)>,
    link_targets: Vec<String>,
    block_link_targets: Vec<String>,
    preview_targets: Vec<String>,
}

#[derive(Default)]
struct MarkdownComputer;

impl egui::cache::ComputerMut<&str, Arc<PreparedMarkdown>> for MarkdownComputer {
    fn compute(&mut self, text: &str) -> Arc<PreparedMarkdown> {
        Arc::new(prepare_markdown(text))
    }
}

type MarkdownCache = egui::cache::FrameCache<Arc<PreparedMarkdown>, MarkdownComputer>;
const MAX_CACHED_MARKDOWN_BYTES: usize = 256 * 1024;
const TABLE_COLUMN_GAP: f32 = 12.;

fn prepared_markdown(ctx: &egui::Context, text: &str) -> Arc<PreparedMarkdown> {
    // Spinner/scroll/hover repaints must not reparse and copy a long code fence.
    // FrameCache drops unused versions on the next pass, so streaming does not
    // retain every prefix. Arc also avoids cloning the extracted blocks on hits.
    if text.len() > MAX_CACHED_MARKDOWN_BYTES {
        return Arc::new(prepare_markdown(text));
    }
    ctx.memory_mut(|memory| memory.caches.cache::<MarkdownCache>().get(text))
}

fn prepare_markdown(text: &str) -> PreparedMarkdown {
    let text = crate::file_citation::markdown_links(text, parser_options());
    let text = text.as_ref();
    let mut link_targets = Vec::new();
    let mut block_link_targets = Vec::new();
    let mut preview_targets = Vec::new();
    let mut blocks = Vec::new();
    let mut code: Option<(Range<usize>, CodeBlock)> = None;
    let mut table: Option<TableBlock<'_>> = None;
    for (event, range) in Parser::new_ext(text, parser_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { id, dest_url, .. }) => {
                if let Some(table) = &mut table {
                    table.add_reference(id, &dest_url);
                }
                if web_link(&dest_url) {
                    continue;
                }
                if table.is_some() {
                    block_link_targets.push(dest_url.to_string());
                } else if dest_url.ends_with(VISUALIZATION_FRAGMENT)
                    && text[..range.start]
                        .rsplit('\n')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .is_empty()
                    && text[range.end..]
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .is_empty()
                {
                    block_link_targets.push(dest_url.to_string());
                    let source = text[range.clone()].to_owned();
                    blocks.push((
                        range,
                        Block::Visualization {
                            target: dest_url.to_string(),
                            source,
                        },
                    ));
                }
                preview_targets.push(dest_url.to_string());
                link_targets.push(dest_url.into_string());
            }
            Event::Start(Tag::Image { id, dest_url, .. }) => {
                if let Some(table) = &mut table {
                    table.add_reference(id, &dest_url);
                }
                preview_targets.push(dest_url.into_string());
            }
            Event::Start(Tag::CodeBlock(kind)) => code = CodeBlock::start(text, range, kind),
            Event::Text(ref content)
            | Event::Code(ref content)
            | Event::InlineHtml(ref content) => {
                if let Some((_, block)) = &mut code {
                    block.content.push_str(content);
                }
                if let Some(cell) = table.as_mut().and_then(|table| table.cells.last_mut()) {
                    cell.push((content.to_string(), matches!(event, Event::Code(_))));
                }
            }
            Event::End(TagEnd::CodeBlock) => blocks.extend(
                code.take()
                    .map(|(range, block)| (range, Block::Code(block))),
            ),
            Event::Start(Tag::Table(alignments)) => {
                table = Some(TableBlock {
                    alignments,
                    source: String::new(),
                    references: BTreeMap::new(),
                    cells: Vec::new(),
                });
            }
            Event::Start(Tag::TableHead) => {
                if let Some(table) = &mut table {
                    table.add_header(&text[range]);
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(table) = &mut table {
                    table.source.push_str(&text[range]);
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some(table) = &mut table {
                    table.cells.push(Vec::new());
                }
            }
            Event::End(TagEnd::Table) => blocks.extend(
                table
                    .take()
                    .map(|table| (range, Block::Table(table.finish()))),
            ),
            _ => {}
        }
    }
    let (markdown, marker) = if blocks.is_empty() {
        (text.to_owned(), String::new())
    } else {
        with_placeholders(text, &blocks)
    };
    PreparedMarkdown {
        markdown,
        marker,
        blocks,
        link_targets,
        block_link_targets,
        preview_targets,
    }
}

pub(super) fn reply_image_paths(
    ctx: &egui::Context,
    text: &str,
    cwd: &Path,
    generated: &[PathBuf],
) -> Vec<PathBuf> {
    let prepared = prepared_markdown(ctx, text);
    if prepared.preview_targets.is_empty() && generated.is_empty() {
        return Vec::new();
    }
    let workspace = cwd.canonicalize().ok();
    let linked = prepared
        .preview_targets
        .iter()
        .filter_map(|target| reply_image_link(target, cwd, workspace.as_deref()));
    let generated = generated
        .iter()
        .filter_map(|path| reply_image_file(path, workspace.as_deref()));
    let mut paths = Vec::new();
    for (path, _) in linked.chain(generated) {
        if !paths.contains(&path) {
            paths.push(path);
            if paths.len() == MAX_REPLY_IMAGE_PREVIEWS {
                break;
            }
        }
    }
    paths
}

fn render_markdown<'a>(
    ui: &mut Ui,
    cache: &mut CommonMarkCache,
    text: &str,
    links: FileLinks<'a>,
) -> Option<FileLink<'a>> {
    let palette = Palette::of(ui);
    let prepared = prepared_markdown(ui.ctx(), text);
    cache.link_hooks_clear();
    let mut linked_files = Vec::new();
    let mut block_cache = CommonMarkCache::default();
    for target in &prepared.block_link_targets {
        block_cache.add_link_hook(target);
    }
    for target in &prepared.link_targets {
        cache.add_link_hook(target);
        // Resolve against the current workspace/host, never the cached document's
        // original cwd or remote file keys.
        let file = match links {
            FileLinks::Local(cwd) => local_file(target, cwd).map(|path| {
                if target.ends_with(VISUALIZATION_FRAGMENT) && is_html_file(&path) {
                    FileLink::Visualization(path)
                } else {
                    FileLink::Local(path)
                }
            }),
            FileLinks::Remote(keys, _) => keys.get(target).map(|key| FileLink::Remote(key.as_str())),
        };
        if let Some(file) = file {
            linked_files.push((target.as_str(), file));
        }
    }

    let block_link = Rc::new(Cell::new(None));
    ui.scope(|ui| {
        // CommonMark builds a LayoutJob for links. An explicit text color on its
        // sections would override the hyperlink color chosen by egui.
        ui.visuals_mut().override_text_color = None;
        ui.visuals_mut().widgets.noninteractive.fg_stroke.color = palette.ink;
        ui.visuals_mut().code_bg_color = palette.soft;
        ui.style_mut().url_in_tooltip = true;
        let viewer = CommonMarkViewer::new().explicit_image_uri_scheme(true);
        let remote = matches!(links, FileLinks::Remote(..));
        if prepared.blocks.is_empty() {
            show_markdown(ui, cache, &prepared.markdown, viewer, remote);
        } else {
            // Use the viewer's block callback so lists, quotes and reference links
            // still belong to one Markdown document.
            let block_cache = RefCell::new(block_cache);
            let block_link = block_link.clone();
            let targets = linked_files
                .iter()
                .map(|(target, _)| target.to_string())
                .collect::<Vec<_>>();
            let visualization_sources: BTreeMap<_, _> = prepared
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(index, (_, block))| {
                    let Block::Visualization { target, .. } = block else {
                        return None;
                    };
                    let source = match links {
                        FileLinks::Local(cwd) => local_file(target, cwd)
                            .filter(|path| is_html_file(path))
                            .map(visualization::Source::Local),
                        FileLinks::Remote(keys, Some(client)) => {
                            keys.get(target).map(|key| visualization::Source::Remote {
                                client: client.clone(),
                                key: key.clone(),
                            })
                        }
                        FileLinks::Remote(_, None) => None,
                    };
                    source.map(|source| (index, source))
                })
                .collect();
            let document = Arc::clone(&prepared);
            let show_block = move |ui: &mut Ui, html: &str| {
                let slot = html
                    .trim()
                    .strip_prefix(&document.marker)
                    .and_then(|html| html.strip_suffix(" -->"))
                    .and_then(|index| index.parse::<usize>().ok());
                if let Some((index, (_, block))) =
                    slot.and_then(|index| document.blocks.get(index).map(|block| (index, block)))
                {
                    if ui.cursor().left() > ui.max_rect().left() {
                        ui.end_row();
                        ui.set_row_height(0.);
                    }
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .id_salt(("markdown block", index))
                            .layout(Layout::top_down(Align::Min))
                            .ui_stack_info(
                                egui::UiStackInfo::default()
                                    .with_tag_value(CHAT_LINE_HEIGHT_TAG, None::<f32>),
                            ),
                        |ui| {
                            let mut cache = block_cache.borrow_mut();
                            match block {
                                Block::Code(code) => render_code_block(ui, code),
                                Block::Table(table) => table.show(ui, &mut cache, remote),
                                Block::Visualization { source, .. } => {
                                    if visualization_sources
                                        .get(&index)
                                        .is_some_and(|source| visualization::show_inline(ui, source))
                                    {
                                        return;
                                    }
                                    let viewer =
                                        CommonMarkViewer::new().explicit_image_uri_scheme(true);
                                    show_markdown(ui, &mut cache, source, viewer, remote);
                                }
                            }
                            if let Some(index) = targets
                                .iter()
                                .position(|target| cache.get_link_hook(target) == Some(true))
                            {
                                block_link.set(Some(index));
                            }
                        },
                    );
                    ui.end_row();
                    // A wrapped row inherits the height of the previous widget.
                    ui.set_row_height(0.);
                } else {
                    ui.label(html);
                }
            };
            let viewer = viewer.render_html_fn(Some(&show_block));
            show_markdown(ui, cache, &prepared.markdown, viewer, remote);
        }
    });
    super::chat_menu::publish_hovered_file(
        ui.ctx(),
        linked_files.iter().filter_map(|(target, file)| match file {
            FileLink::Local(path) | FileLink::Visualization(path) => {
                Some((target.as_ref(), path.as_path()))
            }
            FileLink::Remote(_) => None,
        }),
    );
    linked_files
        .into_iter()
        .enumerate()
        .find(|(index, (target, _))| {
            block_link.get() == Some(*index) || cache.get_link_hook(target) == Some(true)
        })
        .map(|(_, (_, file))| file)
}

fn show_markdown(
    ui: &mut Ui,
    cache: &mut CommonMarkCache,
    source: &str,
    viewer: CommonMarkViewer<'_>,
    remote: bool,
) {
    let source = if remote {
        let text = image_alt_text(source, cache);
        // Rewriting alt text can change how neighboring Markdown is parsed.
        if let Cow::Owned(text) = &text {
            for event in Parser::new_ext(text, parser_options()) {
                match event {
                    Event::Start(Tag::Image { .. }) => {
                        ui.label(text);
                        return;
                    }
                    Event::Start(Tag::Link { dest_url, .. }) if !web_link(&dest_url) => {
                        cache.add_link_hook(dest_url.as_ref());
                    }
                    _ => {}
                }
            }
        }
        text
    } else {
        Cow::Borrowed(source)
    };
    let wrapped = guard_indented_wrap(&source);
    viewer.show(ui, cache, &wrapped);
}

/// Work around an upstream epaint 0.33 line-breaking bug where `first_row_indentation`
/// is not cleared after wrapping row 0, causing a later row with a long unspaced non-CJK
/// run to shift left by `-first_row_indentation` (negative X) outside the chat column.
/// Encoding break characters as HTML numeric character references splits them into
/// separate `pulldown_cmark` text events while decoding back to the exact original text.
fn guard_indented_wrap(source: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut skip_depth = 0usize;

    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => {
                skip_depth += 1;
            }
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => {
                skip_depth = skip_depth.saturating_sub(1);
            }
            Event::Text(_) if skip_depth == 0 => {
                let raw = &source[range.clone()];
                if let Some(rewritten) = split_unspaced_markdown_text(raw) {
                    if out.is_empty() {
                        out.reserve(source.len() + 64);
                    }
                    out.push_str(&source[cursor..range.start]);
                    out.push_str(&rewritten);
                    cursor = range.end;
                }
            }
            _ => {}
        }
    }

    if cursor == 0 {
        Cow::Borrowed(source)
    } else {
        out.push_str(&source[cursor..]);
        Cow::Owned(out)
    }
}

fn is_epaint_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
        || ('\u{3400}'..='\u{4DBF}').contains(&c)
        || ('\u{2B740}'..='\u{2B81F}').contains(&c)
        || ('\u{3040}'..='\u{30FF}').contains(&c)
}

fn is_cjk_break_punct(c: char) -> bool {
    matches!(
        c,
        '、' | '，' | '。' | '；' | '：' | '！' | '？' | '）' | '】' | '》' | '」' | '』' | '·'
    )
}

fn split_unspaced_markdown_text(raw: &str) -> Option<String> {
    // Fast check: only rewrite if the slice has a run of >= 16 non-whitespace non-CJK chars
    // or CJK punctuation adjacent to non-CJK text.
    let mut needs_rewrite = false;
    let mut run = 0usize;
    for ch in raw.chars() {
        if (ch.is_whitespace() && ch != '\u{A0}') || is_epaint_cjk(ch) {
            run = 0;
        } else {
            run += 1;
            if run >= 16 {
                needs_rewrite = true;
                break;
            }
        }
    }
    if !needs_rewrite {
        return None;
    }

    let mut out = String::with_capacity(raw.len() + 32);
    let mut run = 0usize;
    let mut changed = false;
    let mut prev_backslash = false;
    let mut in_entity = false;

    for ch in raw.chars() {
        if prev_backslash {
            prev_backslash = false;
            out.push(ch);
            run += 1;
            continue;
        }
        if ch == '\\' {
            prev_backslash = true;
            out.push(ch);
            run += 1;
            continue;
        }
        if in_entity {
            out.push(ch);
            if ch == ';' || !ch.is_ascii_alphanumeric() && ch != '#' {
                in_entity = false;
            }
            run += 1;
            continue;
        }
        if ch == '&' {
            in_entity = true;
            out.push(ch);
            run += 1;
            continue;
        }

        if (ch.is_whitespace() && ch != '\u{A0}') || is_epaint_cjk(ch) {
            out.push(ch);
            run = 0;
            continue;
        }

        let should_split = (is_cjk_break_punct(ch) && run >= 1)
            || (run >= 10
                && matches!(
                    ch,
                    '/' | '-' | '_' | '.' | ',' | ';' | ':' | '?' | '=' | '+'
                ))
            || (run >= 18 && ch.is_ascii_alphanumeric());

        if should_split {
            let _ = write!(out, "&#x{:x};", ch as u32);
            run = 0;
            changed = true;
        } else {
            out.push(ch);
            run += 1;
        }
    }

    changed.then_some(out)
}

fn image_alt_text<'a>(source: &'a str, cache: &mut CommonMarkCache) -> Cow<'a, str> {
    let mut text = String::new();
    let mut cursor = 0;
    let mut image_depth = 0;
    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) if !web_link(&dest_url) => {
                cache.add_link_hook(dest_url.as_ref());
            }
            Event::Start(Tag::Image { .. }) => {
                if image_depth == 0 {
                    text.push_str(&source[cursor..range.start]);
                    cursor = range.end;
                }
                image_depth += 1;
            }
            Event::End(TagEnd::Image) => image_depth -= 1,
            Event::Text(alt) | Event::Code(alt) if image_depth != 0 => {
                for character in alt.chars() {
                    if character.is_ascii_punctuation() {
                        text.push('\\');
                    }
                    text.push(character);
                }
            }
            Event::SoftBreak | Event::HardBreak if image_depth != 0 => text.push(' '),
            _ => {}
        }
    }
    if cursor == 0 {
        Cow::Borrowed(source)
    } else {
        text.push_str(&source[cursor..]);
        Cow::Owned(text)
    }
}

enum Block {
    Code(CodeBlock),
    Table(MarkdownTable),
    Visualization { target: String, source: String },
}

type TableCell = Vec<(String, bool)>;

struct TableBlock<'a> {
    alignments: Vec<Alignment>,
    source: String,
    references: BTreeMap<String, CowStr<'a>>,
    cells: Vec<TableCell>,
}

impl<'a> TableBlock<'a> {
    fn add_header(&mut self, header: &str) {
        // Row ranges start after the list or quote prefix. Rebuild the delimiter
        // line so the table can be rendered independently of those containers.
        self.source.push_str(header);
        self.source.push('|');
        for alignment in &self.alignments {
            self.source.push_str(match alignment {
                Alignment::None => " --- |",
                Alignment::Left => " :--- |",
                Alignment::Center => " :---: |",
                Alignment::Right => " ---: |",
            });
        }
        self.source.push('\n');
    }

    fn add_reference(&mut self, id: CowStr<'a>, dest: &CowStr<'a>) {
        if !id.is_empty() {
            self.references
                .entry(id.into_string())
                .or_insert_with(|| dest.clone());
        }
    }

    fn finish(mut self) -> MarkdownTable {
        self.source.push('\n');
        for (label, dest) in self.references {
            let dest = dest
                .replace('&', "&amp;")
                .replace('\\', "\\\\")
                .replace('<', "\\<")
                .replace('>', "\\>")
                .replace('\r', "&#13;")
                .replace('\n', "&#10;");
            let _ = write!(self.source, "\n[{label}]: <{dest}>");
        }
        MarkdownTable {
            columns: self.alignments.len(),
            source: self.source,
            cells: self.cells,
        }
    }
}

struct MarkdownTable {
    columns: usize,
    source: String,
    cells: Vec<TableCell>,
}

impl MarkdownTable {
    fn show(&self, ui: &mut Ui, cache: &mut CommonMarkCache, remote: bool) {
        let layout = (Arc::<[f32]>::from(self.column_widths(ui)), TABLE_COLUMN_GAP);
        let info =
            egui::UiStackInfo::default().with_tag_value(egui::Grid::COLUMN_LAYOUT_TAG, layout);
        ui.scope_builder(egui::UiBuilder::new().ui_stack_info(info), |ui| {
            egui::ScrollArea::horizontal()
                .scroll_source(SCROLL_SOURCE)
                .min_scrolled_width(0.)
                .show(ui, |ui| {
                    let viewer = CommonMarkViewer::new().explicit_image_uri_scheme(true);
                    show_markdown(ui, cache, &self.source, viewer, remote);
                });
        });
    }

    fn column_widths(&self, ui: &Ui) -> Vec<f32> {
        let body = egui::FontSelection::Default.resolve(ui.style());
        let mono = egui::TextStyle::Monospace.resolve(ui.style());
        let mut widths = vec![ui.spacing().interact_size.x; self.columns];
        ui.fonts_mut(|fonts| {
            for (index, cell) in self.cells.iter().enumerate() {
                let width: f32 = cell
                    .iter()
                    .map(|(text, code)| {
                        let font = if *code { &mono } else { &body };
                        fonts
                            .layout_no_wrap(text.clone(), font.clone(), egui::Color32::WHITE)
                            .size()
                            .x
                    })
                    .sum();
                let column = &mut widths[index % self.columns];
                *column = column.max(width.ceil());
            }
        });

        let gap = TABLE_COLUMN_GAP * self.columns.saturating_sub(1) as f32;
        let available =
            ui.available_width() - egui::Frame::group(ui.style()).total_margin().sum().x - gap - 1.;
        let natural: f32 = widths.iter().sum();
        if natural > available {
            // Give short columns their natural width. Long columns share the remaining
            // space and wrap. Keep enough width to read each column in a scrolling table.
            let readable_width = 9. * body.size;
            let minimum: f32 = widths.iter().map(|width| width.min(readable_width)).sum();
            let fraction = (available - minimum).max(0.) / (natural - minimum).max(1.);
            for width in &mut widths {
                let base = width.min(readable_width);
                *width = base + (*width - base) * fraction;
            }
        }
        widths
    }
}

struct CodeBlock {
    info: String,
    content: String,
}

impl CodeBlock {
    fn start(
        text: &str,
        mut range: Range<usize>,
        kind: CodeBlockKind<'_>,
    ) -> Option<(Range<usize>, Self)> {
        let info = match kind {
            CodeBlockKind::Fenced(info) => info.into_string(),
            CodeBlockKind::Indented => {
                let prefix = &text[..range.start];
                let spaces = prefix
                    .bytes()
                    .rev()
                    .take_while(|&byte| byte == b' ')
                    .take(4)
                    .count();
                range.start -= spaces;
                if spaces < 4 {
                    if !text[..range.start].ends_with('\t') {
                        return None;
                    }
                    range.start -= 1;
                }
                String::new()
            }
        };
        Some((
            range,
            Self {
                info,
                content: String::new(),
            },
        ))
    }
}

fn with_placeholders(text: &str, blocks: &[(Range<usize>, Block)]) -> (String, String) {
    let mut marker = "<!-- naro-block:".to_owned();
    while text.contains(&marker) {
        marker.push(':');
    }
    let mut markdown = String::new();
    let mut cursor = 0;
    for (index, (range, _)) in blocks.iter().enumerate() {
        markdown.push_str(&text[cursor..range.start]);
        let _ = write!(markdown, "{marker}{index} -->");
        if text[range.clone()].ends_with('\n') {
            markdown.push('\n');
        }
        cursor = range.end;
    }
    markdown.push_str(&text[cursor..]);
    (markdown, marker)
}

fn code_language(info: &str) -> (&str, &str) {
    let language = info.split_whitespace().next().unwrap_or_default();
    let (syntax, name) = match language.to_ascii_lowercase().as_str() {
        "bash" => ("sh", "Bash"),
        "sh" | "shell" => ("sh", "Shell"),
        "zsh" => ("sh", "Zsh"),
        "fish" => ("sh", "Fish"),
        "ps1" | "powershell" => ("sh", "PowerShell"),
        "rs" | "rust" => ("rs", "Rust"),
        "js" | "mjs" | "cjs" | "javascript" => ("js", "JavaScript"),
        "jsx" => ("jsx", "JSX"),
        "ts" | "mts" | "cts" | "typescript" => ("ts", "TypeScript"),
        "tsx" => ("tsx", "TSX"),
        "py" | "python" => ("py", "Python"),
        "go" | "golang" => ("go", "Go"),
        "c" => ("c", "C"),
        "cpp" | "cc" | "cxx" | "c++" | "hpp" => ("cpp", "C++"),
        "java" => ("java", "Java"),
        "kt" | "kotlin" => ("kt", "Kotlin"),
        "swift" => ("swift", "Swift"),
        "cs" | "csharp" | "c#" => ("cs", "C#"),
        "rb" | "ruby" => ("rb", "Ruby"),
        "php" => ("php", "PHP"),
        "lua" => ("lua", "Lua"),
        "zig" => ("zig", "Zig"),
        "dart" => ("dart", "Dart"),
        "json" | "jsonc" | "json5" => ("json", "JSON"),
        "yaml" | "yml" => ("yml", "YAML"),
        "toml" => ("toml", "TOML"),
        "ini" | "cfg" | "conf" | "env" => ("ini", "INI"),
        "sql" => ("sql", "SQL"),
        "html" | "htm" => ("html", "HTML"),
        "xml" | "svg" => ("xml", "XML"),
        "vue" => ("vue", "Vue"),
        "svelte" => ("svelte", "Svelte"),
        "css" => ("css", "CSS"),
        "scss" | "sass" => ("scss", "SCSS"),
        "less" => ("less", "Less"),
        "md" | "markdown" => ("md", "Markdown"),
        "dockerfile" | "docker" => ("dockerfile", "Dockerfile"),
        "makefile" | "make" => ("makefile", "Makefile"),
        "proto" | "protobuf" => ("proto", "Protobuf"),
        "graphql" | "gql" => ("graphql", "GraphQL"),
        "diff" | "patch" => ("diff", "Diff"),
        "" | "text" | "txt" | "plaintext" => ("", "纯文本"),
        _ => (language, language),
    };
    (syntax, name)
}

fn render_code_block(ui: &mut Ui, block: &CodeBlock) {
    let palette = Palette::of(ui);
    let (syntax, name) = code_language(&block.info);
    let name = Language::in_ui(ui).text(name);
    let content = block.content.strip_suffix('\n').unwrap_or(&block.content);
    let icon = if syntax == "sh" {
        Icon::Terminal
    } else {
        Icon::Code
    };
    surface(palette, palette.paper, Margin::ZERO).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.;

        egui::Frame::new()
            .fill(palette.soft)
            .corner_radius(egui::CornerRadius {
                nw: 11,
                ne: 11,
                ..Default::default()
            })
            .inner_margin(Margin::symmetric(14, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        copy_code_button(ui, content);
                        let title = egui::AtomLayout::new((
                            icon.atom(),
                            RichText::new(name).size(13.).color(palette.ink),
                        ))
                        .align2(egui::Align2::LEFT_CENTER)
                        .gap(8.)
                        .min_size(vec2(ui.available_width().max(0.), 28.))
                        .wrap_mode(egui::TextWrapMode::Truncate)
                        .show(ui);
                        icon.paint_in(ui, &title, palette.accent);
                    });
                });
            });

        let (_, divider) = ui.allocate_space(vec2(ui.available_width(), 1.));
        ui.painter().hline(
            divider.x_range(),
            divider.center().y,
            Stroke::new(1., palette.line),
        );

        egui::Frame::new()
            .inner_margin(Margin::symmetric(15, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::horizontal()
                    .scroll_source(SCROLL_SOURCE)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let job = syntax::highlight_job(
                            ui.ctx(),
                            content,
                            syntax,
                            13.,
                            20.,
                            ui.visuals().dark_mode,
                        );
                        ui.add(Label::new(job).extend().selectable(true));
                    });
            });
    });
}

fn copy_code_button(ui: &mut Ui, content: &str) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let id = ui.make_persistent_id("copy code feedback");
    let copied = copy_feedback_active(ui, id);
    let (icon, text, color) = if copied {
        (Icon::Check, language.text("已复制"), palette.accent)
    } else {
        (Icon::Copy, language.text("复制"), palette.muted)
    };
    let button = icon
        .label(RichText::new(text).size(12.).color(color))
        .frame_when_inactive(false)
        .min_size(vec2(70., 28.))
        .atom_ui(ui);
    icon.paint_in(ui, &button, color);
    if button
        .response
        .on_hover_text(language.text("复制代码"))
        .clicked()
    {
        copy_with_feedback(ui, id, content);
    }
}

pub(super) fn reveal_file(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("/usr/bin/open").arg("-R").arg(path).status();
    #[cfg(target_os = "windows")]
    let _ = Command::new("explorer.exe")
        .arg(format!("/select,{}", path.display()))
        .status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    if let Some(directory) = path.parent() {
        let _ = Command::new("xdg-open").arg(directory).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_reply_previews_linked_and_generated_images() {
        use crate::file_preview::tests::TestDirectory;

        let workspace = TestDirectory::new();
        let linked = workspace.file("preview image.png", b"image");
        let embedded = workspace.file("embedded image.png", b"image");
        let generated = workspace.file("generated.png", b"image");
        workspace.file("prompt.txt", b"prompt");
        let other_workspace = TestDirectory::new();
        let outside = other_workspace.file("outside.png", b"image");
        let text = format!(
            "[查看新版效果图](<{}>) · [生成提示词](prompt.txt)\n\n\
             ![Embedded](embedded%20image.png)\n\n\
             [Missing](missing.png) [Outside](<{}>)",
            linked.display(),
            outside.display(),
        );
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            assert_eq!(
                reply_image_paths(ctx, &text, &workspace.0, &[linked.clone(), generated.clone()]),
                vec![
                    linked.canonicalize().unwrap(),
                    embedded.canonicalize().unwrap(),
                    generated.canonicalize().unwrap(),
                ],
            );
        });
    }

    #[test]
    fn long_streaming_fence_reuses_preparation_until_the_content_changes() {
        let ctx = egui::Context::default();
        let body =
            "这是一个很长的 Markdown 提示词，流式输出时不应在每次重绘重新解析。\n".repeat(120);
        let mut text = format!("Before.\n\n```markdown\n{body}");
        let frame = |text: &str| {
            let mut prepared = None;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                prepared = Some(prepared_markdown(ctx, text));
            });
            prepared.unwrap()
        };
        let initial = frame(&text);
        assert!(Arc::ptr_eq(&initial, &frame(&text)));
        assert_eq!(initial.blocks.len(), 1);
        let Block::Code(code) = &initial.blocks[0].1 else {
            panic!("the unfinished fence must already render as a code panel");
        };
        assert_eq!(code.info, "markdown");
        assert_eq!(code.content, body);
        assert!(!initial.markdown.contains(&body));

        let appended = "追加的流式内容，包含中文与 **Markdown**。\n";
        text.push_str(appended);
        let extended = frame(&text);
        assert!(!Arc::ptr_eq(&initial, &extended));
        assert!(Arc::ptr_eq(&extended, &frame(&text)));
        let Block::Code(code) = &extended.blocks[0].1 else {
            panic!("appending must keep the code panel");
        };
        assert_eq!(code.content, format!("{body}{appended}"));
        assert_eq!(extended.markdown, initial.markdown);
        assert_eq!(extended.marker, initial.marker);

        text.push_str("```\n\nAfter.");
        let closed = frame(&text);
        assert!(!Arc::ptr_eq(&extended, &closed));
        let Block::Code(code) = &closed.blocks[0].1 else {
            panic!("closing must keep the code panel");
        };
        assert_eq!(code.content, format!("{body}{appended}"));
        assert!(closed.markdown.ends_with("After."));
    }

    #[test]
    fn markdown_cache_evicts_old_streaming_prefixes_and_unused_documents() {
        use egui::cache::CacheTrait;

        let ctx = egui::Context::default();
        let mut text = format!("```markdown\n{}", "长代码围栏内的提示词。\n".repeat(120));
        let mut previous = Vec::<std::sync::Weak<PreparedMarkdown>>::new();
        for _ in 0..64 {
            text.push_str("继续输出。\n");
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                let prepared = prepared_markdown(ctx, &text);
                previous.push(Arc::downgrade(&prepared));
            });
            assert_eq!(
                ctx.memory_mut(|memory| memory.caches.cache::<MarkdownCache>().len()),
                1,
                "only the current streaming prefix should remain after a pass"
            );
            assert!(previous.last().unwrap().upgrade().is_some());
            assert!(
                previous[..previous.len() - 1]
                    .iter()
                    .all(|old| old.upgrade().is_none())
            );
        }
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        assert!(previous.iter().all(|old| old.upgrade().is_none()));
    }

    #[test]
    fn oversized_markdown_does_not_retain_an_extra_prepared_copy() {
        use egui::cache::CacheTrait;

        let ctx = egui::Context::default();
        let text = format!("```text\n{}", "x".repeat(MAX_CACHED_MARKDOWN_BYTES));
        let first = prepared_markdown(&ctx, &text);
        let second = prepared_markdown(&ctx, &text);
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(
            ctx.memory_mut(|memory| memory.caches.cache::<MarkdownCache>().len()),
            0
        );
    }

    #[test]
    fn long_streaming_fence_keeps_layout_stable_across_repaints_and_closing() {
        let ctx = egui::Context::default();
        let mut cache = CommonMarkCache::default();
        let body = "a long prompt inside one fenced block, with no change on a spinner repaint.\n"
            .repeat(100);
        let mut text = format!("Before.\n\n```markdown\n{body}");
        let mut frame = |text: &str| {
            let mut scroll = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(740., 360.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        scroll = Some(
                            egui::ScrollArea::vertical()
                                .stick_to_bottom(true)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    render(ui, &mut cache, text, Path::new("/tmp"));
                                }),
                        );
                    });
                },
            );
            let code = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().starts_with("a long prompt") => {
                        Some(Arc::clone(&text.galley))
                    }
                    _ => None,
                })
                .expect("the visible part of the code fence must remain painted");
            (scroll.unwrap(), code)
        };
        frame(&text);
        let (initial, code) = frame(&text);
        assert!(initial.state.offset.y > 0.);
        assert_eq!(code.text(), body.trim_end());
        let (repaint, same_code) = frame(&text);
        assert_eq!(repaint.state.offset, initial.state.offset);
        assert_eq!(repaint.content_size, initial.content_size);
        assert!(Arc::ptr_eq(&code, &same_code));

        text.push_str("An appended line.\n");
        frame(&text);
        let (extended, extended_code) = frame(&text);
        assert_eq!(extended_code.text(), format!("{body}An appended line."));
        assert!(extended.content_size.y > initial.content_size.y);
        assert!(extended.state.offset.y > initial.state.offset.y);
        assert!(extended.content_size.x <= extended.inner_rect.width());

        text.push_str("```\n");
        let (closed, closed_code) = frame(&text);
        assert_eq!(closed.state.offset, extended.state.offset);
        assert_eq!(closed.content_size, extended.content_size);
        assert!(Arc::ptr_eq(&extended_code, &closed_code));
    }

    #[test]
    fn remote_markdown_does_not_load_image_uris_or_open_local_links() {
        use egui::load::{LoadError, SizeHint, TextureLoadResult, TextureLoader};
        use std::sync::{Arc, Mutex};

        #[derive(Default)]
        struct RecordingLoader(Mutex<Vec<String>>);

        impl TextureLoader for RecordingLoader {
            fn id(&self) -> &str {
                "remote markdown test"
            }

            fn load(
                &self,
                _ctx: &egui::Context,
                uri: &str,
                _options: egui::TextureOptions,
                _size: SizeHint,
            ) -> TextureLoadResult {
                self.0.lock().unwrap().push(uri.to_owned());
                Err(LoadError::NotSupported)
            }

            fn forget(&self, _uri: &str) {}
            fn forget_all(&self) {}
            fn byte_size(&self) -> usize {
                0
            }
        }

        let document = "[Local document](file:///tmp/private.md)\n\n\
            [Web page](https://example.com)\n\n\
            ![Alt text A](file:///tmp/private.png)\n\n\
            | Image |\n| --- |\n| ![Alt text B][reference] |\n\n\
            [reference]: https://example.com/remote.png";
        let ctx = egui::Context::default();
        let loads = Arc::new(RecordingLoader::default());
        ctx.add_texture_loader(loads.clone());
        let mut cache = CommonMarkCache::default();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert_eq!(
                    render_remote(ui, &mut cache, document, &BTreeMap::new(), None),
                    None
                );
            });
        });
        assert!(loads.0.lock().unwrap().is_empty());
        assert_eq!(cache.get_link_hook("file:///tmp/private.md"), Some(false));
        assert_eq!(cache.get_link_hook("https://example.com"), None);
        for alt in ["Alt text A", "Alt text B"] {
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains(alt))
            }));
        }

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render(ui, &mut cache, document, Path::new("/tmp"));
            });
        });
        let loads = loads.0.lock().unwrap();
        assert!(loads.iter().any(|uri| uri == "file:///tmp/private.png"));
        assert!(
            loads
                .iter()
                .any(|uri| uri == "https://example.com/remote.png")
        );
    }

    #[test]
    fn remote_file_links_use_host_keys_in_prose_and_tables() {
        let document = "[Mac README](file:///Volumes/Workspace/README.md#L10)\n\n\
            [Unregistered](file:///tmp/local.md)\n\n\
            | File |\n| --- |\n| [Source code][relative] |\n\n\
            [relative]: src/main.rs:42";
        let readme_key = "a".repeat(64);
        let source_key = "b".repeat(64);
        let links = BTreeMap::from([
            (
                "file:///Volumes/Workspace/README.md#L10".to_owned(),
                readme_key.clone(),
            ),
            ("src/main.rs:42".to_owned(), source_key.clone()),
        ]);
        let ctx = egui::Context::default();
        let mut cache = CommonMarkCache::default();
        let mut frame = |events| {
            let mut opened = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(600., 400.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        opened = render_remote(ui, &mut cache, document, &links, None);
                    });
                },
            );
            (output, opened)
        };
        frame(Vec::new());
        let (output, opened) = frame(Vec::new());
        assert!(opened.is_none());
        for (label, expected) in [
            ("Mac README", Some(&readme_key)),
            ("Source code", Some(&source_key)),
            ("Unregistered", None),
        ] {
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("link should be painted");
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let (clicked, opened) = frame(vec![
                egui::Event::PointerMoved(pos),
                button(true),
                button(false),
            ]);
            assert_eq!(opened.as_ref(), expected, "clicked {label}");
            assert!(clicked.platform_output.commands.is_empty());
        }
    }

    #[test]
    fn cached_markdown_resolves_file_links_against_the_current_workspace_and_host_keys() {
        let ctx = egui::Context::default();
        let mut cache = CommonMarkCache::default();
        let document = concat!(
            "[Source](src/main.rs)\n\n| File |\n| --- |\n| [Table source](src/lib.rs) |\n\n```text\ncode\n```\n\n",
            r#":codex-file-citation{path="summary.csv"}"#,
            "\n",
            r#":codex-file-citation{path="details.csv"}"#,
        );
        let frame = |cache: &mut CommonMarkCache, links, events| {
            let mut opened = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(740., 400.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        opened = render_markdown(ui, cache, document, links);
                    });
                },
            );
            (output, opened)
        };
        let roots = [
            std::env::temp_dir().join("first"),
            std::env::temp_dir().join("second"),
        ];
        let hosts = [
            BTreeMap::from([
                ("src/main.rs".to_owned(), "first-source-key".to_owned()),
                ("src/lib.rs".to_owned(), "first-table-key".to_owned()),
                ("summary.csv".to_owned(), "first-summary-key".to_owned()),
                ("details.csv".to_owned(), "first-details-key".to_owned()),
            ]),
            BTreeMap::from([
                ("src/main.rs".to_owned(), "second-source-key".to_owned()),
                ("src/lib.rs".to_owned(), "second-table-key".to_owned()),
                ("summary.csv".to_owned(), "second-summary-key".to_owned()),
                ("details.csv".to_owned(), "second-details-key".to_owned()),
            ]),
        ];
        let mut previous = None;
        for links in roots
            .iter()
            .map(|root| FileLinks::Local(root))
            .chain(hosts.iter().map(|links| FileLinks::Remote(links, None)))
        {
            let (output, opened) = frame(&mut cache, links, Vec::new());
            assert!(opened.is_none());
            let prepared = prepared_markdown(&ctx, document);
            if let Some(previous) = previous.replace(prepared.clone()) {
                assert!(Arc::ptr_eq(&prepared, &previous));
            }
            for (label, target) in [
                ("Source", "src/main.rs"),
                ("Table source", "src/lib.rs"),
                ("summary.csv", "summary.csv"),
                ("details.csv", "details.csv"),
            ] {
                let pos = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(text.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .expect("file link should be painted");
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                let (_, opened) = frame(
                    &mut cache,
                    links,
                    vec![egui::Event::PointerMoved(pos), button(true), button(false)],
                );
                match (links, opened) {
                    (FileLinks::Local(root), Some(FileLink::Local(path))) => {
                        assert_eq!(path, root.join(target));
                    }
                    (FileLinks::Remote(keys, _), Some(FileLink::Remote(key))) => {
                        assert_eq!(key, keys[target]);
                    }
                    _ => panic!("cached links must use the current workspace/host"),
                }
            }
        }
    }

    #[test]
    fn clicking_a_visualization_opens_an_isolated_html_preview() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("Naro preview #1.html");
        std::fs::write(
            &path,
            r#"<canvas></canvas><script>const label = "动效";</script>"#,
        )
        .unwrap();
        let document = format!(
            "\u{e200}visualize\u{e202}{}\u{e201}",
            serde_json::json!({ "path": path })
        );
        let ctx = egui::Context::default();
        let mut cache = CommonMarkCache::default();
        let mut frame = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        assert_eq!(render(ui, &mut cache, &document, workspace.path()), None);
                    });
                },
            )
        };
        frame(Vec::new());
        let idle = frame(Vec::new());
        assert!(idle.platform_output.commands.is_empty());
        let pos = idle
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Naro preview #1.html" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("visualization link should be painted");
        let button = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        let clicked = frame(vec![
            egui::Event::PointerMoved(pos),
            button(true),
            button(false),
        ]);
        let [egui::OutputCommand::OpenUrl(command)] = clicked.platform_output.commands.as_slice()
        else {
            panic!(
                "click should open a browser preview: {:?}",
                clicked.platform_output.commands
            );
        };
        let preview = Url::parse(&command.url).unwrap().to_file_path().unwrap();
        assert_ne!(preview, path);
        let html = std::fs::read_to_string(preview).unwrap();
        assert!(html.contains("<iframe sandbox=\"allow-scripts\""));
        assert!(html.contains("&lt;script&gt;const label = &quot;动效&quot;;&lt;/script&gt;"));
    }

    #[test]
    fn code_panels_preserve_nested_markdown_and_reference_links() {
        let document = r#"Before [example][ref].

> ```bash
> echo hello
> ```
> After the quote's code.

- ```rust
  let value = 1;
  ```

      indented code

[ref]: example.txt
"#;
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        let mut cache = CommonMarkCache::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(740., 580.),
            )),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let cwd = std::env::temp_dir();
                render(ui, &mut cache, document, &cwd);
            });
        });
        let drawn_text: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for expected in [
            "Bash",
            "echo hello",
            "After the quote's code.",
            "Rust",
            "let value = 1;",
            "indented code",
        ] {
            assert!(
                drawn_text.contains(&expected),
                "missing {expected:?} in {drawn_text:?}"
            );
        }
        assert!(
            !drawn_text
                .iter()
                .any(|text| text.contains("<!-- naro-block"))
        );
        assert_eq!(cache.get_link_hook("example.txt"), Some(false));
    }

    #[test]
    fn code_panels_start_on_a_new_row_after_inline_list_text() {
        let document = r#"Plain paragraph:
```python
print(1)
```

1. **Check file**: run in terminal
   ```bash
   cat ~/.gemini/antigravity-cli/settings.json
   ```
   Confirm both keys exist:
   ```json
   "toolPermission": "always-proceed",
   "enableTerminalSandbox": false
   ```

> Quote note
> ```sh
> echo quoted
> ```
"#;
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        let mut cache = CommonMarkCache::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(740., 800.),
            )),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let cwd = std::env::temp_dir();
                render(ui, &mut cache, document, &cwd);
            });
        });
        let text_rect = |needle: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().contains(needle) => {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text containing {needle:?}"))
        };

        let paragraph_text = text_rect("Plain paragraph:");
        let python_header = text_rect("Python");
        let first_text = text_rect("run in terminal");
        let bash_header = text_rect("Bash");
        let second_text = text_rect("Confirm both keys exist:");
        let json_header = text_rect("JSON");
        let quote_text = text_rect("Quote note");
        let shell_header = text_rect("Shell");
        let header_bar_rect = |header: egui::Rect| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == Palette::LIGHT.soft
                            && rect.rect.contains(header.center()) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing code header bar containing {header:?}"))
        };
        let python_bar = header_bar_rect(python_header);
        let bash_bar = header_bar_rect(bash_header);
        let json_bar = header_bar_rect(json_header);
        let shell_bar = header_bar_rect(shell_header);

        assert!(
            python_bar.top() >= paragraph_text.bottom(),
            "Python block ({python_bar:?}) should render below {paragraph_text:?}"
        );
        assert!(
            bash_bar.top() >= first_text.bottom(),
            "Bash block ({bash_bar:?}) should render below {first_text:?}"
        );
        assert!(
            second_text.top() >= bash_bar.bottom(),
            "Follow-up text ({second_text:?}) should render below {bash_bar:?}"
        );
        assert!(
            json_bar.top() >= second_text.bottom(),
            "JSON block ({json_bar:?}) should render below {second_text:?}"
        );
        assert!(
            (bash_bar.left() - second_text.left()).abs() < 2.0,
            "Bash block ({bash_bar:?}) should align with list text column ({second_text:?})"
        );
        assert!(
            (json_bar.left() - second_text.left()).abs() < 2.0,
            "JSON block ({json_bar:?}) should align with list text column ({second_text:?})"
        );
        assert!(
            bash_bar.width() > 600.0 && json_bar.width() > 600.0,
            "Code blocks should span the full list width: {bash_bar:?}, {json_bar:?}"
        );
        assert!(
            shell_bar.top() >= quote_text.bottom(),
            "Quoted code block ({shell_bar:?}) should render below {quote_text:?}"
        );
    }

    #[test]
    fn code_panel_copies_the_multiline_source() {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        let mut cache = CommonMarkCache::default();
        let mut render_frame = |time, events| {
            ctx.run(
                egui::RawInput {
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let document = "```bash\necho first\n  echo second\n```";
                        render(ui, &mut cache, document, &std::env::temp_dir());
                    });
                },
            )
        };
        let rendered = render_frame(0.0, Vec::new());
        let position = rendered
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "复制" => {
                    Some(text.pos + text.galley.size() / 2.)
                }
                _ => None,
            })
            .expect("copy button");
        let button = |pressed| egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let click = || {
            vec![
                egui::Event::PointerMoved(position),
                button(true),
                button(false),
            ]
        };
        let clicked = render_frame(1.0, click());
        assert!(clicked.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text == "echo first\n  echo second")
        }));
        let has_label = |frame: &egui::FullOutput, label: &str| {
            frame.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)
            })
        };
        assert!(has_label(&render_frame(1.05, Vec::new()), "已复制"));
        let idle = render_frame(3.5, Vec::new());
        assert!(has_label(&idle, "已复制"));
        assert!(
            idle.viewport_output[&egui::ViewportId::ROOT]
                .repaint_delay
                .as_secs_f64()
                <= 0.5
        );
        render_frame(3.75, click());
        assert!(has_label(&render_frame(4.0, Vec::new()), "已复制"));
        assert!(has_label(&render_frame(6.74, Vec::new()), "已复制"));
        assert!(has_label(&render_frame(6.75, Vec::new()), "复制"));
    }

    #[test]
    fn reply_links_resolve_files_without_opening_unhandled_schemes() {
        #[cfg(windows)]
        let cwd = Path::new("C:/project");
        #[cfg(not(windows))]
        let cwd = Path::new("/project");
        assert_eq!(
            local_file("src/app.rs:42", cwd),
            Some(cwd.join("src/app.rs"))
        );
        assert_eq!(
            local_file("dist/Naro%20mac.zip", cwd),
            Some(cwd.join("dist/Naro mac.zip"))
        );
        assert_eq!(local_file("https://github.com/example/project", cwd), None);
        assert_eq!(local_file("javascript:alert(1)", cwd), None);
        assert_eq!(local_file("file://another-host/project/main.rs", cwd), None);
        assert_eq!(local_file("//another-host/project/main.rs", cwd), None);
    }

    #[test]
    fn long_unspaced_list_after_inline_links_stays_inside_column() {
        let documents = [
            "- **统一语法分词器**（[src/syntax.rs](file:///tmp/src/syntax.rs)、[src/file_preview.rs](file:///tmp/src/file_preview.rs)）：支持 Rust、TypeScript/TSX、JavaScript/JSX/MJS、Python、Go、C/C++、Java、Kotlin、Swift、C#、Ruby、PHP、Lua、Zig、Dart、Shell/PowerShell、SQL、HTML/XML/Vue/Svelte（含内嵌 `<script>`/`<style>`）、CSS/SCSS/Less、JSON/JSONC、YAML、TOML、INI/ENV、Markdown、Dockerfile、Makefile、Protobuf、GraphQL、Diff 等常见语言。\n",
            "- **参考路径**（[README.md](file:///tmp/README.md)）：说明 very_long_unspaced_identifier_segment_one/segment_two/segment_three/segment_four/segment_five/segment_six/segment_seven。\n",
        ];
        let column_left = 260.0;
        for document in documents {
            for column_width in [560.0, 400.0, 320.0] {
                let ctx = egui::Context::default();
                super::super::style::setup(&ctx);
                ctx.set_theme(egui::Theme::Light);
                let mut cache = CommonMarkCache::default();
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(1200., 800.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.scope_builder(
                                egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                                    egui::pos2(column_left, 20.),
                                    vec2(column_width, 700.),
                                )),
                                |ui| {
                                    render(ui, &mut cache, document, Path::new("/tmp"));
                                },
                            );
                        });
                    },
                );
                let mut combined = String::new();
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        combined.push_str(text.galley.text());
                        for row in &text.galley.rows {
                            for glyph in &row.glyphs {
                                let gx = text.pos.x + row.pos.x + glyph.pos.x;
                                assert!(
                                    gx >= column_left - 2.0,
                                    "glyph {:?} escaped left of column ({gx} < {column_left}) at width {column_width} in {:?}",
                                    glyph.chr,
                                    text.galley.text()
                                );
                                assert!(
                                    gx + glyph.advance_width <= column_left + column_width + 8.0,
                                    "glyph {:?} escaped right of column ({} > {}) at width {column_width} in {:?}",
                                    glyph.chr,
                                    gx + glyph.advance_width,
                                    column_left + column_width,
                                    text.galley.text()
                                );
                            }
                        }
                    }
                }
                if document.contains("TypeScript") {
                    assert!(combined.contains("Rust、TypeScript/TSX、JavaScript/JSX/MJS"));
                    assert!(combined.contains("Shell/PowerShell"));
                } else {
                    assert!(combined.contains("segment_one/segment_two/segment_three"));
                }
            }
        }
    }
}
