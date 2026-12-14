//! Settings page (ui/pages/settings.slint): every field of `Settings`, the output devices,
//! hotkeys, the music account, the Discord presence options with a preview of the activity,
//! the accent with its custom colour picker, and scrobbling: the Last.fm connection and API
//! settings, and the ListenBrainz token, and the local API with its port and token. Keys and
//! tokens typed into the dialog go straight to the controller, which stores them; the page
//! never reads them back. The local API's token comes from the controller for Copy and is
//! kept on this thread, never in a Slint property: the page shows it masked.
//!
//! The window keeps its own copy of the settings for what it applies itself (the close
//! button, the theme, the accent, the hotkeys, which live on this thread). Every change goes to
//! the controller as a `Change`, which applies the rest live and saves the file.
//!
//! Each section's code is in its own module in `settings/`, as the page's Slint is; the
//! shared state, `init`, `show`, the dialogs' opening and closing, and the switches
//! (`toggled`) stay here. The page's search, and the settings among the top bar's
//! suggestions, are `settings/search.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use featherplay_controller::presence::Status as DiscordStatus;
use featherplay_controller::scrobbler::build_keys;
use featherplay_core::tr;
use featherplay_integrations::local_api::Token;
use featherplay_platform::{Feature, supports};
use featherplay_store::{
    Backdrop, BarVisualizer, CardSize, CloseAction, DesktopLyrics, Equalizer, Paths, Renderer,
    Settings, TRANSLATION_FOLLOWS_APP, WindowPlace,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::Ctx;
use crate::controller::{
    AccountAction, Action, Change, LastfmStatus, ListenBrainzStatus, PlayerState,
};
use crate::router::Page;
use crate::ui::{
    Frame, LibraryData, LyricsData, Player, SettingKey, SettingsData, SettingsDialog, SidebarData,
    Theme, Tooltips,
};
use crate::{desktop_lyrics, follow, language, lyrics, shell, updates};

mod discord;
mod local_api;
mod lyrics_size;
mod playback;
mod quick_key;
mod scrobbling;
pub mod search;
mod shortcuts;
mod sound;
mod startup;
mod window;

pub use discord::{Preview, PreviewTime, discord_changed, discord_preview, step_minutes};
pub use local_api::{local_api_changed, mask, parse_port, show_local_api_for_snapshot};
pub use lyrics_size::{pick_lyrics_size, reset_lyrics, show_lyrics_resettable};
pub use playback::{show_sleep_timer_for_snapshot, show_speed_for_snapshot};
pub use quick_key::{capture_text, show_for_snapshot as show_quick_key_for_snapshot};
pub use scrobbling::{
    check_keys, lastfm_changed, lastfm_keys_changed, lastfm_refused, listenbrainz_changed,
    open_service, show_dialog_for_snapshot, show_scrobbling_for_snapshot,
};
pub use shortcuts::show_shortcuts_for_snapshot;
pub use sound::show_sound_for_snapshot;
pub use startup::use_entry as use_autostart_entry;
pub use window::{apply_colour_theme, apply_theme, check_hotkeys, reload_themes};

use discord::{
    discord_options, show_discord, show_preview, status_text_choice, time_choice, unlight,
};
use local_api::{copy_api_token, local_api_port_entered};
use lyrics_size::show_lyrics_size;
use playback::{
    crossfade_index, pick_crossfade, pick_skip_silence, pick_sleep_fade, pick_speed,
    pick_volume_step, show_speed, show_volume_step, skip_silence_index, sleep_fade_index,
};
use scrobbling::{lastfm_state, listenbrainz_state, save_keys, save_token};
use shortcuts::keycaps;
use sound::{
    eq_band_moved, loudness_index, pick_device, pick_equalizer, pick_loudness,
    pick_streaming_quality, set_devices, set_equalizer, show_equalizer, streaming_quality_index,
};
use window::{
    CLOSE_ACTIONS, accent_swatches, appearance, close_action_index, colour_theme_cards,
    colour_theme_index, custom_hex_entered, custom_hue_moved, fill_default_hotkeys, hotkeys_edited,
    open_colour_settings, open_themes_folder, pick_accent, pick_backdrop, pick_card_size,
    pick_colour_theme_at, pick_language, pick_theme, show_accent, show_card_size, show_custom,
    show_languages, shown_accent_index, theme_mode,
};

/// Shown with `--fixtures`, so snapshots don't depend on the machine.
const FIXTURE_DEVICES: [&str; 2] = ["Speakers (Realtek(R) Audio)", "Headphones (WH-1000XM4)"];

thread_local! {
    static SETTINGS: RefCell<Settings> = RefCell::new(Settings::default());
    /// The device list as shown: `None` is the system default.
    static DEVICES: RefCell<Vec<Option<String>>> = const { RefCell::new(Vec::new()) };
    static LASTFM: Cell<LastfmStatus> = const { Cell::new(LastfmStatus::SignedOut) };
    static LISTENBRAINZ: Cell<ListenBrainzStatus> =
        const { Cell::new(ListenBrainzStatus::SignedOut) };
    /// The Discord preview as shown, so a player update that changes nothing in it (the
    /// position, the volume) doesn't touch the page.
    static PREVIEW: RefCell<Option<Preview>> = const { RefCell::new(None) };
    /// The local API's token, for Copy.
    static API_TOKEN: RefCell<Option<Token>> = const { RefCell::new(None) };
    /// The settings `app::run` read at startup, for `init`: the file is read once.
    static AT_START: RefCell<Option<Settings>> = const { RefCell::new(None) };
    /// The themes folder, read on a thread of its own while the window is made
    /// (`read_at_start`); `init` waits for it.
    static THEMES_AT_START: RefCell<Option<std::thread::JoinHandle<Option<crate::palettes::Scan>>>> =
        const { RefCell::new(None) };
    /// Whether Settings-page-only data (swatches, language list) has been populated yet.
    static PAGE_POPULATED: Cell<bool> = const { Cell::new(false) };
}

/// The settings as `app::run` read them at startup: `init` takes them instead of reading the
/// file again. Without them (tests, snapshots), `init` reads the file.
pub fn read_at_start(settings: Settings) {
    AT_START.with(|s| *s.borrow_mut() = Some(settings));
    // The user's theme files, read beside the window's making rather than before it, on the
    // UI thread: the folder may sit on a slow share.
    let read = crate::palettes::reader(Paths::resolve().themes());
    let reading = std::thread::Builder::new()
        .name("featherplay-themes".into())
        .spawn(read)
        .ok();
    THEMES_AT_START.with(|t| *t.borrow_mut() = reading);
}

/// Whether the Up next panel was open and Now playing's side panel shown when the app last
/// ran, as the settings were read at startup (`queue_panel::restore`). The controller saves
/// their later changes, which this copy doesn't follow.
pub fn panels_at_start() -> (bool, bool) {
    SETTINGS.with(|s| {
        let s = s.borrow();
        (s.queue_open, s.nowplaying_side_open)
    })
}

/// What closing the window does.
pub fn close_action() -> CloseAction {
    SETTINGS.with(|s| s.borrow().close_action)
}

/// Saves `action` as what closing the window does (the close dialog's "Remember my
/// choice", or the page's own choice) and shows it on the page.
pub fn set_close_action(ctx: &Ctx, action: CloseAction) {
    if let Some(ui) = ctx.window() {
        ui.global::<SettingsData>()
            .set_close_action(close_action_index(action));
    }
    if close_action() != action {
        commit(ctx, Change::CloseAction(action));
    }
}

/// Whether lyrics show at all ("Show lyrics"): off, nothing looks them up.
pub fn lyrics_shown() -> bool {
    SETTINGS.with(|s| s.borrow().lyrics)
}

/// Desktop lyrics: on or off, and how the strip was left.
pub fn desktop_lyrics() -> DesktopLyrics {
    SETTINGS.with(|s| s.borrow().desktop_lyrics.clone())
}

/// Saves desktop lyrics' setting and how the strip was left (`desktop_lyrics`).
pub fn set_desktop_lyrics(ctx: &Ctx, value: DesktopLyrics) {
    if desktop_lyrics() != value {
        commit(ctx, Change::DesktopLyrics(value));
        show_lyrics_resettable(ctx);
    }
}

/// Whether the mini player remembers being expanded to its lyrics view.
pub fn mini_lyrics() -> bool {
    SETTINGS.with(|s| s.borrow().mini_lyrics)
}

/// Saves whether the mini player is expanded to its lyrics view. Not a row of Settings, so
/// its search stays as it is.
pub fn set_mini_lyrics(ctx: &Ctx, on: bool) {
    if mini_lyrics() != on {
        let change = Change::MiniLyrics(on);
        SETTINGS.with(|s| change.apply(&mut s.borrow_mut()));
        ctx.send(Action::Account(AccountAction::Set(change)));
    }
}

/// Whether Library's card tabs show a list rather than the card grid.
pub fn library_list_view() -> bool {
    SETTINGS.with(|s| s.borrow().library_list_view)
}

/// Saves whether Library's card tabs show a list or the card grid (`LibraryData.view`). Not
/// a row of Settings, so its search stays as it is.
pub fn set_library_list_view(ctx: &Ctx, on: bool) {
    if library_list_view() != on {
        let change = Change::LibraryListView(on);
        SETTINGS.with(|s| change.apply(&mut s.borrow_mut()));
        ctx.send(Action::Account(AccountAction::Set(change)));
    }
}

/// Saves the sidebar folded to its rail or unfolded (the sidebar toggle, Ctrl+B). Not a row
/// of the page, so its search stays as it is.
fn set_sidebar_collapsed(ctx: &Ctx, collapsed: bool) {
    let change = Change::SidebarCollapsed(collapsed);
    SETTINGS.with(|s| change.apply(&mut s.borrow_mut()));
    ctx.send(Action::Account(AccountAction::Set(change)));
}

/// The user's accent (`accent`): under a colour theme the window may show the theme's own
/// instead (`theme_accent`).
pub fn accent() -> featherplay_store::Accent {
    SETTINGS.with(|s| s.borrow().accent)
}

/// The player bar's visualizer (`visualizer`).
pub fn bar_visualizer() -> BarVisualizer {
    SETTINGS.with(|s| s.borrow().bar_visualizer)
}

/// The Player bar visualizer row's choice `i` (`BarVisualizer::ALL`: 0 Off, 1 Bars, 2 Line):
/// drawn at once and saved.
fn pick_bar_visualizer(ctx: &Rc<Ctx>, i: i32) {
    let Some(&mode) = usize::try_from(i)
        .ok()
        .and_then(|i| BarVisualizer::ALL.get(i))
    else {
        return;
    };
    if let Some(ui) = ctx.window() {
        ui.global::<SettingsData>().set_bar_visualizer(i);
    }
    if bar_visualizer() != mode {
        commit(ctx, Change::BarVisualizer(mode));
        crate::visualizer::set(ctx, mode);
    }
}

fn bar_visualizer_index(mode: BarVisualizer) -> i32 {
    BarVisualizer::ALL
        .iter()
        .position(|&m| m == mode)
        .unwrap_or(0) as i32
}

/// Where the main window was left (`window_place`).
pub fn main_window() -> Option<WindowPlace> {
    SETTINGS.with(|s| s.borrow().main_window)
}

/// Saves where the main window was left. Not a row of the page, so its search stays as it is.
pub fn set_main_window(ctx: &Ctx, place: WindowPlace) {
    let change = Change::MainWindow(place);
    SETTINGS.with(|s| change.apply(&mut s.borrow_mut()));
    ctx.send(Action::Account(AccountAction::Set(change)));
}

/// Whether the lyrics view may look up synced lyrics on LRCLIB.
pub fn lyrics_lrclib() -> bool {
    SETTINGS.with(|s| s.borrow().lyrics_lrclib)
}

/// Whether Unison and Lyrictified are asked for lyrics timed by the word.
pub fn lyrics_word_timed() -> bool {
    SETTINGS.with(|s| s.borrow().lyrics_word_timed)
}

/// The language lyrics are translated into now: the one picked in Settings > Lyrics, or
/// the app's while following it (`language::translation_target`).
pub fn lyrics_translation_target() -> &'static str {
    SETTINGS.with(|s| {
        language::translation_target(
            &s.borrow().lyrics_translation_target,
            featherplay_core::i18n::selected(),
            &language::bundled(),
        )
    })
}

