use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{DesktopLyrics, Paths, WindowPlace, atomic};

/// The settings file layout this build writes. Raise it with each change that needs a
/// migration, and add that step to `MIGRATIONS`.
pub const SCHEMA: u32 = 2;

/// User settings, stored in `config/settings.toml`. Missing keys and values of the wrong
/// type take their defaults (see `load`); unknown keys are ignored, and dropped on save,
/// unless the file comes from a newer featherplay (see `save`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The layout of the file: [`SCHEMA`] for this build. A file without it is 0, from
    /// 0.1.0. `load` migrates older files; a newer file loads what this build knows.
    pub schema: u32,
    /// What the window's close button does.
    #[serde(deserialize_with = "lenient")]
    pub close_action: CloseAction,
    /// The one-time "still playing in the tray" notice has been shown.
    pub tray_notice_shown: bool,
    pub notifications: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkeys: Option<Hotkeys>,
    /// "Quick search from anywhere" (Settings > Window, off by default): `quick_search_key`
    /// opens the quick search box over any app. A value that isn't a bool loads as off.
    #[serde(deserialize_with = "lenient")]
    pub quick_search: bool,
    /// The quick search's key, e.g. `"Ctrl+Alt+K"` (`QUICK_SEARCH_KEY`); kept while the
    /// switch is off. A value that isn't text loads as "", which the app takes as the
    /// default, as it does any text that isn't a key it can use.
    #[serde(deserialize_with = "lenient")]
    pub quick_search_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_device: Option<String>,
    pub volume: f32,
    /// The Up next panel was open when the app last ran.
    pub queue_open: bool,
    /// Now playing's side panel (Up next and Related) shows; hidden with the bar's Up next
    /// button there.
    pub nowplaying_side_open: bool,
    /// The sidebar folded to its icon rail by the user (the sidebar toggle, Ctrl+B), at any
    /// width; off (the full sidebar where it fits) by default.
    pub sidebar_collapsed: bool,
    /// The player bar's visualizer, on the bar's floor: off (the default), bars rising with the
    /// spectrum, or the waveform as a line (Settings › Window › Player bar visualizer).
    #[serde(deserialize_with = "lenient")]
    pub bar_visualizer: BarVisualizer,
    /// Scrobbling as a whole (Pear's Scrobbler "Enabled"); each service has its own switch.
    pub scrobbling: bool,
    pub lastfm_enabled: bool,
    pub listenbrainz_enabled: bool,
    pub scrobble_other_media: bool,
    /// Send the video's own title instead of YouTube Music's (Pear's "Use alternative titles").
    pub alternative_titles: bool,
    /// Send the video's first tag as the artist (Pear's "Use alternative artists").
    pub alternative_artists: bool,
    pub sponsorblock: bool,
    pub discord: bool,
    pub prefer_song_versions: bool,
    pub skip_non_music_in_radio: bool,
    /// The accent: from the current cover (the default), or a fixed colour.
    #[serde(deserialize_with = "lenient")]
    pub accent: Accent,
    /// The colour the user picked for `Accent::Custom`, kept while another accent is in use
    /// so it comes back when Custom is picked again. Stored as `"#RRGGBB"`.
    #[serde(deserialize_with = "lenient")]
    pub custom_accent: AccentColour,
    /// Under a colour theme, the accent is the theme's own ("From the theme"), on by default and
    /// whenever a theme is picked from the Default; `accent` stays the user's choice, shown
    /// again under the Default or once another accent is picked. A value that isn't a bool
    /// loads as on.
    #[serde(deserialize_with = "lenient_true")]
    pub theme_accent: bool,
    /// Light or dark. Dark by default, also for files written before the setting existed.
    /// A colour theme (`colour_theme`) other than the default brings its own.
    pub theme: ThemeMode,
    /// The colour theme: the default greys, or a palette (Catppuccin, Dracula, Nord,
    /// Gruvbox) that sets every colour, light or dark with it.
    #[serde(deserialize_with = "lenient")]
    pub colour_theme: ColourTheme,
    /// The theme file `ColourTheme::Custom` uses: its name in the themes folder
    /// (`Paths::themes`), without `.toml`. Kept while another theme is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_theme: Option<String>,
    /// How the Discord activity looks and when it's cleared; used while `discord` is on.
    pub discord_options: DiscordOptions,
    /// The YouTube Music identity the app acts as, picked in the account menu: the key
    /// `featherplay_ytm::Identity::key` gives ("2", or "0/<page id>" for a brand account).
    /// Not secret, and no names. `None` is the identity the cookies were signed in with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// "Add what I play to my history" (Settings > Account, on by default): signed in, a song
    /// that really plays is reported to the account as the web player reports it, so its
    /// history and recommendations learn from it. Off, nothing is sent.
    pub play_history: bool,
    /// The browser the sign-in page's "Use Microsoft Edge" row last opened or was switched
    /// to: "edge", "chrome", "brave" or "vivaldi". `None` (the default) is Windows' default
    /// browser when it's one of them. A name this build doesn't know, or a browser that's
    /// no longer installed, is passed over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_browser: Option<String>,
    /// Lyrics show at all (on by default): the Lyrics toggles and tab, and their lookups.
    pub lyrics: bool,
    /// The lyrics view looks up synced lyrics on LRCLIB (on by default); off, it shows only
    /// the music service's own lyrics (timed for some songs).
    pub lyrics_lrclib: bool,
    /// The lyrics view looks up lyrics timed by the word on Unison (by the song's video ID)
    /// and Lyrictified (by its title). Off by default; off, neither server is asked.
    pub lyrics_word_timed: bool,
    /// Show a translation under each lyric line. Off by default; while on, lyrics
    /// shown for a new song are sent to Google Translate.
    pub lyrics_translation: bool,
    /// The language lyrics are translated into, kept even while translation is off:
    /// [`TRANSLATION_FOLLOWS_APP`] (the default) for the language the app shows, `"en"`, or a
    /// bundled app language's code (`"pt-BR"`). Anything else, such as a code no longer
    /// bundled, loads as it is and follows the app.
    #[serde(deserialize_with = "lenient")]
    pub lyrics_translation_target: String,
    /// Show a Latin-script rendering under lyric lines written in another script. Off by
    /// default; while on, those lines are sent to Google Translate for romanization.
    pub lyrics_romanization: bool,
    /// Desktop lyrics: the strip above other apps, and how it was left.
    #[serde(deserialize_with = "lenient")]
    pub desktop_lyrics: DesktopLyrics,
    /// The mini player opens expanded to its synced-lyrics view (off by default).
    #[serde(deserialize_with = "lenient")]
    pub mini_lyrics: bool,
    /// Library's card tabs (Playlists, Albums, Artists) show a list instead of the card grid
    /// (off by default).
    #[serde(deserialize_with = "lenient")]
    pub library_list_view: bool,
    /// When a list (not a radio) runs out with Repeat off, play on with a radio of its last
    /// track (on by default); off, the list restarts from the top.
    pub autoplay: bool,
    /// What each identity pinned to the top of the sidebar's list, by identity key (as
    /// `identity`; "" for the cookies' own), newest pin first: `"playlist:<id>"`,
    /// `"album:<id>"` or `"artist:<id>"`. Ids only, no names.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, Vec<String>>,
    /// Ask GitHub once a day whether a newer featherplay is out (on by default). Off, the
    /// app doesn't contact GitHub about its own releases at all.
    pub check_for_updates: bool,
    /// When a newer release is out and this is the installed copy, download its setup in
    /// the background, check its sha256, and offer "Restart to update" (on by default).
    /// Used only while `check_for_updates` is on; off, a newer release is only announced.
    pub install_updates: bool,
    /// The local API for overlays and scripts (Settings > Local API), off by default. Its
    /// token is in Credential Manager, not here.
    pub local_api: bool,
    /// The local API's port. A value that isn't a port from `LOCAL_API_MIN_PORT` up loads as
    /// `LOCAL_API_PORT`, so one bad value doesn't reset the file.
    #[serde(deserialize_with = "lenient_port")]
    pub local_api_port: u16,
    /// The endpoint of Pear's Amuse plugin, for the Amuse widget (Settings > Local API), off
    /// by default. It has no token and its own port, 9863, as Pear's.
    pub amuse: bool,
    /// The language picked in Settings > Window: `"system"` (the default) for the system's
    /// language when featherplay has it and English otherwise, `"en"` for English, or a
    /// bundled language's code (`"de"`). Anything else, such as the "" older versions wrote
    /// for the default or a code no longer bundled, loads as it is and follows the system.
    pub language: String,
    /// How many percent of the volume slider a mouse-wheel notch and the Up and Down keys
    /// move it: one of `VOLUME_STEPS`, 5 by default. Any other value loads as 5.
    #[serde(deserialize_with = "lenient_volume_step")]
    pub volume_step: u8,
    /// When the queue moves on (a track ends, Next, autoplay), pass over songs the user
    /// disliked (on by default). One the user starts directly still plays.
    pub skip_disliked: bool,
    /// The audio format streams are asked for: `High` (the default) prefers Opus, `Standard`
    /// always takes AAC. Files from before the setting, and a value this build doesn't know,
    /// load as `High`. Applies from the next stream resolved.
    #[serde(deserialize_with = "lenient")]
    pub streaming_quality: StreamingQuality,
    /// A left click on the tray icon shows and brings forward the main window (off by
    /// default: it opens the mini player). A right click opens the menu either way. Files up
    /// to 0.1.1 may also hold `mini_pinned`, the mini player's pin, kept between openings
    /// then; it's an unknown key now, so it's ignored and not written back.
    pub tray_click_opens_window: bool,
    /// "Start in the tray" (Settings > Window, shown while featherplay starts when the user
    /// signs in): a start at sign-in shows no window, only the tray icon (off by default).
    /// Whether it starts at sign-in at all isn't kept here: the system's entry is the truth.
    /// Anything but a bool loads as off.
    #[serde(deserialize_with = "lenient")]
    pub start_in_tray: bool,
    /// What draws the window: the graphics card (the default; the processor when it can't)
    /// or the processor. Read at startup; a build without the GPU renderer always uses the
    /// processor. A value this build doesn't know loads as the default.
    #[serde(deserialize_with = "lenient")]
    pub renderer: Renderer,
    /// The equalizer (Settings > Sound): Off (the default), a preset, or the user's bands.
    /// A value this build doesn't know loads as Off.
    #[serde(deserialize_with = "lenient")]
    pub equalizer: Equalizer,
    /// The Custom equalizer's bands in dB (60 Hz, 250 Hz, 1 kHz, 4 kHz, 12 kHz), kept while
    /// Off or a preset is picked. Values past ±12 load clamped; anything but five numbers
    /// loads flat.
    #[serde(deserialize_with = "lenient_bands")]
    pub equalizer_bands: [i8; 5],
    /// "Even out loudness", the compressor (Settings > Sound): Off (the default), Light or
    /// Strong. A value this build doesn't know loads as Off.
    #[serde(deserialize_with = "lenient")]
    pub loudness: Loudness,
    /// "Match song volumes" (Settings > Sound, on by default): a song YouTube measured as
    /// louder than its reference level plays turned down to it, as YouTube's own player
    /// does. Quieter songs, and songs without the value (yt-dlp's), play unchanged.
    pub match_volumes: bool,
    /// "Skip silence" (Settings > Playback): Off (the default), the start and end of a song,
    /// or everywhere. A value this build doesn't know loads as Off.
    #[serde(deserialize_with = "lenient")]
    pub skip_silence: SkipSilence,
    /// "Crossfade" (Settings > Playback): how many seconds the end of a song fades into the
    /// next, one of `CROSSFADES`; 0 (the default) is off. Any other value loads as 0.
    #[serde(deserialize_with = "lenient_crossfade")]
    pub crossfade: u8,
    /// "Fade on skip": with crossfade on, Next, Previous and a click on another song fade
    /// too instead of cutting (off by default).
    pub fade_on_skip: bool,
    /// "Playback speed" (Settings > Playback and the bar), in percent, with the pitch kept:
    /// one of `SPEEDS`, 100 (the default) being normal. Any other value loads as 100.
    #[serde(deserialize_with = "lenient_speed")]
    pub playback_speed: u8,
    /// "Sleep timer" (Settings > Playback, off by default): the player bar's button and the
    /// tray menu's submenu that pause the music after a while. Anything but a bool loads as
    /// off.
    #[serde(deserialize_with = "lenient")]
    pub sleep_timer: bool,
    /// "Fade out": how many seconds the music fades out before the sleep timer pauses it,
    /// one of `SLEEP_FADES`; 20 by default. Any other value loads as 20.
    #[serde(deserialize_with = "lenient_sleep_fade")]
    pub sleep_fade: u8,
    /// "Show tooltips" (Settings > Window): the player bar's buttons name themselves and
    /// their shortcut when the pointer rests on them (on by default).
    pub tooltips: bool,
    /// "Title bar" (Settings > Window, Windows only): Windows' own title bar instead of
    /// featherplay's (off by default). Anything but a bool loads as off.
    #[serde(deserialize_with = "lenient")]
    pub system_title_bar: bool,
    /// "Background" (Settings > Window, Windows 11 22H2 and later): Solid (the default), or a
    /// system backdrop under the window, Mica or Mica Alt. Acrylic, which test builds offered,
    /// loads as Mica Alt; a value this build doesn't know loads as Solid.
    #[serde(deserialize_with = "lenient")]
    pub backdrop: Backdrop,
    /// "Frosted glass" (Settings > Window, on by default): in-app blurred translucency on
    /// overlays and sheets while drawing on the GPU, plus Windows' transient Acrylic backdrop on
    /// floating popups (mini player and quick search) when Background is Solid. A value that
    /// isn't a bool loads as on.
    #[serde(deserialize_with = "lenient_true")]
    pub frosted_glass: bool,
    /// "Lyrics glow and depth" (Settings > Lyrics, on by default): depth-of-field blur and glow
    /// on lyrics while drawing on the GPU. A value that isn't a bool loads as on.
    #[serde(deserialize_with = "lenient_true")]
    pub lyrics_effects: bool,
    /// "Look up YouTube directly" (Settings > Playback, off by default): YouTube's hosts are
    /// looked up over DNS over HTTPS instead of the system's DNS (`featherplay_proxy::doh`),
    /// for networks whose DNS sends YouTube abroad. Does nothing through a proxy.
    pub dns_over_https: bool,
    /// Custom proxy address (`http://`, `https://`, `socks4://`, `socks4a://`, `socks5://`,
    /// `socks5h://`, or `host:port`), without credentials: any username and password live in
    /// the OS credential store (`SecretKey::ProxyAuth`), and legacy `user:pass@` values are
    /// migrated there on startup. Empty uses the environment or system proxy. A value that
    /// isn't text loads as `""`.
    #[serde(default, deserialize_with = "lenient")]
    pub proxy: String,
    /// "Show settings in search suggestions" (Settings > Window): the top bar's suggestions
    /// end with the settings that match (on by default).
    pub settings_in_suggestions: bool,
    /// "Shortcuts" (Settings > Window, Home): the row of Liked songs, the pins and what's
    /// played lately first on Home (on by default).
    pub shortcuts: bool,
    /// "Suggest from what you play" (Settings > Window, Home): Shortcuts adds what's played
    /// lately and the library after the pins (on by default); off, Liked songs and the
    /// pins only, and plays aren't recorded.
    pub shortcut_suggestions: bool,
    /// "Listening stats" (on by default): each song heard 5 s is added to the play
    /// record on this PC (`stats`). Nothing is sent.
    pub keep_listening_stats: bool,
    /// The lyrics' text size (Settings > Lyrics and the lyrics menu): Small, Medium (the
    /// default) or Large. A value this build doesn't know loads as Medium.
    #[serde(deserialize_with = "lenient")]
    pub lyrics_size: LyricsSize,
    /// The size of cards in grids (Settings > Window, and Library's tabs): Compact, Standard
    /// (the default) or Large. A value this build doesn't know loads as Standard.
    #[serde(deserialize_with = "lenient")]
    pub card_size: CardSize,
    /// Where the main window was left (`[main_window]`), saved as it's moved, resized,
    /// maximised and closed. `None` (the first run, a file from before 0.4.1, or a table
    /// this build can't read) opens it at its own size where the desktop puts it.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub main_window: Option<WindowPlace>,
}

