//! The Settings page's changes (`Change`): applied to the settings, saved, and passed on
//! to the player, the audio engine, the scrobblers, Discord and the local API.

use featherplay_core::player::Input;
use featherplay_core::tr;
use featherplay_proxy::ProxyAuth;
use featherplay_store::{
    Accent, AccentColour, Backdrop, BarVisualizer, CardSize, CloseAction, ColourTheme,
    DesktopLyrics, DiscordOptions, Equalizer, Hotkeys, Loudness, LyricsSize, Renderer, SecretKey,
    Settings, SkipSilence, StreamingQuality, ThemeMode, WindowPlace, delete_secret, get_secret,
    set_secret,
};

use super::start_presence;
use crate::controller::{
    Controller, UiEvent, compressor, equalizer_bands, prefs, skip_silences, stream_quality,
};
use crate::presence;

/// One settings change. `apply` is shared by the window's copy and the controller's.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    PreferSongVersions(bool),
    SkipNonMusicInRadio(bool),
    /// Moving on passes over songs the user disliked.
    SkipDisliked(bool),
    Sponsorblock(bool),
    /// `None` is the system default.
    OutputDevice(Option<String>),
    /// Scrobbling as a whole, for every service.
    Scrobbling(bool),
    /// Last.fm scrobbling on or off; the Last.fm session is kept either way.
    Scrobble(bool),
    /// ListenBrainz on or off; the token is kept either way.
    ListenBrainz(bool),
    ScrobbleOtherMedia(bool),
    AlternativeTitles(bool),
    AlternativeArtists(bool),
    Discord(bool),
    DiscordOptions(DiscordOptions),
    Notifications(bool),
    CloseAction(CloseAction),
    /// The one-time "still playing in the tray" notice has been shown.
    TrayNoticeShown,
    Accent(Accent),
    /// A colour picked for the custom accent, which also becomes the accent.
    CustomAccent(AccentColour),
    /// Under a colour theme, the theme's own accent (`Settings::theme_accent`).
    ThemeAccent(bool),
    Theme(ThemeMode),
    Hotkeys(Option<Hotkeys>),
    /// "Quick search from anywhere" on or off (the window registers its key).
    QuickSearch(bool),
    /// The quick search's key, as `"Ctrl+Alt+K"`.
    QuickSearchKey(String),
    /// Lyrics show at all: the Lyrics toggles and tab, and their lookups.
    Lyrics(bool),
    /// The lyrics view looks up synced lyrics on LRCLIB.
    LyricsLrclib(bool),
    /// The lyrics view looks up lyrics timed by the word on Unison and Lyrictified.
    LyricsWordTimed(bool),
    /// A translation under the lyric lines.
    LyricsTranslation(bool),
    /// The language lyrics are translated into: "follow" (the app's) or a language's code.
    LyricsTranslationTarget(String),
    /// A Latin-script rendering under lyric lines written in another script.
    LyricsRomanization(bool),
    /// Desktop lyrics on or off, and how the strip was left (locked, its size, its place).
    DesktopLyrics(DesktopLyrics),
    /// The mini player opens expanded to its synced-lyrics view.
    MiniLyrics(bool),
    /// Library's card tabs show a list (on) or the card grid (off).
    LibraryListView(bool),
    /// A list that runs out plays on with similar songs (on) or restarts (off).
    Autoplay(bool),
    /// What an identity (its key) pinned to the top of the sidebar's list, newest first.
    Pins(String, Vec<String>),
    /// "Add what I play to my history": a song that really plays is reported to the account.
    PlayHistory(bool),
    /// Ask GitHub once a day whether a newer featherplay is out.
    CheckForUpdates(bool),
    /// Download a newer release's setup and offer "Restart to update" (the installed copy).
    InstallUpdates(bool),
    /// The local API on or off.
    LocalApi(bool),
    /// The local API's port (1024 or higher; the page checks it).
    LocalApiPort(u16),
    /// The Amuse endpoint on or off.
    Amuse(bool),
    /// The Language setting: "system", "en", or a bundled code.
    Language(String),
    /// What a wheel notch and Up or Down move the volume, in percent (one of
    /// `Settings::VOLUME_STEPS`; the window applies it).
    VolumeStep(u8),
    /// The format streams are asked for, from the next resolve on.
    StreamingQuality(StreamingQuality),
    /// A left click on the tray icon opens the main window (on) or the mini player (off).
    TrayClickOpensWindow(bool),
    /// A start at sign-in shows no window, only the tray icon.
    StartInTray(bool),
    /// "Show tooltips": the player bar's buttons name themselves when the pointer rests.
    Tooltips(bool),
    /// "Title bar": Windows' own (on) or featherplay's (off).
    SystemTitleBar(bool),
    /// "Background": Solid or a system backdrop (the window switches itself).
    Backdrop(Backdrop),
    /// "Frosted glass": blurred translucency on overlays and sheets while drawing on the GPU.
    FrostedGlass(bool),
    /// "Lyrics glow and depth": depth-of-field blur and glow on lyrics while drawing on the GPU.
    LyricsEffects(bool),
    /// "Draw with": the graphics card or the processor (the window switches itself).
    Renderer(Renderer),
    /// "Show settings in search suggestions": the top bar's suggestions end with settings.
    SettingsInSuggestions(bool),
    /// "Shortcuts": Home's first row.
    Shortcuts(bool),
    /// "Suggest from what you play": Shortcuts' suggestions after the pins.
    ShortcutSuggestions(bool),
    /// "Listening stats": songs heard go in the play record (`plays.rs`).
    KeepListeningStats(bool),
    /// The equalizer's choice and the Custom bands (kept while another choice is picked).
    Equalizer(Equalizer, [i8; 5]),
    /// "Even out loudness", the compressor.
    Loudness(Loudness),
    /// "Match song volumes": louder songs play turned down to YouTube's reference level.
    MatchVolumes(bool),
    SkipSilence(SkipSilence),
    /// Seconds the end of a song fades into the next (one of `Settings::CROSSFADES`); 0 off.
    Crossfade(u8),
    /// With crossfade on, Next, Previous and a click fade too.
    FadeOnSkip(bool),
    /// The playback speed in percent, one of `Settings::SPEEDS` (100 is normal).
    PlaybackSpeed(u8),
    /// The sleep timer's button and tray submenu; off also turns a running timer off.
    SleepTimer(bool),
    /// Seconds the music fades out before the sleep timer pauses (one of
    /// `Settings::SLEEP_FADES`); 0 is no fade.
    SleepFade(u8),
    /// The browser the sign-in page's browser row opened or was switched to, by its id.
    SignInBrowser(String),
    /// "Look up YouTube directly": YouTube's hosts over DNS over HTTPS.
    DnsOverHttps(bool),
    /// Custom proxy override (`http://`, `https://`, `socks4/4a/5/5h://`, or `host:port`);
    /// empty restores the environment / system proxy and deletes stored credentials.
    /// Credentials embedded as `user:pass@` are split into `SecretKey::ProxyAuth` and never
    /// written to `settings.toml`.
    Proxy(String),
    /// Custom proxy credentials for the OS credential store (`Some` saves, `None` deletes).
    /// Never written to `settings.toml` and redacted in `Debug`.
    ProxyAuth(Option<ProxyAuth>),
    /// The lyrics' text size (the window applies it).
    LyricsSize(LyricsSize),
    /// How large cards are in grids (the window applies it).
    CardSize(CardSize),
    /// Where the main window was left (the window saves it as it settles and at quit).
    MainWindow(WindowPlace),
    /// The sidebar folded to its icon rail, or unfolded (the window applies it).
    SidebarCollapsed(bool),
    /// The player bar's visualizer (the window applies it).
    BarVisualizer(BarVisualizer),
    /// The colour theme (the window applies it).
    ColourTheme(ColourTheme),
    /// The theme file the custom theme uses.
    CustomTheme(Option<String>),
}