/// Translation language's list (Settings > Lyrics) in the language shown: "Same as the app
/// (English)" first, naming the language it gives now, then the Language setting's own
/// (English and the bundled languages, by their own names, never the test one), with the
/// saved pick, and the language Translate uses now for Now playing's button.
pub(crate) fn show_translation_targets(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let setting = SETTINGS.with(|s| s.borrow().lyrics_translation_target.clone());
    let languages: Vec<_> = language::choices(false).into_iter().skip(1).collect();
    let name = |code: &str| {
        languages
            .iter()
            .find(|c| c.code == code)
            .map_or("English", |c| c.name.as_str())
    };
    let app = language::translation_target(
        TRANSLATION_FOLLOWS_APP,
        featherplay_core::i18n::selected(),
        &language::bundled(),
    );
    let names: Vec<SharedString> = std::iter::once(tr!("Same as the app ({})", name(app)).into())
        .chain(languages.iter().map(|c| c.name.as_str().into()))
        .collect();
    // Following the app (first) for anything else: a code no longer bundled.
    let at = languages
        .iter()
        .position(|c| c.code == setting)
        .map_or(0, |i| i + 1);
    let data = ui.global::<LyricsData>();
    data.set_translation_targets(ModelRc::new(VecModel::from(names)));
    data.set_translation_target(i32::try_from(at).unwrap_or(0));
    data.set_translation_language(name(lyrics_translation_target()).into());
}

