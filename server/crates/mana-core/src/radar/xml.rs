//! Read only the feed fields used by Radar. No DTDs, custom entities or external resources.
use super::super::home::decoded;
use serde_json::{Value, json};

fn entities(s: &str) -> Option<()> {
    for tail in s.split('&').skip(1) {
        let (name, _) = tail.split_once(';')?;
        if name.len() > 12 {
            return None;
        }
        if !matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") {
            let digits = name.strip_prefix('#')?;
            let code = match digits.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            if !matches!(code, 9 | 10 | 13 | 32..=0xd7ff | 0xe000..=0xfffd | 0x10000..=0x10ffff) {
                return None;
            }
        }
    }
    Some(())
}

fn name<'a>(raw: &mut &'a str) -> Option<&'a str> {
    let end =
        raw.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, ':' | '-' | '_' | '.'))?;
    let key = &raw[..end];
    if end > 100 || !key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    *raw = &raw[end..];
    Some(key)
}

fn attributes<'a>(raw: &mut &'a str) -> Option<(Option<&'a str>, bool)> {
    let mut href = None;
    let mut keys = Vec::new();
    loop {
        let s = raw.trim_start();
        if let Some(tail) = s.strip_prefix("/>") {
            *raw = tail;
            return Some((href, true));
        }
        if let Some(tail) = s.strip_prefix('>') {
            *raw = tail;
            return Some((href, false));
        }
        if s.len() == raw.len() || keys.len() >= 32 {
            return None;
        }
        *raw = s;
        let key = name(raw)?;
        if keys.contains(&key) {
            return None;
        }
        keys.push(key);
        let s = raw.trim_start().strip_prefix('=')?.trim_start();
        let quote = s.chars().next().filter(|&c| matches!(c, '"' | '\''))?;
        let (value, tail) = s[1..].split_once(quote)?;
        if value.len() > 4096 || value.contains('<') {
            return None;
        }
        entities(value)?;
        if key == "href" {
            href = Some(value);
        }
        *raw = tail;
    }
}

fn local(name: &str) -> &str {
    name.strip_prefix("atom:").unwrap_or(name)
}

