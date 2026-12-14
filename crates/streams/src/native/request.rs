//! The player API requests' bodies and headers, and the reading of its answer.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    CLIENT_ID, CLIENT_NAME, EMBED_URL, EmbedConfig, NativeError, Pending, USER_AGENT, VISIONOS,
    VISIONOS_ID, VISIONOS_USER_AGENT, VISIONOS_VERSION, failed,
};
use crate::expiry::{form_value, query_param};
use crate::lenient;
use crate::{ResolvedStream, Via, expires_at_from_url};

/// The player API request's body, as yt-dlp's `web_embedded` client sends it.
pub(crate) fn player_request_body(video: &str, c: &EmbedConfig, sts: u64) -> Value {
    let mut client = json!({
        "clientName": CLIENT_NAME,
        "clientVersion": c.client_version,
        "userAgent": USER_AGENT,
        "hl": "en",
        "timeZone": "UTC",
        "utcOffsetMinutes": 0,
    });
    if let Some(v) = &c.visitor_data {
        client["visitorData"] = json!(v);
    }
    let mut playback = json!({
        "html5Preference": "HTML5_PREF_WANTS",
        "signatureTimestamp": sts,
    });
    if let Some(f) = &c.host_flags {
        playback["encryptedHostFlags"] = json!(f);
    }
    json!({
        "context": {
            "client": client,
            "thirdParty": { "embedUrl": EMBED_URL },
        },
        "videoId": video,
        "playbackContext": { "contentPlaybackContext": playback },
        "contentCheckOk": true,
        "racyCheckOk": true,
    })
}

/// The client headers of the player API request (the body and origin aside).
pub(crate) fn player_headers(c: &EmbedConfig) -> Vec<(&'static str, String)> {
    let mut h = vec![
        ("X-YouTube-Client-Name", CLIENT_ID.to_string()),
        ("X-YouTube-Client-Version", c.client_version.clone()),
    ];
    if let Some(v) = &c.visitor_data {
        h.push(("X-Goog-Visitor-Id", v.clone()));
    }
    h
}

/// The player API request's body as yt-dlp's `visionos` client sends it: no player, so no
/// `signatureTimestamp`.
pub(crate) fn visionos_request_body(video: &str, visitor: &str) -> Value {
    json!({
        "context": {
            "client": {
                "clientName": VISIONOS,
                "clientVersion": VISIONOS_VERSION,
                "deviceMake": "Apple",
                "deviceModel": "RealityDevice17,1",
                "osName": "visionOS",
                "osVersion": "26.5.23O471",
                "userAgent": VISIONOS_USER_AGENT,
                "hl": "en",
                "timeZone": "UTC",
                "utcOffsetMinutes": 0,
                "visitorData": visitor,
            },
        },
        "videoId": video,
        "playbackContext": {
            "contentPlaybackContext": { "html5Preference": "HTML5_PREF_WANTS" },
        },
        "contentCheckOk": true,
        "racyCheckOk": true,
    })
}