/// Saves the Translation language at `i` in its list (`show_translation_targets`): whether
/// it changed.
pub(crate) fn pick_lyrics_translation_target(ctx: &Ctx, i: i32) -> bool {
    let languages = language::choices(false);
    let Some(code) = usize::try_from(i).ok().and_then(|i| match i {
        0 => Some(TRANSLATION_FOLLOWS_APP),
        i => languages.get(i).map(|c| c.code),
    }) else {
        return false;
    };
    if SETTINGS.with(|s| s.borrow().lyrics_translation_target == code) {
        return false;
    }
    commit(ctx, Change::LyricsTranslationTarget(code.into()));
    show_translation_targets(ctx);
    true
}

/// Whether the lyrics view shows a translation under each line.
pub fn lyrics_translation() -> bool {
    SETTINGS.with(|s| s.borrow().lyrics_translation)
}

/// Saves the translation button's state.
pub fn set_lyrics_translation(ctx: &Ctx, on: bool) {
    if lyrics_translation() != on {
        commit(ctx, Change::LyricsTranslation(on));
    }
}

/// Whether the lyrics view shows a Latin rendering of non-Latin lines.
pub fn lyrics_romanization() -> bool {
    SETTINGS.with(|s| s.borrow().lyrics_romanization)
}

/// Saves the romanization button's state.
pub fn set_lyrics_romanization(ctx: &Ctx, on: bool) {
    if lyrics_romanization() != on {
        commit(ctx, Change::LyricsRomanization(on));
    }
}

/// Whether songs heard go in the play record ("Listening stats").
pub fn keep_listening_stats() -> bool {
    SETTINGS.with(|s| s.borrow().keep_listening_stats)
}

/// Whether songs played go in the account's history ("Add what I play to my history").
pub fn play_history() -> bool {
    SETTINGS.with(|s| s.borrow().play_history)
}

/// Whether the app may ask GitHub about newer releases on its own ("Check for updates");
/// About's button asks whatever it says.
pub fn check_for_updates() -> bool {
    SETTINGS.with(|s| s.borrow().check_for_updates)
}

/// Whether the installed copy may download a newer release's setup ("Install updates
/// automatically").
pub fn install_updates() -> bool {
    SETTINGS.with(|s| s.borrow().install_updates)
}

/// Whether YouTube's hosts are looked up over DNS over HTTPS ("Look up YouTube directly").
pub fn dns_over_https() -> bool {
    SETTINGS.with(|s| s.borrow().dns_over_https)
}

/// The refused songs' toast's button: turns "Look up YouTube directly" on. The controller
/// then drops the old route's streams and refusals, so the queue tries those songs again.
pub fn look_up_directly(ctx: &Rc<Ctx>) {
    if let Some(ui) = ctx.window() {
        ui.global::<SettingsData>().set_dns_over_https(true);
    }
    if !dns_over_https() {
        commit(ctx, Change::DnsOverHttps(true));
    }
}

/// What identity `key` pinned to the top of the sidebar's list, newest first.
pub fn pins(key: &str) -> Vec<String> {
    SETTINGS.with(|s| s.borrow().pins.get(key).cloned().unwrap_or_default())
}

/// Stores what identity `key` pinned (the sidebar's right-click menus).
pub fn set_pins(ctx: &Ctx, key: &str, pins: Vec<String>) {
    commit(ctx, Change::Pins(key.to_string(), pins));
}

/// The browser the sign-in page's browser row last opened or was switched to, by its id.
pub fn sign_in_browser() -> Option<String> {
    SETTINGS.with(|s| s.borrow().sign_in_browser.clone())
}

/// Remembers the browser the sign-in page's row opened or was switched to.
pub fn set_sign_in_browser(ctx: &Ctx, id: &str) {
    if sign_in_browser().as_deref() != Some(id) {
        commit(ctx, Change::SignInBrowser(id.to_string()));
    }
}

/// Whether the one-time "still playing in the tray" notice has been shown.
pub fn tray_notice_shown() -> bool {
    SETTINGS.with(|s| s.borrow().tray_notice_shown)
}

/// Remembers that the tray notice has been shown, so it never shows again.
pub fn mark_tray_notice_shown(ctx: &Ctx) {
    commit(ctx, Change::TrayNoticeShown);
}

/// Whether a left click on the tray icon opens the main window instead of the mini player
/// ("Turn off the mini player").
pub fn tray_click_opens_window() -> bool {
    SETTINGS.with(|s| s.borrow().tray_click_opens_window)
}

/// Whether the sleep timer's button and tray submenu show ("Sleep timer").
pub fn sleep_timer() -> bool {
    SETTINGS.with(|s| s.borrow().sleep_timer)
}

/// Whether Home shows its Shortcuts row ("Shortcuts", Window's Home group).
pub fn shortcuts() -> bool {
    SETTINGS.with(|s| s.borrow().shortcuts)
}

/// Whether Shortcuts suggests from what's played, after the pins ("Suggest from what you
/// play"); off, nothing played is recorded.
pub fn shortcut_suggestions() -> bool {
    SETTINGS.with(|s| s.borrow().shortcut_suggestions)
}

/// Whether the player bar's buttons show their tooltips ("Show tooltips").
pub fn tooltips() -> bool {
    SETTINGS.with(|s| s.borrow().tooltips)
}

/// What draws the window ("Draw with").
pub fn renderer() -> Renderer {
    SETTINGS.with(|s| s.borrow().renderer)
}

/// The window's background, as picked (`backdrop` shows what Windows lets it be).
pub fn backdrop() -> Backdrop {
    SETTINGS.with(|s| s.borrow().backdrop)
}

/// The card size in vertical grids (Library, Search, Discography).
pub fn card_size() -> CardSize {
    SETTINGS.with(|s| s.borrow().card_size)
}

/// Whether in-app frosted glass (and Windows transient Acrylic on floating popups when
/// Background is Solid) is enabled.
pub fn frosted_glass() -> bool {
    SETTINGS.with(|s| s.borrow().frosted_glass)
}

/// Whether lyrics depth-of-field blur and glow effects are enabled.
pub fn lyrics_effects() -> bool {
    SETTINGS.with(|s| s.borrow().lyrics_effects)
}

