use std::time::{Duration, SystemTime, UNIX_EPOCH};

use featherplay_integrations::NowPlaying;
use featherplay_integrations::discord::{self, art_url, card, play_label, timeline, truncate_utf8};
use featherplay_store::{DiscordOptions, DiscordStatusText, DiscordTime};
use proptest::prelude::*;

fn read_at() -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(1_700_000_000_000)
}

fn playing() -> NowPlaying {
    NowPlaying {
        track_id: Some("vid123".into()),
        title: "Windowlicker".into(),
        artist: "Aphex Twin".into(),
        artist_id: Some("UCartist".into()),
        album: Some("Windowlicker EP".into()),
        album_id: Some("MPREb_album".into()),
        art_url: Some("https://lh3.googleusercontent.com/cover=w544-h544".into()),
        playing: true,
        position: Duration::from_secs(10),
        duration: Some(Duration::from_secs(100)),
        speed: 1.0,
    }
}

#[test]
fn discord_card_defaults_show_the_bar_links_and_button() {
    let c = card(&playing(), read_at(), &DiscordOptions::default());
    assert_eq!(c.details, "Windowlicker");
    assert_eq!(c.state.as_deref(), Some("Aphex Twin"));
    assert_eq!(c.start, Some(1_699_999_990_000));
    assert_eq!(c.end, Some(1_700_000_090_000));
    assert_eq!(
        c.details_url.as_deref(),
        Some("https://music.youtube.com/watch?v=vid123")
    );
    assert_eq!(
        c.state_url.as_deref(),
        Some("https://music.youtube.com/channel/UCartist")
    );
    assert_eq!(
        c.image_url.as_deref(),
        Some("https://music.youtube.com/browse/MPREb_album")
    );
    assert_eq!(c.image_text.as_deref(), Some("Windowlicker EP"));
    assert_eq!(c.status_text, DiscordStatusText::Title);
    assert_eq!(
        c.button,
        Some((
            play_label().to_string(),
            "https://music.youtube.com/watch?v=vid123".to_string()
        ))
    );
}

#[test]
fn discord_card_time_can_be_elapsed_only_or_hidden() {
    let elapsed = DiscordOptions {
        time: DiscordTime::Elapsed,
        ..Default::default()
    };
    let c = card(&playing(), read_at(), &elapsed);
    assert_eq!((c.start, c.end), (Some(1_699_999_990_000), None));

    let off = DiscordOptions {
        time: DiscordTime::Off,
        ..Default::default()
    };
    let c = card(&playing(), read_at(), &off);
    assert_eq!((c.start, c.end), (None, None));

    // Paused: no time whatever the choice, and the cover says so.
    let paused = NowPlaying {
        playing: false,
        ..playing()
    };
    for time in [DiscordTime::Bar, DiscordTime::Elapsed, DiscordTime::Off] {
        let o = DiscordOptions {
            time,
            ..Default::default()
        };
        let c = card(&paused, read_at(), &o);
        assert_eq!((c.start, c.end), (None, None), "{time:?}");
        assert_eq!(c.image_text.as_deref(), Some(discord::paused()));
    }
}

#[test]
fn discord_status_text_follows_the_choice() {
    // What Discord's member list shows next to the user: the app's name, the state line
    // (artist) or the details line (title), as `status_display_type` 0, 1 or 2.
    for (choice, sent_as) in [
        (DiscordStatusText::App, 0),
        (DiscordStatusText::Artist, 1),
        (DiscordStatusText::Title, 2),
    ] {
        let o = DiscordOptions {
            status_text: choice,
            ..Default::default()
        };
        let c = card(&playing(), read_at(), &o);
        let sent = serde_json::to_value(discord::activity(&c)).expect("activity as JSON");
        assert_eq!(sent["status_display_type"], sent_as, "{choice:?}");
        // The lines themselves stay: title above, artist below.
        assert_eq!(c.details, "Windowlicker");
        assert_eq!(c.state.as_deref(), Some("Aphex Twin"));
    }
}