impl Change {
    pub fn apply(&self, s: &mut Settings) {
        match self.clone() {
            Change::PreferSongVersions(v) => s.prefer_song_versions = v,
            Change::SkipNonMusicInRadio(v) => s.skip_non_music_in_radio = v,
            Change::SkipDisliked(v) => s.skip_disliked = v,
            Change::Sponsorblock(v) => s.sponsorblock = v,
            Change::OutputDevice(v) => s.output_device = v,
            Change::Scrobbling(v) => s.scrobbling = v,
            Change::Scrobble(v) => s.lastfm_enabled = v,
            Change::ListenBrainz(v) => s.listenbrainz_enabled = v,
            Change::ScrobbleOtherMedia(v) => s.scrobble_other_media = v,
            Change::AlternativeTitles(v) => s.alternative_titles = v,
            Change::AlternativeArtists(v) => s.alternative_artists = v,
            Change::Discord(v) => s.discord = v,
            Change::DiscordOptions(v) => s.discord_options = v,
            Change::Notifications(v) => s.notifications = v,
            Change::CloseAction(v) => s.close_action = v,
            Change::TrayNoticeShown => s.tray_notice_shown = true,
            Change::Accent(v) => s.accent = v,
            Change::ThemeAccent(v) => s.theme_accent = v,
            Change::CustomAccent(v) => {
                s.accent = Accent::Custom;
                s.custom_accent = v;
            }
            Change::Theme(v) => s.theme = v,
            Change::Hotkeys(v) => s.hotkeys = v,
            Change::QuickSearch(v) => s.quick_search = v,
            Change::QuickSearchKey(v) => s.quick_search_key = v,
            Change::Lyrics(v) => s.lyrics = v,
            Change::LyricsLrclib(v) => s.lyrics_lrclib = v,
            Change::LyricsWordTimed(v) => s.lyrics_word_timed = v,
            Change::LyricsTranslation(v) => s.lyrics_translation = v,
            Change::LyricsTranslationTarget(v) => s.lyrics_translation_target = v,
            Change::LyricsRomanization(v) => s.lyrics_romanization = v,
            Change::DesktopLyrics(v) => s.desktop_lyrics = v,
            Change::MiniLyrics(v) => s.mini_lyrics = v,
            Change::LibraryListView(v) => s.library_list_view = v,
            Change::Autoplay(v) => s.autoplay = v,
            Change::PlayHistory(v) => s.play_history = v,
            Change::CheckForUpdates(v) => s.check_for_updates = v,
            Change::InstallUpdates(v) => s.install_updates = v,
            Change::Pins(identity, pins) => {
                if pins.is_empty() {
                    s.pins.remove(&identity);
                } else {
                    s.pins.insert(identity, pins);
                }
            }
            Change::LocalApi(v) => s.local_api = v,
            Change::LocalApiPort(v) => s.local_api_port = v,
            Change::Amuse(v) => s.amuse = v,
            Change::Language(v) => s.language = v,
            Change::VolumeStep(v) => s.volume_step = v,
            Change::StreamingQuality(v) => s.streaming_quality = v,
            Change::TrayClickOpensWindow(v) => s.tray_click_opens_window = v,
            Change::StartInTray(v) => s.start_in_tray = v,
            Change::Tooltips(v) => s.tooltips = v,
            Change::SystemTitleBar(v) => s.system_title_bar = v,
            Change::Backdrop(v) => s.backdrop = v,
            Change::FrostedGlass(v) => s.frosted_glass = v,
            Change::LyricsEffects(v) => s.lyrics_effects = v,
            Change::Renderer(v) => s.renderer = v,
            Change::SettingsInSuggestions(v) => s.settings_in_suggestions = v,
            Change::Shortcuts(v) => s.shortcuts = v,
            Change::ShortcutSuggestions(v) => s.shortcut_suggestions = v,
            Change::KeepListeningStats(v) => s.keep_listening_stats = v,
            Change::Equalizer(v, bands) => {
                s.equalizer = v;
                s.equalizer_bands = bands;
            }
            Change::Loudness(v) => s.loudness = v,
            Change::MatchVolumes(v) => s.match_volumes = v,
            Change::SkipSilence(v) => s.skip_silence = v,
            Change::Crossfade(v) => s.crossfade = v,
            Change::FadeOnSkip(v) => s.fade_on_skip = v,
            Change::PlaybackSpeed(v) => s.playback_speed = v,
            Change::SleepTimer(v) => s.sleep_timer = v,
            Change::SleepFade(v) => s.sleep_fade = v,
            Change::SignInBrowser(v) => s.sign_in_browser = Some(v),
            Change::DnsOverHttps(v) => s.dns_over_https = v,
            Change::Proxy(v) => match featherplay_proxy::split_credentials(&v) {
                Ok(Some((clean, _))) => s.proxy = clean,
                Ok(None) => s.proxy = String::new(),
                Err(_) => {}
            },
            Change::ProxyAuth(_) => {}
            Change::LyricsSize(v) => s.lyrics_size = v,
            Change::CardSize(v) => s.card_size = v,
            Change::MainWindow(v) => s.main_window = Some(v),
            Change::SidebarCollapsed(v) => s.sidebar_collapsed = v,
            Change::BarVisualizer(v) => s.bar_visualizer = v,
            Change::ColourTheme(v) => s.colour_theme = v,
            Change::CustomTheme(v) => s.custom_theme = v,
        }
    }
}