/// Once at startup: load the settings, apply the theme and the accent, connect
/// `SettingsData`.
pub fn init(ctx: &Rc<Ctx>) {
    let settings = AT_START
        .with(|s| s.borrow_mut().take())
        .unwrap_or_else(|| Settings::load(&Paths::resolve()));
    let theme = settings.theme;
    let show_lyrics = settings.lyrics;
    let language_setting = settings.language.clone();
    let sidebar_collapsed = settings.sidebar_collapsed;
    SETTINGS.with(|s| *s.borrow_mut() = settings);
    lyrics::on_changed(ctx, show_lyrics);

    let Some(ui) = ctx.window() else { return };
    // The sidebar as it was left, before the first frame: no slide at startup.
    let frame = ui.global::<Frame>();
    frame.set_sidebar_collapsed(sidebar_collapsed);
    let c = ctx.clone();
    frame.on_sidebar_toggled(move |collapsed| set_sidebar_collapsed(&c, collapsed));
    // The theme flips (the setting, or Windows under System): the window crossfades to it,
    // the cover's colours and the title bar with it.
    let c = ctx.clone();
    ui.global::<Theme>()
        .on_dark_changed(move |_| follow::theme_changed(&c));
    // The user's theme files, before the theme: it may be one. Read since `read_at_start`;
    // without it (tests, snapshots), here.
    let read = THEMES_AT_START
        .with(|t| t.borrow_mut().take())
        .map(|t| t.join());
    match read {
        Some(Ok(Some(scan))) => crate::palettes::install(scan),
        Some(Ok(None)) => {}
        _ => {
            crate::palettes::load(&Paths::resolve().themes());
        }
    }
    crate::palettes::choose(
        SETTINGS
            .with(|s| s.borrow().custom_theme.clone())
            .as_deref(),
    );
    crate::palettes::apply(&ui, SETTINGS.with(|s| s.borrow().colour_theme));
    apply_theme(ctx, theme);
    show_accent(ctx);

    let data = ui.global::<SettingsData>();
    data.set_lastfm_builtin_key(build_keys().is_some());
    PAGE_POPULATED.set(false);
    language::install();
    language::apply(&language::for_setting(&language_setting));
    // The swatches' names and the language list are populated on first Settings open, and
    // refreshed on later language changes once populated.
    let weak = Rc::downgrade(ctx);
    language::on_change(move || {
        if !PAGE_POPULATED.get() {
            return;
        }
        if let Some(c) = weak.upgrade() {
            if let Some(ui) = c.window() {
                ui.global::<SettingsData>().set_accents(accent_swatches());
                ui.global::<SettingsData>()
                    .set_colour_themes(colour_theme_cards());
            }
            show_languages(&c);
        }
    });
    search::init(ctx);
    show_shell(ctx);
    crate::backdrop::sync_visual_effects(&ui);

    let c = ctx.clone();
    data.on_toggled(move |key, on| toggled(&c, key, on));
    let c = ctx.clone();
    data.on_forget_suggestions(move || {
        crate::sidebar::forget_suggestions(&c);
        c.toast(tr!("Shortcuts forgot what you played"));
    });
    let c = ctx.clone();
    data.on_clear_stats(move || crate::pages::stats::clear(&c));
    let c = ctx.clone();
    data.on_past_bring_in(move || crate::pages::stats::bring_in(&c, true));
    let c = ctx.clone();
    data.on_past_stop(move || crate::pages::stats::bring_in(&c, false));
    let c = ctx.clone();
    data.on_past_take_out(move || crate::pages::stats::take_out(&c));
    let c = ctx.clone();
    data.on_pick_device(move |i| pick_device(&c, i));
    let c = ctx.clone();
    data.on_pick_appearance(move |a| pick_theme(&c, theme_mode(a)));
    let c = ctx.clone();
    data.on_pick_colour_theme(move |i| pick_colour_theme_at(&c, i));
    data.on_open_themes_folder(open_themes_folder);
    let c = ctx.clone();
    data.on_reload_themes(move || reload_themes(&c));
    let c = ctx.clone();
    data.on_pick_backdrop(move |i| pick_backdrop(&c, i));
    let c = ctx.clone();
    data.on_pick_card_size(move |i| pick_card_size(&c, i));
    let c = ctx.clone();
    data.on_pick_bar_visualizer(move |i| pick_bar_visualizer(&c, i));
    let c = ctx.clone();
    data.on_open_colour_settings(move || open_colour_settings(&c));
    let c = ctx.clone();
    data.on_pick_language(move |i| pick_language(&c, i));
    let c = ctx.clone();
    data.on_pick_accent(move |i| pick_accent(&c, i));
    let c = ctx.clone();
    data.on_custom_hue_moved(move |degrees, done| custom_hue_moved(&c, degrees, done));
    let c = ctx.clone();
    data.on_custom_hex_entered(move |text| custom_hex_entered(&c, &text));
    let c = ctx.clone();
    data.on_hotkey_edited(move |_, _| hotkeys_edited(&c));
    quick_key::init(ctx);
    let c = ctx.clone();
    data.on_lastfm_connect(move || {
        lastfm_changed(&c, LastfmStatus::Opening, None);
        c.send(Action::Account(AccountAction::LastfmConnect));
    });
    let c = ctx.clone();
    data.on_lastfm_approved(move || {
        lastfm_changed(&c, LastfmStatus::Finishing, None);
        c.send(Action::Account(AccountAction::LastfmApproved));
    });
    let c = ctx.clone();
    data.on_lastfm_cancel(move || c.send(Action::Account(AccountAction::LastfmCancel)));
    let c = ctx.clone();
    data.on_lastfm_sign_out(move || c.send(Action::Account(AccountAction::LastfmSignOut)));
    let c = ctx.clone();
    data.on_open_dialog(move |which| open_dialog(&c, which));
    let c = ctx.clone();
    data.on_close_dialog(move || close_dialog(&c));
    let c = ctx.clone();
    data.on_lastfm_keys_save(move |key, secret| save_keys(&c, &key, &secret));
    let c = ctx.clone();
    data.on_lastfm_keys_remove(move || {
        close_dialog(&c);
        c.send(Action::Account(AccountAction::LastfmKeys(None)));
    });
    let c = ctx.clone();
    data.on_listenbrainz_save(move |token| save_token(&c, &token));
    let c = ctx.clone();
    data.on_listenbrainz_remove(move || c.send(Action::Account(AccountAction::ListenbrainzRemove)));
    let c = ctx.clone();
    data.on_sign_out(move || c.send(Action::Account(AccountAction::SignOut)));
    let c = ctx.clone();
    data.on_discord_connect(move || c.send(Action::Account(AccountAction::DiscordConnect)));
    let c = ctx.clone();
    data.on_discord_clear(move || c.send(Action::Account(AccountAction::DiscordClear)));
    let c = ctx.clone();
    data.on_discord_step_minutes(move |dir| {
        discord_options(&c, |o| {
            o.clear_after_minutes = step_minutes(o.clear_after_minutes, dir)
        });
    });
    let c = ctx.clone();
    data.on_discord_pick_time(move |i| {
        discord_options(&c, |o| o.time = time_choice(i));
    });
    let c = ctx.clone();
    data.on_discord_pick_status_text(move |i| {
        discord_options(&c, |o| o.status_text = status_text_choice(i));
    });
    let c = ctx.clone();
    data.on_discord_custom_app_id_entered(move |text| discord_custom_app_id_entered(&c, &text));
    let c = ctx.clone();
    data.on_proxy_entered(move |text| proxy_entered(&c, &text));
    let c = ctx.clone();
    data.on_proxy_auth_entered(move |user, pass| proxy_auth_entered(&c, &user, &pass));
    let c = ctx.clone();
    data.on_proxy_auth_cleared(move || proxy_auth_cleared(&c));
    let c = ctx.clone();
    data.on_local_api_port_entered(move |text| local_api_port_entered(&c, &text));
    data.on_local_api_copy(copy_api_token);
    let c = ctx.clone();
    data.on_local_api_regenerate(move || {
        c.send(Action::Account(AccountAction::LocalApiRegenerate));
    });
    let c = ctx.clone();
    data.on_pick_close_action(move |i| {
        if let Some(&action) = usize::try_from(i).ok().and_then(|i| CLOSE_ACTIONS.get(i)) {
            set_close_action(&c, action);
        }
    });
    let c = ctx.clone();
    data.on_pick_volume_step(move |i| pick_volume_step(&c, i));
    let c = ctx.clone();
    data.on_pick_streaming_quality(move |i| pick_streaming_quality(&c, i));
    // One model for the dialog's bands, updated row by row, so a band keeps its focus
    // while it moves.
    data.set_eq_bands(ModelRc::new(VecModel::from(vec![0; 5])));
    let c = ctx.clone();
    data.on_pick_equalizer(move |i| pick_equalizer(&c, i));
    let c = ctx.clone();
    data.on_eq_band_moved(move |band, db| eq_band_moved(&c, band, db));
    let c = ctx.clone();
    data.on_eq_reset(move || set_equalizer(&c, Equalizer::Off, [0; 5]));
    let c = ctx.clone();
    data.on_pick_loudness(move |i| pick_loudness(&c, i));
    let c = ctx.clone();
    data.on_pick_skip_silence(move |i| pick_skip_silence(&c, i));
    let c = ctx.clone();
    data.on_pick_crossfade(move |i| pick_crossfade(&c, i));
    let c = ctx.clone();
    data.on_pick_sleep_fade(move |i| pick_sleep_fade(&c, i));
    // Settings' row and the bar's popup share the chips.
    let c = ctx.clone();
    ui.global::<Player>()
        .on_pick_speed(move |i| pick_speed(&c, i));
}

