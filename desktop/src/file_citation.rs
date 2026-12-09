use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, fmt::Write, path::Path};

const DIRECTIVE: &str = ":codex-file-citation{";
const VISUALIZATION: &str = "\u{e200}visualize\u{e202}";
const VISUALIZATION_END: char = '\u{e201}';
pub(crate) const VISUALIZATION_FRAGMENT: &str = "#naro-visualization";
const PATH_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Translate Codex's file and visualization references into Markdown links for display.
pub(crate) fn markdown_links(source: &str, options: Options) -> Cow<'_, str> {
    markdown_links_with(source, options, |_, _| {})
}

pub(crate) struct ReferenceLink {
    pub markdown: String,
    pub target: String,
    pub label: String,
}

pub(crate) fn markdown_links_with(
    source: &str,
    options: Options,
    mut reference: impl FnMut(std::ops::Range<usize>, &ReferenceLink),
) -> Cow<'_, str> {
    if !source.contains(DIRECTIVE) && !source.contains(VISUALIZATION) {
        return Cow::Borrowed(source);
    }

    let mut markdown = String::new();
    let mut cursor = 0;
    let mut literal_depth = 0;
    for (event, mut range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => {
                literal_depth += 1;
                continue;
            }
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => {
                literal_depth -= 1;
                continue;
            }
            Event::Start(Tag::DefinitionListDefinition) => {
                // The source range still includes the leading colon that the definition's text omits.
                let content = source[range.clone()].trim_start_matches([' ', '\t']);
                if !content.starts_with(DIRECTIVE) {
                    continue;
                }
                range.start = range.end - content.len();
                range.end = range.start + DIRECTIVE.len();
            }
            Event::Text(_) if literal_depth == 0 => {}
            _ => continue,
        }
        for (index, _) in source[range.clone()].match_indices([':', '\u{e200}']) {
            let start = range.start + index;
            if start < cursor || escaped(&source[..start]) {
                continue;
            }
            let Some((length, link)) = reference_link(&source[start..]) else {
                continue;
            };
            markdown.push_str(&source[cursor..start]);
            markdown.push_str(&link.markdown);
            cursor = start + length;
            reference(start..cursor, &link);
        }
    }
    if cursor == 0 {
        Cow::Borrowed(source)
    } else {
        markdown.push_str(&source[cursor..]);
        Cow::Owned(markdown)
    }
}

#[derive(serde::Deserialize)]
struct Visualization {
    path: String,
    title: Option<String>,
}

fn reference_link(source: &str) -> Option<(usize, ReferenceLink)> {
    if let Some(body) = source.strip_prefix(DIRECTIVE) {
        let (length, path) = citation_path(body)?;
        return Some((DIRECTIVE.len() + length, file_link(&path, None, "")?));
    }

    let body = source.strip_prefix(VISUALIZATION)?;
    let (json, _) = body.lines().next()?.split_once(VISUALIZATION_END)?;
    let visualization: Visualization = serde_json::from_str(json).ok()?;
    if !is_html_file(Path::new(&visualization.path)) {
        return None;
    }
    let title = visualization
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty() && !title.chars().any(char::is_control));
    let link = file_link(&visualization.path, title, VISUALIZATION_FRAGMENT)?;
    Some((
        VISUALIZATION.len() + json.len() + VISUALIZATION_END.len_utf8(),
        link,
    ))
}

pub(crate) fn is_html_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}

fn escaped(prefix: &str) -> bool {
    prefix.bytes().rev().take_while(|&b| b == b'\\').count() % 2 != 0
}

fn citation_path(body: &str) -> Option<(usize, Cow<'_, str>)> {
    let line = body.lines().next()?;
    let mut remaining = line;
    let mut path = None;
    loop {
        remaining = remaining.trim_start_matches([' ', '\t']);
        if let Some(after) = remaining.strip_prefix('}') {
            return Some((line.len() - after.len(), path?));
        }
        let (key, value) = remaining.split_once('=')?;
        let key = key.trim_end_matches([' ', '\t']);
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        let value = value.trim_start_matches([' ', '\t']);
        let quote = value.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
        let value = &value[1..];
        let end = value
            .match_indices(quote)
            .find(|(index, _)| !escaped(&value[..*index]))?
            .0;
        if key == "path" {
            let raw = &value[..end];
            let escape = format!("\\{quote}");
            path = Some(if raw.contains(&escape) {
                Cow::Owned(raw.replace(&escape, &quote.to_string()))
            } else {
                Cow::Borrowed(raw)
            });
        }
        remaining = &value[end + 1..];
        if !remaining.starts_with([' ', '\t', '}']) {
            return None;
        }
    }
}