impl Controller {
    pub(super) fn change(&mut self, change: Change) {
        log!("setting {}", describe(&change));
        if let Change::Proxy(ref raw) = change {
            let outcome = apply_proxy_change_with(
                &mut self.settings,
                raw,
                || get_secret(SecretKey::ProxyAuth),
                |auth| set_secret(SecretKey::ProxyAuth, auth).map_err(|e| e.to_string()),
                || delete_secret(SecretKey::ProxyAuth).map_err(|e| e.to_string()),
            );
            if outcome.save_settings {
                self.save_settings();
            }
            if let Some(err) = outcome.toast_error {
                (self.ui.events)(UiEvent::ToastError(err));
            }
            if outcome.route_changed {
                self.route_changed();
            }
            return;
        }
        if let Change::ProxyAuth(ref auth) = change {
            let outcome = apply_proxy_auth_change_with(
                &self.settings,
                auth.as_ref(),
                |creds| set_secret(SecretKey::ProxyAuth, creds).map_err(|e| e.to_string()),
                || delete_secret(SecretKey::ProxyAuth).map_err(|e| e.to_string()),
            );
            if let Some(err) = outcome.toast_error {
                (self.ui.events)(UiEvent::ToastError(err));
            }
            if outcome.route_changed {
                self.route_changed();
            }
            return;
        }
        change.apply(&mut self.settings);
        self.save_settings();
        match change {
            Change::PreferSongVersions(_)
            | Change::SkipNonMusicInRadio(_)
            | Change::ScrobbleOtherMedia(_) => {
                self.input(Input::SetPrefs(prefs(&self.settings)));
                self.scrobblers.set_options(&self.settings);
            }
            // The autoplay tracks not played yet go when it's turned off.
            Change::Autoplay(_) => self.input(Input::SetPrefs(prefs(&self.settings))),
            Change::SkipDisliked(_) | Change::FadeOnSkip(_) => {
                self.input(Input::SetPrefs(prefs(&self.settings)))
            }
            // From the next song's end; the decoders start finding where songs end.
            Change::Crossfade(n) => {
                self.audio.set_crossfade(n > 0);
                self.input(Input::SetPrefs(prefs(&self.settings)));
            }
            // Heard within ~30 ms. Scrobbling counts the song's time from the next tick;
            // the bar, Discord and the media card follow the new rate.
            Change::PlaybackSpeed(_) => {
                self.audio
                    .set_speed(crate::controller::playback_speed(&self.settings));
                self.input(Input::SetPrefs(prefs(&self.settings)));
                self.push_now_playing();
            }
            // At once, without a fade, and the volume comes back.
            Change::SleepTimer(false) => self.sleep_action(crate::controller::SleepAction::Off),
            // Streams already resolved keep their format.
            Change::StreamingQuality(q) => self.resolver.set_quality(stream_quality(q)),
            // Heard within a device buffer, mid-song too.
            Change::Equalizer(..) => self.audio.set_equalizer(equalizer_bands(&self.settings)),
            Change::Loudness(l) => self.audio.set_compressor(compressor(l)),
            // The playing songs move to their new level within ~150 ms.
            Change::MatchVolumes(on) => self.audio.set_match_volumes(on),
            // From the next silence the decoder reaches.
            // The bar's marks follow at once.
            Change::SkipSilence(m) => {
                self.audio.set_skip_silences(skip_silences(m));
                self.push_marks();
            }
            Change::Sponsorblock(false) => self.segments = None,
            Change::OutputDevice(name) => self.audio.set_device(name.as_deref()),
            Change::Scrobbling(_) | Change::Scrobble(_) | Change::ListenBrainz(_) => {
                self.restart_scrobbler()
            }
            Change::AlternativeTitles(_) | Change::AlternativeArtists(_) => {
                self.scrobblers.set_options(&self.settings)
            }
            Change::Discord(true) => {
                if self.presence.is_none() {
                    self.presence = start_presence(&self.settings, &self.tx);
                    if self.presence.is_none() {
                        (self.ui.events)(UiEvent::Discord(presence::off_status_for(
                            &self.settings.discord_options,
                        )));
                    }
                    // Shows the current track on the new connection.
                    self.shown = None;
                    self.push_now_playing();
                }
            }
            Change::Discord(false) => {
                if let Some(p) = self.presence.take() {
                    // Clears the activity; waits up to a second for Discord.
                    crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
                        p.quit()
                    });
                }
                (self.ui.events)(UiEvent::Discord(presence::off_status_for(
                    &self.settings.discord_options,
                )));
            }
            Change::DiscordOptions(o) => {
                presence::note_options(&o);
                let has_id = presence::effective_client_id(&o).is_some();
                match (self.presence.is_some(), self.settings.discord, has_id) {
                    (true, _, true) => {
                        if let Some(p) = &self.presence {
                            p.set_options(&o);
                        }
                    }
                    (true, _, false) => {
                        if let Some(p) = self.presence.take() {
                            crate::task::blocking_detached(
                                &tokio::runtime::Handle::current(),
                                move || p.quit(),
                            );
                        }
                        (self.ui.events)(UiEvent::Discord(presence::off_status_for(&o)));
                    }
                    (false, true, true) => {
                        self.presence = start_presence(&self.settings, &self.tx);
                        if self.presence.is_none() {
                            (self.ui.events)(UiEvent::Discord(presence::off_status_for(&o)));
                        }
                        self.shown = None;
                        self.push_now_playing();
                    }
                    (false, _, _) => {
                        (self.ui.events)(UiEvent::Discord(presence::off_status_for(&o)));
                    }
                }
            }
            Change::LocalApi(true) => self.start_local_api(),
            Change::LocalApi(false) => self.stop_local_api(),
            Change::LocalApiPort(_) => self.local_api_port_changed(),
            Change::Amuse(true) => self.start_amuse(),
            Change::Amuse(false) => self.stop_amuse(),
            // From the next lookup; the streams and refusals of the old route go.
            Change::DnsOverHttps(on) => {
                featherplay_proxy::doh::set(on);
                self.route_changed();
            }
            // Read when needed (notifications, SponsorBlock on) or applied by the window
            // (the close button, the accent, the theme, hotkeys).
            _ => {}
        }
    }
}