/// The page is being shown: refresh the devices and the Last.fm state.
pub fn open(ctx: &Rc<Ctx>) {
    if !PAGE_POPULATED.replace(true) {
        if let Some(ui) = ctx.window() {
            ui.global::<SettingsData>().set_accents(accent_swatches());
        }
        show_languages(ctx);
    }
    show(ctx);
    // The gallery, and the folder again: a theme file may have been edited since.
    window::show_themes(ctx);
    crate::pages::stats::show_brought_in(ctx);
    // Windows' Startup apps may have turned featherplay off since; read off the UI thread.
    startup::show(ctx);
    if let Some(ui) = ctx.window() {
        // No option is under the pointer yet (one hovered as the page was left is gone).
        unlight(&ui.global::<SettingsData>());
        // A search left behind is gone: the page opens whole.
        search::reset(&ui);
    }
    if ctx.catalog.fixtures().is_some() {
        let names = FIXTURE_DEVICES.iter().map(|d| d.to_string()).collect();
        set_devices(ctx, names);
        discord_changed(ctx, DiscordStatus::Connected);
        return;
    }
    ctx.send(Action::Account(AccountAction::LastfmStatus));
    ctx.send(Action::Account(AccountAction::DiscordCheck));
    ctx.send(Action::Account(AccountAction::LocalApiCheck));
    ctx.load_for_page(
        |_| async {
            featherplay_controller::task::blocking(featherplay_audio::output_devices)
                .await
                .unwrap_or_default()
        },
        |ctx, _, names| set_devices(ctx, names),
    );
}

/// The controller's state changed: the accent follows the cover, and the Discord preview
/// the track while Settings shows (`open` brings it up to date).
pub fn player_changed(ctx: &Rc<Ctx>, state: &PlayerState) {
    follow::player_changed(ctx, state);
    if ctx.current_page() == Page::Settings {
        let options = SETTINGS.with(|s| s.borrow().discord_options.clone());
        show_preview(ctx, &options, Some(state));
    }
}

/// The desktop's tray came or went (`shell::tray_shown`), or the tray icon was just put
/// there: the tray's options show or hide, and the bar's mini player button the other way.
pub fn tray_changed(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    ui.global::<SettingsData>()
        .set_has_tray(supports(Feature::Tray));
    search::refresh(&ui);
}

/// Signed in or out.
pub fn account_changed(ctx: &Rc<Ctx>, signed_in: bool) {
    let Some(ui) = ctx.window() else { return };
    ui.global::<SettingsData>().set_signed_in(signed_in);
}

/// Opens a dialog with empty fields.
fn open_dialog(ctx: &Ctx, which: SettingsDialog) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    clear_fields(&data);
    if which == SettingsDialog::Shortcuts {
        // Where the desktop has none, they're not registered: not listed either.
        let hotkeys = SETTINGS
            .with(|s| s.borrow().hotkeys.clone())
            .filter(|_| supports(Feature::GlobalHotkeys));
        let keys: Vec<ModelRc<SharedString>> = hotkeys
            .iter()
            .flat_map(|h| [&h.play_pause, &h.next, &h.previous])
            .map(|k| keycaps(k))
            .collect();
        data.set_hotkey_keys(ModelRc::new(VecModel::from(keys)));
    }
    data.set_dialog(which);
}

fn close_dialog(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    // Typed keys and tokens don't stay in the window after it closes.
    clear_fields(&data);
    data.set_dialog(SettingsDialog::None);
}

fn clear_fields(data: &SettingsData) {
    data.set_dialog_key("".into());
    data.set_dialog_secret("".into());
    data.set_dialog_token("".into());
    data.set_dialog_error("".into());
}

/// Populates only the properties read outside the Settings page at startup (frame, bar,
/// tooltips, sidebar, lyrics menu, top-bar setting suggestions). Settings-page-only setters
/// wait until `open`.
fn show_shell(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    let s = SETTINGS.with(|s| s.borrow().clone());
    ui.global::<Frame>()
        .set_own_bar(crate::title_bar::wanted(s.system_title_bar));
    ui.global::<Tooltips>().set_on(s.tooltips);
    ui.global::<SidebarData>()
        .set_show_stats(s.keep_listening_stats);
    show_speed(ctx, s.playback_speed);
    ui.global::<Player>()
        .set_volume_step(i32::from(s.volume_step));
    let lyrics_data = ui.global::<LyricsData>();
    lyrics_data.set_translation_on(s.lyrics_translation);
    lyrics_data.set_romanization_on(s.lyrics_romanization);
    show_translation_targets(ctx);
    show_lyrics_size(ctx, s.lyrics_size);
    show_card_size(ctx, s.card_size);
    ui.global::<LibraryData>()
        .set_view(i32::from(s.library_list_view));
    data.set_bar_visualizer(bar_visualizer_index(s.bar_visualizer));
    data.set_sleep_timer(s.sleep_timer);
    data.set_crossfade(crossfade_index(s.crossfade));
    data.set_close_action(close_action_index(s.close_action));
    data.set_has_notifications(supports(Feature::Notifications));
    data.set_has_tray(supports(Feature::Tray));
    data.set_has_hotkeys(supports(Feature::GlobalHotkeys));
    data.set_on_windows(cfg!(windows));
    data.set_offer_languages(language::offered());
    data.set_frosted_glass(s.frosted_glass);
    data.set_settings_in_suggestions(s.settings_in_suggestions);
    data.set_signed_in(ctx.signed_in());
    data.set_lyrics(s.lyrics);
    data.set_lyrics_word_timed(s.lyrics_word_timed);
    data.set_lyrics_effects(s.lyrics_effects);
    data.set_desktop_lyrics(s.desktop_lyrics.on);
    data.set_desktop_lyrics_here(desktop_lyrics::available());
    data.set_discord(s.discord);
    data.set_local_api(s.local_api);
    data.set_amuse(s.amuse);
}

