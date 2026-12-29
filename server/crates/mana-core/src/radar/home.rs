//! Extract semantic news and ledger markers without rendering HTML or fetching linked content.
use super::{Text, beijing, classify_radar_importance, epoch, safe_url, sources, text};
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::HashMap;

fn home_link(s: &str) -> Option<String> {
    if s.is_empty() || s.len() > 2048 {
        return None;
    }
    let url = Url::parse(sources::get("home")?.url).ok()?.join(s).ok()?;
    safe_url(url.as_str())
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

pub(super) fn decoded(mut s: &str) -> impl Iterator<Item = char> + '_ {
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
            "id" | "class"
                | "datetime"
                | "href"
                | "data-news-entry"
                | "data-ledger-event"
                | "data-ledger-kind"
                | "data-date-basis"
                | "data-qr-track"
                | "data-qr-state"
                | "type"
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
    links_depth: Option<usize>,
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
        let track = self.kind == "tracks";
        if !news && !track {
            if class("qr-confirm-owner") {
                self.item["confirmation"] = "owner".into();
                self.item["observation"] = true.into();
            } else if class("qr-confirm-official") {
                // Upstream labels are not proof of an official post.
                self.item["confirmation"] = "official".into();
            }
        }
        if tag == "time"
            && !track
            && let Some(dt) = attrs.get("datetime")
            && let Some(time) = epoch(dt)
        {
            if !news && self.item["date"] == "" {
                self.item["date"] = Value::String(beijing(time).chars().take(10).collect());
                self.item["published_at_epoch"] = time.into();
            } else if news && class("news-time") {
                self.item["published_at"] = beijing(time).into();
                self.item["published_at_epoch"] = time.into();
            }
        }
        if class("qr-ledger-links") || track && class("qr-sources") {
            self.links_depth = Some(stack.len());
        }
        if tag == "a"
            && (news && class("news-source") || self.links_depth.is_some())
            && let Some(url) = attrs.get("href").and_then(|s| home_link(s))
        {
            if self.item["url"] == "" {
                self.item["url"] = url.clone().into();
            }
            let links = self.item["evidence_urls"].as_array_mut().unwrap();
            if links.len() < 32 && !links.iter().any(|link| link == &url) {
                links.push(url.into());
            }
        }
        if self.capture.is_none() {
            let field = if track {
                if class("qr-track-headline") {
                    "headline"
                } else if class("qr-track-detail") && self.item["detail"] == "" {
                    "detail"
                } else if class("qr-confirmation") {
                    "confirmation"
                } else {
                    return;
                }
            } else if news && class("news-title") || !news && class("qr-ledger-title") {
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
    status_depth: Option<usize>,
    tracks: Vec<Value>,
    updated: String,
    item_count: usize,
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
        if attrs.get("id").is_some_and(|s| s == "quota-reset-status") {
            self.status_depth = Some(self.stack.len());
        }
        if self.status_depth.is_some()
            && tag == "time"
            && self.record.is_none()
            && let Some(time) = attrs.get("datetime").and_then(|s| epoch(s))
        {
            self.updated = beijing(time);
        }
        if self.record.is_none() && matches!(tag, "li" | "article") {
            let field = |key| attrs.get(key).map(|s| text(s, 128)).unwrap_or_default();
            let (kind, item) = if tag == "article"
                && self.status_depth.is_some()
                && attrs
                    .get("class")
                    .is_some_and(|s| s.split_whitespace().any(|s| s == "qr-track"))
                && matches!(
                    field("data-qr-track").as_str(),
                    "hard_reset" | "banked_reset"
                )
                && !field("data-qr-state").is_empty()
            {
                (
                    "tracks",
                    json!({"track":field("data-qr-track"),"state":field("data-qr-state"),
                    "headline":"","detail":"","url":"","evidence_urls":[]}),
                )
            } else if tag == "li" && attrs.contains_key("data-news-entry") {
                (
                    "news",
                    json!({"title":"","published_at":"","summary":"","url":"","evidence_urls":[]}),
                )
            } else if tag == "li" && attrs.contains_key("data-ledger-event") {
                let id = field("data-ledger-event");
                let kind = field("data-ledger-kind");
                (
                    "reset_ledger",
                    json!({"title":"","date":"","detail":"","url":"","ledger_event":id,
                        "ledger_kind":kind, "date_basis":field("data-date-basis"),"evidence_urls":[],
                        "kind":if kind=="card" {"banked_reset"} else {"direct_reset"},
                        "phase":"confirmed","curated":true,"observation":id.starts_with("stationmaster:")}),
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
                links_depth: None,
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
        if self.status_depth.is_some_and(|depth| depth > index) {
            self.status_depth = None;
        }
        let Some(record) = &mut self.record else {
            return;
        };
        if record.links_depth.is_some_and(|depth| depth > index) {
            record.links_depth = None;
        }
        if let Some((field, _, content)) = record.capture.take_if(|(_, depth, _)| *depth > index) {
            record.item[field] = content.value.into();
        }
        if record.depth > index {
            let mut record = self.record.take().unwrap();
            if record.kind == "tracks" {
                if record.item["headline"] != "" {
                    self.item_count += 1;
                    if self.tracks.len() < 4 {
                        self.tracks.push(record.item);
                    }
                }
                return;
            }
            // Older complete ledger rows omit the headline, but still carry
            // an event, confirmation, date, kind and an explanatory paragraph.
            if record.kind == "reset_ledger"
                && record.item["title"] == ""
                && record.item["ledger_event"] != ""
                && record.item["date"] != ""
                && record.item["confirmation"].is_string()
                && record.item["detail"] != ""
                && matches!(record.item["ledger_kind"].as_str(), Some("direct" | "card"))
            {
                let subject = if record.item["ledger_kind"] == "card" {
                    "重置卡"
                } else {
                    "额度重置"
                };
                record.item["title"] =
                    format!("{} Codex {subject}", record.item["date"].as_str().unwrap()).into();
            }
            if record.item["title"] == "" {
                return;
            }
            self.item_count += 1;
            let target = if record.kind == "news" {
                &mut self.news
            } else {
                &mut self.ledger
            };
            if target.len() < 100 {
                record.item["importance"] =
                    classify_radar_importance(record.kind, &record.item).into();
                target.push(record.item);
            }
        }
    }
}

pub(super) fn parse(raw: &str) -> Option<Value> {
    extract(raw, false)
}

pub(super) fn news_data(raw: &str) -> Option<Value> {
    extract(raw, true)
}

fn extract(mut raw: &str, news_data: bool) -> Option<Value> {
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
            if news_data && name == "script" {
                let attrs = attributes(rest);
                if attrs.get("id").is_some_and(|s| s == "news-data")
                    && attrs
                        .get("type")
                        .is_none_or(|s| s.eq_ignore_ascii_case("application/json"))
                {
                    return serde_json::from_str(&raw[..index]).ok();
                }
            }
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
    if news_data
        || !parser.recognized
        || parser.record.is_some()
        || (parser.news.is_empty()
            && parser.ledger.is_empty()
            && parser.tracks.is_empty()
            && (parser.has_content || parser.section_depth.is_some()))
    {
        return None;
    }
    for track in &mut parser.tracks {
        track["updated_at"] = parser.updated.clone().into();
    }
    Some(
        json!({"reset_ledger":parser.ledger,"news":parser.news,"tracks":parser.tracks,
        "item_count":parser.item_count}),
    )
}
