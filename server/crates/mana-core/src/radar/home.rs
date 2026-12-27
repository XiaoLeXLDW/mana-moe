//! Extract semantic news and ledger markers without rendering HTML or fetching linked content.
use super::{HOME, Text, classify_radar_importance};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::HashMap;

fn beijing_time(s: &str) -> String {
    let date = DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| {
            t.with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
                .naive_local()
        })
        .or_else(|| s.replace(' ', "T").parse::<NaiveDateTime>().ok())
        .or_else(|| s.parse::<NaiveDate>().ok()?.and_hms_opt(0, 0, 0));
    date.map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn safe_url(s: &str) -> Option<String> {
    let mut url = Url::parse(HOME).ok()?.join(s).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

fn entity(s: &str) -> Option<char> {
    Some(match s {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "bull" => '•',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        _ => {
            let code = s.strip_prefix('#')?;
            let number = match code.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => code.parse().ok()?,
            };
            char::from_u32(number).unwrap_or('�')
        }
    })
}

fn decoded(mut s: &str) -> impl Iterator<Item = char> + '_ {
    std::iter::from_fn(move || {
        let c = s.chars().next()?;
        s = &s[c.len_utf8()..];
        if c == '&'
            && let Some(end) = s.bytes().take(16).position(|b| b == b';')
            && let Some(decoded) = entity(&s[..end])
        {
            s = &s[end + 1..];
            return Some(decoded);
        }
        Some(c)
    })
}

fn attributes(mut rest: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let len = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if len == 0 {
            break;
        }
        let key = rest[..len].to_ascii_lowercase();
        rest = rest[len..].trim_start();
        let mut value = "";
        if let Some(tail) = rest.strip_prefix('=') {
            rest = tail.trim_start();
            if let Some(quote @ ('\'' | '"')) = rest.chars().next() {
                (value, rest) = rest[1..].split_once(quote).unwrap_or((&rest[1..], ""));
            } else {
                (value, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            }
        }
        if matches!(
            key.as_str(),
            "id" | "class" | "datetime" | "href" | "data-news-entry" | "data-ledger-event"
        ) {
            attrs.insert(key, decoded(value).collect());
        }
    }
    attrs
}

struct Record {
    depth: usize,
    kind: &'static str,
    item: Value,
    capture: Option<(&'static str, usize, Text)>,
}

impl Record {
    fn start(&mut self, tag: &str, attrs: &HashMap<String, String>, stack: &[(String, bool)]) {
        let class = |key| {
            attrs
                .get("class")
                .is_some_and(|s| s.split_whitespace().any(|c| c == key))
        };
        let news = self.kind == "news";
        if tag == "time"
            && let Some(dt) = attrs.get("datetime").filter(|s| !s.is_empty())
        {
            if !news {
                self.item["date"] = Value::String(dt.chars().take(10).collect());
            } else if class("news-time") {
                self.item["published_at"] = beijing_time(dt).into();
            }
        }
        if tag == "a"
            && (!news || class("news-source"))
            && let Some(url) = attrs
                .get("href")
                .filter(|s| !s.is_empty())
                .and_then(|s| safe_url(s))
        {
            self.item["url"] = url.into();
        }
        if self.capture.is_none() {
            let field = if news && class("news-title") || !news && class("qr-ledger-title") {
                "title"
            } else if news && class("news-summary") {
                "summary"
            } else if !news
                && tag == "p"
                && !class("qr-ledger-links")
                && stack.iter().any(|(_, body)| *body)
            {
                "detail"
            } else {
                return;
            };
            self.capture = Some((field, stack.len(), Text::new(1000)));
        }
    }
}

#[derive(Default)]
struct Parser {
    stack: Vec<(String, bool)>,
    record: Option<Record>,
    recognized: bool,
    section_depth: Option<usize>,
    has_content: bool,
    news: Vec<Value>,
    ledger: Vec<Value>,
}

impl Parser {
    fn start(&mut self, tag: &str, attrs: HashMap<String, String>) {
        // An opening li implicitly closes its preceding sibling, but never
        // an outer li in a nested list.
        if tag == "li"
            && self
                .stack
                .iter()
                .rev()
                .find(|(name, _)| matches!(name.as_str(), "li" | "ul" | "ol" | "menu"))
                .is_some_and(|(name, _)| name == "li")
        {
            self.end("li");
        }
        if self.section_depth.is_some() && !matches!(tag, "ul" | "ol") {
            self.has_content = true;
        }
        let body = attrs
            .get("class")
            .is_some_and(|s| s.split_whitespace().any(|c| c == "qr-ledger-body"));
        self.stack.push((tag.to_owned(), body));
        if matches!(
            attrs.get("id").map(String::as_str),
            Some("codex-reviewed-news" | "reset-ledger")
        ) {
            self.recognized = true;
            self.section_depth = Some(self.stack.len());
        }
        if tag == "li" && self.record.is_none() {
            let (kind, item) = if attrs.contains_key("data-news-entry") {
                (
                    "news",
                    json!({"title":"","published_at":"","summary":"","url":""}),
                )
            } else if attrs.contains_key("data-ledger-event") {
                (
                    "reset_ledger",
                    json!({"title":"","date":"","detail":"","url":""}),
                )
            } else {
                return;
            };
            self.recognized = true;
            self.has_content = true;
            self.record = Some(Record {
                depth: self.stack.len(),
                kind,
                item,
                capture: None,
            });
        }
        if let Some(record) = &mut self.record {
            record.start(tag, &attrs, &self.stack);
        }
    }