/// Fills the page from the window's copy of the settings.
fn show(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    let s = SETTINGS.with(|s| s.borrow().clone());
    data.set_prefer_song_versions(s.prefer_song_versions);
    data.set_skip_non_music(s.skip_non_music_in_radio);
    data.set_autoplay(s.autoplay);
    show_volume_step(ctx, s.volume_step);
    show_equalizer(&data, &s);
    data.set_loudness(loudness_index(s.loudness));
    data.set_match_volumes(s.match_volumes);
    data.set_skip_silence(skip_silence_index(s.skip_silence));
    data.set_crossfade(crossfade_index(s.crossfade));
    data.set_fade_on_skip(s.fade_on_skip);
    data.set_sleep_timer(s.sleep_timer);
    data.set_sleep_fade(sleep_fade_index(s.sleep_fade));
    show_speed(ctx, s.playback_speed);
    data.set_streaming_quality(streaming_quality_index(s.streaming_quality));
    data.set_skip_disliked(s.skip_disliked);
    data.set_sponsorblock(s.sponsorblock);
    data.set_scrobbling(s.scrobbling);
    data.set_scrobble(s.lastfm_enabled);
    data.set_listenbrainz(s.listenbrainz_enabled);
    data.set_scrobble_other_media(s.scrobble_other_media);
    data.set_alternative_titles(s.alternative_titles);
    data.set_alternative_artists(s.alternative_artists);
    data.set_discord(s.discord);
    show_discord(&data, &s.discord_options);
    let custom_id = s.discord_options.valid_custom_app_id().unwrap_or("");
    data.set_discord_custom_app_id(custom_id.into());
    data.set_discord_custom_app_id_input(custom_id.into());
    data.set_discord_custom_app_id_error("".into());
    show_preview(ctx, &s.discord_options, ctx.player().as_ref());
    show_custom(&data, s.custom_accent);
    data.set_notifications(s.notifications);
    data.set_has_notifications(featherplay_platform::supports(
        featherplay_platform::Feature::Notifications,
    ));
    data.set_close_action(close_action_index(s.close_action));
    data.set_tray_click_opens_window(s.tray_click_opens_window);
    data.set_start_in_tray(s.start_in_tray);
    data.set_has_tray(supports(Feature::Tray));
    data.set_has_hotkeys(supports(Feature::GlobalHotkeys));
    data.set_on_windows(cfg!(windows));
    data.set_tooltips(s.tooltips);
    ui.global::<Tooltips>().set_on(s.tooltips);
    data.set_system_title_bar(s.system_title_bar);
    data.set_backdrop(crate::backdrop::index(s.backdrop));
    data.set_frosted_glass(s.frosted_glass);
    show_card_size(ctx, s.card_size);
    data.set_bar_visualizer(bar_visualizer_index(s.bar_visualizer));
    data.set_lyrics_effects(s.lyrics_effects);
    data.set_processor_draws(s.renderer == Renderer::Software);
    data.set_drawing_fallback(crate::app::gpu_unavailable());
    crate::app::show_drawing(&data);
    ui.global::<Frame>()
        .set_own_bar(crate::title_bar::wanted(s.system_title_bar));
    data.set_settings_in_suggestions(s.settings_in_suggestions);
    data.set_home_shortcuts(s.shortcuts);
    data.set_shortcut_suggestions(s.shortcut_suggestions);
    data.set_keep_listening_stats(s.keep_listening_stats);
    ui.global::<SidebarData>()
        .set_show_stats(s.keep_listening_stats);
    data.set_accent(shown_accent_index(&s));
    data.set_colour_theme(colour_theme_index(s.colour_theme));
    data.set_appearance(appearance(s.theme));
    data.set_hotkeys(s.hotkeys.is_some());
    if let Some(h) = &s.hotkeys {
        data.set_hotkey_play_pause(h.play_pause.as_str().into());
        data.set_hotkey_next(h.next.as_str().into());
        data.set_hotkey_previous(h.previous.as_str().into());
    }
    quick_key::show(ctx, &s);
    data.set_signed_in(ctx.signed_in());
    data.set_lyrics(s.lyrics);
    data.set_lyrics_lrclib(s.lyrics_lrclib);
    data.set_lyrics_word_timed(s.lyrics_word_timed);
    let lyrics_data = ui.global::<LyricsData>();
    lyrics_data.set_translation_on(s.lyrics_translation);
    lyrics_data.set_romanization_on(s.lyrics_romanization);
    data.set_desktop_lyrics(s.desktop_lyrics.on);
    data.set_desktop_lyrics_here(desktop_lyrics::available());
    show_lyrics_size(ctx, s.lyrics_size);
    show_lyrics_resettable(ctx);
    data.set_play_history(s.play_history);
    data.set_check_for_updates(s.check_for_updates);
    data.set_install_updates(s.install_updates);
    let clean_proxy = featherplay_proxy::split_credentials(&s.proxy)
        .ok()
        .flatten()
        .map(|(clean, _)| clean)
        .unwrap_or_default();
    let has_auth =
        !clean_proxy.is_empty() && featherplay_proxy::custom().is_some_and(|p| p.has_auth());
    let username = if has_auth {
        featherplay_proxy::custom_username().unwrap_or_default()
    } else {
        String::new()
    };
    data.set_proxy(clean_proxy.as_str().into());
    data.set_proxy_input(clean_proxy.as_str().into());
    data.set_proxy_error("".into());
    data.set_proxy_has_auth(has_auth);
    data.set_proxy_username(username.as_str().into());
    data.set_proxy_username_input(username.as_str().into());
    data.set_proxy_password_input("".into());
    data.set_proxy_auth_error("".into());
    data.set_dns_over_https(s.dns_over_https);
    // A proxy looks the names up itself: the setting does nothing then.
    data.set_youtube_proxied(featherplay_proxy::for_url(featherplay_proxy::YOUTUBE).is_some());
    data.set_local_api(s.local_api);
    data.set_local_api_port(s.local_api_port.to_string().into());
    data.set_local_api_port_error("".into());
    data.set_amuse(s.amuse);
    data.set_lastfm_state(lastfm_state(LASTFM.with(Cell::get)));
    data.set_listenbrainz_state(listenbrainz_state(LISTENBRAINZ.with(Cell::get)));
}