/// [`Settings::lyrics_translation_target`]'s value for "Same as the app": lyrics are
/// translated into the language the app shows, and follow it when it changes.
pub const TRANSLATION_FOLLOWS_APP: &str = "follow";

/// The lyrics' text size, on Now playing and in the Lyrics tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LyricsSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl LyricsSize {
    /// Every size, smallest first, as Settings and the menu show them.
    pub const ALL: [LyricsSize; 3] = [LyricsSize::Small, LyricsSize::Medium, LyricsSize::Large];
}

/// How large cards are in grids (`Settings::card_size`): Library, Search and Discography.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardSize {
    Compact,
    #[default]
    Standard,
    Large,
}

impl CardSize {
    /// Every size, smallest first, as Settings and Library show them.
    pub const ALL: [CardSize; 3] = [CardSize::Compact, CardSize::Standard, CardSize::Large];
}

/// The Equalizer setting: off, one of three presets, or the user's own bands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Equalizer {
    #[default]
    Off,
    Bass,
    Treble,
    Vocal,
    Custom,
}

impl Equalizer {
    /// Every choice, in the order Settings shows them.
    pub const ALL: [Equalizer; 5] = [
        Equalizer::Off,
        Equalizer::Bass,
        Equalizer::Treble,
        Equalizer::Vocal,
        Equalizer::Custom,
    ];
    /// The most a band moves, in dB either way.
    pub const MAX_DB: i8 = 12;