/// The change for the log: the setting and its new value (device names included, never
/// secrets or proxy credentials).
fn describe(c: &Change) -> String {
    match c {
        Change::Hotkeys(Some(h)) => {
            format!("hotkeys {} / {} / {}", h.play_pause, h.next, h.previous)
        }
        Change::Proxy(p) => match featherplay_proxy::validate_custom(p) {
            Ok(Some(proxy)) => {
                if proxy.has_auth() {
                    format!("proxy {proxy} (auth)")
                } else {
                    format!("proxy {proxy}")
                }
            }
            Ok(None) => "proxy off".into(),
            Err(_) => "proxy (invalid)".into(),
        },
        Change::ProxyAuth(Some(_)) => "proxy credentials saved".into(),
        Change::ProxyAuth(None) => "proxy credentials cleared".into(),
        other => format!("{other:?}"),
    }
}

/// Result of applying a proxy or proxy-credentials change.
#[derive(Debug, PartialEq, Eq)]
struct ProxyChangeOutcome {
    save_settings: bool,
    route_changed: bool,
    toast_error: Option<&'static str>,
}

fn apply_proxy_change_with(
    settings: &mut Settings,
    raw: &str,
    get_auth: impl FnOnce() -> Option<String>,
    set_auth: impl FnOnce(&str) -> Result<(), String>,
    delete_auth: impl FnOnce() -> Result<(), String>,
) -> ProxyChangeOutcome {
    match featherplay_proxy::split_credentials(raw) {
        Err(e) => {
            log!("proxy: rejected invalid proxy setting: {e}");
            ProxyChangeOutcome {
                save_settings: false,
                route_changed: false,
                toast_error: None,
            }
        }
        Ok(None) => {
            featherplay_proxy::clear_custom();
            settings.proxy = String::new();
            if let Err(e) = delete_auth() {
                log!("proxy: deleting credentials failed: {e}");
            }
            ProxyChangeOutcome {
                save_settings: true,
                route_changed: true,
                toast_error: None,
            }
        }
        Ok(Some((clean, Some(auth)))) => {
            let toast_error = match set_auth(&auth) {
                Ok(()) => None,
                Err(e) => {
                    log!("proxy: saving credentials failed: {e}");
                    Some(tr!(
                        "Proxy credentials couldn't be saved to the system credential store; they will only last for this run."
                    ))
                }
            };
            match featherplay_proxy::combine_credentials(&clean, Some(&auth))
                .and_then(|combined| featherplay_proxy::set_custom(&combined))
            {
                Ok(_) => {
                    // Never persist `user:pass@` in settings.toml.
                    settings.proxy = clean;
                    ProxyChangeOutcome {
                        save_settings: true,
                        route_changed: true,
                        toast_error,
                    }
                }
                Err(e) => {
                    log!("proxy: rejected invalid proxy setting: {e}");
                    ProxyChangeOutcome {
                        save_settings: false,
                        route_changed: false,
                        toast_error,
                    }
                }
            }
        }
        Ok(Some((clean, None))) => {
            let auth = if featherplay_proxy::same_host(&settings.proxy, &clean) {
                get_auth().filter(|a| !a.is_empty())
            } else {
                if let Err(e) = delete_auth() {
                    log!("proxy: deleting credentials failed: {e}");
                }
                None
            };
            let applied = match featherplay_proxy::combine_credentials(&clean, auth.as_deref()) {
                Ok(combined) => featherplay_proxy::set_custom(&combined),
                Err(e) => {
                    log!("proxy: stored credentials ignored ({e}); using proxy without auth");
                    featherplay_proxy::set_custom(&clean)
                }
            };
            match applied {
                Ok(_) => {
                    settings.proxy = clean;
                    ProxyChangeOutcome {
                        save_settings: true,
                        route_changed: true,
                        toast_error: None,
                    }
                }
                Err(e) => {
                    log!("proxy: rejected invalid proxy setting: {e}");
                    ProxyChangeOutcome {
                        save_settings: false,
                        route_changed: false,
                        toast_error: None,
                    }
                }
            }
        }
    }
}

