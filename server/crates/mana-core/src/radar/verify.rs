//! Authenticate a quoted post. A valid author alone cannot prove that a
//! particular reset landed, or that the post even discusses a reset.
use super::{Client, Duration, Instant, Mime, Url, Value, body, bounded, home, text};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, LazyLock, Mutex},
};

const LIMIT: usize = 64 * 1024;
const MAX_CHECKS: usize = 6;
const MAX_VERDICTS: usize = 4096;
const OPENAI: &[&str] = &["thsottiaux", "openai", "openaidevs", "gdb", "sama"];
const GOOGLE: &[&str] = &[
    "_mohansolo",
    "kevinhou22",
    "antigravity",
    "googleaistudio",
    "googledeepmind",
    "googledevs",
    "officiallogank",
    "demishassabis",
];

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Verdict {
    Verified {
        handle: String,
        author: String,
        snippet: String,
    },
    Invalid,
    Unavailable,
}

pub(super) type Cache = HashMap<Post, Verdict>;

#[derive(Default)]
struct History {
    verdicts: Arc<Cache>,
    order: VecDeque<Post>,
}

impl History {
    fn remember(&mut self, results: Vec<(Post, Verdict)>) {
        for (post, verdict) in results {
            if verdict == Verdict::Unavailable || self.verdicts.contains_key(&post) {
                continue;
            }
            let cache = Arc::make_mut(&mut self.verdicts);
            if self.order.len() == MAX_VERDICTS
                && let Some(oldest) = self.order.pop_front()
            {
                cache.remove(&oldest);
            }
            self.order.push_back(post.clone());
            cache.insert(post, verdict);
        }
    }
}

static CACHE: LazyLock<Mutex<History>> = LazyLock::new(Mutex::default);

// A slow merge must not hold the synchronous lock across the next poll.
pub(super) fn cache() -> Arc<Cache> {
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .verdicts
        .clone()
}

// A verdict authenticates the requested handle and ID together.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct Post {
    pub handle: String,
    pub id: String,
}

pub(super) fn valid_id(id: &str) -> bool {
    (15..=22).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

impl Post {
    pub fn parse(s: &str) -> Option<Self> {
        let u = Url::parse(s).ok()?;
        if u.scheme() != "https"
            || !matches!(
                u.host_str()?,
                "x.com" | "twitter.com" | "www.x.com" | "www.twitter.com"
            )
            || !u.username().is_empty()
            || u.password().is_some()
            || u.port().is_some()
        {
            return None;
        }
        let mut path = u.path_segments()?;
        let handle = path.next()?.to_ascii_lowercase();
        if path.next()? != "status" {
            return None;
        }
        let id = path.next().unwrap_or_default().to_owned();
        Some(Self { handle, id })
    }

    pub fn provider(&self) -> Option<&'static str> {
        if !valid_id(&self.id) {
            return None;
        }
        if OPENAI.contains(&self.handle.as_str()) {
            Some("codex")
        } else if GOOGLE.contains(&self.handle.as_str()) {
            Some("antigravity")
        } else {
            None
        }
    }

    fn endpoint(&self) -> Option<Url> {
        self.provider()?;
        let mut url = Url::parse("https://publish.x.com/oembed").ok()?;
        url.query_pairs_mut()
            .append_pair(
                "url",
                &format!("https://x.com/{}/status/{}", self.handle, self.id),
            )
            .append_pair("omit_script", "true");
        Some(url)
    }

    pub fn validate(&self, status: u16, raw: &str) -> Verdict {
        if status == 404 || self.provider().is_none() {
            return Verdict::Invalid;
        }
        if status != 200 || raw.len() > LIMIT {
            return Verdict::Unavailable;
        }
        let Ok(data) = serde_json::from_str::<Value>(raw) else {
            return Verdict::Unavailable;
        };
        let author = data["author_url"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('/');
        let post = data["url"].as_str().and_then(Self::parse);
        if !["https://twitter.com/", "https://x.com/"]
            .iter()
            .any(|base| author.eq_ignore_ascii_case(&format!("{base}{}", self.handle)))
            || !post.is_some_and(|post| post.id == self.id && post.handle == self.handle)
        {
            return Verdict::Invalid;
        }
        let html = data["html"].as_str().unwrap_or_default();
        // Only retain visible text from the tweet paragraph, excluding the attribution.
        let mut tag = false;
        let visible: String = html
            .split("</p>")
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| match c {
                '<' => {
                    tag = true;
                    false
                }
                '>' => {
                    tag = false;
                    false
                }
                _ => !tag,
            })
            .collect();
        let snippet = text(&home::decoded(&visible).collect::<String>(), 1200);
        Verdict::Verified {
            handle: self.handle.clone(),
            author: text(data["author_name"].as_str().unwrap_or(&self.handle), 100),
            snippet,
        }
    }

    async fn fetch(&self, client: Client) -> Verdict {
        let Some(url) = self.endpoint() else {
            return Verdict::Invalid;
        };
        let Ok(response) = client.get(url).timeout(Duration::from_secs(5)).send().await else {
            return Verdict::Unavailable;
        };
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Verdict::Invalid;
        }
        match body(response, Mime::Json, LIMIT).await {
            Some(raw) => self.validate(200, &raw),
            None => Verdict::Unavailable,
        }
    }
}