fn file_link(path: &str, title: Option<&str>, fragment: &str) -> Option<ReferenceLink> {
    if path.starts_with("//") || path.starts_with('\\') || path.chars().any(char::is_control) {
        return None;
    }
    let windows = matches!(
        path.as_bytes(),
        [b'a'..=b'z' | b'A'..=b'Z', b':', b'/' | b'\\', ..]
    );
    let (name, target) = if windows {
        let tail = path[2..].replace('\\', "/");
        let target = utf8_percent_encode(&tail, PATH_ENCODE_SET);
        (
            path.rsplit(['/', '\\']).next()?,
            format!("file:///{}{target}", &path[..2]),
        )
    } else if let Some(tail) = path
        .strip_prefix("sandbox:/")
        .filter(|tail| !tail.starts_with('/'))
    {
        let target = utf8_percent_encode(tail, PATH_ENCODE_SET);
        (tail.rsplit('/').next()?, format!("sandbox:/{target}"))
    } else {
        // A path attribute is a file path, not an arbitrary URL.
        if url::Url::parse(path).is_ok() {
            return None;
        }
        let prefix = if path.starts_with('/') { "file://" } else { "" };
        let target = utf8_percent_encode(path, PATH_ENCODE_SET);
        (path.rsplit('/').next()?, format!("{prefix}{target}"))
    };
    if name.is_empty() || matches!(name, "." | "..") || target.len() + fragment.len() > 4096 {
        return None;
    }

    let label = title.unwrap_or(name);
    let mut markdown = String::from("[");
    for ch in label.chars() {
        if matches!(
            ch,
            '&' | '<' | '>' | '[' | ']' | '*' | '_' | '`' | '~' | '|' | '\\'
        ) {
            let _ = write!(markdown, "&#{};", ch as u32);
        } else {
            markdown.push(ch);
        }
    }
    let target = format!("{target}{fragment}");
    let _ = write!(markdown, "](<{target}>)");
    Some(ReferenceLink {
        markdown,
        target,
        label: label.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_citation_keeps_the_file_name_and_encodes_the_destination() {
        let source = r#"报表 :codex-file-citation{artifact_kind="workbook" path="H:\Download\11 月_[确认] #1.csv" purpose="source"}。"#;
        let markdown = markdown_links(source, Options::empty());
        let mut parser = Parser::new(&markdown)
            .filter(|event| matches!(event, Event::Start(Tag::Link { .. }) | Event::Text(_)));
        assert_eq!(parser.next().unwrap(), Event::Text("报表 ".into()));
        let Some(Event::Start(Tag::Link { dest_url, .. })) = parser.next() else {
            panic!("missing file link in {markdown}");
        };
        assert_eq!(
            dest_url.as_ref(),
            "file:///H:/Download/11%20%E6%9C%88_%5B%E7%A1%AE%E8%AE%A4%5D%20%231.csv"
        );
        let text: String = parser
            .filter_map(|event| match event {
                Event::Text(text) => Some(text.into_string()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "11 月_[确认] #1.csv。");
    }

    #[test]
    fn consecutive_codex_citations_render_with_definition_lists_enabled() {
        let source = r#":codex-file-citation{path="H:/Download/原始订单.csv" artifact_kind="workbook" purpose="source"}
:codex-file-citation{path="H:/Download/财务对账.csv" artifact_kind="workbook" purpose="source"}
:codex-file-citation{path="H:/Download/调整记录.csv" artifact_kind="workbook" purpose="source"}

退款见 :codex-file-citation{path="H:/Download/售后退款.csv" artifact_kind="workbook" purpose="source"}。

应收余额
: 尚未收款的金额。
"#;
        let options = Options::ENABLE_DEFINITION_LIST;
        let markdown = markdown_links(source, options);
        let mut html = String::new();
        pulldown_cmark::html::push_html(&mut html, Parser::new_ext(&markdown, options));
        for file in [
            "原始订单.csv",
            "财务对账.csv",
            "调整记录.csv",
            "售后退款.csv",
        ] {
            assert!(
                html.contains(&format!(">{file}</a>")),
                "missing {file}: {html}"
            );
        }
        assert_eq!(html.matches("<dl>").count(), 1);
        assert!(html.contains("<dt>应收余额</dt>"));
        assert!(html.contains("<dd>尚未收款的金额。</dd>"));
    }

    #[test]
    fn visualization_reference_links_to_the_html_file_with_its_title() {
        let reference = serde_json::json!({
            "path": r"D:\Naro previews\动效 [1].html",
            "mode": "wide",
            "title": "Naro [回复] 动效",
        });
        let source = format!("{VISUALIZATION}{reference}{VISUALIZATION_END}");
        let markdown = markdown_links(&source, Options::empty());
        let mut html = String::new();
        pulldown_cmark::html::push_html(&mut html, Parser::new(&markdown));
        assert_eq!(
            html,
            concat!(
                "<p><a href=\"file:///D:/Naro%20previews/%E5%8A%A8%E6%95%88%20%5B1%5D.html#naro-visualization\">",
                "Naro [回复] 动效</a></p>\n",
            )
        );
    }

    #[test]
    fn file_references_preserve_literals_and_incomplete_markup() {
        let directive = r#":codex-file-citation{path="/tmp/report.csv"}"#;
        let visualization = format!(
            "{VISUALIZATION}{}{VISUALIZATION_END}",
            r#"{"path":"/tmp/preview.html"}"#
        );
        for source in [
            format!("`{directive}`"),
            format!("```text\n{directive}\n```"),
            format!("    {directive}"),
            format!("Term\n: ```text\n  {directive}\n  ```"),
            format!("\\{directive}"),
            format!("[{directive}](https://example.test)"),
            directive.trim_end_matches('}').into(),
            format!("`{visualization}`"),
            format!("```text\n{visualization}\n```"),
            visualization.trim_end_matches(VISUALIZATION_END).into(),
            visualization.replace("preview.html", "preview.exe"),
            visualization.replace("/tmp/preview.html", "https://example.test/preview.html"),
        ] {
            assert!(
                matches!(
                    markdown_links(&source, Options::ENABLE_DEFINITION_LIST),
                    Cow::Borrowed(_)
                ),
                "{source}"
            );
        }
    }
}