/// Applies `change` to the window's copy and sends it to the controller. A search shown
/// runs again: the change may bring rows in or take them away (Crossfade's Fade on skip).
fn commit(ctx: &Ctx, change: Change) {
    SETTINGS.with(|s| change.apply(&mut s.borrow_mut()));
    ctx.send(Action::Account(AccountAction::Set(change)));
    if let Some(ui) = ctx.window() {
        search::refresh(&ui);
    }
}

fn discord_custom_app_id_entered(ctx: &Ctx, text: &str) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    if featherplay_store::settings::is_valid_discord_app_id(text) {
        let trimmed = text.trim().to_string();
        data.set_discord_custom_app_id_error("".into());
        data.set_discord_custom_app_id(trimmed.as_str().into());
        data.set_discord_custom_app_id_input(trimmed.as_str().into());
        discord_options(ctx, |o| o.custom_app_id = trimmed);
        search::refresh(&ui);
    } else {
        data.set_discord_custom_app_id_error(
            tr!("Enter a 17 to 20 digit Discord application ID, or leave blank for default.")
                .into(),
        );
        search::refresh(&ui);
    }
}

fn proxy_entered(ctx: &Ctx, text: &str) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    let trimmed = text.trim().to_string();
    match featherplay_proxy::split_credentials(&trimmed) {
        Ok(None) => {
            featherplay_proxy::clear_custom();
            data.set_proxy_error("".into());
            data.set_proxy("".into());
            data.set_proxy_input("".into());
            data.set_proxy_has_auth(false);
            data.set_proxy_username("".into());
            data.set_proxy_username_input("".into());
            data.set_proxy_password_input("".into());
            data.set_proxy_auth_error("".into());
            data.set_youtube_proxied(
                featherplay_proxy::for_url(featherplay_proxy::YOUTUBE).is_some(),
            );
            commit(ctx, Change::Proxy(String::new()));
        }
        Ok(Some((clean, Some(auth)))) => {
            match featherplay_proxy::combine_credentials(&clean, Some(&auth))
                .and_then(|combined| featherplay_proxy::set_custom(&combined))
            {
                Ok(_) => {
                    let username = featherplay_proxy::credentials_username(&auth);
                    data.set_proxy_error("".into());
                    data.set_proxy(clean.as_str().into());
                    data.set_proxy_input(clean.as_str().into());
                    data.set_proxy_has_auth(true);
                    data.set_proxy_username(username.as_str().into());
                    data.set_proxy_username_input(username.as_str().into());
                    data.set_proxy_password_input("".into());
                    data.set_proxy_auth_error("".into());
                    data.set_youtube_proxied(
                        featherplay_proxy::for_url(featherplay_proxy::YOUTUBE).is_some(),
                    );
                    commit(ctx, Change::Proxy(trimmed));
                }
                Err(err) => {
                    data.set_proxy_error(err.into());
                    search::refresh(&ui);
                }
            }
        }
        Ok(Some((clean, None))) => {
            let prev = SETTINGS.with(|s| s.borrow().proxy.clone());
            let keep_auth =
                data.get_proxy_has_auth() && featherplay_proxy::same_host(&prev, &clean);
            let applied = if keep_auth {
                featherplay_proxy::set_custom_preserving_auth(&clean)
            } else {
                featherplay_proxy::set_custom(&clean)
            };
            match applied {
                Ok(_) => {
                    data.set_proxy_error("".into());
                    data.set_proxy(clean.as_str().into());
                    data.set_proxy_input(clean.as_str().into());
                    if !keep_auth {
                        data.set_proxy_has_auth(false);
                        data.set_proxy_username("".into());
                        data.set_proxy_username_input("".into());
                        data.set_proxy_password_input("".into());
                        data.set_proxy_auth_error("".into());
                    }
                    data.set_youtube_proxied(
                        featherplay_proxy::for_url(featherplay_proxy::YOUTUBE).is_some(),
                    );
                    commit(ctx, Change::Proxy(clean));
                }
                Err(err) => {
                    data.set_proxy_error(err.into());
                    search::refresh(&ui);
                }
            }
        }
        Err(err) => {
            data.set_proxy_error(err.into());
            search::refresh(&ui);
        }
    }
}

fn proxy_auth_entered(ctx: &Ctx, username: &str, password: &str) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    let clean = SETTINGS.with(|s| s.borrow().proxy.clone());
    if clean.is_empty() {
        return;
    }
    let username = username.trim();
    let Some(auth) = featherplay_proxy::ProxyAuth::from_raw_pair(username, password) else {
        data.set_proxy_auth_error(
            tr!("Enter a username or password, or click Remove to clear saved credentials.").into(),
        );
        search::refresh(&ui);
        return;
    };
    match featherplay_proxy::combine_credentials(&clean, Some(auth.as_str()))
        .and_then(|combined| featherplay_proxy::set_custom(&combined))
    {
        Ok(_) => {
            let shown_user = auth.username();
            data.set_proxy_auth_error("".into());
            data.set_proxy_has_auth(true);
            data.set_proxy_username(shown_user.as_str().into());
            data.set_proxy_username_input(shown_user.as_str().into());
            data.set_proxy_password_input("".into());
            data.set_youtube_proxied(
                featherplay_proxy::for_url(featherplay_proxy::YOUTUBE).is_some(),
            );
            commit(ctx, Change::ProxyAuth(Some(auth)));
        }
        Err(err) => {
            data.set_proxy_auth_error(err.into());
            search::refresh(&ui);
        }
    }
}

fn proxy_auth_cleared(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    let clean = SETTINGS.with(|s| s.borrow().proxy.clone());
    if !clean.is_empty() {
        let _ = featherplay_proxy::set_custom(&clean);
    }
    data.set_proxy_auth_error("".into());
    data.set_proxy_has_auth(false);
    data.set_proxy_username("".into());
    data.set_proxy_username_input("".into());
    data.set_proxy_password_input("".into());
    data.set_youtube_proxied(featherplay_proxy::for_url(featherplay_proxy::YOUTUBE).is_some());
    commit(ctx, Change::ProxyAuth(None));
}