#[test]
fn discord_card_links_and_button_can_be_hidden() {
    let o = DiscordOptions {
        links: false,
        play_button: false,
        ..Default::default()
    };
    let c = card(&playing(), read_at(), &o);
    assert_eq!(
        (c.details_url, c.state_url, c.image_url),
        (None, None, None)
    );
    assert_eq!(c.button, None);
    // The cover itself stays.
    assert!(c.image.is_some());

    let button_only = DiscordOptions {
        links: false,
        ..Default::default()
    };
    assert!(card(&playing(), read_at(), &button_only).button.is_some());
}

#[test]
fn discord_activity_sends_the_play_song_button() {
    // What goes down the pipe: Discord draws the button from `buttons` (for others only;
    // it hides an activity's buttons from its own user).
    let c = card(&playing(), read_at(), &DiscordOptions::default());
    let sent = serde_json::to_value(discord::activity(&c)).expect("activity as JSON");
    assert_eq!(
        sent["buttons"],
        serde_json::json!([{
            "label": play_label(),
            "url": "https://music.youtube.com/watch?v=vid123",
        }])
    );
    assert_eq!(sent["type"], 2, "a Listening activity");

    let off = DiscordOptions {
        play_button: false,
        ..Default::default()
    };
    let sent = serde_json::to_value(discord::activity(&card(&playing(), read_at(), &off)))
        .expect("activity as JSON");
    assert!(sent.get("buttons").is_none(), "{sent}");
}

#[test]
fn discord_card_pads_short_and_drops_empty_fields() {
    let np = NowPlaying {
        title: "X".into(),
        artist: "  ".into(),
        track_id: None,
        ..playing()
    };
    let c = card(&np, read_at(), &DiscordOptions::default());
    assert_eq!(c.details.chars().count(), 2);
    assert!(c.details.starts_with('X'));
    assert_eq!(c.state, None);
    // No song id: no link and no button.
    assert_eq!((c.details_url, c.button), (None, None));
}

#[test]
fn discord_truncates_on_char_boundary() {
    let e = "é".repeat(100);
    assert_eq!(truncate_utf8(&e, 128).len(), 128);

    let cjk = "日本".repeat(50);
    let cut = truncate_utf8(&cjk, 128);
    assert!(cut.len() <= 128);
    assert!(cjk.is_char_boundary(cut.len()));
    assert!(cut.chars().all(|c| c == '日' || c == '本'));
    assert_eq!(cut.len(), 126);

    assert_eq!(truncate_utf8("short", 128), "short");
}

#[test]
fn discord_timeline_runs_from_the_position() {
    let secs = |s: u64| Some(Duration::from_secs(s));
    // (case, position in ms, duration, speed, playing, the bar's start and end)
    let cases = [
        // "00:05 ━━━ 02:27": started 5.25 s before the read, ends 147 s after the start.
        (
            "playing",
            5_250,
            secs(147),
            1.0,
            true,
            Some((1_699_999_994_750, 1_700_000_141_750)),
        ),
        (
            "a seek moves both ends",
            60_000,
            secs(147),
            1.0,
            true,
            Some((1_699_999_940_000, 1_700_000_087_000)),
        ),
        // 10 s into a 100 s song is 5 s of listening, with 45 s to go.
        (
            "at 2x the bar ends when the song does",
            10_000,
            secs(100),
            2.0,
            true,
            Some((1_699_999_995_000, 1_700_000_045_000)),
        ),
        ("paused: no bar", 5_250, secs(147), 1.0, false, None),
        ("no duration: no bar", 5_250, None, 1.0, true, None),
    ];
    for (case, position, duration, speed, playing, bar) in cases {
        let np = NowPlaying {
            playing,
            position: Duration::from_millis(position),
            duration,
            speed,
            ..Default::default()
        };
        assert_eq!(timeline(&np, read_at()), bar, "{case}");
    }
}