    /// The bands in dB (60 Hz, 250 Hz, 1 kHz, 4 kHz, 12 kHz) this choice plays, with
    /// `custom` as the Custom bands; `None` when off.
    pub fn bands(self, custom: [i8; 5]) -> Option<[i8; 5]> {
        match self {
            Equalizer::Off => None,
            Equalizer::Bass => Some([8, 0, 0, 0, 0]),
            Equalizer::Treble => Some([0, 0, 0, 3, 6]),
            Equalizer::Vocal => Some([0, -2, 3, 4, 0]),
            Equalizer::Custom => Some(custom),
        }
    }
}

/// The "Skip silence" setting: which silences playback passes over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipSilence {
    #[default]
    Off,
    /// The silence before a song starts and after it ends.
    StartAndEnd,
    /// Also silences of 2 seconds or more inside a song, shortened.
    Everywhere,
}

/// The "Even out loudness" setting: how hard the compressor works.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Loudness {
    #[default]
    Off,
    Light,
    Strong,
}

/// The Streaming quality setting. `High` asks for Opus (format 251) when a track has it and
/// AAC (140) otherwise; `Standard` always asks for AAC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamingQuality {
    #[default]
    High,
    Standard,
}

/// The Appearance setting. `System` follows Windows' app mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    System,
}