fn toggled(ctx: &Rc<Ctx>, key: SettingKey, on: bool) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    let change = match key {
        SettingKey::PreferSongVersions => {
            data.set_prefer_song_versions(on);
            Change::PreferSongVersions(on)
        }
        SettingKey::SkipNonMusic => {
            data.set_skip_non_music(on);
            Change::SkipNonMusicInRadio(on)
        }
        SettingKey::Autoplay => {
            data.set_autoplay(on);
            Change::Autoplay(on)
        }
        SettingKey::SkipDisliked => {
            data.set_skip_disliked(on);
            Change::SkipDisliked(on)
        }
        SettingKey::FadeOnSkip => {
            data.set_fade_on_skip(on);
            Change::FadeOnSkip(on)
        }
        SettingKey::SleepTimer => {
            data.set_sleep_timer(on);
            commit(ctx, Change::SleepTimer(on));
            crate::sleep::setting_changed(ctx);
            return;
        }
        SettingKey::MatchVolumes => {
            data.set_match_volumes(on);
            Change::MatchVolumes(on)
        }
        SettingKey::Sponsorblock => {
            data.set_sponsorblock(on);
            Change::Sponsorblock(on)
        }
        SettingKey::Scrobbling => {
            data.set_scrobbling(on);
            Change::Scrobbling(on)
        }
        SettingKey::Scrobble => {
            data.set_scrobble(on);
            Change::Scrobble(on)
        }
        SettingKey::Listenbrainz => {
            data.set_listenbrainz(on);
            Change::ListenBrainz(on)
        }
        SettingKey::ScrobbleOtherMedia => {
            data.set_scrobble_other_media(on);
            Change::ScrobbleOtherMedia(on)
        }
        SettingKey::AlternativeTitles => {
            data.set_alternative_titles(on);
            Change::AlternativeTitles(on)
        }
        SettingKey::AlternativeArtists => {
            data.set_alternative_artists(on);
            Change::AlternativeArtists(on)
        }
        SettingKey::Discord => {
            data.set_discord(on);
            if !on {
                // The other options go, perhaps from under the pointer.
                unlight(&data);
            }
            Change::Discord(on)
        }
        SettingKey::PlayHistory => {
            data.set_play_history(on);
            Change::PlayHistory(on)
        }
        SettingKey::CheckForUpdates => {
            data.set_check_for_updates(on);
            commit(ctx, Change::CheckForUpdates(on));
            // Turned on: a check, if one is due.
            if on {
                updates::maybe_run(ctx);
            }
            return;
        }
        SettingKey::InstallUpdates => {
            data.set_install_updates(on);
            Change::InstallUpdates(on)
        }
        SettingKey::DnsOverHttps => {
            data.set_dns_over_https(on);
            Change::DnsOverHttps(on)
        }
        SettingKey::LocalApi => {
            data.set_local_api(on);
            Change::LocalApi(on)
        }
        SettingKey::Amuse => {
            data.set_amuse(on);
            Change::Amuse(on)
        }
        SettingKey::TrayClickOpensWindow => {
            data.set_tray_click_opens_window(on);
            Change::TrayClickOpensWindow(on)
        }
        SettingKey::StartWithSystem => {
            startup::toggled(ctx, &data, on);
            // "Start in the tray" comes or goes with it.
            search::refresh(&ui);
            return;
        }
        SettingKey::StartInTray => {
            data.set_start_in_tray(on);
            Change::StartInTray(on)
        }
        SettingKey::Tooltips => {
            data.set_tooltips(on);
            if let Some(ui) = ctx.window() {
                ui.global::<Tooltips>().set_on(on);
            }
            Change::Tooltips(on)
        }
        SettingKey::SystemTitleBar => {
            data.set_system_title_bar(on);
            crate::title_bar::switch(ctx, !on);
            Change::SystemTitleBar(on)
        }
        SettingKey::FrostedGlass => {
            data.set_frosted_glass(on);
            commit(ctx, Change::FrostedGlass(on));
            crate::backdrop::sync_visual_effects(&ui);
            return;
        }
        SettingKey::LyricsEffects => {
            data.set_lyrics_effects(on);
            commit(ctx, Change::LyricsEffects(on));
            crate::backdrop::sync_visual_effects(&ui);
            return;
        }
        SettingKey::Drawing => {
            data.set_processor_draws(on);
            let renderer = if on {
                Renderer::Software
            } else {
                Renderer::Gpu
            };
            crate::app::switch_renderer(ui.window(), renderer);
            Change::Renderer(renderer)
        }
        SettingKey::SettingsInSuggestions => {
            data.set_settings_in_suggestions(on);
            Change::SettingsInSuggestions(on)
        }
        SettingKey::HomeShortcuts => {
            data.set_home_shortcuts(on);
            commit(ctx, Change::Shortcuts(on));
            crate::pages::home::shortcuts_changed(ctx);
            return;
        }
        SettingKey::KeepListeningStats => {
            data.set_keep_listening_stats(on);
            let sidebar = ui.global::<SidebarData>();
            sidebar.set_stats_animate(true);
            sidebar.set_show_stats(on);
            commit(ctx, Change::KeepListeningStats(on));
            if !on {
                ctx.drop_page(&Page::Stats);
            }
            return;
        }
        SettingKey::ShortcutSuggestions => {
            data.set_shortcut_suggestions(on);
            commit(ctx, Change::ShortcutSuggestions(on));
            crate::pages::home::shortcuts_changed(ctx);
            return;
        }
        SettingKey::DiscordAutoReconnect => {
            discord_options(ctx, |o| o.auto_reconnect = on);
            return;
        }
        SettingKey::DiscordClearOnPause => {
            discord_options(ctx, |o| o.clear_on_pause = on);
            return;
        }
        SettingKey::DiscordPlayButton => {
            discord_options(ctx, |o| o.play_button = on);
            return;
        }
        SettingKey::DiscordLinks => {
            discord_options(ctx, |o| o.links = on);
            return;
        }
        SettingKey::Notifications => {
            data.set_notifications(on);
            Change::Notifications(on)
        }
        SettingKey::Hotkeys => {
            data.set_hotkeys(on);
            if on {
                fill_default_hotkeys(&data);
                hotkeys_edited(ctx);
            } else {
                data.set_hotkeys_error("".into());
                let previous = SETTINGS.with(|s| s.borrow().hotkeys.clone());
                if let Err(e) = shell::set_hotkeys(None, previous.as_ref()) {
                    log!("hotkeys: {e}");
                }
                commit(ctx, Change::Hotkeys(None));
            }
            return;
        }
        SettingKey::Lyrics => {
            data.set_lyrics(on);
            commit(ctx, Change::Lyrics(on));
            // Which tells the mini player too.
            lyrics::on_changed(ctx, on);
            desktop_lyrics::apply(ctx);
            return;
        }
        SettingKey::DesktopLyrics => {
            desktop_lyrics::set_on(ctx, on);
            return;
        }
        // The lyrics' own switch (`lyrics::enrich`) saves it and fetches what's missing.
        SettingKey::LyricsTranslation => {
            ui.global::<LyricsData>().invoke_set_translation(on);
            return;
        }
        SettingKey::LyricsRomanization => {
            ui.global::<LyricsData>().invoke_set_romanization(on);
            return;
        }
        SettingKey::LyricsLrclib => {
            data.set_lyrics_lrclib(on);
            commit(ctx, Change::LyricsLrclib(on));
            lyrics::setting_changed(ctx);
            return;
        }
        SettingKey::LyricsWordTimed => {
            data.set_lyrics_word_timed(on);
            commit(ctx, Change::LyricsWordTimed(on));
            lyrics::setting_changed(ctx);
            return;
        }
    };
    commit(ctx, change);
}
