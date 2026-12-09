use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, fmt::Write};

const DIRECTIVE: &str = ":codex-file-citation{";
const PATH_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Translate Codex's file references into ordinary Markdown links for display.
pub(crate) fn markdown_links(source: &str, options: Options) -> Cow<'_, str> {
    if !source.contains(DIRECTIVE) {
        return Cow::Borrowed(source);
    }

    let mut markdown = String::new();
    let mut cursor = 0;
    let mut literal_depth = 0;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => {
                literal_depth += 1;
            }
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => literal_depth -= 1,
            Event::Text(_) if literal_depth == 0 => {
                for (index, _) in source[range.clone()].match_indices(DIRECTIVE) {
                    let start = range.start + index;
                    if start < cursor || escaped(&source[..start]) {
                        continue;
                    }
                    let body = start + DIRECTIVE.len();
                    let Some((length, path)) = citation_path(&source[body..]) else {
                        continue;
                    };
                    let Some(link) = file_link(&path) else {
                        continue;
                    };
                    markdown.push_str(&source[cursor..start]);
                    markdown.push_str(&link);
                    cursor = body + length;
                }
            }
            _ => {}
        }
    }
    if cursor == 0 {
        Cow::Borrowed(source)
    } else {
        markdown.push_str(&source[cursor..]);
        Cow::Owned(markdown)
    }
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

fn file_link(path: &str) -> Option<String> {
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
    if name.is_empty() || matches!(name, "." | "..") || target.len() > 4096 {
        return None;
    }

    let mut link = String::from("[");
    for ch in name.chars() {
        if matches!(
            ch,
            '&' | '<' | '>' | '[' | ']' | '*' | '_' | '`' | '~' | '|' | '\\'
        ) {
            let _ = write!(link, "&#{};", ch as u32);
        } else {
            link.push(ch);
        }
    }
    let _ = write!(link, "](<{target}>)");
    Some(link)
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
    fn codex_citation_preserves_literals_and_incomplete_markup() {
        let directive = r#":codex-file-citation{path="/tmp/report.csv"}"#;
        for source in [
            format!("`{directive}`"),
            format!("```text\n{directive}\n```"),
            format!("    {directive}"),
            format!("\\{directive}"),
            format!("[{directive}](https://example.test)"),
            directive.trim_end_matches('}').into(),
        ] {
            assert!(
                matches!(markdown_links(&source, Options::empty()), Cow::Borrowed(_)),
                "{source}"
            );
        }
    }
}