    fn end(&mut self, tag: &str) {
        let Some(index) = self.stack.iter().rposition(|(name, _)| name == tag) else {
            return;
        };
        self.stack.truncate(index);
        if self.section_depth.is_some_and(|depth| depth > index) {
            self.section_depth = None;
        }
        let Some(record) = &mut self.record else {
            return;
        };
        if let Some((field, _, content)) = record.capture.take_if(|(_, depth, _)| *depth > index) {
            record.item[field] = content.value.into();
        }
        if record.depth > index {
            let mut record = self.record.take().unwrap();
            let target = if record.kind == "news" {
                &mut self.news
            } else {
                &mut self.ledger
            };
            if target.len() < 100 && record.item["title"] != "" {
                record.item["importance"] =
                    classify_radar_importance(record.kind, &record.item).into();
                target.push(record.item);
            }
        }
    }
}

pub(super) fn parse(mut raw: &str) -> Option<Value> {
    let mut parser = Parser::default();
    while let Some((data, tail)) = raw.split_once('<') {
        if parser.section_depth.is_some() && !data.trim().is_empty() {
            parser.has_content = true;
        }
        if let Some(record) = &mut parser.record
            && let Some((_, _, content)) = &mut record.capture
        {
            content.push(decoded(data));
        }
        if tail.starts_with("!--") {
            raw = tail.split_once("-->")?.1;
            continue;
        }
        let mut quote = None;
        let end = tail.find(|c| {
            if quote == Some(c) {
                quote = None;
            } else if quote.is_none() && matches!(c, '"' | '\'') {
                quote = Some(c);
            }
            c == '>' && quote.is_none()
        })?;
        raw = &tail[end + 1..];
        let tag = tail[..end].trim();
        if tag.starts_with(['!', '?']) {
            continue;
        }
        let closing = tag.starts_with('/');
        let stripped = tag.trim_matches('/');
        let (name, rest) = stripped
            .split_once(char::is_whitespace)
            .unwrap_or((stripped, ""));
        let name = name.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "br" | "hr"
                | "p"
                | "div"
                | "li"
                | "ul"
                | "ol"
                | "blockquote"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "pre"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "table"
                | "tr"
                | "td"
                | "th"
        ) && let Some(record) = &mut parser.record
            && let Some((_, _, content)) = &mut record.capture
        {
            content.push(std::iter::once(' '));
        }
        if closing {
            parser.end(&name);
        } else if !tag.ends_with('/') && matches!(name.as_str(), "script" | "style") {
            let close = format!("</{name}>");
            let index = raw
                .as_bytes()
                .windows(close.len())
                .position(|s| s.eq_ignore_ascii_case(close.as_bytes()))?;
            raw = &raw[index + close.len()..];
        } else {
            if parser.stack.len() >= 512 {
                return None;
            }
            parser.start(&name, attributes(rest));
            if tag.ends_with('/')
                || matches!(
                    name.as_str(),
                    "area"
                        | "base"
                        | "br"
                        | "col"
                        | "embed"
                        | "hr"
                        | "img"
                        | "input"
                        | "link"
                        | "meta"
                        | "param"
                        | "source"
                        | "track"
                        | "wbr"
                )
            {
                parser.end(&name);
            }
        }
    }
    if parser
        .record
        .as_ref()
        .is_some_and(|record| record.depth == parser.stack.len())
    {
        parser.end("li");
    }
    // An explicitly empty section is valid. A changed or truncated page
    // with no usable records must not replace a known-good snapshot.
    if !parser.recognized
        || parser.record.is_some()
        || (parser.news.is_empty()
            && parser.ledger.is_empty()
            && (parser.has_content || parser.section_depth.is_some()))
    {
        return None;
    }
    Some(json!({"reset_ledger":parser.ledger,"news":parser.news}))
}