#[test]
fn discord_art_url_preserves_ytimg_and_googleusercontent_urls_up_to_256_bytes() {
    let sd = "https://i.ytimg.com/vi/dQw4w9WgXcQ/sddefault.jpg?sqp=-oaymwEWCJADEOEBIAQqCghqEJQEGHgg6AJIWg&rs=AMzJL3k0123456789abcdef0123456789a";
    let hq = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg?sqp=-oaymwEWCJADEOEBIAQqCghqEJQEGHgg6AJIWg&rs=AMzJL3k0123456789abcdef0123456789a";
    assert_eq!(sd.len(), 129);
    assert_eq!(hq.len(), 129);
    assert_eq!(art_url(sd).as_deref(), Some(sd));
    assert_eq!(art_url(hq).as_deref(), Some(hq));

    let yt3 = format!(
        "https://yt3.googleusercontent.com/{}=w544-h544-l90-rj",
        "a".repeat(83)
    );
    assert!((130..=136).contains(&yt3.len()), "len={}", yt3.len());
    assert_eq!(art_url(&yt3).as_deref(), Some(yt3.as_str()));
}

#[test]
fn discord_art_url_shortens_overlong_urls_or_drops_them() {
    let ytimg_base = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg";
    let ytimg_long = format!("{ytimg_base}?sqp={}&rs=AMzJL3", "a".repeat(220));
    assert!(ytimg_long.len() > 256);
    assert_eq!(art_url(&ytimg_long).as_deref(), Some(ytimg_base));

    let ytimg_base_too_long = format!(
        "https://i.ytimg.com/vi/{}/hqdefault.jpg?sqp=1",
        "a".repeat(240)
    );
    assert_eq!(art_url(&ytimg_base_too_long), None);

    let guc_base_fits = format!("https://yt3.googleusercontent.com/{}", "a".repeat(211));
    let guc_long_fits = format!("{guc_base_fits}=w544-h544-l90-rj");
    assert_eq!(guc_long_fits.len(), 262);
    let expected = format!("{guc_base_fits}=w544-h544");
    assert_eq!(expected.len(), 255);
    assert_eq!(art_url(&guc_long_fits).as_deref(), Some(expected.as_str()));

    let guc_base_too_long = format!("https://yt3.googleusercontent.com/{}", "a".repeat(213));
    let guc_still_too_long = format!("{guc_base_too_long}=w544-h544-l90-rj");
    assert_eq!(guc_still_too_long.len(), 264);
    assert_eq!(art_url(&guc_still_too_long), None);
}

#[test]
fn discord_art_url_rejects_invalid_urls() {
    for bad in [
        "",
        "http://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg",
        "//lh3.googleusercontent.com/cover=w544-h544",
        "https://",
        "https://lh3.googleusercontent.com/cover with space",
        "https://lh3.googleusercontent.com/cover\n",
        "https://lh3.googleusercontent.com/cover\t",
        "https://lh3.googleusercontent.com/cover\x00",
        "https://lh3.googleusercontent.com/cover\x7f",
    ] {
        assert_eq!(art_url(bad), None, "expected None for {bad:?}");
    }
}

#[test]
fn discord_card_falls_back_to_ytimg_for_missing_or_invalid_art() {
    let opts = DiscordOptions::default();

    let no_art = NowPlaying {
        track_id: Some("dQw4w9WgXcQ".into()),
        art_url: None,
        ..playing()
    };
    assert_eq!(
        card(&no_art, read_at(), &opts).image.as_deref(),
        Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg")
    );

    let bad_art = NowPlaying {
        track_id: Some("ab_-12CD".into()),
        art_url: Some("http://insecure.example/cover.jpg".into()),
        ..playing()
    };
    assert_eq!(
        card(&bad_art, read_at(), &opts).image.as_deref(),
        Some("https://i.ytimg.com/vi/ab_-12CD/hqdefault.jpg")
    );

    for bad_id in [
        None,
        Some(""),
        Some("vid/123"),
        Some("vid?foo=1"),
        Some("vid#frag"),
        Some("vid..123"),
    ] {
        let np = NowPlaying {
            track_id: bad_id.map(str::to_string),
            art_url: None,
            ..playing()
        };
        assert_eq!(
            card(&np, read_at(), &opts).image,
            None,
            "expected None for track_id={bad_id:?}"
        );
    }

    let overlong_id = NowPlaying {
        track_id: Some("a".repeat(230)),
        art_url: None,
        ..playing()
    };
    assert_eq!(card(&overlong_id, read_at(), &opts).image, None);
}

