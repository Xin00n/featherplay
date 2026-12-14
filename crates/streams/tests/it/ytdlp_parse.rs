use std::time::{Duration, SystemTime, UNIX_EPOCH};

use featherplay_streams::{ResolveError, classify_failure, parse_ytdlp_json};

const FIXTURE_140: &str = include_str!("../fixtures/ytdlp_140.json");
const UNAVAILABLE_STDERR: &str = include_str!("../fixtures/unavailable.stderr.txt");
/// yt-dlp 2026.12.06's `-J` for `_ArzSEWJVcE`, an English podcast with automatic dubs (issue
/// #37), cut to two of its 251 tracks: each track's format is `251-<n>`, and the one selected
/// is the original's.
const FIXTURE_DUBBED: &str = include_str!("../fixtures/ytdlp_dubbed.json");

/// A format of one of several audio tracks (`251-12`) reads as its itag.
#[test]
fn parse_reads_a_tracks_format_as_its_itag() {
    let now = UNIX_EPOCH + Duration::from_secs(1_796_923_000);
    let s = parse_ytdlp_json(FIXTURE_DUBBED, now).expect("fixture parses");
    assert_eq!((s.itag, s.mime.as_str()), (251, "audio/webm"));
    assert!(
        s.url.contains("xtags=acont%3Doriginal"),
        "the original track's URL"
    );
    let mut v: serde_json::Value = serde_json::from_str(FIXTURE_DUBBED).unwrap();
    v["url"] = "https://media.example.invalid/videoplayback?expire=1".into();
    let s = parse_ytdlp_json(&v.to_string(), now).expect("parses");
    assert_eq!(s.itag, 251, "from the format id alone");
}

#[test]
fn parse_picks_requested_format() {
    let now = UNIX_EPOCH + Duration::from_secs(1_793_021_330);
    let s = parse_ytdlp_json(FIXTURE_140, now).expect("fixture parses");
    assert_eq!(s.itag, 140);
    assert_eq!(s.mime, "audio/mp4");
    assert_eq!(s.bitrate_kbps, 130);
    assert_eq!(s.content_length, Some(6_953_417));
    assert_eq!(s.duration, Some(Duration::from_secs(430)));
    assert_eq!(
        s.expires_at,
        UNIX_EPOCH + Duration::from_secs(1_793_042_928)
    );
    assert_eq!(
        s.available_at,
        Some(UNIX_EPOCH + Duration::from_secs(1_793_021_334))
    );
    // The scrobbler's alternates: for a song, the tags start with the artist.
    assert_eq!(s.video_title.as_deref(), Some("Around the World"));
    assert_eq!(s.first_tag.as_deref(), Some("Daft Punk"));
    assert!(
        s.url.contains("itag=140"),
        "url is the selected format's, not another one"
    );
}

/// An `available_at` past what the clock can hold is left out, without a panic.
#[test]
fn parse_leaves_out_a_gate_too_far_ahead() {
    let mut v: serde_json::Value = serde_json::from_str(FIXTURE_140).unwrap();
    v["available_at"] = u64::MAX.into();
    let now = UNIX_EPOCH + Duration::from_secs(1_793_021_330);
    let s = parse_ytdlp_json(&v.to_string(), now).expect("parses");
    assert_eq!(s.available_at, None);
}

#[test]
fn parse_unavailable_maps_error() {
    // yt-dlp -J prints `null` and exits 1 for an unavailable video.
    assert!(
        matches!(classify_failure(1, UNAVAILABLE_STDERR), ResolveError::Unavailable(m) if m.contains("unavailable"))
    );
    assert!(matches!(
        parse_ytdlp_json("null", SystemTime::now()),
        Err(ResolveError::Unavailable(_))
    ));
    // Anything else is a tool failure, which earns an update and a retry.
    let bot = "ERROR: [youtube] x: Sign in to confirm you're not a bot";
    assert!(matches!(
        classify_failure(1, bot),
        ResolveError::ToolFailed { code: 1, .. }
    ));
}

/// High quality picked Opus: the mime is WebM's, from the URL or else from the extension.
#[test]
fn parse_reports_webm_for_format_251() {
    let now = SystemTime::now();
    let json =
        |url: &str| format!(r#"{{"format_id":"251","ext":"webm","abr":135.2,"url":"{url}"}}"#);
    let s = parse_ytdlp_json(
        &json("https://media.example.invalid/videoplayback?itag=251&mime=audio%2Fwebm"),
        now,
    )
    .unwrap();
    assert_eq!(
        (s.itag, s.mime.as_str(), s.bitrate_kbps),
        (251, "audio/webm", 135)
    );
    let s = parse_ytdlp_json(
        &json("https://media.example.invalid/videoplayback?itag=251"),
        now,
    )
    .unwrap();
    assert_eq!(s.mime, "audio/webm");
}