/// What draws the window (`Settings::renderer`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    #[default]
    Gpu,
    Software,
}

/// What's behind the window's ground (`Settings::backdrop`): its own solid colour, or one of
/// Windows' system backdrops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backdrop {
    #[default]
    Solid,
    Mica,
    /// Also what a stored `acrylic` reads as: Acrylic is for menus and flyouts, not a window.
    #[serde(alias = "acrylic")]
    MicaAlt,
}

/// What closing the window does: ask each time until the user picks (the default), quit,
/// or hide the window to the tray and keep playing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    #[default]
    Ask,
    Quit,
    Tray,
}

/// The Accent setting: the colour of the app's marks and fills (progress, the play button,
/// switches, the selected chip). `Cover` takes it from the current cover and falls back to
/// `Red` when there's no cover or the art is grey. `Custom` is `Settings::custom_accent`. A
/// colour theme's own accent is `Settings::theme_accent`, not one of these, so the user's
/// choice survives a theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    /// Also what a test build's "theme" reads as: the theme's own accent is `theme_accent`.
    #[default]
    #[serde(alias = "theme")]
    Cover,
    Red,
    Rose,
    Amber,
    Teal,
    Violet,
    Custom,
}

impl Accent {
    /// Every choice, in the order of Settings' places for them: "From the cover", the
    /// colours, then the custom colour.
    pub const ALL: [Accent; 7] = [
        Accent::Cover,
        Accent::Red,
        Accent::Rose,
        Accent::Amber,
        Accent::Teal,
        Accent::Violet,
        Accent::Custom,
    ];

    /// The fixed colours, the page's swatches.
    pub const COLOURS: [Accent; 5] = [
        Accent::Red,
        Accent::Rose,
        Accent::Amber,
        Accent::Teal,
        Accent::Violet,
    ];
}

/// The colour theme (`Settings::colour_theme`): the default greys, or a palette that sets every
/// colour. The palettes' colours are the app's (`src/palettes.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColourTheme {
    #[default]
    Default,
    /// Also what a file naming Catppuccin's Macchiato or Frappé reads as: test builds had them.
    #[serde(alias = "catppuccin-macchiato", alias = "catppuccin-frappe")]
    CatppuccinMocha,
    CatppuccinLatte,
    Dracula,
    Nord,
    GruvboxDark,
    GruvboxLight,
    /// A theme file of the user's (`Settings::custom_theme`).
    Custom,
}

impl ColourTheme {
    /// The built-in themes, in the order Settings shows them (the user's files after them).
    pub const ALL: [ColourTheme; 7] = [
        ColourTheme::Default,
        ColourTheme::CatppuccinMocha,
        ColourTheme::CatppuccinLatte,
        ColourTheme::Dracula,
        ColourTheme::Nord,
        ColourTheme::GruvboxDark,
        ColourTheme::GruvboxLight,
    ];
}

/// The player bar's visualizer (`Settings::bar_visualizer`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarVisualizer {
    #[default]
    Off,
    /// The spectrum as bars rising from the bar's foot, a cap hanging above each ("Bars").
    Blocks,
    /// The waveform as one line across the bar's middle.
    Line,
}

