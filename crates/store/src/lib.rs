//! featherplay's on-disk and OS-store state: paths, settings, the saved session, secrets,
//! the Library's cache, the songs' silences, the play record.

mod atomic;
pub mod desktop_lyrics;
pub mod library_cache;
pub mod lyrics_choices;
pub mod paths;
pub mod secrets;
pub mod session;
pub mod settings;
pub mod silence_cache;
pub mod stats;
pub mod window_place;

pub use atomic::write as write_atomic;
pub use desktop_lyrics::{DesktopLyrics, StripPlace, StripSize};
pub use library_cache::{LibraryCache, LibraryList};
pub use lyrics_choices::{LyricsChoice, LyricsChoices, LyricsPick};
pub use paths::Paths;
pub use secrets::{SecretKey, StoreError, delete_secret, get_secret, set_secret};
pub use session::{
    SavedSession, load_client_version, load_session, save_client_version, save_session,
    save_session_position,
};
pub use settings::{
    Accent, AccentColour, Backdrop, BarVisualizer, CardSize, CloseAction, ColourTheme,
    DiscordOptions, DiscordStatusText, DiscordTime, Equalizer, Hotkeys, Loudness, LyricsSize,
    Renderer, Settings, SkipSilence, StreamingQuality, TRANSLATION_FOLLOWS_APP, ThemeMode,
};
pub use silence_cache::{SilenceCache, SongSilences};
pub use window_place::WindowPlace;