pub(super) fn candidates(data: &Value, known: &Cache) -> Vec<Post> {
    let mut candidates = Vec::new();
    for source in super::SOURCES {
        for category in ["reset_ledger", "news"] {
            for item in data[source.id][category].as_array().into_iter().flatten() {
                if item["phase"] == "retracted"
                    || (category == "news"
                        && super::classify_radar_importance("news", item) != "high")
                {
                    continue;
                }
                let provider = item["provider"].as_str().unwrap_or(source.provider);
                let Some(post) = item["url"].as_str().and_then(Post::parse) else {
                    continue;
                };
                if post.provider() == Some(provider) && !known.contains_key(&post) {
                    candidates.push((
                        item["published_at_epoch"].as_i64().unwrap_or_default(),
                        post,
                    ));
                }
            }
        }
    }
    candidates.sort_by_key(|(time, _)| Reverse(*time));
    let mut seen = HashSet::new();
    candidates
        .iter()
        .filter_map(|(_, post)| seen.insert(post).then_some(post))
        .take(MAX_CHECKS)
        .cloned()
        .collect()
}

pub(super) async fn check(client: &Client, data: &Value, deadline: Instant) {
    // Serialize selection through cache publication, even across providers.
    static CHECKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let Ok(_guard) = tokio::time::timeout_at(deadline, CHECKING.lock()).await else {
        return;
    };
    let posts = candidates(data, &cache());
    let jobs = posts.into_iter().map(|post| {
        let client = client.clone();
        async move {
            let result = post.fetch(client).await;
            (post, result)
        }
    });
    let results = bounded(jobs, deadline).await;
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remember(results);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn oembed_invalid_handle_does_not_block_the_real_author() {
        let url = "https://x.com/thsottiaux/status/1000000000000000001";
        let raw = json!({
            "author_url":"https://x.com/thsottiaux", "url":url, "html":"<p>Reset complete.</p>"
        })
        .to_string();
        let data = json!({"home":{"reset_ledger":[{"url":url}]}});
        // Exercise both an unlisted handle and an allowed but mismatched author.
        for handle in ["fake_handle", "openai"] {
            let mut history = History::default();
            let wrong = Post::parse(&url.replace("thsottiaux", handle)).unwrap();
            let invalid = wrong.validate(200, &raw);
            assert_eq!(invalid, Verdict::Invalid);
            history.remember(vec![(wrong.clone(), invalid)]);

            let pending = candidates(&data, &history.verdicts);
            assert_eq!(pending.len(), 1, "cached invalid verdict for {handle}");
            let real = &pending[0];
            let verified = real.validate(200, &raw);
            assert!(matches!(verified, Verdict::Verified { .. }));
            history.remember(vec![(real.clone(), verified)]);
            assert_eq!(history.verdicts.get(&wrong), Some(&Verdict::Invalid));
            assert!(matches!(
                history.verdicts.get(real),
                Some(Verdict::Verified { .. })
            ));
            assert!(candidates(&data, &history.verdicts).is_empty());
        }
    }

    #[test]
    fn oembed_candidates_deduplicate_only_matching_handle_and_id() {
        let data = json!({"home":{"reset_ledger":[
            {"url":"https://x.com/openai/status/1000000000000000001"},
            {"url":"https://twitter.com/OpenAI/status/1000000000000000001"},
            {"url":"https://x.com/thsottiaux/status/1000000000000000001"}
        ]}});
        let pending = candidates(&data, &Cache::new());
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].handle, "openai");
        assert_eq!(pending[1].handle, "thsottiaux");
    }

    #[test]
    fn history_is_bounded_without_caching_transient_failures() {
        let post = |id: &str| Post {
            handle: "openai".into(),
            id: id.into(),
        };
        let mut history = History::default();
        history.remember(
            (0..MAX_VERDICTS)
                .map(|i| (post(&i.to_string()), Verdict::Invalid))
                .collect(),
        );
        let before = history.verdicts.clone();
        history.remember(vec![
            (post("retry"), Verdict::Unavailable),
            (post("new"), Verdict::Invalid),
        ]);
        assert!(before.contains_key(&post("0")));
        assert!(!history.verdicts.contains_key(&post("0")));
        assert!(!history.verdicts.contains_key(&post("retry")));
        assert!(history.verdicts.contains_key(&post("new")));
        assert_eq!(history.verdicts.len(), MAX_VERDICTS);
    }
}