impl BarVisualizer {
    /// In Settings' order: Off, Bars, Line.
    pub const ALL: [BarVisualizer; 3] = [
        BarVisualizer::Off,
        BarVisualizer::Blocks,
        BarVisualizer::Line,
    ];
}

/// An sRGB colour as `0xRRGGBB`, written `"#RRGGBB"` in the file: the custom accent as the
/// user picked it. The app adjusts its lightness per theme before using it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AccentColour(pub u32);

impl AccentColour {
    /// `"#RRGGBB"`, `"RRGGBB"` or `"#RGB"`, any case, spaces around ignored.
    pub fn parse(text: &str) -> Option<AccentColour> {
        let digits = text.trim();
        let digits = digits.strip_prefix('#').unwrap_or(digits);
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            6 => Some(AccentColour(value)),
            3 => {
                let [r, g, b] = [value >> 8, (value >> 4) & 0xF, value & 0xF].map(|v| v * 0x11);
                Some(AccentColour(r << 16 | g << 8 | b))
            }
            _ => None,
        }
    }
}

impl Default for AccentColour {
    /// A blue, the hue none of the fixed accents has.
    fn default() -> Self {
        AccentColour(0x4390EE)
    }
}

impl std::fmt::Display for AccentColour {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:06X}", self.0 & 0xFF_FFFF)
    }
}

impl TryFrom<String> for AccentColour {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        AccentColour::parse(&text).ok_or_else(|| format!("not a colour: {text:?}"))
    }
}

impl From<AccentColour> for String {
    fn from(c: AccentColour) -> String {
        c.to_string()
    }
}

/// Global hotkeys, e.g. `"Ctrl+Alt+Space"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkeys {
    pub play_pause: String,
    pub next: String,
    pub previous: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema: SCHEMA,
            close_action: CloseAction::Ask,
            tray_notice_shown: false,
            notifications: false,
            hotkeys: None,
            quick_search: false,
            quick_search_key: Settings::QUICK_SEARCH_KEY.to_string(),
            output_device: None,
            volume: 0.7,
            queue_open: false,
            nowplaying_side_open: true,
            sidebar_collapsed: false,
            bar_visualizer: BarVisualizer::Off,
            scrobbling: true,
            lastfm_enabled: false,
            listenbrainz_enabled: false,
            scrobble_other_media: true,
            alternative_titles: true,
            alternative_artists: true,
            sponsorblock: true,
            discord: false,
            prefer_song_versions: true,
            skip_non_music_in_radio: true,
            accent: Accent::Cover,
            custom_accent: AccentColour::default(),
            theme_accent: true,
            theme: ThemeMode::Dark,
            colour_theme: ColourTheme::Default,
            custom_theme: None,
            discord_options: DiscordOptions::default(),
            identity: None,
            sign_in_browser: None,
            lyrics: true,
            lyrics_lrclib: true,
            lyrics_word_timed: false,
            lyrics_translation: false,
            lyrics_translation_target: TRANSLATION_FOLLOWS_APP.into(),
            lyrics_romanization: false,
            desktop_lyrics: DesktopLyrics::default(),
            mini_lyrics: false,
            library_list_view: false,
            autoplay: true,
            pins: BTreeMap::new(),
            check_for_updates: true,
            install_updates: true,
            play_history: true,
            local_api: false,
            local_api_port: Settings::LOCAL_API_PORT,
            amuse: false,
            language: "system".into(),
            volume_step: Settings::VOLUME_STEP,
            skip_disliked: true,
            streaming_quality: StreamingQuality::High,
            tray_click_opens_window: false,
            start_in_tray: false,
            renderer: Renderer::Gpu,
            equalizer: Equalizer::Off,
            equalizer_bands: [0; 5],
            loudness: Loudness::Off,
            match_volumes: true,
            skip_silence: SkipSilence::Off,
            crossfade: 0,
            fade_on_skip: false,
            playback_speed: Settings::NORMAL_SPEED,
            sleep_timer: false,
            sleep_fade: Settings::SLEEP_FADE,
            tooltips: true,
            system_title_bar: false,
            backdrop: Backdrop::Solid,
            frosted_glass: true,
            lyrics_effects: true,
            dns_over_https: false,
            proxy: String::new(),
            settings_in_suggestions: true,
            shortcuts: true,
            shortcut_suggestions: true,
            keep_listening_stats: true,
            lyrics_size: LyricsSize::Medium,
            card_size: CardSize::Standard,
            main_window: None,
        }
    }
}

/// Whether `s` is empty (use the compiled-in default Discord app ID) or a valid Discord
/// application snowflake ID (17 to 20 ASCII digits, ignoring surrounding whitespace).
pub fn is_valid_discord_app_id(s: &str) -> bool {
    let s = s.trim();
    s.is_empty() || ((17..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
}

/// The Discord presence options, modelled on Pear's Discord plugin. Stored as the
/// `[discord_options]` table; missing keys take their defaults and a value featherplay
/// doesn't know takes the default for that key only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordOptions {
    /// Retry with backoff while music plays when Discord isn't running or restarts.
    pub auto_reconnect: bool,
    /// Clear the activity once playback has stayed paused for `clear_after_minutes`.
    pub clear_on_pause: bool,
    pub clear_after_minutes: u32,
    #[serde(deserialize_with = "lenient")]
    pub time: DiscordTime,
    /// What "Listening to …" names in the compact status (member lists, DMs).
    #[serde(deserialize_with = "lenient")]
    pub status_text: DiscordStatusText,
    /// The title links to the song, the artist to the artist page, the cover to the album.
    pub links: bool,
    /// A "Play song" button that opens the song (Pear's "Play on …").
    pub play_button: bool,
    /// User-supplied Discord application ID; empty uses featherplay's compiled-in default.
    #[serde(deserialize_with = "lenient")]
    pub custom_app_id: String,
}

impl std::fmt::Debug for DiscordOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordOptions")
            .field("auto_reconnect", &self.auto_reconnect)
            .field("clear_on_pause", &self.clear_on_pause)
            .field("clear_after_minutes", &self.clear_after_minutes)
            .field("time", &self.time)
            .field("status_text", &self.status_text)
            .field("links", &self.links)
            .field("play_button", &self.play_button)
            .field(
                "custom_app_id",
                &if self.custom_app_id.trim().is_empty() {
                    ""
                } else {
                    "<custom>"
                },
            )
            .finish()
    }
}