const URL_TOKEN_CHARS: &[char] = &[
    'a', 'b', 'c', 'd', 'e', 'f', '0', '1', '2', '3', 'A', 'B', 'Z', '-', '_',
];

fn token_strategy(min: usize, max: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(URL_TOKEN_CHARS), min..=max)
        .prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    #[test]
    fn art_url_arbitrary_input_invariants_and_idempotence(
        s in prop_oneof![
            any::<String>(),
            any::<String>().prop_map(|rest| format!("https://{rest}")),
        ]
    ) {
        let valid_short = s.starts_with("https://")
            && s.len() > "https://".len()
            && s.len() <= 256
            && !s.bytes().any(|b| b <= b' ' || b == 0x7f);

        let res = art_url(&s);
        if valid_short {
            prop_assert_eq!(res.as_deref(), Some(s.as_str()));
        }
        if let Some(out) = res {
            prop_assert!(out.starts_with("https://"));
            prop_assert!(out.len() > "https://".len());
            prop_assert!(out.len() <= 256);
            prop_assert!(!out.bytes().any(|b| b <= b' ' || b == 0x7f));
            prop_assert_eq!(art_url(&out), Some(out));
        }
    }

    #[test]
    fn art_url_structured_ytimg_urls(
        id in token_strategy(1, 32),
        variant in prop::sample::select(&["hqdefault.jpg", "sddefault.jpg", "maxresdefault.jpg"][..]),
        query in prop_oneof![
            Just(String::new()),
            token_strategy(10, 120).prop_map(|q| format!("?sqp={q}&rs=AMzJL3")),
            token_strategy(200, 320).prop_map(|q| format!("?sqp={q}&rs=AMzJL3")),
        ]
    ) {
        let base = format!("https://i.ytimg.com/vi/{id}/{variant}");
        let url = format!("{base}{query}");
        let out = art_url(&url).expect("valid ytimg base always fits within 256 bytes");
        prop_assert!(out.starts_with("https://i.ytimg.com/vi/"));
        prop_assert!(out.len() <= 256);
        prop_assert!(!out.bytes().any(|b| b <= b' ' || b == 0x7f));
        prop_assert_eq!(art_url(&out), Some(out.clone()));
        if url.len() <= 256 {
            prop_assert_eq!(out, url);
        } else {
            prop_assert_eq!(out, base);
        }
    }

    #[test]
    fn art_url_structured_googleusercontent_urls(
        host in prop::sample::select(&["yt3.googleusercontent.com", "lh3.googleusercontent.com"][..]),
        path in prop_oneof![
            token_strategy(20, 120),
            token_strategy(190, 235),
        ],
        size_opts in prop::sample::select(&["w544-h544", "w226-h226", "s512"][..]),
        extra_opts in prop::sample::select(&["", "-l90-rj", "-l90-rj-mo-c0x00ffffff-no"][..]),
    ) {
        let base = format!("https://{host}/{path}");
        let url = format!("{base}={size_opts}{extra_opts}");
        let shortened = format!("{base}={size_opts}");
        let res = art_url(&url);

        if url.len() <= 256 {
            prop_assert_eq!(res.as_deref(), Some(url.as_str()));
        } else if shortened.len() <= 256 {
            prop_assert_eq!(res.as_deref(), Some(shortened.as_str()));
        } else {
            prop_assert_eq!(res.as_deref(), None);
        }

        if let Some(out) = res {
            prop_assert!(out.starts_with("https://"));
            prop_assert!(out.len() <= 256);
            prop_assert!(!out.bytes().any(|b| b <= b' ' || b == 0x7f));
            prop_assert_eq!(art_url(&out), Some(out));
        }
    }
}