fn apply_proxy_auth_change_with(
    settings: &Settings,
    auth: Option<&ProxyAuth>,
    set_auth: impl FnOnce(&str) -> Result<(), String>,
    delete_auth: impl FnOnce() -> Result<(), String>,
) -> ProxyChangeOutcome {
    let Ok(Some((clean, _))) = featherplay_proxy::split_credentials(&settings.proxy) else {
        if auth.is_none()
            && let Err(e) = delete_auth()
        {
            log!("proxy: deleting credentials failed: {e}");
        }
        return ProxyChangeOutcome {
            save_settings: false,
            route_changed: false,
            toast_error: None,
        };
    };
    let toast_error = match auth {
        Some(creds) => match set_auth(creds.as_str()) {
            Ok(()) => None,
            Err(e) => {
                log!("proxy: saving credentials failed: {e}");
                Some(tr!(
                    "Proxy credentials couldn't be saved to the system credential store; they will only last for this run."
                ))
            }
        },
        None => {
            if let Err(e) = delete_auth() {
                log!("proxy: deleting credentials failed: {e}");
            }
            None
        }
    };
    let applied = match featherplay_proxy::combine_credentials(&clean, auth.map(ProxyAuth::as_str))
    {
        Ok(combined) => featherplay_proxy::set_custom(&combined),
        Err(e) => Err(e),
    };
    match applied {
        Ok(_) => ProxyChangeOutcome {
            save_settings: false,
            route_changed: true,
            toast_error,
        },
        Err(e) => {
            log!("proxy: rejected invalid proxy credentials: {e}");
            ProxyChangeOutcome {
                save_settings: false,
                route_changed: false,
                toast_error,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use featherplay_core::player::ListEnd;

    use super::*;

    #[test]
    fn a_custom_colour_is_picked_and_kept_while_another_accent_is_in_use() {
        let mut s = Settings::default();
        Change::CustomAccent(AccentColour(0x3A7BFF)).apply(&mut s);
        assert_eq!(s.accent, Accent::Custom);
        assert_eq!(s.custom_accent, AccentColour(0x3A7BFF));
        Change::Accent(Accent::Teal).apply(&mut s);
        assert_eq!(s.custom_accent, AccentColour(0x3A7BFF));
    }

    /// The changes that do more than set their one field.
    #[test]
    fn the_changes_with_more_than_a_field_land_whole() {
        let mut s = Settings::default();
        let place = WindowPlace {
            width: 900.0,
            height: 700.0,
            position: None,
            scale: 1.0,
            maximised: true,
            monitor: None,
        };
        let changes = [
            Change::TrayNoticeShown,
            Change::LyricsTranslation(true),
            Change::LyricsTranslationTarget("pt-BR".into()),
            Change::LyricsRomanization(true),
            Change::Equalizer(Equalizer::Custom, [4, 0, -3, 0, 2]),
            Change::SignInBrowser("brave".into()),
            Change::MainWindow(place),
            Change::Pins("".into(), vec!["a".into()]),
            Change::Pins("2".into(), vec!["b".into()]),
        ];
        for c in &changes {
            c.apply(&mut s);
        }
        assert!(s.tray_notice_shown);
        assert!(s.lyrics_translation && s.lyrics_romanization);
        assert_eq!(s.lyrics_translation_target, "pt-BR");
        assert_eq!(
            (s.equalizer, s.equalizer_bands),
            (Equalizer::Custom, [4, 0, -3, 0, 2])
        );
        assert_eq!(s.sign_in_browser.as_deref(), Some("brave"));
        assert!(s.main_window.is_some_and(|w| w.maximised));
        assert_eq!(s.pins.get("2"), Some(&vec!["b".to_string()]));
        // No pins left for an account: its entry goes.
        Change::Pins("".into(), Vec::new()).apply(&mut s);
        assert!(!s.pins.contains_key(""), "{:?}", s.pins);
        assert_eq!(
            s.volume,
            Settings::default().volume,
            "the volume isn't a page setting"
        );
    }

    /// The settings the player and the audio bus take converted: autoplay to the list's
    /// end, a crossfade of 0 to none, the speed in percent to a rate, the equalizer to bands.
    #[test]
    fn the_playback_settings_reach_the_player_and_the_audio_bus() {
        let mut s = Settings::default();
        let p = prefs(&s);
        assert_eq!(p.list_end, ListEnd::Autoplay, "autoplay on");
        assert_eq!((p.crossfade, p.fade_on_skip), (None, false), "no crossfade");
        assert_eq!(p.speed_percent, 100);
        assert_eq!(crate::controller::playback_speed(&s), 1.0);
        assert_eq!(equalizer_bands(&s), None, "equalizer off");

        s.autoplay = false;
        s.crossfade = 5;
        s.fade_on_skip = true;
        s.playback_speed = 75;
        s.equalizer = Equalizer::Bass;
        s.equalizer_bands = [1, 1, 1, 1, 1];
        let p = prefs(&s);
        assert_eq!(p.list_end, ListEnd::Restart, "autoplay off");
        assert_eq!(
            (p.crossfade, p.fade_on_skip),
            (Some(std::time::Duration::from_secs(5)), true)
        );
        assert_eq!(p.speed_percent, 75);
        assert_eq!(crate::controller::playback_speed(&s), 0.75);
        assert_eq!(equalizer_bands(&s), Some([8.0, 0.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn describe_never_logs_custom_discord_app_id() {
        let opts = DiscordOptions {
            custom_app_id: "123456789012345678".into(),
            ..Default::default()
        };
        let logged = describe(&Change::DiscordOptions(opts));
        assert!(!logged.contains("123456789012345678"), "{logged}");
    }

    #[test]
    fn describe_never_logs_proxy_credentials() {
        let logged = describe(&Change::Proxy(
            "http://alice:supersecret@proxy.example:8080".into(),
        ));
        assert_eq!(logged, "proxy http://proxy.example:8080 (auth)");
        assert!(!logged.contains("alice") && !logged.contains("supersecret"));

        let socks = describe(&Change::Proxy("socks5://bob:hunter2@127.0.0.1:1080".into()));
        assert_eq!(socks, "proxy socks5://127.0.0.1:1080 (auth)");
        assert!(!socks.contains("bob") && !socks.contains("hunter2"));

        let invalid = describe(&Change::Proxy("not a proxy secretpass".into()));
        assert_eq!(invalid, "proxy (invalid)");
        assert!(!invalid.contains("secretpass"));

        assert_eq!(describe(&Change::Proxy(String::new())), "proxy off");

        let auth = ProxyAuth::from_raw_pair("alice", "supersecret").unwrap();
        let change = Change::ProxyAuth(Some(auth));
        assert_eq!(describe(&change), "proxy credentials saved");
        assert!(!format!("{change:?}").contains("supersecret"));
        assert!(!format!("{change:?}").contains("alice"));
        assert_eq!(
            describe(&Change::ProxyAuth(None)),
            "proxy credentials cleared"
        );
    }

    #[test]
    fn proxy_change_applies_to_settings() {
        let mut s = Settings::default();
        Change::Proxy("socks5://127.0.0.1:1080".into()).apply(&mut s);
        assert_eq!(s.proxy, "socks5://127.0.0.1:1080");
        // Credentials embedded in Change::Proxy are stripped before touching Settings.
        Change::Proxy("http://ada:secret@proxy.example:8080".into()).apply(&mut s);
        assert_eq!(s.proxy, "http://proxy.example:8080");
        Change::Proxy(String::new()).apply(&mut s);
        assert_eq!(s.proxy, "");
    }

    #[test]
    fn proxy_change_stores_credentials_only_in_secret_store_never_settings() {
        use std::cell::RefCell;

        let _lock = crate::controller::startup::PROXY_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                featherplay_proxy::clear_custom();
            }
        }
        let _reset = Reset;

        let mut settings = Settings::default();
        let store = RefCell::new(None::<String>);

        // 1. Pasting user:pass@ stores credentials in the secret store and strips settings.proxy.
        let outcome = apply_proxy_change_with(
            &mut settings,
            "http://ada:s3cret@proxy.example:8080",
            || store.borrow().clone(),
            |a| {
                *store.borrow_mut() = Some(a.to_string());
                Ok(())
            },
            || {
                *store.borrow_mut() = None;
                Ok(())
            },
        );
        assert_eq!(
            outcome,
            ProxyChangeOutcome {
                save_settings: true,
                route_changed: true,
                toast_error: None,
            }
        );
        assert_eq!(settings.proxy, "http://proxy.example:8080");
        assert_eq!(store.borrow().as_deref(), Some("ada:s3cret"));
        assert!(featherplay_proxy::custom().unwrap().has_auth());

        // 2. Updating port on the same host preserves stored credentials.
        let outcome = apply_proxy_change_with(
            &mut settings,
            "https://proxy.example:8443",
            || store.borrow().clone(),
            |_| panic!("should not overwrite secret"),
            || panic!("should not delete secret on same host"),
        );
        assert!(outcome.save_settings && outcome.route_changed && outcome.toast_error.is_none());
        assert_eq!(settings.proxy, "https://proxy.example:8443");
        assert_eq!(store.borrow().as_deref(), Some("ada:s3cret"));
        assert!(featherplay_proxy::custom().unwrap().has_auth());

        // 3. Updating credentials via ProxyAuth updates the store without touching settings.proxy.
        let new_auth = ProxyAuth::from_raw_pair("bob", "p:ss@1").unwrap();
        let outcome = apply_proxy_auth_change_with(
            &settings,
            Some(&new_auth),
            |a| {
                *store.borrow_mut() = Some(a.to_string());
                Ok(())
            },
            || panic!("should not delete secret"),
        );
        assert!(!outcome.save_settings && outcome.route_changed && outcome.toast_error.is_none());
        assert_eq!(settings.proxy, "https://proxy.example:8443");
        assert_eq!(store.borrow().as_deref(), Some("bob:p%3Ass%401"));
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("bob"));

        // 4. Switching to a different host clears the old proxy's credentials.
        let outcome = apply_proxy_change_with(
            &mut settings,
            "socks5://127.0.0.1:1080",
            || store.borrow().clone(),
            |_| panic!("should not store secret"),
            || {
                *store.borrow_mut() = None;
                Ok(())
            },
        );
        assert!(outcome.save_settings && outcome.route_changed && outcome.toast_error.is_none());
        assert_eq!(settings.proxy, "socks5://127.0.0.1:1080");
        assert_eq!(*store.borrow(), None);
        assert!(!featherplay_proxy::custom().unwrap().has_auth());

        // 5. Store write failure surfaces a clear toast error and still never writes passwords to settings.
        let outcome = apply_proxy_change_with(
            &mut settings,
            "http://ada:topsecret@proxy.example:8080",
            || None,
            |_| Err("no keyring running".into()),
            || Ok(()),
        );
        assert!(outcome.save_settings && outcome.route_changed);
        assert!(outcome.toast_error.is_some());
        assert_eq!(settings.proxy, "http://proxy.example:8080");
        assert!(!settings.proxy.contains("topsecret"));

        // 6. Clearing proxy deletes stored credentials and clears active proxy.
        *store.borrow_mut() = Some("ada:topsecret".into());
        let outcome = apply_proxy_change_with(
            &mut settings,
            "",
            || store.borrow().clone(),
            |_| Ok(()),
            || {
                *store.borrow_mut() = None;
                Ok(())
            },
        );
        assert!(outcome.save_settings && outcome.route_changed && outcome.toast_error.is_none());
        assert_eq!(settings.proxy, "");
        assert_eq!(*store.borrow(), None);
        assert_eq!(featherplay_proxy::custom(), None);
    }
}