impl DiscordOptions {
    /// The longest pause timeout, a day.
    pub const MAX_MINUTES: u32 = 24 * 60;

    /// How long a paused track stays up, or `None` to keep it until playback resumes.
    pub fn clear_after(&self) -> Option<std::time::Duration> {
        self.clear_on_pause.then(|| {
            let minutes = self.clear_after_minutes.clamp(1, Self::MAX_MINUTES);
            std::time::Duration::from_secs(u64::from(minutes) * 60)
        })
    }

    /// The trimmed custom Discord application ID when one is configured and valid.
    pub fn valid_custom_app_id(&self) -> Option<&str> {
        let trimmed = self.custom_app_id.trim();
        (!trimmed.is_empty() && is_valid_discord_app_id(trimmed)).then_some(trimmed)
    }
}

impl Default for DiscordOptions {
    fn default() -> Self {
        DiscordOptions {
            auto_reconnect: true,
            clear_on_pause: true,
            clear_after_minutes: 10,
            time: DiscordTime::default(),
            status_text: DiscordStatusText::default(),
            links: true,
            play_button: true,
            custom_app_id: String::new(),
        }
    }
}

/// The track's time on the activity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscordTime {
    /// The progress bar, between the time elapsed and the track's length.
    #[default]
    Bar,
    /// Only the time elapsed (Pear's "Hide duration left" shows no time at all).
    Elapsed,
    /// No time.
    Off,
}

/// What the compact status says: "Listening to featherplay", "… to {artist}" or
/// "… to {song title}" (Discord's `status_display_type`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscordStatusText {
    App,
    Artist,
    #[default]
    Title,
}

/// Reads a value, or takes the default when it isn't one featherplay knows (a newer
/// version's choice, a typo), so one bad key doesn't reset the whole file.
fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    let value = toml::Value::deserialize(d)?;
    Ok(T::deserialize(value).unwrap_or_default())
}

/// Reads a bool that defaults to on, or `true` when the value isn't a bool.
fn lenient_true<'de, D>(d: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = toml::Value::deserialize(d)?;
    Ok(value.as_bool().unwrap_or(true))
}

/// Reads the local API's port, or takes the default when the value isn't one it can use.
fn lenient_port<'de, D>(d: D) -> Result<u16, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = toml::Value::deserialize(d)?;
    Ok(value
        .as_integer()
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&p| p >= Settings::LOCAL_API_MIN_PORT)
        .unwrap_or(Settings::LOCAL_API_PORT))
}

/// Reads a `u8` from `choices`, or takes `default` when the value isn't one of them.
fn lenient_u8_choice<'de, D>(d: D, choices: &[u8], default: u8) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = toml::Value::deserialize(d)?;
    Ok(value
        .as_integer()
        .and_then(|n| u8::try_from(n).ok())
        .filter(|n| choices.contains(n))
        .unwrap_or(default))
}

fn lenient_volume_step<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    lenient_u8_choice(d, &Settings::VOLUME_STEPS, Settings::VOLUME_STEP)
}

fn lenient_crossfade<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    lenient_u8_choice(d, &Settings::CROSSFADES, 0)
}

fn lenient_sleep_fade<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    lenient_u8_choice(d, &Settings::SLEEP_FADES, Settings::SLEEP_FADE)
}

fn lenient_speed<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    lenient_u8_choice(d, &Settings::SPEEDS, Settings::NORMAL_SPEED)
}

/// Reads the Custom equalizer's bands: five numbers, each clamped to ±12 dB, or flat when
/// the value isn't five numbers.
fn lenient_bands<'de, D>(d: D) -> Result<[i8; 5], D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = toml::Value::deserialize(d)?;
    let max = i64::from(Equalizer::MAX_DB);
    let bands: Option<Vec<i8>> = value.as_array().and_then(|a| {
        a.iter()
            .map(|v| v.as_integer().map(|n| n.clamp(-max, max) as i8))
            .collect()
    });
    Ok(bands
        .and_then(|b| <[i8; 5]>::try_from(b).ok())
        .unwrap_or_default())
}

fn file(p: &Paths) -> PathBuf {
    p.config.join("settings.toml")
}

/// One step per schema: `MIGRATIONS[n]` rewrites a schema-`n` file as schema `n + 1`. Its
/// length is `SCHEMA`, so raising `SCHEMA` without adding the step doesn't compile.
const MIGRATIONS: [fn(&mut toml::Table); SCHEMA as usize] = [
    // 0 -> 1: the 0.1.0 file. Schema 1 only adds the `schema` key.
    |_| {},
    // 1 -> 2: nothing to rewrite. Schema 2 (0.9.1) adds the colour theme and the visualizer;
    // the higher number is what makes 0.9.0 and earlier keep their keys when they save over
    // this build's file (`save`), so going back a version and forward again loses neither.
    |_| {},
];