pub(super) fn feed(raw: &str, atom: bool) -> Option<Vec<Value>> {
    let (root, record, depth) = if atom {
        ("feed", "entry", 2)
    } else {
        ("rss", "item", 3)
    };
    let mut raw = raw.trim_start_matches('\u{feff}').trim_start();
    if let Some(rest) = raw.strip_prefix("<?xml ") {
        let (declaration, tail) = rest.split_once("?>")?;
        if declaration.len() > 256 || declaration.contains(['<', '>']) {
            return None;
        }
        raw = tail;
    }
    let mut stack: Vec<&str> = Vec::new();
    let mut seen_root = false;
    let mut seen_channel = false;
    let mut rows = Vec::new();
    let mut row = None;
    let mut field: Option<(&str, String)> = None;
    let mut tags = 0;
    while !raw.is_empty() {
        if field.as_ref().is_some_and(|(_, buf)| buf.len() > 64 * 1024) {
            return None;
        }
        if let Some(rest) = raw.strip_prefix("<!--") {
            let (comment, tail) = rest.split_once("-->")?;
            if comment.contains("--") {
                return None;
            }
            raw = tail;
            continue;
        }
        let cdata = raw.strip_prefix("<![CDATA[");
        if cdata.is_some() || !raw.starts_with('<') {
            let (s, tail) = if let Some(rest) = cdata {
                rest.split_once("]]>")?
            } else {
                let parts = raw.split_at(raw.find('<').unwrap_or(raw.len()));
                entities(parts.0)?;
                parts
            };
            if stack.is_empty() && (cdata.is_some() || !s.trim().is_empty()) {
                return None;
            }
            if let Some((_, buf)) = &mut field {
                if buf.len() + s.len() > 64 * 1024 {
                    return None;
                }
                if cdata.is_some() {
                    buf.push_str(s);
                } else {
                    buf.extend(decoded(s));
                }
            }
            raw = tail;
            continue;
        }
        raw = raw.strip_prefix('<')?;
        if let Some(rest) = raw.strip_prefix('/') {
            raw = rest;
            if stack.last().copied()? != name(&mut raw)? {
                return None;
            }
            raw = raw.trim_start().strip_prefix('>')?;
        } else {
            // Other declarations (including DOCTYPE / ENTITY) and processing
            // instructions cannot start a tag and are rejected here.
            let tag = name(&mut raw)?;
            let key = local(tag);
            let (href, empty) = attributes(&mut raw)?;
            tags += 1;
            if tags > 16384 || stack.len() >= 32 {
                return None;
            }
            stack.push(tag);
            if stack.len() == 1 {
                if seen_root || key != root {
                    return None;
                }
                seen_root = true;
            } else if !atom && stack.len() == 2 && key == "channel" {
                if seen_channel {
                    return None;
                }
                seen_channel = true;
            } else if key == record {
                if stack.len() != depth || (!atom && stack[1] != "channel") || rows.len() >= 256 {
                    return None;
                }
                row = Some(json!({}));
            } else if row.is_some()
                && stack.len() == depth + 1
                && matches!(
                    key,
                    "id" | "title"
                        | "link"
                        | "updated"
                        | "published"
                        | "summary"
                        | "content"
                        | "pubDate"
                        | "description"
                        | "category"
                )
            {
                let initial = if atom && key == "link" {
                    href.unwrap_or("")
                } else {
                    ""
                };
                field = Some((key, decoded(initial).collect()));
            } else if let Some((_, buf)) = &mut field {
                buf.push_str(if key == "li" { "<li>" } else { " " });
            }
            if !empty {
                continue;
            }
        }
        let tag = stack.pop()?;
        if stack.len() == depth
            && let Some((key, value)) = field.take()
        {
            let row = row.as_mut()?;
            // RSS permits repeated categories. Examples vetoes a Product
            // or Model tag, regardless of the order supplied by the feed.
            if key == "category" && !atom {
                let tag = value.trim();
                if row[key].is_null()
                    || tag == "Examples"
                    || row[key] != "Examples" && matches!(tag, "Product" | "Model")
                {
                    row[key] = tag.into();
                }
            } else if !row[key].is_null() {
                return None;
            } else {
                row[key] = value.trim().into();
            }
        } else if stack.len() > depth
            && let Some((_, buf)) = &mut field
        {
            buf.push_str(if local(tag) == "li" { "</li>" } else { " " });
        } else if stack.len() == depth - 1 && local(tag) == record {
            rows.push(row.take()?);
        }
    }
    (stack.is_empty() && seen_root && (atom || seen_channel)).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_reject_declarations_unknown_entities_and_broken_structures() {
        for invalid in [
            "<!DOCTYPE feed><feed/>",
            "<feed><!ENTITY example 'example'></feed>",
            "<feed><entry><title>&unknown;</title></entry></feed>",
            "<feed><entry></feed>",
            "<feed/><feed/>",
            "<feed><entry><title><![CDATA[",
            "<feed><entry link=unquoted /></feed>",
            "<feed><entry></entry>",
            "<rss><channel/></rss>",
        ] {
            assert!(feed(invalid, true).is_none());
        }
        assert!(
            feed(
                &format!("<feed>{}{}</feed>", "<e>".repeat(32), "</e>".repeat(32)),
                true
            )
            .is_none()
        );
        assert!(feed(&format!("<feed>{}</feed>", "<entry/>".repeat(257)), true).is_none());
        assert!(feed("<rss/>", false).is_none());
        let sample = "<feed><entry><title>A &amp; B<![CDATA[ + C & D]]></title>\
            <link href='https://example.org/'/></entry></feed>";
        let entries = feed(sample, true).unwrap();
        assert_eq!(entries[0]["title"], "A & B + C & D");
        assert_eq!(entries[0]["link"], "https://example.org/");
    }
}
