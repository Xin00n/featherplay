//! A user's listens, read back: `GET /1/user/{name}/listens?max_ts=…&count=…` (public,
//! newest first), for bringing them into the Stats page's record once.

use std::time::Duration;

use serde_json::Value;

use crate::ListenBrainzError;

/// The most listens one page asks for (the API's own limit).
pub const MAX_COUNT: u32 = 1000;

/// One listen as ListenBrainz keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listened {
    /// UTC seconds since 1970.
    pub listened_at: i64,
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    /// The video id, from an `origin_url` on YouTube or YouTube Music (featherplay's own
    /// listens carry one).
    pub video_id: Option<String>,
    pub duration_s: Option<u32>,
}

/// A page of listens, and how long to wait before the next one (the rate limit's
/// `X-RateLimit-Reset-In` once `X-RateLimit-Remaining` is 0). `limited`: the page was refused
/// for the rate limit (HTTP 429); ask for it again after `wait`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListensPage {
    pub listens: Vec<Listened>,
    pub wait: Option<Duration>,
    pub limited: bool,
}

/// The listens in a reply's body: `{"payload": {"listens": [...]}}`. A listen without a
/// time, an artist or a title is passed over.
pub fn parse_listens(body: &str) -> Result<Vec<Listened>, ListenBrainzError> {
    let reply: Value = serde_json::from_str(body)
        .map_err(|e| ListenBrainzError::BadResponse(format!("listens: {e}")))?;
    let listens = reply
        .pointer("/payload/listens")
        .and_then(Value::as_array)
        .ok_or_else(|| ListenBrainzError::BadResponse("listens: no payload.listens".into()))?;
    Ok(listens.iter().filter_map(listened).collect())
}

fn listened(item: &Value) -> Option<Listened> {
    let text = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let meta = item.get("track_metadata")?;
    let info = meta.get("additional_info");
    let field = |name: &str| info.and_then(|i| i.get(name));
    let duration_s = field("duration_ms")
        .and_then(Value::as_u64)
        .map(|ms| ms / 1000)
        .or_else(|| field("duration").and_then(Value::as_u64))
        .and_then(|s| u32::try_from(s).ok())
        .filter(|&s| s > 0);
    Some(Listened {
        listened_at: item.get("listened_at")?.as_i64()?,
        artist: text(meta.get("artist_name"))?,
        track: text(meta.get("track_name"))?,
        album: text(meta.get("release_name")),
        video_id: field("origin_url")
            .and_then(Value::as_str)
            .and_then(video_id),
        duration_s,
    })
}

/// `v=` of a YouTube or YouTube Music watch link, or a youtu.be link's path.
pub fn video_id(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let id = match host.trim_start_matches("www.").trim_start_matches("m.") {
        "music.youtube.com" | "youtube.com" => path
            .strip_prefix("watch?")?
            .split('&')
            .find_map(|p| p.strip_prefix("v="))?,
        "youtu.be" => path.split(['?', '#']).next()?,
        _ => return None,
    };
    let ok = (6..=20).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| id.to_string())
}

/// The wait the rate-limit headers ask for: none while requests remain.
pub(crate) fn wait_from(remaining: Option<&str>, reset_in: Option<&str>) -> Option<Duration> {
    let remaining: u64 = remaining?.trim().parse().ok()?;
    if remaining > 0 {
        return None;
    }
    let secs: u64 = reset_in.and_then(|r| r.trim().parse().ok()).unwrap_or(10);
    Some(Duration::from_secs(secs.clamp(1, 120)))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_page_reads_its_listens_and_skips_the_incomplete() {
        let body = r#"{"payload":{"count":3,"listens":[
            {"listened_at":1764000000,"track_metadata":{"artist_name":"A","track_name":"T",
              "release_name":"R","additional_info":{"origin_url":"https://music.youtube.com/watch?v=abcDEF12345","duration_ms":201500}}},
            {"listened_at":1763990000,"track_metadata":{"artist_name":"B","track_name":"U"}},
            {"track_metadata":{"artist_name":"C","track_name":"V"}}
        ]}}"#;
        let l = parse_listens(body).expect("listens");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].video_id.as_deref(), Some("abcDEF12345"));
        assert_eq!(
            (l[0].duration_s, l[0].album.as_deref()),
            (Some(201), Some("R"))
        );
        assert_eq!(
            (l[1].listened_at, l[1].video_id.as_deref()),
            (1_763_990_000, None)
        );
        assert!(parse_listens(r#"{"error":"x"}"#).is_err());
    }

    #[test]
    fn the_rate_limit_waits_only_when_none_remain() {
        assert_eq!(wait_from(Some("3"), Some("9")), None);
        assert_eq!(
            wait_from(Some("0"), Some("9")),
            Some(Duration::from_secs(9))
        );
        assert_eq!(wait_from(None, Some("9")), None);
    }

    proptest! {
        /// Any text reads as listens or an error, never a panic; links give an id or none.
        #[test]
        fn any_reply_reads_without_a_panic(body in any::<String>(), url in any::<String>()) {
            let _ = parse_listens(&body);
            let _ = video_id(&url);
            let wrapped = format!(r#"{{"payload":{{"listens":[{body}]}}}}"#);
            let _ = parse_listens(&wrapped);
        }
    }
}