/// The visionOS client's headers of the player API request (the body and origin aside).
pub(crate) fn visionos_headers(visitor: &str) -> Vec<(&'static str, String)> {
    vec![
        ("User-Agent", VISIONOS_USER_AGENT.to_string()),
        ("X-YouTube-Client-Name", VISIONOS_ID.to_string()),
        ("X-YouTube-Client-Version", VISIONOS_VERSION.to_string()),
        ("X-Goog-Visitor-Id", visitor.to_string()),
    ]
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PlayerResponse {
    #[serde(deserialize_with = "lenient::opt_map")]
    playability_status: Option<PlayabilityStatus>,
    #[serde(deserialize_with = "lenient::opt_map")]
    video_details: Option<VideoDetails>,
    #[serde(deserialize_with = "lenient::opt_map")]
    streaming_data: Option<StreamingData>,
    #[serde(deserialize_with = "lenient::opt_map")]
    player_config: Option<PlayerConfig>,
    #[serde(deserialize_with = "lenient::vec_of_maps")]
    ad_placements: Vec<AdPlacement>,
    #[serde(deserialize_with = "lenient::vec_of_maps")]
    ad_slots: Vec<AdSlot>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PlayabilityStatus {
    #[serde(deserialize_with = "lenient::opt_string")]
    status: Option<String>,
    #[serde(deserialize_with = "lenient::opt_string")]
    reason: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct VideoDetails {
    #[serde(deserialize_with = "lenient::opt_string")]
    video_id: Option<String>,
    #[serde(deserialize_with = "lenient::opt_u64_or_str")]
    length_seconds: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_trimmed")]
    title: Option<String>,
    #[serde(deserialize_with = "lenient::first_trimmed")]
    keywords: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StreamingData {
    #[serde(deserialize_with = "lenient::vec_of_maps")]
    adaptive_formats: Vec<AdaptiveFormat>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdaptiveFormat {
    #[serde(deserialize_with = "lenient::opt_u64")]
    itag: Option<u64>,
    #[serde(rename = "drmFamilies", deserialize_with = "lenient::key_present")]
    has_drm_families: bool,
    #[serde(deserialize_with = "lenient::opt_string")]
    url: Option<String>,
    #[serde(deserialize_with = "lenient::opt_string")]
    signature_cipher: Option<String>,
    #[serde(deserialize_with = "lenient::opt_string")]
    mime_type: Option<String>,
    #[serde(deserialize_with = "lenient::opt_u64_or_str")]
    average_bitrate: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_u64_or_str")]
    bitrate: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_u64_or_str")]
    content_length: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_u64_or_str")]
    approx_duration_ms: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_f64")]
    loudness_db: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_map")]
    audio_track: Option<AudioTrack>,
}

/// One of a video's audio tracks, when it has several (its original voices and dubs, YouTube's
/// automatic ones too): each comes as its own format of the same itag.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AudioTrack {
    #[serde(deserialize_with = "lenient::opt_string")]
    display_name: Option<String>,
    #[serde(deserialize_with = "lenient::opt_bool")]
    audio_is_default: Option<bool>,
}

impl AdaptiveFormat {
    /// How this format's audio track ranks, best first: the original voices, then the track
    /// YouTube plays by default (which can be a dub in the listener's language), then any
    /// other. The original is what the stream URL's `xtags` call `acont=original` (dubs say
    /// `dubbed-auto` or `dubbed`), else a track named "original", as yt-dlp reads it (the
    /// requests ask in English). A format without a track (most videos) ranks last, so
    /// the first one wanted plays, as before there were tracks.
    fn track_rank(&self) -> u8 {
        let Some(track) = &self.audio_track else {
            return 2;
        };
        let url = match (&self.url, &self.signature_cipher) {
            (Some(u), _) => Some(u.clone()),
            (None, Some(sc)) => form_value(sc, "url"),
            (None, None) => None,
        };
        let tagged = url
            .and_then(|u| query_param(&u, "xtags"))
            .is_some_and(|x| x.split(':').any(|t| t == "acont=original"));
        let named = track
            .display_name
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("original"));
        if tagged || named {
            0
        } else if track.audio_is_default == Some(true) {
            1
        } else {
            2
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PlayerConfig {
    #[serde(deserialize_with = "lenient::opt_map")]
    audio_config: Option<AudioConfig>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AudioConfig {
    #[serde(deserialize_with = "lenient::opt_f64")]
    loudness_db: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdPlacement {
    #[serde(deserialize_with = "lenient::opt_map")]
    ad_placement_renderer: Option<AdPlacementRenderer>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdPlacementRenderer {
    #[serde(deserialize_with = "lenient::opt_map")]
    config: Option<AdPlacementConfigWrap>,
    #[serde(deserialize_with = "lenient::opt_map")]
    renderer: Option<AdRendererWrap>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdPlacementConfigWrap {
    #[serde(deserialize_with = "lenient::opt_map")]
    ad_placement_config: Option<AdPlacementConfig>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdPlacementConfig {
    #[serde(deserialize_with = "lenient::opt_string")]
    kind: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdRendererWrap {
    #[serde(deserialize_with = "lenient::opt_map")]
    instream_video_ad_renderer: Option<InstreamAd>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdSlot {
    #[serde(deserialize_with = "lenient::opt_map")]
    ad_slot_renderer: Option<AdSlotRenderer>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdSlotRenderer {
    #[serde(deserialize_with = "lenient::opt_map")]
    ad_slot_metadata: Option<AdSlotMetadata>,
    #[serde(deserialize_with = "lenient::opt_map")]
    fulfillment_content: Option<FulfillmentContent>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdSlotMetadata {
    #[serde(deserialize_with = "lenient::opt_string")]
    trigger_event: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FulfillmentContent {
    #[serde(deserialize_with = "lenient::opt_map")]
    fulfilled_layout: Option<LayoutContainer>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LayoutContainer {
    #[serde(deserialize_with = "lenient::opt_map")]
    player_bytes_ad_layout_renderer: Option<AdLayoutRenderer>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AdLayoutRenderer {
    #[serde(deserialize_with = "lenient::opt_map")]
    rendering_content: Option<RenderingContent>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RenderingContent {
    #[serde(deserialize_with = "lenient::opt_map")]
    instream_video_ad_renderer: Option<InstreamAd>,
    #[serde(deserialize_with = "lenient::opt_map")]
    player_bytes_sequential_layout_renderer: Option<SequentialLayoutRenderer>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SequentialLayoutRenderer {
    #[serde(deserialize_with = "lenient::vec_of_maps")]
    sequential_layouts: Vec<LayoutContainer>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct InstreamAd {
    #[serde(deserialize_with = "lenient::opt_f64")]
    skip_offset_milliseconds: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_string")]
    player_vars: Option<String>,
}

/// Reads a player API answer: the URL and challenges of the first format in `wanted` that
/// it has (and isn't DRM-protected), and the metadata. Of a format a video has once per
/// audio track, the original track's (`AdaptiveFormat::track_rank`): the answer may list a
/// dub first, or make one the default, whatever language the request is in (issue #37).
pub(crate) fn parse_player_response(
    body: &str,
    video: &str,
    wanted: &[u32],
) -> Result<Pending, NativeError> {
    let lenient::ObjectOnly(v) = serde_json::from_str::<lenient::ObjectOnly<PlayerResponse>>(body)
        .map_err(|e| failed(format!("player API JSON: {e}")))?;
    let status = v
        .playability_status
        .as_ref()
        .and_then(|s| s.status.as_deref())
        .unwrap_or("");
    if status != "OK" {
        let reason = v
            .playability_status
            .as_ref()
            .and_then(|s| s.reason.as_deref())
            .unwrap_or("no reason");
        let m = format!("{status}: {reason}");
        // `UNPLAYABLE` is a video that can't be embedded, the others a sign-in or age check.
        // `ERROR` ("This video is unavailable") is also what a request with a bad config
        // gets, so yt-dlp's own embedded run decides then.
        return Err(match status {
            "UNPLAYABLE"
            | "LOGIN_REQUIRED"
            | "AGE_CHECK_REQUIRED"
            | "AGE_VERIFICATION_REQUIRED"
            | "CONTENT_CHECK_REQUIRED" => NativeError::Skip(m),
            _ => failed(m),
        });
    }
    let details = v.video_details.as_ref();
    if details.and_then(|d| d.video_id.as_deref()) != Some(video) {
        return Err(failed("the answer is for another video"));
    }
    let gate = preroll_gate(&v)?;
    let formats = v
        .streaming_data
        .as_ref()
        .map_or(&[][..], |s| s.adaptive_formats.as_slice());
    let there: Vec<(u32, &AdaptiveFormat)> = wanted
        .iter()
        .filter_map(|&itag| {
            let f = formats
                .iter()
                .filter(|f| f.itag == Some(u64::from(itag)))
                .min_by_key(|f| f.track_rank())?;
            Some((itag, f))
        })
        .collect();
    if there.is_empty() {
        let names: Vec<String> = wanted.iter().map(u32::to_string).collect();
        return Err(NativeError::Skip(format!(
            "no format {}",
            names.join(" or ")
        )));
    }
    let (itag, f) = there
        .into_iter()
        .find(|(_, f)| !f.has_drm_families)
        .ok_or_else(|| NativeError::Skip("the stream is DRM-protected".into()))?;
    let (url, sig) = match f.url.as_deref() {
        Some(u) => (u.to_string(), None),
        None => {
            let sc = f
                .signature_cipher
                .as_deref()
                .ok_or_else(|| NativeError::NoUrl(format!("format {itag} has no URL")))?;
            let url = form_value(sc, "url").ok_or_else(|| failed("a cipher without a URL"))?;
            let s = form_value(sc, "s").ok_or_else(|| failed("a cipher without s"))?;
            let sp = form_value(sc, "sp").unwrap_or_else(|| "signature".into());
            (url, Some((sp, s)))
        }
    };
    if !url.starts_with("https://") {
        return Err(failed(format!("format {itag}'s URL isn't https")));
    }
    let mime = query_param(&url, "mime")
        .filter(|m| m.contains('/'))
        .or_else(|| {
            f.mime_type
                .as_deref()
                .map(|m| m.split(';').next().unwrap_or(m).trim().to_string())
        })
        .unwrap_or_else(|| "audio/mp4".into());
    let kbps = f.average_bitrate.or(f.bitrate).unwrap_or(0);
    let player_loudness = v
        .player_config
        .as_ref()
        .and_then(|c| c.audio_config.as_ref())
        .and_then(|a| a.loudness_db);
    Ok(Pending {
        itag,
        n: query_param(&url, "n").filter(|n| !n.is_empty()),
        url,
        sig,
        mime,
        bitrate_kbps: u32::try_from(kbps.saturating_add(500) / 1000).unwrap_or(u32::MAX),
        content_length: f.content_length,
        duration: details
            .and_then(|d| d.length_seconds)
            .filter(|s| *s > 0)
            .map(Duration::from_secs)
            .or_else(|| f.approx_duration_ms.map(Duration::from_millis)),
        video_title: details.and_then(|d| d.title.clone()),
        first_tag: details.and_then(|d| d.keywords.clone()),
        // Per format, as the web player reads it; else the one for the whole video.
        loudness_db: f.loudness_db.or(player_loudness).map(|db| db as f32),
        gate,
    })
}

/// How long the URL of an answer with ads before the song is refused: each ad until it
/// could be skipped, else its length, added up (as yt-dlp reads them). The embedded client
/// sends them as `adSlots` since 2026-11-05; `adPlacements` is the older form. An ad before
/// the song whose length isn't given is an error: yt-dlp gets the resolve.
fn preroll_gate(v: &PlayerResponse) -> Result<Option<Duration>, NativeError> {
    let mut ads: Vec<&InstreamAd> = Vec::new();
    let mut unreadable = false;
    for p in &v.ad_placements {
        let Some(p) = &p.ad_placement_renderer else {
            continue;
        };
        let kind = p
            .config
            .as_ref()
            .and_then(|c| c.ad_placement_config.as_ref())
            .and_then(|c| c.kind.as_deref());
        if kind == Some("AD_PLACEMENT_KIND_START") {
            match p
                .renderer
                .as_ref()
                .and_then(|r| r.instream_video_ad_renderer.as_ref())
            {
                Some(ad) => ads.push(ad),
                None => unreadable = true,
            }
        }
    }
    for s in &v.ad_slots {
        let Some(s) = &s.ad_slot_renderer else {
            continue;
        };
        let trigger = s
            .ad_slot_metadata
            .as_ref()
            .and_then(|m| m.trigger_event.as_deref());
        if trigger != Some("SLOT_TRIGGER_EVENT_BEFORE_CONTENT") {
            continue;
        }
        let before = ads.len();
        if let Some(content) = s
            .fulfillment_content
            .as_ref()
            .and_then(|f| f.fulfilled_layout.as_ref())
            .and_then(|l| l.player_bytes_ad_layout_renderer.as_ref())
            .and_then(|r| r.rendering_content.as_ref())
        {
            if let Some(ad) = &content.instream_video_ad_renderer {
                ads.push(ad);
            }
            if let Some(seq) = &content.player_bytes_sequential_layout_renderer {
                for l in &seq.sequential_layouts {
                    if let Some(ad) = l
                        .player_bytes_ad_layout_renderer
                        .as_ref()
                        .and_then(|r| r.rendering_content.as_ref())
                        .and_then(|c| c.instream_video_ad_renderer.as_ref())
                    {
                        ads.push(ad);
                    }
                }
            }
        }
        unreadable |= ads.len() == before;
    }
    let mut gate = Duration::ZERO;
    for ad in ads {
        let skip = ad.skip_offset_milliseconds.map(|ms| ms / 1000.0);
        let length = ad
            .player_vars
            .as_deref()
            .and_then(|q| form_value(q, "length_seconds"))
            .and_then(|s| s.parse::<f64>().ok());
        match skip
            .or(length)
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
        {
            Some(wait) => gate = gate.saturating_add(wait),
            None => unreadable = true,
        }
    }
    if unreadable {
        return Err(failed("an ad before the song, of unknown length"));
    }
    Ok((!gate.is_zero()).then_some(gate))
}

/// The solver's answers, by challenge.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Answers {
    pub n: HashMap<String, String>,
    pub sig: HashMap<String, String>,
}

/// The stream, with the answered challenges put in its URL.
pub(crate) fn finish(
    p: Pending,
    a: &Answers,
    now: SystemTime,
) -> Result<ResolvedStream, NativeError> {
    let mut url = p.url;
    if let Some(n) = &p.n {
        let answer = a.n.get(n).ok_or_else(|| failed("no answer for n"))?;
        url = with_param(&url, "n", answer);
    }
    if let Some((sp, s)) = &p.sig {
        let answer = a.sig.get(s).ok_or_else(|| failed("no answer for sig"))?;
        url = with_param(&url, sp, answer);
    }
    // Counted from the next whole second, as yt-dlp does (its URLs played so, 2026-11-07).
    // A gate past what the clock can hold (a damaged answer) is left out.
    let available_at = p.gate.and_then(|gate| {
        let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
        let whole = since.as_secs() + u64::from(since.subsec_nanos() > 0);
        crate::expiry::unix_secs(whole)?.checked_add(gate)
    });
    Ok(ResolvedStream {
        expires_at: expires_at_from_url(&url, now),
        url,
        mime: p.mime,
        itag: p.itag,
        bitrate_kbps: p.bitrate_kbps,
        content_length: p.content_length,
        duration: p.duration,
        available_at,
        video_title: p.video_title,
        first_tag: p.first_tag,
        loudness_db: p.loudness_db,
        via: Via::NativeEmbedded,
    })
}

/// `url` with `key` set to `value` (replaced in place, or added at the end).
pub(crate) fn with_param(url: &str, key: &str, value: &str) -> String {
    let encoded = percent_encode(value);
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut found = false;
    let mut pairs: Vec<String> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            if p.split('=').next() == Some(key) && !found {
                found = true;
                format!("{key}={encoded}")
            } else {
                p.to_string()
            }
        })
        .collect();
    if !found {
        pairs.push(format!("{key}={encoded}"));
    }
    format!("{base}?{}", pairs.join("&"))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Quality;
    use crate::native::tests::{AD_SLOT, PLAYER, VIDEO, VISIONOS_PLAYER, config};

    #[test]
    fn the_request_is_the_embedded_clients() {
        let body = player_request_body(VIDEO, &config(), 20752);
        let client = &body["context"]["client"];
        assert_eq!(client["clientVersion"], "2.20261028.01.00");
        assert_eq!(client["visitorData"], "CgtTY3J1YmJlZA%3D%3D");
        assert_eq!(body["context"]["thirdParty"]["embedUrl"], EMBED_URL);
        assert_eq!(body["videoId"], VIDEO);
        let pb = &body["playbackContext"]["contentPlaybackContext"];
        assert_eq!(pb["signatureTimestamp"], 20752);
        assert_eq!(pb["encryptedHostFlags"], "AEZHscrubbed==");
        assert_eq!(body["contentCheckOk"], true);
        assert_eq!(body["racyCheckOk"], true);
        let h = player_headers(&config());
        assert!(h.contains(&("X-YouTube-Client-Version", "2.20261028.01.00".into())));
        assert!(h.contains(&("X-Goog-Visitor-Id", "CgtTY3J1YmJlZA%3D%3D".into())));
        // No visitor data or host flags: neither the fields nor the header.
        let bare = EmbedConfig {
            visitor_data: None,
            host_flags: None,
            ..config()
        };
        let body = player_request_body(VIDEO, &bare, 1);
        assert!(body["context"]["client"].get("visitorData").is_none());
        let pb = &body["playbackContext"]["contentPlaybackContext"];
        assert!(pb.get("encryptedHostFlags").is_none());
        assert_eq!(player_headers(&bare).len(), 2);
    }

    #[test]
    fn the_visionos_request_is_yt_dlps() {
        let body = visionos_request_body(VIDEO, "visitor");
        let client = &body["context"]["client"];
        assert_eq!(client["visitorData"], "visitor");
        assert!(body["context"].get("thirdParty").is_none());
        let pb = &body["playbackContext"]["contentPlaybackContext"];
        assert!(pb.get("signatureTimestamp").is_none(), "no player");
        assert_eq!(body["videoId"], VIDEO);
        let h = visionos_headers("visitor");
        assert!(h.contains(&("X-Goog-Visitor-Id", "visitor".into())));
        assert!(h.contains(&("User-Agent", VISIONOS_USER_AGENT.into())));
    }

    #[test]
    fn a_recorded_visionos_answer_has_a_url_without_challenges() {
        let p = parse_player_response(VISIONOS_PLAYER, VIDEO, Quality::High.itags()).unwrap();
        assert_eq!((p.itag, p.mime.as_str()), (251, "audio/webm"));
        assert_eq!(query_param(&p.url, "c").as_deref(), Some("VISIONOS"));
        assert_eq!((p.n, p.sig, p.gate), (None, None, None));
        assert_eq!(p.loudness_db, Some(7.17));
        assert_eq!(p.video_title.as_deref(), Some("affection"));
    }

    #[test]
    fn a_recorded_answer_gives_format_140_and_its_challenges() {
        let p = parse_player_response(PLAYER, VIDEO, Quality::Standard.itags()).unwrap();
        assert!(
            p.url
                .starts_with("https://rr1---sn-scrubbed.googlevideo.com/videoplayback?")
        );
        assert_eq!(query_param(&p.url, "itag").as_deref(), Some("140"));
        assert_eq!(p.n.as_deref(), Some("tbgZJm7jUNULHGjSAEd"));
        let (sp, s) = p.sig.clone().unwrap();
        assert_eq!((sp.as_str(), s.len()), ("sig", 107));
        assert_eq!(p.mime, "audio/mp4");
        assert_eq!(p.bitrate_kbps, 130);
        assert_eq!(p.content_length, Some(3_809_688));
        assert_eq!(p.duration, Some(Duration::from_secs(235)));
        assert_eq!(p.video_title.as_deref(), Some("affection"));
        assert!(p.first_tag.is_some());

        let answers = Answers {
            n: HashMap::from([("tbgZJm7jUNULHGjSAEd".into(), "solved-n".into())]),
            sig: HashMap::from([(s.clone(), "AB=C/D".into())]),
        };
        let now = SystemTime::now();
        let stream = finish(p.clone(), &answers, now).unwrap();
        assert_eq!(query_param(&stream.url, "n").as_deref(), Some("solved-n"));
        assert_eq!(query_param(&stream.url, "sig").as_deref(), Some("AB=C/D"));
        assert!(stream.url.contains("&sig=AB%3DC%2FD"));
        assert_eq!(stream.url.matches("&n=").count(), 1);
        assert_eq!(stream.itag, 140);
        assert_eq!(stream.available_at, None);
        assert_eq!(
            stream.expires_at,
            UNIX_EPOCH + Duration::from_secs(1_793_234_740)
        );
        // An unanswered challenge is an error, not a URL that fails later.
        assert!(finish(p, &Answers::default(), now).is_err());
    }

    #[test]
    fn the_answer_gives_the_songs_loudness() {
        let p = parse_player_response(PLAYER, VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.loudness_db, Some(7.17));
        let (_, s) = p.sig.clone().unwrap();
        let answers = Answers {
            n: HashMap::from([("tbgZJm7jUNULHGjSAEd".into(), "solved-n".into())]),
            sig: HashMap::from([(s, "solved-sig".into())]),
        };
        let stream = finish(p, &answers, SystemTime::now()).unwrap();
        assert_eq!(stream.loudness_db, Some(7.17));

        // Without one per format, the player's own (`playerConfig.audioConfig`); else none.
        let bare = PLAYER.replace("\"loudnessDb\": 7.17,", "");
        let p = parse_player_response(&bare, VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.loudness_db, None);
        let config = bare.replacen(
            '{',
            r#"{ "playerConfig": { "audioConfig": { "loudnessDb": -2.5 } },"#,
            1,
        );
        let p = parse_player_response(&config, VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.loudness_db, Some(-2.5));
    }

    #[test]
    fn high_quality_picks_format_251_as_webm() {
        let p = parse_player_response(PLAYER, VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(query_param(&p.url, "itag").as_deref(), Some("251"));
        assert_eq!(p.mime, "audio/webm");
        assert_eq!(p.content_length, Some(3_856_919));
        let (_, s) = p.sig.clone().unwrap();
        let answers = Answers {
            n: HashMap::from([("tbgZJm7jUNULHGjSAEd".into(), "solved-n".into())]),
            sig: HashMap::from([(s, "solved-sig".into())]),
        };
        let stream = finish(p, &answers, SystemTime::now()).unwrap();
        assert_eq!(stream.itag, 251);
        assert_eq!(stream.mime, "audio/webm");
    }

    #[test]
    fn high_quality_falls_back_to_format_140_without_251() {
        let body = PLAYER.replace("\"itag\": 251", "\"itag\": 250");
        let p = parse_player_response(&body, VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(query_param(&p.url, "itag").as_deref(), Some("140"));
        assert_eq!(p.mime, "audio/mp4");
        assert_eq!(p.itag, 140);
    }

    /// A recorded visionOS answer (2026-12-10, `hl=en`) for `_ArzSEWJVcE`, an English podcast
    /// YouTube dubs automatically (issue #37): formats 140 and 251, each once per track, cut to
    /// two dubs listed before the original, the URLs scrubbed down to their `xtags`.
    const DUBBED: &str = include_str!("../../tests/fixtures/native/player-dubbed.json");
    const DUBBED_VIDEO: &str = "_ArzSEWJVcE";

    /// `DUBBED` with `edit` applied to each format's `audioTrack` and URL.
    fn dubbed(edit: impl Fn(&mut serde_json::Map<String, Value>, &mut String)) -> String {
        let mut v: Value = serde_json::from_str(DUBBED).unwrap();
        for f in v["streamingData"]["adaptiveFormats"]
            .as_array_mut()
            .unwrap()
        {
            let mut url = f["url"].as_str().unwrap().to_string();
            edit(f["audioTrack"].as_object_mut().unwrap(), &mut url);
            f["url"] = url.into();
        }
        v.to_string()
    }

    /// The itag and track (its URL's `xtags`) of the format picked from `body`.
    fn picked(body: &str, q: Quality) -> (u32, String) {
        let p = parse_player_response(body, DUBBED_VIDEO, q.itags()).unwrap();
        let track = query_param(&p.url, "xtags").unwrap_or_default();
        (p.itag, track)
    }

    #[test]
    fn a_dubbed_video_plays_its_original_track() {
        let original = "acont=original:lang=en-US".to_string();
        assert_eq!(picked(DUBBED, Quality::High), (251, original.clone()));
        assert_eq!(picked(DUBBED, Quality::Standard), (140, original));
    }

    /// A request in another language names the tracks in it, and the listener's dub can be
    /// the default: the URL's `xtags` still say which is the original.
    #[test]
    fn the_original_plays_when_a_dub_is_the_default() {
        let body = dubbed(|t, _| {
            let korean = t["id"] == "ko.10";
            t.insert("audioIsDefault".into(), korean.into());
            if t["displayName"] == "English (US) original" {
                t.insert("displayName".into(), "英文 (US) (原文)".into());
            }
        });
        assert_eq!(
            picked(&body, Quality::High),
            (251, "acont=original:lang=en-US".into())
        );
    }

    /// Without `xtags`: the track named "original", else the default, else the first listed.
    #[test]
    fn without_xtags_the_name_then_the_default_then_the_first() {
        // Each URL names its track in place of its `xtags`, so the pick can be told apart.
        let untag = |t: &serde_json::Map<String, Value>, url: &mut String| {
            let (head, rest) = url.split_once("&xtags=").unwrap();
            let tail = rest.split_once('&').map_or("", |(_, t)| t);
            *url = format!("{head}&track={}&{tail}", t["id"].as_str().unwrap());
        };
        let track = |body: &str| {
            let p = parse_player_response(body, DUBBED_VIDEO, Quality::High.itags()).unwrap();
            assert!(query_param(&p.url, "xtags").is_none());
            query_param(&p.url, "track").unwrap()
        };
        let body = dubbed(|t, url| {
            untag(t, url);
            t.insert("audioIsDefault".into(), (t["id"] == "ko.10").into());
        });
        assert_eq!(track(&body), "en-US.4", "named original");
        let body = dubbed(|t, url| {
            untag(t, url);
            t.insert("audioIsDefault".into(), (t["id"] == "ko.10").into());
            if t["id"] == "en-US.4" {
                t.insert("displayName".into(), "English (US)".into());
            }
        });
        assert_eq!(track(&body), "ko.10", "the default");
        let body = dubbed(|t, url| {
            untag(t, url);
            t.insert("audioIsDefault".into(), false.into());
            if t["id"] == "en-US.4" {
                t.insert("displayName".into(), "English (US)".into());
            }
        });
        assert_eq!(track(&body), "bn.10", "the first listed");
    }

    #[test]
    fn a_missing_format_names_the_ones_wanted() {
        let skip = |body: &str, q: Quality| match parse_player_response(body, VIDEO, q.itags()) {
            Err(NativeError::Skip(m)) => m,
            other => panic!("{other:?}"),
        };
        let neither = PLAYER
            .replace("\"itag\": 251", "\"itag\": 250")
            .replace("\"itag\": 140", "\"itag\": 139");
        assert_eq!(skip(&neither, Quality::High), "no format 251 or 140");
        let no_140 = PLAYER.replace("\"itag\": 140", "\"itag\": 139");
        assert_eq!(skip(&no_140, Quality::Standard), "no format 140");
    }

    #[test]
    fn answers_that_mean_another_client_or_yt_dlp() {
        let skip = |body: &str| {
            matches!(
                parse_player_response(body, VIDEO, Quality::Standard.itags()),
                Err(NativeError::Skip(_))
            )
        };
        let fail = |body: &str| {
            matches!(
                parse_player_response(body, VIDEO, Quality::Standard.itags()),
                Err(NativeError::Failed(_))
            )
        };
        assert!(skip(
            r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"Playback on other websites has been disabled by the video owner"}}"#
        ));
        assert!(skip(
            r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm your age"}}"#
        ));
        // What a request with a bad config gets too.
        assert!(fail(
            r#"{"playabilityStatus":{"status":"ERROR","reason":"This video is unavailable"}}"#
        ));
        assert!(fail("not json"));
        assert!(
            fail(&PLAYER.replace(VIDEO, "aaaaaaaaaaa")),
            "another video's answer"
        );
        assert!(
            skip(&PLAYER.replace("\"itag\": 140", "\"itag\": 139")),
            "no format 140"
        );
        let preroll = PLAYER.replacen(
            '{',
            r#"{"adPlacements":[{"adPlacementRenderer":{"config":{"adPlacementConfig":{"kind":"AD_PLACEMENT_KIND_START"}}}}],"#,
            1,
        );
        assert!(
            fail(&preroll),
            "a pre-roll of unknown length is left to yt-dlp"
        );
    }

    /// `PLAYER` with `ads` (a JSON member) in front.
    fn with_ads(ads: &str) -> String {
        PLAYER.replacen('{', &format!("{{{ads},"), 1)
    }

    #[test]
    fn a_pre_roll_ad_slot_gates_the_url_until_it_could_be_skipped() {
        let p = parse_player_response(&with_ads(AD_SLOT), VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.gate, Some(Duration::from_secs(5)));
        let (_, s) = p.sig.clone().unwrap();
        let answers = Answers {
            n: HashMap::from([("tbgZJm7jUNULHGjSAEd".into(), "solved-n".into())]),
            sig: HashMap::from([(s, "solved-sig".into())]),
        };
        // As yt-dlp counts it: from the next whole second.
        let now = UNIX_EPOCH + Duration::from_millis(1_794_043_690_250);
        let stream = finish(p, &answers, now).unwrap();
        assert_eq!(
            stream.available_at,
            Some(UNIX_EPOCH + Duration::from_secs(1_794_043_696))
        );
    }

    /// A gate past what the clock can hold (a damaged answer) is left out, without a panic.
    #[test]
    fn a_gate_too_far_ahead_is_left_out() {
        let mut p =
            parse_player_response(&with_ads(AD_SLOT), VIDEO, Quality::High.itags()).unwrap();
        p.gate = Some(Duration::MAX);
        let (_, s) = p.sig.clone().unwrap();
        let answers = Answers {
            n: HashMap::from([("tbgZJm7jUNULHGjSAEd".into(), "solved-n".into())]),
            sig: HashMap::from([(s, "solved-sig".into())]),
        };
        let stream = finish(p, &answers, SystemTime::now()).unwrap();
        assert_eq!(stream.available_at, None);
    }

    #[test]
    fn an_ad_that_cant_be_skipped_gates_the_url_for_its_length() {
        let ads = AD_SLOT.replace(r#""skipOffsetMilliseconds":5000,"#, "");
        let p = parse_player_response(&with_ads(&ads), VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.gate, Some(Duration::from_secs(15)));
    }

    /// A pod of two ads before the song, and an older-style placement: the waits add up.
    #[test]
    fn the_waits_of_every_ad_before_the_song_add_up() {
        let pod = r#""adSlots":[{"adSlotRenderer":{"adSlotMetadata":{"triggerEvent":"SLOT_TRIGGER_EVENT_BEFORE_CONTENT"},"fulfillmentContent":{"fulfilledLayout":{"playerBytesAdLayoutRenderer":{"renderingContent":{"playerBytesSequentialLayoutRenderer":{"sequentialLayouts":[{"playerBytesAdLayoutRenderer":{"renderingContent":{"instreamVideoAdRenderer":{"skipOffsetMilliseconds":5000}}}},{"playerBytesAdLayoutRenderer":{"renderingContent":{"instreamVideoAdRenderer":{"playerVars":"length_seconds=6"}}}}]}}}}}}}],"adPlacements":[{"adPlacementRenderer":{"config":{"adPlacementConfig":{"kind":"AD_PLACEMENT_KIND_START"}},"renderer":{"instreamVideoAdRenderer":{"skipOffsetMilliseconds":2500}}}},{"adPlacementRenderer":{"config":{"adPlacementConfig":{"kind":"AD_PLACEMENT_KIND_END"}},"renderer":{"instreamVideoAdRenderer":{"skipOffsetMilliseconds":9000}}}}]"#;
        let p = parse_player_response(&with_ads(pod), VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.gate, Some(Duration::from_millis(13_500)));
    }

    #[test]
    fn an_answer_without_ads_before_the_song_is_not_gated() {
        let after = AD_SLOT.replace(
            "SLOT_TRIGGER_EVENT_BEFORE_CONTENT",
            "SLOT_TRIGGER_EVENT_LAYOUT_ID_ENTERED",
        );
        let p = parse_player_response(&with_ads(&after), VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.gate, None);
        let p = parse_player_response(PLAYER, VIDEO, Quality::High.itags()).unwrap();
        assert_eq!(p.gate, None);
    }

    #[test]
    fn params_are_replaced_or_added() {
        assert_eq!(
            with_param("https://h/p?a=1&n=x&b=2", "n", "y z"),
            "https://h/p?a=1&n=y%20z&b=2"
        );
        assert_eq!(
            with_param("https://h/p?a=1", "sig", "s"),
            "https://h/p?a=1&sig=s"
        );
        assert_eq!(
            with_param("https://h/p?an=1", "n", "2"),
            "https://h/p?an=1&n=2"
        );
    }
}

#[cfg(test)]
mod proptests {
    use std::time::Duration;

    use proptest::prelude::*;
    use serde_json::{Map, Number, Value};

    use super::{NativeError, Pending, failed, parse_player_response};
    use crate::expiry::{form_value, query_param};
    use crate::lenient::test_support::{
        arb_extra_entries, arb_finite_f64, arb_json_value, arb_tricky_string, arb_unicode_string,
        permute, serialize_entries,
    };

    const TOP_KEYS: &[&str] = &[
        "playabilityStatus",
        "videoDetails",
        "streamingData",
        "playerConfig",
        "adPlacements",
        "adSlots",
    ];
    const DETAILS_KEYS: &[&str] = &["videoId", "lengthSeconds", "title", "keywords"];
    const FORMAT_KEYS: &[&str] = &[
        "itag",
        "drmFamilies",
        "url",
        "signatureCipher",
        "mimeType",
        "averageBitrate",
        "bitrate",
        "contentLength",
        "approxDurationMs",
        "loudnessDb",
        "audioTrack",
    ];

    fn f64_value(x: f64) -> Value {
        Number::from_f64(x).map_or_else(|| Value::Number(0.into()), Value::Number)
    }

    fn val_u64_or_str(v: &Value) -> Option<u64> {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
    }

    fn val_opt_trimmed(v: &Value) -> Option<String> {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    /// Independent reference implementation over `serde_json::Value` (the DOM parser that
    /// the streaming deserializer replaced).
    fn oracle_parse_player_response(
        v: &Value,
        video: &str,
        wanted: &[u32],
    ) -> Result<Pending, NativeError> {
        let Some(root) = v.as_object() else {
            return Err(failed("non-object"));
        };
        let playability = root.get("playabilityStatus").and_then(Value::as_object);
        let status = playability
            .and_then(|s| s.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if status != "OK" {
            let reason = playability
                .and_then(|s| s.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("no reason");
            let m = format!("{status}: {reason}");
            return Err(match status {
                "UNPLAYABLE"
                | "LOGIN_REQUIRED"
                | "AGE_CHECK_REQUIRED"
                | "AGE_VERIFICATION_REQUIRED"
                | "CONTENT_CHECK_REQUIRED" => NativeError::Skip(m),
                _ => failed(m),
            });
        }
        let details = root.get("videoDetails").and_then(Value::as_object);
        if details
            .and_then(|d| d.get("videoId"))
            .and_then(Value::as_str)
            != Some(video)
        {
            return Err(failed("the answer is for another video"));
        }
        let gate = oracle_preroll_gate(root)?;
        let formats: Vec<&Map<String, Value>> = root
            .get("streamingData")
            .and_then(Value::as_object)
            .and_then(|s| s.get("adaptiveFormats"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_object).collect())
            .unwrap_or_default();
        let there: Vec<(u32, &Map<String, Value>)> = wanted
            .iter()
            .filter_map(|&itag| {
                let f = formats
                    .iter()
                    .copied()
                    .filter(|f| f.get("itag").and_then(Value::as_u64) == Some(u64::from(itag)))
                    .min_by_key(|f| oracle_track_rank(f))?;
                Some((itag, f))
            })
            .collect();
        if there.is_empty() {
            let names: Vec<String> = wanted.iter().map(u32::to_string).collect();
            return Err(NativeError::Skip(format!(
                "no format {}",
                names.join(" or ")
            )));
        }
        let (itag, f) = there
            .into_iter()
            .find(|(_, f)| !f.contains_key("drmFamilies"))
            .ok_or_else(|| NativeError::Skip("the stream is DRM-protected".into()))?;
        let (url, sig) = match f.get("url").and_then(Value::as_str) {
            Some(u) => (u.to_string(), None),
            None => {
                let sc = f
                    .get("signatureCipher")
                    .and_then(Value::as_str)
                    .ok_or_else(|| NativeError::NoUrl(format!("format {itag} has no URL")))?;
                let url = form_value(sc, "url").ok_or_else(|| failed("a cipher without a URL"))?;
                let s = form_value(sc, "s").ok_or_else(|| failed("a cipher without s"))?;
                let sp = form_value(sc, "sp").unwrap_or_else(|| "signature".into());
                (url, Some((sp, s)))
            }
        };
        if !url.starts_with("https://") {
            return Err(failed(format!("format {itag}'s URL isn't https")));
        }
        let mime = query_param(&url, "mime")
            .filter(|m| m.contains('/'))
            .or_else(|| {
                f.get("mimeType")
                    .and_then(Value::as_str)
                    .map(|m| m.split(';').next().unwrap_or(m).trim().to_string())
            })
            .unwrap_or_else(|| "audio/mp4".into());
        let kbps = f
            .get("averageBitrate")
            .and_then(val_u64_or_str)
            .or_else(|| f.get("bitrate").and_then(val_u64_or_str))
            .unwrap_or(0);
        let player_loudness = root
            .get("playerConfig")
            .and_then(Value::as_object)
            .and_then(|c| c.get("audioConfig"))
            .and_then(Value::as_object)
            .and_then(|a| a.get("loudnessDb"))
            .and_then(Value::as_f64);
        let fmt_loudness = f.get("loudnessDb").and_then(Value::as_f64);
        let duration = details
            .and_then(|d| d.get("lengthSeconds"))
            .and_then(val_u64_or_str)
            .filter(|s| *s > 0)
            .map(Duration::from_secs)
            .or_else(|| {
                f.get("approxDurationMs")
                    .and_then(val_u64_or_str)
                    .map(Duration::from_millis)
            });
        Ok(Pending {
            itag,
            n: query_param(&url, "n").filter(|n| !n.is_empty()),
            url,
            sig,
            mime,
            bitrate_kbps: u32::try_from(kbps.saturating_add(500) / 1000).unwrap_or(u32::MAX),
            content_length: f.get("contentLength").and_then(val_u64_or_str),
            duration,
            video_title: details
                .and_then(|d| d.get("title"))
                .and_then(val_opt_trimmed),
            first_tag: details
                .and_then(|d| d.get("keywords"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(val_opt_trimmed),
            loudness_db: fmt_loudness.or(player_loudness).map(|db| db as f32),
            gate,
        })
    }

    fn oracle_track_rank(f: &Map<String, Value>) -> u8 {
        let Some(track) = f.get("audioTrack").and_then(Value::as_object) else {
            return 2;
        };
        let url = match f.get("url").and_then(Value::as_str) {
            Some(u) => Some(u.to_string()),
            None => f
                .get("signatureCipher")
                .and_then(Value::as_str)
                .and_then(|sc| form_value(sc, "url")),
        };
        let tagged = url
            .and_then(|u| query_param(&u, "xtags"))
            .is_some_and(|x| x.split(':').any(|t| t == "acont=original"));
        let named = track
            .get("displayName")
            .and_then(Value::as_str)
            .is_some_and(|n| n.to_ascii_lowercase().contains("original"));
        if tagged || named {
            0
        } else if track.get("audioIsDefault").and_then(Value::as_bool) == Some(true) {
            1
        } else {
            2
        }
    }

    fn oracle_preroll_gate(root: &Map<String, Value>) -> Result<Option<Duration>, NativeError> {
        let mut ads: Vec<&Map<String, Value>> = Vec::new();
        let mut unreadable = false;
        if let Some(placements) = root.get("adPlacements").and_then(Value::as_array) {
            for p in placements.iter().filter_map(Value::as_object) {
                let Some(p) = p.get("adPlacementRenderer").and_then(Value::as_object) else {
                    continue;
                };
                let kind = p
                    .get("config")
                    .and_then(Value::as_object)
                    .and_then(|c| c.get("adPlacementConfig"))
                    .and_then(Value::as_object)
                    .and_then(|c| c.get("kind"))
                    .and_then(Value::as_str);
                if kind == Some("AD_PLACEMENT_KIND_START") {
                    match p
                        .get("renderer")
                        .and_then(Value::as_object)
                        .and_then(|r| r.get("instreamVideoAdRenderer"))
                        .and_then(Value::as_object)
                    {
                        Some(ad) => ads.push(ad),
                        None => unreadable = true,
                    }
                }
            }
        }
        if let Some(slots) = root.get("adSlots").and_then(Value::as_array) {
            for s in slots.iter().filter_map(Value::as_object) {
                let Some(s) = s.get("adSlotRenderer").and_then(Value::as_object) else {
                    continue;
                };
                let trigger = s
                    .get("adSlotMetadata")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("triggerEvent"))
                    .and_then(Value::as_str);
                if trigger != Some("SLOT_TRIGGER_EVENT_BEFORE_CONTENT") {
                    continue;
                }
                let before = ads.len();
                if let Some(content) = s
                    .get("fulfillmentContent")
                    .and_then(Value::as_object)
                    .and_then(|f| f.get("fulfilledLayout"))
                    .and_then(Value::as_object)
                    .and_then(|l| l.get("playerBytesAdLayoutRenderer"))
                    .and_then(Value::as_object)
                    .and_then(|r| r.get("renderingContent"))
                    .and_then(Value::as_object)
                {
                    if let Some(ad) = content
                        .get("instreamVideoAdRenderer")
                        .and_then(Value::as_object)
                    {
                        ads.push(ad);
                    }
                    if let Some(seq_layouts) = content
                        .get("playerBytesSequentialLayoutRenderer")
                        .and_then(Value::as_object)
                        .and_then(|r| r.get("sequentialLayouts"))
                        .and_then(Value::as_array)
                    {
                        for l in seq_layouts.iter().filter_map(Value::as_object) {
                            if let Some(ad) = l
                                .get("playerBytesAdLayoutRenderer")
                                .and_then(Value::as_object)
                                .and_then(|r| r.get("renderingContent"))
                                .and_then(Value::as_object)
                                .and_then(|c| c.get("instreamVideoAdRenderer"))
                                .and_then(Value::as_object)
                            {
                                ads.push(ad);
                            }
                        }
                    }
                }
                unreadable |= ads.len() == before;
            }
        }
        let mut gate = Duration::ZERO;
        for ad in ads {
            let skip = ad
                .get("skipOffsetMilliseconds")
                .and_then(Value::as_f64)
                .map(|ms| ms / 1000.0);
            let length = ad
                .get("playerVars")
                .and_then(Value::as_str)
                .and_then(|q| form_value(q, "length_seconds"))
                .and_then(|s| s.parse::<f64>().ok());
            match skip
                .or(length)
                .and_then(|s| Duration::try_from_secs_f64(s).ok())
            {
                Some(wait) => gate = gate.saturating_add(wait),
                None => unreadable = true,
            }
        }
        if unreadable {
            return Err(failed("an ad before the song, of unknown length"));
        }
        Ok((!gate.is_zero()).then_some(gate))
    }

    fn arb_u64_or_str_value() -> BoxedStrategy<Value> {
        prop_oneof![
            any::<u64>().prop_map(|n| Value::Number(n.into())),
            any::<u64>().prop_map(|n| Value::String(n.to_string())),
            arb_tricky_string().prop_map(Value::String),
            arb_json_value(),
        ]
        .boxed()
    }

    fn arb_stream_url() -> BoxedStrategy<String> {
        let opt_mime = prop::option::of(prop::sample::select(vec![
            "audio%2Fwebm",
            "audio%2Fmp4",
            "broken",
        ]));
        let opt_n = prop::option::of(prop::sample::select(vec!["", "nTok123", "abc-XYZ_9"]));
        let opt_xtags = prop::option::of(prop::sample::select(vec![
            "acont%3Doriginal%3Alang%3Den-US",
            "acont%3Doriginal%3Adrc%3D1%3Alang%3Den-US",
            "acont%3Ddubbed-auto%3Alang%3Dzh-TW",
            "acont%3Ddubbed%3Alang%3Dfr",
            "acont%3Doriginalish",
        ]));
        (opt_mime, opt_n, opt_xtags)
            .prop_map(|(mime, n, xtags)| {
                let mut params = vec!["expire=1800000000".to_string()];
                if let Some(m) = mime {
                    params.push(format!("mime={m}"));
                }
                if let Some(nv) = n {
                    params.push(format!("n={nv}"));
                }
                if let Some(x) = xtags {
                    params.push(format!("xtags={x}"));
                }
                format!(
                    "https://rr1.googlevideo.com/videoplayback?{}",
                    params.join("&")
                )
            })
            .boxed()
    }

    fn arb_instream_ad() -> BoxedStrategy<Value> {
        let skip = prop::option::of(prop_oneof![0.0_f64..30_000.0_f64, arb_finite_f64(),]);
        let pvars = prop::option::of(prop_oneof![
            (1_u32..60_u32).prop_map(|s| format!("foo=1&length_seconds={s}")),
            Just("length_seconds=-5".to_string()),
            Just("length_seconds=notnum".to_string()),
            Just("other=1".to_string()),
        ]);
        (skip, pvars)
            .prop_map(|(skip, pvars)| {
                let mut m = Map::new();
                if let Some(ms) = skip {
                    m.insert("skipOffsetMilliseconds".into(), f64_value(ms));
                }
                if let Some(pv) = pvars {
                    m.insert("playerVars".into(), Value::String(pv));
                }
                Value::Object(m)
            })
            .boxed()
    }

    fn arb_ad_placement() -> BoxedStrategy<Value> {
        prop_oneof![
            3 => (
                prop::sample::select(vec!["AD_PLACEMENT_KIND_START", "AD_PLACEMENT_KIND_END"]),
                prop::option::of(arb_instream_ad()),
            )
                .prop_map(|(kind, ad)| {
                    let mut renderer = Map::new();
                    if let Some(ad) = ad {
                        renderer.insert("instreamVideoAdRenderer".into(), ad);
                    }
                    serde_json::json!({
                        "adPlacementRenderer": {
                            "config": { "adPlacementConfig": { "kind": kind } },
                            "renderer": Value::Object(renderer),
                        }
                    })
                }),
            1 => arb_json_value(),
        ]
        .boxed()
    }

    fn arb_ad_slot() -> BoxedStrategy<Value> {
        prop_oneof![
            2 => (
                prop::sample::select(vec![
                    "SLOT_TRIGGER_EVENT_BEFORE_CONTENT",
                    "SLOT_TRIGGER_EVENT_LAYOUT_ID_ENTERED",
                ]),
                prop::option::of(arb_instream_ad()),
                prop::collection::vec(arb_instream_ad(), 0..3),
            )
                .prop_map(|(trigger, direct, seq)| {
                    let mut rc = Map::new();
                    if let Some(ad) = direct {
                        rc.insert("instreamVideoAdRenderer".into(), ad);
                    }
                    if !seq.is_empty() {
                        let layouts: Vec<Value> = seq
                            .into_iter()
                            .map(|ad| {
                                serde_json::json!({
                                    "playerBytesAdLayoutRenderer": {
                                        "renderingContent": { "instreamVideoAdRenderer": ad }
                                    }
                                })
                            })
                            .collect();
                        rc.insert(
                            "playerBytesSequentialLayoutRenderer".into(),
                            serde_json::json!({ "sequentialLayouts": layouts }),
                        );
                    }
                    serde_json::json!({
                        "adSlotRenderer": {
                            "adSlotMetadata": { "triggerEvent": trigger },
                            "fulfillmentContent": {
                                "fulfilledLayout": {
                                    "playerBytesAdLayoutRenderer": {
                                        "renderingContent": Value::Object(rc)
                                    }
                                }
                            }
                        }
                    })
                }),
            1 => arb_json_value(),
        ]
        .boxed()
    }

    fn arb_format() -> BoxedStrategy<Value> {
        let itag = prop::sample::select(vec![251_u64, 140, 250, 139]);
        let drm = prop_oneof![
            4 => Just(None),
            1 => Just(Some(Value::Null)),
            1 => Just(Some(serde_json::json!(["WIDEVINE"]))),
        ];
        let delivery = prop_oneof![
            3 => arb_stream_url().prop_map(|u| (Some(Value::String(u)), None)),
            2 => (
                arb_stream_url(),
                prop::sample::select(vec!["sig", "s", ""]),
                prop::sample::select(vec!["abc123", "xyz%2F9"]),
            )
                .prop_map(|(u, sp, s)| {
                    let encoded_u = u.replace('&', "%26").replace('?', "%3F");
                    let sc = if sp.is_empty() {
                        format!("s={s}&url={encoded_u}")
                    } else {
                        format!("s={s}&sp={sp}&url={encoded_u}")
                    };
                    (None, Some(Value::String(sc)))
                }),
            1 => Just((Some(Value::String("http://insecure.example/x".into())), None)),
            1 => Just((None, Some(Value::String("s=only_sig".into())))),
            1 => Just((None, None)),
        ];
        let mime_type = prop::option::of(prop::sample::select(vec![
            "audio/webm; codecs=\"opus\"",
            "audio/mp4; codecs=\"mp4a.40.2\"",
            "audio/ogg",
        ]));
        let track = prop_oneof![
            3 => Just(None),
            3 => (
                prop::option::of(prop::sample::select(vec![
                    "English (US) original",
                    "ORIGINAL",
                    "英文 (US) (原文)",
                    "Chinese (Taiwan)",
                ])),
                prop::option::of(prop_oneof![
                    any::<bool>().prop_map(Value::Bool),
                    Just(Value::String("true".into())),
                ]),
            )
                .prop_map(|(name, default)| {
                    let mut t = Map::new();
                    if let Some(n) = name {
                        t.insert("displayName".into(), Value::String(n.into()));
                    }
                    if let Some(d) = default {
                        t.insert("audioIsDefault".into(), d);
                    }
                    Some(Value::Object(t))
                }),
            1 => arb_json_value().prop_map(Some),
        ];
        (
            itag,
            drm,
            delivery,
            mime_type,
            prop::option::of(arb_u64_or_str_value()),
            prop::option::of(arb_u64_or_str_value()),
            prop::option::of(arb_u64_or_str_value()),
            prop::option::of(arb_u64_or_str_value()),
            prop::option::of(arb_finite_f64()),
            track,
            arb_extra_entries(FORMAT_KEYS, 3),
        )
            .prop_map(
                |(
                    itag,
                    drm,
                    (url, sc),
                    mime_type,
                    avg_br,
                    br,
                    clen,
                    approx_ms,
                    loudness,
                    track,
                    extra,
                )| {
                    let mut m = Map::new();
                    m.insert("itag".into(), Value::Number(itag.into()));
                    if let Some(d) = drm {
                        m.insert("drmFamilies".into(), d);
                    }
                    if let Some(u) = url {
                        m.insert("url".into(), u);
                    }
                    if let Some(sc) = sc {
                        m.insert("signatureCipher".into(), sc);
                    }
                    if let Some(mt) = mime_type {
                        m.insert("mimeType".into(), Value::String(mt.into()));
                    }
                    if let Some(v) = avg_br {
                        m.insert("averageBitrate".into(), v);
                    }
                    if let Some(v) = br {
                        m.insert("bitrate".into(), v);
                    }
                    if let Some(v) = clen {
                        m.insert("contentLength".into(), v);
                    }
                    if let Some(v) = approx_ms {
                        m.insert("approxDurationMs".into(), v);
                    }
                    if let Some(l) = loudness {
                        m.insert("loudnessDb".into(), f64_value(l));
                    }
                    if let Some(t) = track {
                        m.insert("audioTrack".into(), t);
                    }
                    for (k, v) in extra {
                        m.insert(k, v);
                    }
                    Value::Object(m)
                },
            )
            .boxed()
    }

    fn arb_player_entries(video: &'static str) -> BoxedStrategy<Vec<(String, Value)>> {
        let status = prop_oneof![
            5 => Just("OK"),
            1 => Just("UNPLAYABLE"),
            1 => Just("LOGIN_REQUIRED"),
            1 => Just("AGE_CHECK_REQUIRED"),
            1 => Just("AGE_VERIFICATION_REQUIRED"),
            1 => Just("CONTENT_CHECK_REQUIRED"),
            1 => Just("ERROR"),
        ];
        let playability = (status, prop::option::of(arb_tricky_string())).prop_map(|(st, rsn)| {
            let mut m = Map::new();
            m.insert("status".into(), Value::String(st.into()));
            if let Some(r) = rsn {
                m.insert("reason".into(), Value::String(r));
            }
            Value::Object(m)
        });
        let vid_choice = prop_oneof![
            5 => Just(video.to_string()),
            1 => Just("otherVideo1".to_string()),
        ];
        let details = (
            vid_choice,
            prop::option::of(arb_u64_or_str_value()),
            prop::option::of(arb_tricky_string()),
            prop::option::of(prop::collection::vec(arb_json_value(), 0..4)),
        )
            .prop_map(|(vid, len, title, keywords)| {
                let mut m = Map::new();
                m.insert("videoId".into(), Value::String(vid));
                if let Some(l) = len {
                    m.insert("lengthSeconds".into(), l);
                }
                if let Some(t) = title {
                    m.insert("title".into(), Value::String(t));
                }
                if let Some(kw) = keywords {
                    m.insert("keywords".into(), Value::Array(kw));
                }
                Value::Object(m)
            });
        let formats =
            prop::collection::vec(prop_oneof![3 => arb_format(), 1 => arb_json_value()], 0..5);
        let player_config = prop::option::of(arb_finite_f64()).prop_map(|l| {
            l.map(|db| serde_json::json!({ "audioConfig": { "loudnessDb": f64_value(db) } }))
        });
        let ad_placements = prop::collection::vec(arb_ad_placement(), 0..3);
        let ad_slots = prop::collection::vec(arb_ad_slot(), 0..3);

        (
            playability,
            details,
            formats,
            player_config,
            ad_placements,
            ad_slots,
        )
            .prop_map(|(playability, details, formats, cfg, placements, slots)| {
                let mut entries = vec![
                    ("playabilityStatus".into(), playability),
                    ("videoDetails".into(), details),
                    (
                        "streamingData".into(),
                        serde_json::json!({ "adaptiveFormats": formats }),
                    ),
                ];
                if let Some(c) = cfg {
                    entries.push(("playerConfig".into(), c));
                }
                if !placements.is_empty() {
                    entries.push(("adPlacements".into(), Value::Array(placements)));
                }
                if !slots.is_empty() {
                    entries.push(("adSlots".into(), Value::Array(slots)));
                }
                entries
            })
            .boxed()
    }

    fn assert_pending_invariants(p: &Pending, wanted: &[u32]) -> Result<(), TestCaseError> {
        prop_assert!(
            wanted.contains(&p.itag),
            "itag={} not in {wanted:?}",
            p.itag
        );
        prop_assert!(p.url.starts_with("https://"), "url={}", p.url);
        if let Some(n) = &p.n {
            prop_assert!(!n.is_empty());
        }
        if let Some(title) = &p.video_title {
            prop_assert!(!title.is_empty());
            prop_assert_eq!(title.as_str(), title.trim());
        }
        if let Some(tag) = &p.first_tag {
            prop_assert!(!tag.is_empty());
            prop_assert_eq!(tag.as_str(), tag.trim());
        }
        if let Some(gate) = p.gate {
            prop_assert!(!gate.is_zero());
        }
        Ok(())
    }

    proptest! {
        /// Streaming `parse_player_response` matches the DOM `serde_json::Value` oracle across
        /// playability statuses, video details, formats (direct URL, signatureCipher, DRM),
        /// ads (adPlacements & adSlots), extra unknown keys, and arbitrary key ordering.
        #[test]
        fn parse_player_response_matches_value_oracle(
            mut entries in arb_player_entries("vid12345678"),
            extra in arb_extra_entries(TOP_KEYS, 6),
            swaps in prop::collection::vec(any::<u8>(), 0..32),
            wanted in prop::sample::select(vec![vec![251_u32, 140], vec![140_u32], vec![251_u32]]),
        ) {
            entries.extend(extra);
            let ordered = permute(entries, &swaps);
            let json = serialize_entries(&ordered);

            let got = parse_player_response(&json, "vid12345678", &wanted);
            let dom: Value = serde_json::from_str(&json).expect("valid JSON");
            let expected = oracle_parse_player_response(&dom, "vid12345678", &wanted);

            prop_assert_eq!(&got, &expected);
            if let Ok(pending) = &got {
                assert_pending_invariants(pending, &wanted)?;
            }
        }

        /// Adding arbitrary extra unknown keys (top-level and nested), injecting non-object
        /// junk into `adaptiveFormats`, and permuting key order never changes the `Pending`
        /// parsed from a valid player response.
        #[test]
        fn parse_player_response_ignores_unknown_keys_and_key_order(
            use_cipher in any::<bool>(),
            url in arb_stream_url(),
            itag in prop::sample::select(vec![251_u32, 140]),
            len_secs in prop::option::of(1_u64..100_000_u64),
            len_as_str in any::<bool>(),
            bitrate in prop::option::of(any::<u64>()),
            title in prop::option::of(arb_tricky_string()),
            keywords in prop::collection::vec(arb_tricky_string(), 0..4),
            loudness in prop::option::of(-60.0_f64..20.0_f64),
            skip_ms in prop::option::of(100_u32..30_000_u32),
            top_extra in arb_extra_entries(TOP_KEYS, 6),
            details_extra in arb_extra_entries(DETAILS_KEYS, 4),
            format_extra in arb_extra_entries(FORMAT_KEYS, 4),
            junk_items in prop::collection::vec(
                prop_oneof![
                    Just(Value::Null),
                    any::<bool>().prop_map(Value::Bool),
                    any::<i64>().prop_map(|n| Value::Number(n.into())),
                    arb_tricky_string().prop_map(Value::String),
                    Just(Value::Array(vec![Value::Null])),
                ],
                0..4,
            ),
            swaps in prop::collection::vec(any::<u8>(), 0..32),
        ) {
            let wanted = [251_u32, 140];
            let mut details = vec![("videoId".to_owned(), Value::String("vid12345678".into()))];
            if let Some(secs) = len_secs {
                let v = if len_as_str {
                    Value::String(secs.to_string())
                } else {
                    Value::Number(secs.into())
                };
                details.push(("lengthSeconds".to_owned(), v));
            }
            if let Some(t) = title {
                details.push(("title".to_owned(), Value::String(t)));
            }
            if !keywords.is_empty() {
                details.push((
                    "keywords".to_owned(),
                    Value::Array(keywords.into_iter().map(Value::String).collect()),
                ));
            }

            let mut fmt_entries = vec![("itag".to_owned(), Value::Number(u64::from(itag).into()))];
            if use_cipher {
                let enc = url.replace('&', "%26").replace('?', "%3F");
                fmt_entries.push((
                    "signatureCipher".to_owned(),
                    Value::String(format!("s=sigVal123&sp=sig&url={enc}")),
                ));
            } else {
                fmt_entries.push(("url".to_owned(), Value::String(url)));
            }
            if let Some(br) = bitrate {
                fmt_entries.push(("averageBitrate".to_owned(), Value::Number(br.into())));
            }
            if let Some(db) = loudness {
                fmt_entries.push(("loudnessDb".to_owned(), f64_value(db)));
            }

            let make_obj = |pairs: Vec<(String, Value)>| -> Value {
                Value::Object(pairs.into_iter().collect())
            };

            let mut base_top = vec![
                (
                    "playabilityStatus".to_owned(),
                    serde_json::json!({ "status": "OK" }),
                ),
                ("videoDetails".to_owned(), make_obj(details.clone())),
                (
                    "streamingData".to_owned(),
                    serde_json::json!({ "adaptiveFormats": [make_obj(fmt_entries.clone())] }),
                ),
            ];
            if let Some(ms) = skip_ms {
                base_top.push((
                    "adPlacements".to_owned(),
                    serde_json::json!([{
                        "adPlacementRenderer": {
                            "config": { "adPlacementConfig": { "kind": "AD_PLACEMENT_KIND_START" } },
                            "renderer": {
                                "instreamVideoAdRenderer": { "skipOffsetMilliseconds": ms }
                            }
                        }
                    }]),
                ));
            }

            let clean_json = serialize_entries(&base_top);
            let clean = parse_player_response(&clean_json, "vid12345678", &wanted)
                .expect("valid player response must parse");
            assert_pending_invariants(&clean, &wanted)?;

            let mut p_details = details;
            p_details.extend(details_extra);
            let mut p_fmt = fmt_entries;
            p_fmt.extend(format_extra);
            let mut p_formats = junk_items;
            p_formats.push(make_obj(p_fmt));

            let mut perturbed_top = vec![
                (
                    "playabilityStatus".to_owned(),
                    serde_json::json!({ "status": "OK", "__extra": [1, 2, 3] }),
                ),
                ("videoDetails".to_owned(), make_obj(p_details)),
                (
                    "streamingData".to_owned(),
                    serde_json::json!({ "adaptiveFormats": p_formats, "__extra": true }),
                ),
            ];
            if let Some(ms) = skip_ms {
                perturbed_top.push((
                    "adPlacements".to_owned(),
                    serde_json::json!([
                        null,
                        42,
                        {
                            "adPlacementRenderer": {
                                "config": { "adPlacementConfig": { "kind": "AD_PLACEMENT_KIND_START" } },
                                "renderer": {
                                    "instreamVideoAdRenderer": {
                                        "skipOffsetMilliseconds": ms,
                                        "__ignored": { "nested": [true, null] }
                                    }
                                }
                            }
                        }
                    ]),
                ));
            }
            perturbed_top.extend(top_extra);
            let ordered = permute(perturbed_top, &swaps);
            let perturbed_json = serialize_entries(&ordered);
            let perturbed = parse_player_response(&perturbed_json, "vid12345678", &wanted);

            prop_assert_eq!(perturbed, Ok(clean));
        }

        /// Arbitrary JSON values never panic `parse_player_response`, and objects match the
        /// DOM oracle while non-objects return `NativeError::Failed`.
        #[test]
        fn parse_player_response_handles_arbitrary_json_values(val in arb_json_value()) {
            let wanted = [251_u32, 140];
            let json = serde_json::to_string(&val).unwrap();
            let got = parse_player_response(&json, "vid12345678", &wanted);
            let dom: Value = serde_json::from_str(&json).unwrap();
            if dom.is_object() {
                prop_assert_eq!(&got, &oracle_parse_player_response(&dom, "vid12345678", &wanted));
                if let Ok(pending) = &got {
                    assert_pending_invariants(pending, &wanted)?;
                }
            } else {
                prop_assert!(matches!(got, Err(NativeError::Failed(_))));
            }
        }

        /// Of a format the answer has once per audio track, the original track's is picked
        /// wherever it's listed and whichever track is the default; with no track marked
        /// original, the default's; with neither, the first listed.
        #[test]
        fn the_original_track_is_picked_wherever_it_is_listed(
            dubs in 1_usize..6,
            at in any::<prop::sample::Index>(),
            defaults in prop::collection::vec(any::<bool>(), 6),
            marked in prop::sample::select(vec!["xtags", "name", "none"]),
        ) {
            let n = dubs + 1;
            let original = at.index(n);
            let formats: Vec<Value> = (0..n)
                .map(|i| {
                    let mine = i == original;
                    let xtags = match (mine, marked) {
                        (true, "xtags") => "acont%3Doriginal%3Alang%3Den-US",
                        (true, _) => "lang%3Den-US",
                        (false, _) => "acont%3Ddubbed-auto%3Alang%3Dzh-TW",
                    };
                    let name = if mine && marked == "name" {
                        "English (US) original"
                    } else {
                        "Chinese (Taiwan)"
                    };
                    serde_json::json!({
                        "itag": 251,
                        "url": format!("https://rr1.googlevideo.com/videoplayback?track={i}&xtags={xtags}"),
                        "audioTrack": { "displayName": name, "audioIsDefault": defaults[i] },
                    })
                })
                .collect();
            let body = serde_json::json!({
                "playabilityStatus": { "status": "OK" },
                "videoDetails": { "videoId": "vid12345678" },
                "streamingData": { "adaptiveFormats": formats },
            })
            .to_string();
            let p = parse_player_response(&body, "vid12345678", &[251, 140]).unwrap();
            let got: usize = query_param(&p.url, "track").unwrap().parse().unwrap();
            let want = if marked == "none" {
                (0..n).find(|&i| defaults[i]).unwrap_or(0)
            } else {
                original
            };
            prop_assert_eq!(got, want);
        }

        /// Arbitrary Unicode strings never panic `parse_player_response`.
        #[test]
        fn parse_player_response_arbitrary_text_never_panics(input in arb_unicode_string()) {
            let wanted = [251_u32, 140];
            if let Ok(pending) = parse_player_response(&input, "vid12345678", &wanted) {
                assert_pending_invariants(&pending, &wanted)?;
            }
        }
    }

    #[test]
    fn positional_array_rejected_and_huge_bitrate_saturates() {
        // A positional JSON array mimicking PlayerResponse's field order must be rejected.
        let arr = r#"[{"status":"OK"},{"videoId":"vid12345678"},{"adaptiveFormats":[{"itag":140,"url":"https://rr1.googlevideo.com/videoplayback"}]}]"#;
        assert!(matches!(
            parse_player_response(arr, "vid12345678", &[140]),
            Err(NativeError::Failed(_))
        ));
        // u64::MAX bitrate must not panic on `+ 500` overflow.
        let huge_br = format!(
            r#"{{"playabilityStatus":{{"status":"OK"}},"videoDetails":{{"videoId":"vid12345678"}},"streamingData":{{"adaptiveFormats":[{{"itag":140,"url":"https://rr1.googlevideo.com/videoplayback","averageBitrate":{}}}]}}}}"#,
            u64::MAX
        );
        let parsed = parse_player_response(&huge_br, "vid12345678", &[140]).unwrap();
        assert_eq!(parsed.bitrate_kbps, u32::MAX);
    }
}
