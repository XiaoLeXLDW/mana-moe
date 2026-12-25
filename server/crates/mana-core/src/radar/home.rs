//! Extract semantic news and ledger markers without rendering HTML or fetching linked content.
use super::{HOME, classify_radar_importance, text};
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

fn decode(s: &str) -> String {
    let mut parts = s.split('&');
    let mut out = parts.next().unwrap().to_owned();
    for part in parts {
        if let Some((name, tail)) = part.split_once(';')
            && let Some(c) = entity(name)
        {
            out.push(c);
            out.push_str(tail);
        } else {
            out.push('&');
            out.push_str(part);
        }
    }
    out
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
            attrs.insert(key, decode(value));
        }
    }
    attrs
}

struct Record {
    depth: usize,
    kind: &'static str,
    item: Value,
    capture: Option<(&'static str, usize, String)>,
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
            self.capture = Some((field, stack.len(), String::new()));
        }
    }
}

#[derive(Default)]
struct Parser {
    stack: Vec<(String, bool)>,
    record: Option<Record>,
    recognized: bool,
    news: Vec<Value>,
    ledger: Vec<Value>,
}

impl Parser {
    fn start(&mut self, tag: &str, attrs: HashMap<String, String>) {
        let body = attrs
            .get("class")
            .is_some_and(|s| s.split_whitespace().any(|c| c == "qr-ledger-body"));
        self.stack.push((tag.to_owned(), body));
        if matches!(
            attrs.get("id").map(String::as_str),
            Some("codex-reviewed-news" | "reset-ledger")
        ) {
            self.recognized = true;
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
        let Some(record) = &mut self.record else {
            return;
        };
        if let Some((field, _, content)) = record.capture.take_if(|(_, depth, _)| *depth > index) {
            record.item[field] = text(&content, 1000).into();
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
        if let Some(record) = &mut parser.record
            && let Some((_, _, content)) = &mut record.capture
        {
            content.push(' ');
            content.push_str(&decode(data));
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
    parser
        .recognized
        .then(|| json!({"reset_ledger":parser.ledger,"news":parser.news}))
}