/// Brings a schema-`from` file up to `SCHEMA`; a newer file is left as it is.
fn migrate(from: u32, file: &mut toml::Table) {
    for step in MIGRATIONS.iter().skip(from as usize) {
        step(file);
    }
}

/// The schema a file says it has: 0 when it says none (0.1.0) or nothing usable.
fn schema_of(file: &toml::Table) -> u32 {
    file.get("schema")
        .and_then(toml::Value::as_integer)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

fn read_table(p: &Paths) -> Option<toml::Table> {
    let text = fs::read_to_string(file(p)).ok()?;
    toml::from_str(&text).ok()
}

/// The settings in `table`. Read as a plain map of its keys: the same visits as from a
/// `toml::Value`, whose deserializer would also compile the settings' reading for an array
/// and a date (~6 KB apiece), neither of which they ever are.
fn from_table(table: toml::Table) -> Result<Settings, toml::de::Error> {
    Settings::deserialize(serde::de::value::MapDeserializer::new(table.into_iter()))
}

/// Whether `table` loads as settings.
fn loads(table: &toml::Table) -> bool {
    from_table(table.clone()).is_ok()
}

/// Puts `value` at `key` in `kept` when the settings still load with it, and says so;
/// otherwise leaves `kept` as it was.
fn keep_if_it_loads(kept: &mut toml::Table, key: &str, value: toml::Value) -> bool {
    let before = kept.insert(key.to_owned(), value);
    if loads(kept) {
        return true;
    }
    if let Some(v) = before {
        kept.insert(key.to_owned(), v);
    } else {
        kept.remove(key);
    }
    false
}

/// Loads a file that doesn't load as a whole (a value of the wrong type for a key read
/// strictly, such as `volume = "loud"`) key by key, so only the bad values are lost. A key is
/// kept when the settings still load with it; a table that doesn't (`[discord_options]`,
/// `[hotkeys]`, the pins) is tried key by key the same way. What's left out takes its value
/// from `Settings::default()`, as a missing key does, which is right for every key (`lenient`
/// gives the type's default: off, for a switch that's on by default). Logs the keys left
/// out, by name only.
fn salvage(file: toml::Table) -> Settings {
    let mut kept = toml::Table::new();
    let mut dropped = Vec::new();
    for (key, value) in file {
        if keep_if_it_loads(&mut kept, &key, value.clone()) {
            continue;
        }
        let toml::Value::Table(inner) = value else {
            dropped.push(key);
            continue;
        };
        let mut inner_dropped = Vec::new();
        for (name, v) in inner {
            let mut table = kept
                .get(&key)
                .and_then(toml::Value::as_table)
                .cloned()
                .unwrap_or_default();
            table.insert(name.clone(), v);
            if !keep_if_it_loads(&mut kept, &key, toml::Value::Table(table)) {
                inner_dropped.push(format!("{key}.{name}"));
            }
        }
        if kept.contains_key(&key) {
            dropped.extend(inner_dropped);
        } else {
            dropped.push(key);
        }
    }
    if !dropped.is_empty() {
        log::warn!(
            "settings.toml: {} didn't load, using the defaults",
            dropped.join(", ")
        );
    }
    from_table(kept).unwrap_or_default()
}

/// Adds every key of `theirs` that `ours` lacks, table by table; ours win.
fn keep_missing(ours: &mut toml::Table, theirs: toml::Table) {
    for (key, value) in theirs {
        match (ours.get_mut(&key), value) {
            (Some(toml::Value::Table(o)), toml::Value::Table(t)) => keep_missing(o, t),
            (Some(_), _) => {}
            (None, value) => {
                ours.insert(key, value);
            }
        }
    }
}

impl Settings {
    /// The local API's default port: Pear Desktop's API Server's, so tools made for it find
    /// featherplay.
    pub const LOCAL_API_PORT: u16 = 26538;
    /// The lowest port the local API takes (below it, ports are the system's).
    pub const LOCAL_API_MIN_PORT: u16 = 1024;
    /// The volume steps Settings offers, in percent.
    pub const VOLUME_STEPS: [u8; 4] = [1, 2, 5, 10];
    /// The default volume step, in percent: the wheel's step before it was a setting.
    pub const VOLUME_STEP: u8 = 5;
    /// The crossfades Settings offers, in seconds; 0 is off.
    pub const CROSSFADES: [u8; 5] = [0, 2, 5, 8, 12];
    /// The playback speeds Settings offers, in percent.
    pub const SPEEDS: [u8; 6] = [50, 75, 100, 125, 150, 200];
    /// Normal speed, in percent.
    pub const NORMAL_SPEED: u8 = 100;
    /// The sleep timer's fades Settings offers, in seconds; 0 is no fade.
    pub const SLEEP_FADES: [u8; 4] = [0, 10, 20, 30];
    /// The sleep timer's fade by default, in seconds.
    pub const SLEEP_FADE: u8 = 20;
    /// The quick search's default key: Ctrl+K is the search inside featherplay, and Windows
    /// uses no Ctrl+Alt+K.
    pub const QUICK_SEARCH_KEY: &str = "Ctrl+Alt+K";

    /// Loads the settings. A missing or unreadable file, or one that isn't TOML, gives the
    /// defaults; in a file that is, a value of the wrong type takes its default and the
    /// other keys count (`salvage`). An older file is migrated first; a newer one keeps its
    /// schema number.
    pub fn load(p: &Paths) -> Settings {
        let Some(mut table) = read_table(p) else {
            return Settings::default();
        };
        let from = schema_of(&table);
        migrate(from, &mut table);
        table.insert("schema".into(), i64::from(from.max(SCHEMA)).into());
        from_table(table.clone()).unwrap_or_else(|_| salvage(table))
    }

    /// Writes the settings. Over a file from a newer featherplay (a higher schema), the
    /// keys this build doesn't write survive, and so does the higher schema number, so
    /// going back to an older version and forward again loses nothing. A key this build
    /// leaves out when unset (an `Option`, the pins) keeps the newer file's value then.
    pub fn save(&self, p: &Paths) -> io::Result<()> {
        let mut text = toml::to_string(self).map_err(io::Error::other)?;
        if let Some(newer) = read_table(p).filter(|t| schema_of(t) > SCHEMA) {
            let schema = schema_of(&newer).max(self.schema);
            // Parsed back from the text rather than built with `Value::try_from`, which
            // widens the f32 volume to 0.8999999761581421 where the text says 0.9.
            let mut ours: toml::Table = toml::from_str(&text).map_err(io::Error::other)?;
            keep_missing(&mut ours, newer);
            ours.insert("schema".into(), i64::from(schema).into());
            text = toml::to_string(&ours).map_err(io::Error::other)?;
        }
        atomic::write(&file(p), text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_app_id_validation_accepts_empty_and_snowflakes_only() {
        assert!(is_valid_discord_app_id(""));
        assert!(is_valid_discord_app_id("   "));
        assert!(is_valid_discord_app_id("12345678901234567")); // 17 digits
        assert!(is_valid_discord_app_id("123456789012345678")); // 18 digits
        assert!(is_valid_discord_app_id(" 1234567890123456789 ")); // 19 digits, padded
        assert!(is_valid_discord_app_id("12345678901234567890")); // 20 digits

        for bad in [
            "1234567890123456",      // 16 digits
            "123456789012345678901", // 21 digits
            "1234567890123456a",     // non-digit
            "abc",
            "-12345678901234567",
            "123456789 012345678",
        ] {
            assert!(!is_valid_discord_app_id(bad), "should reject {bad:?}");
        }
    }

    #[test]
    fn discord_options_missing_or_bad_custom_app_id_defaults_to_empty() {
        let missing: DiscordOptions = toml::from_str("auto_reconnect = false\n").unwrap();
        assert_eq!(missing.custom_app_id, "");
        assert!(!missing.auto_reconnect);

        let wrong_type: DiscordOptions = toml::from_str("custom_app_id = 12345\n").unwrap();
        assert_eq!(wrong_type.custom_app_id, "");

        let set: DiscordOptions =
            toml::from_str("custom_app_id = \"123456789012345678\"\n").unwrap();
        assert_eq!(set.valid_custom_app_id(), Some("123456789012345678"));
    }

    #[test]
    fn discord_options_debug_redacts_custom_app_id() {
        let o = DiscordOptions {
            custom_app_id: "123456789012345678".into(),
            ..Default::default()
        };
        let dbg = format!("{o:?}");
        assert!(!dbg.contains("123456789012345678"), "{dbg}");
        assert!(dbg.contains("<custom>"), "{dbg}");
    }

    #[test]
    fn card_size_defaults_roundtrips_and_falls_back_leniently() {
        assert_eq!(CardSize::default(), CardSize::Standard);
        assert_eq!(Settings::default().card_size, CardSize::Standard);

        for (text, want) in [
            ("compact", CardSize::Compact),
            ("standard", CardSize::Standard),
            ("large", CardSize::Large),
        ] {
            let s: Settings = toml::from_str(&format!("card_size = \"{text}\"\n")).unwrap();
            assert_eq!(s.card_size, want);
            let encoded = toml::to_string(&s).unwrap();
            assert!(
                encoded.contains(&format!("card_size = \"{text}\"")),
                "{encoded}"
            );
        }

        for bad in ["\"tiny\"", "\"Standard\"", "2", "true"] {
            let s: Settings =
                toml::from_str(&format!("volume = 0.5\ncard_size = {bad}\n")).unwrap();
            assert_eq!(s.card_size, CardSize::Standard, "{bad}");
            assert_eq!(s.volume, 0.5);
        }
    }

    #[test]
    fn library_list_view_defaults_off_and_falls_back_leniently() {
        assert!(!Settings::default().library_list_view);
        let s: Settings = toml::from_str(
            "library_list_view = true
",
        )
        .unwrap();
        assert!(s.library_list_view);
        assert!(
            toml::to_string(&s)
                .unwrap()
                .contains("library_list_view = true")
        );
        let s: Settings = toml::from_str(
            "volume = 0.5
library_list_view = \"yes\"
",
        )
        .unwrap();
        assert!(!s.library_list_view);
        assert_eq!(s.volume, 0.5);
    }

    #[test]
    fn mini_lyrics_defaults_roundtrips_and_falls_back_leniently() {
        assert!(!Settings::default().mini_lyrics);

        for want in [false, true] {
            let s: Settings = toml::from_str(&format!("mini_lyrics = {want}\n")).unwrap();
            assert_eq!(s.mini_lyrics, want);
            let encoded = toml::to_string(&s).unwrap();
            assert!(
                encoded.contains(&format!("mini_lyrics = {want}")),
                "{encoded}"
            );
        }

        for bad in ["\"yes\"", "1", "[]"] {
            let s: Settings =
                toml::from_str(&format!("volume = 0.5\nmini_lyrics = {bad}\n")).unwrap();
            assert!(!s.mini_lyrics, "{bad}");
            assert_eq!(s.volume, 0.5);
        }
    }
}
