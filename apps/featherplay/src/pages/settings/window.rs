//! Settings' Window section (ui/pages/settings/window.slint): the close choice, the theme, the
//! window's background, the language, the accent with its custom colour picker, and the global
//! hotkeys.

use std::rc::Rc;

use featherplay_core::tr;
use featherplay_integrations::parse_hotkey;
use featherplay_store::{
    Accent, AccentColour, CardSize, CloseAction, ColourTheme, Hotkeys, ThemeMode,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{SETTINGS, commit};
use crate::app::Ctx;
use crate::controller::Change;
use crate::ui::{AccentSwatch, Appearance, SettingsData, Theme, ThemeCard};
use crate::{follow, language, palettes, shell};

/// Offered when the hotkeys are first switched on.
pub(super) const DEFAULT_HOTKEYS: [&str; 3] = ["Ctrl+Alt+Space", "Ctrl+Alt+Right", "Ctrl+Alt+Left"];
/// The close choices in the order the page lists them.
pub(super) const CLOSE_ACTIONS: [CloseAction; 3] =
    [CloseAction::Ask, CloseAction::Quit, CloseAction::Tray];

/// Background's chip `i`: the window shows it at once (`backdrop::apply`), and it's saved.
/// Ignored while a colour theme is on (themes draw solid; the saved choice comes back with Default).
pub(super) fn pick_backdrop(ctx: &Ctx, i: i32) {
    if ctx
        .window()
        .is_some_and(|ui| ui.global::<Theme>().get_themed())
    {
        return;
    }
    let Some(&b) = usize::try_from(i)
        .ok()
        .and_then(|i| crate::backdrop::CHOICES.get(i))
    else {
        return;
    };
    // Update `SETTINGS` before `backdrop::apply` so open popups (Mini Player, Quick Search,
    // Sign-in) read the new choice rather than the previous one.
    if SETTINGS.with(|s| s.borrow().backdrop) != b {
        commit(ctx, Change::Backdrop(b));
    }
    if let Some(ui) = ctx.window() {
        ui.global::<SettingsData>().set_backdrop(i);
        crate::backdrop::apply(&ui, ctx.native().as_deref(), b);
    }
}

/// Card size's index in `CardSize::ALL`: 0 Compact, 1 Standard, 2 Large.
pub(super) fn card_size_index(size: CardSize) -> i32 {
    CardSize::ALL.iter().position(|&s| s == size).unwrap_or(1) as i32
}

/// Shows `size` on vertical card grids (`Theme.card-size`) and the Settings row
/// (`SettingsData.card-size`).
pub(super) fn show_card_size(ctx: &Ctx, size: CardSize) {
    let Some(ui) = ctx.window() else { return };
    let i = card_size_index(size);
    ui.global::<Theme>().set_card_size(i);
    ui.global::<SettingsData>().set_card_size(i);
}

/// Card size's choice `i` (0 Compact, 1 Standard, 2 Large), from Library or Settings: applied
/// at once and saved.
pub(super) fn pick_card_size(ctx: &Ctx, i: i32) {
    let Some(&size) = usize::try_from(i).ok().and_then(|i| CardSize::ALL.get(i)) else {
        return;
    };
    show_card_size(ctx, size);
    if SETTINGS.with(|s| s.borrow().card_size != size) {
        commit(ctx, Change::CardSize(size));
    }
}

/// "Open Windows settings" under Background: Windows' Colors page, where Transparency effects
/// are. Off the UI thread, as the shell may take a moment.
pub(super) fn open_colour_settings(ctx: &Ctx) {
    featherplay_controller::task::blocking_detached(ctx.catalog.runtime(), || {
        if let Err(e) = featherplay_platform::open::url("ms-settings:colors") {
            log!("background: opening Windows' colour settings: {e}");
        }
    });
}

/// Shows `mode` (live, without saving): `--snapshot --theme` forces Dark or Light this way. A
/// colour theme's palette brings its own light or dark, which wins.
pub fn apply_theme(ctx: &Ctx, mode: ThemeMode) {
    let Some(ui) = ctx.window() else { return };
    // The Appearance chips keep the setting; the window shows the palette's.
    ui.global::<SettingsData>().set_appearance(appearance(mode));
    let shown = match palettes::dark(SETTINGS.with(|s| s.borrow().colour_theme)) {
        Some(true) => ThemeMode::Dark,
        Some(false) => ThemeMode::Light,
        None => mode,
    };
    // Until the flip's crossfade starts (`follow::theme_changed`).
    follow::hold(&ui);
    ui.global::<Theme>().invoke_apply(appearance(shown));
}

/// Shows the colour theme `theme` (live, without saving), with its light or dark, or the
/// Appearance setting's for the default.
pub fn apply_colour_theme(ctx: &Ctx, theme: ColourTheme) {
    let Some(ui) = ctx.window() else { return };
    SETTINGS.with(|s| s.borrow_mut().colour_theme = theme);
    ui.global::<SettingsData>()
        .set_colour_theme(colour_theme_index(theme));
    palettes::apply(&ui, theme);
    show_theme_note(&ui.global::<SettingsData>());
    apply_theme(ctx, SETTINGS.with(|s| s.borrow().theme));
    // A theme draws solid: Mica goes while one is on, and comes back with the default.
    let native = ctx.native();
    crate::backdrop::apply(
        &ui,
        native.as_deref(),
        SETTINGS.with(|s| s.borrow().backdrop),
    );
    // Between two dark (or two light) themes nothing flips, so what follows a flip follows
    // here: the open popups and the title bar.
    if let Some(native) = &native {
        crate::title_bar::colours(&ui, &**native);
    }
    if let Some(ctx) = Ctx::get() {
        // The accent follows the theme on or off: its own, or the user's again (a theme file
        // that can't be used shows the Default, and with it the user's accent).
        show_accent(&ctx);
        crate::mini::theme_changed(&ctx);
        crate::desktop_lyrics::theme_changed(&ctx);
        crate::quick_search::theme_changed(&ctx);
    }
}

/// A colour theme picked. From the Default to a theme, the accent becomes the theme's own
/// (`theme_accent`); the user's accent stays as it is, and shows again under the Default.
fn pick_colour_theme(ctx: &Rc<Ctx>, theme: ColourTheme) {
    let (was, theme_accent) = SETTINGS.with(|s| {
        let s = s.borrow();
        (s.colour_theme, s.theme_accent)
    });
    if was == theme && theme != ColourTheme::Custom {
        return;
    }
    if was == ColourTheme::Default && theme != ColourTheme::Default && !theme_accent {
        commit(ctx, Change::ThemeAccent(true));
    }
    apply_colour_theme(ctx, theme);
    commit(ctx, Change::ColourTheme(theme));
}

/// The Accent row's place for "From the theme": after the custom colour (the page's
/// `from-theme`).
const FROM_THEME: i32 = Accent::ALL.len() as i32;

/// The accent's place on the Accent row as the settings have it: "From the theme" while a
/// colour theme is on and its accent is in use, else the user's accent.
pub(super) fn shown_accent_index(s: &featherplay_store::Settings) -> i32 {
    if s.theme_accent && s.colour_theme != ColourTheme::Default {
        FROM_THEME
    } else {
        accent_index(s.accent)
    }
}

/// Puts the accent the settings name on the window and the Accent row: the user's, or under a
/// colour theme its own (`theme_accent`).
pub(super) fn show_accent(ctx: &Rc<Ctx>) {
    let s = SETTINGS.with(|s| s.borrow().clone());
    follow::set_accent(ctx, s.accent, s.custom_accent, s.theme_accent);
    if let Some(ui) = ctx.window() {
        ui.global::<SettingsData>()
            .set_accent(shown_accent_index(&s));
    }
}

pub(super) fn pick_theme(ctx: &Ctx, mode: ThemeMode) {
    if SETTINGS.with(|s| s.borrow().theme == mode) {
        return;
    }
    apply_theme(ctx, mode);
    commit(ctx, Change::Theme(mode));
}

/// The Language setting's list, in the language shown now ("System (English)" is
/// translated), with the saved choice picked, and whether the row shows: once a language
/// besides English is bundled. The test language is listed in debug builds only, and
/// doesn't make the row show (`FEATHERPLAY_LANGUAGE` shows it, `language`).
pub(super) fn show_languages(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    data.set_offer_languages(language::offered());
    let setting = SETTINGS.with(|s| s.borrow().language.clone());
    let choices = language::choices(cfg!(debug_assertions));
    let names: Vec<SharedString> = choices.iter().map(|c| c.name.as_str().into()).collect();
    // System (first) for anything else: "" from older versions, a code no longer bundled.
    let at = choices.iter().position(|c| c.code == setting).unwrap_or(0);
    data.set_language_names(ModelRc::new(VecModel::from(names)));
    data.set_language(i32::try_from(at).unwrap_or(0));
}

/// Applies the language at `i` in the list on the spot and saves it.
pub(super) fn pick_language(ctx: &Ctx, i: i32) {
    let choices = language::choices(cfg!(debug_assertions));
    let Some(code) = usize::try_from(i)
        .ok()
        .and_then(|i| choices.get(i))
        .map(|c| c.code)
    else {
        return;
    };
    if SETTINGS.with(|s| s.borrow().language == code) {
        return;
    }
    // Saved first: the change refills the list with the new choice picked.
    commit(ctx, Change::Language(code.into()));
    language::apply(&language::for_setting(code));
}

/// The Theme row's choices: the built-in themes in `ColourTheme::ALL`'s order (the default in
/// its dark greys and red), then the user's theme files that can be used (`usable`). A file
/// that can't be is no card: the row's note names it (`show_theme_note`).
pub(super) fn colour_theme_cards() -> ModelRc<ThemeCard> {
    let c = |hex: u32| slint::Color::from_argb_encoded(0xFF00_0000 | hex);
    let card = |name: SharedString, label: SharedString, d: palettes::Def| ThemeCard {
        name,
        label,
        ground: c(d.ground),
        sidebar: c(d.sidebar),
        card: c(d.card),
        text: c(d.text1),
        accent: c(d.accent),
    };
    let built_in = ColourTheme::ALL.iter().map(|&t| match t {
        ColourTheme::Default => {
            let name: SharedString = tr!("colour theme" => "Default").into();
            card(name.clone(), name, palettes::default_dark())
        }
        other => card(
            palettes::name(other).into(),
            palettes::label(other).into(),
            palettes::def(other).unwrap_or_else(palettes::default_dark),
        ),
    });
    let files = usable().into_iter().filter_map(|t| {
        let d = t.def.ok()?;
        let name: SharedString = t.name.into();
        Some(card(name.clone(), name, d))
    });
    ModelRc::new(VecModel::from(built_in.chain(files).collect::<Vec<_>>()))
}

/// The theme files as last loaded that can be used, by name: the cards after the built-in ones.
fn usable() -> Vec<palettes::CustomTheme> {
    palettes::customs()
        .into_iter()
        .filter(|t| t.def.is_ok())
        .collect()
}

/// The colour theme's place on the Theme row: a theme file's after the built-in ones, the
/// default's while the file is gone or can't be used.
pub(super) fn colour_theme_index(t: ColourTheme) -> i32 {
    let at = match t {
        ColourTheme::Custom => palettes::chosen()
            .and_then(|c| usable().iter().position(|f| f.stem == c.stem))
            .map_or(0, |i| ColourTheme::ALL.len() + i),
        t => ColourTheme::ALL.iter().position(|&x| x == t).unwrap_or(0),
    };
    at as i32
}

/// The Theme row's card `i` picked.
pub(super) fn pick_colour_theme_at(ctx: &Rc<Ctx>, i: i32) {
    let Ok(i) = usize::try_from(i) else { return };
    let theme = match ColourTheme::ALL.get(i) {
        Some(&t) => t,
        None => {
            let Some(file) = usable().into_iter().nth(i - ColourTheme::ALL.len()) else {
                return;
            };
            palettes::choose(Some(&file.stem));
            commit(ctx, Change::CustomTheme(Some(file.stem)));
            ColourTheme::Custom
        }
    };
    pick_colour_theme(ctx, theme);
}

/// The note at the foot of the Theme row's gallery, one line, with the whole story behind its
/// Why?: the theme file in use gone or unusable (the Default shows), else the files that can't
/// be used, else where the file in use is hard to read. Nothing when all's fine.
fn show_theme_note(data: &SettingsData) {
    let files = palettes::customs();
    let in_use = SETTINGS.with(|s| s.borrow().colour_theme) == ColourTheme::Custom;
    let stem = SETTINGS
        .with(|s| s.borrow().custom_theme.clone())
        .unwrap_or_default();
    let using = files.iter().find(|f| in_use && f.stem == stem);
    let refused: Vec<&palettes::CustomTheme> = files.iter().filter(|f| f.def.is_err()).collect();
    let why = |list: &[&palettes::CustomTheme]| {
        list.iter()
            .filter_map(|f| {
                f.def
                    .as_ref()
                    .err()
                    .map(|e| format!("{}.toml: {e}.", palettes::clip(&f.stem)))
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (note, error, detail) = match (in_use, using) {
        (true, None) => (
            tr!(
                "{}.toml is gone, so the Default shows.",
                palettes::clip(&stem)
            ),
            true,
            String::new(),
        ),
        (true, Some(f)) if f.def.is_err() => (
            tr!(
                "{}.toml can't be used, so the Default shows.",
                palettes::clip(&f.stem)
            ),
            true,
            why(&[f]),
        ),
        _ if !refused.is_empty() => {
            let names: Vec<String> = refused
                .iter()
                .map(|f| format!("{}.toml", palettes::clip(&f.stem)))
                .collect();
            (tr!("Not used: {}.", names.join(", ")), true, why(&refused))
        }
        (true, Some(f)) if !f.warnings.is_empty() => (
            tr!(
                "{}.toml is hard to read in places.",
                palettes::clip(&f.stem)
            ),
            false,
            tr!(
                "Text and the accent need 4.5:1 against what they're on. Short of it: {}.",
                f.warnings.join(", ")
            ),
        ),
        _ => (String::new(), false, String::new()),
    };
    data.set_theme_files(!files.is_empty());
    data.set_theme_note(note.into());
    data.set_theme_note_error(error);
    data.set_theme_why(detail.into());
}

/// Settings opens: the Theme row's gallery, made the first time from the theme files as last
/// read (no disk on the UI thread), then the folder looked at again (`reload_themes`).
pub(super) fn show_themes(ctx: &Rc<Ctx>) {
    if let Some(ui) = ctx.window() {
        let data = ui.global::<SettingsData>();
        if data.get_colour_themes().row_count() == 0 {
            data.set_colour_themes(colour_theme_cards());
            let theme = SETTINGS.with(|s| s.borrow().colour_theme);
            data.set_colour_theme(colour_theme_index(theme));
            show_theme_note(&data);
        }
    }
    reload_themes(ctx);
}

/// Reads the themes folder again, off the UI thread, as the folder may sit on a slow share
/// (Settings opened, the window back, Reload). When a file was added, removed or changed: the
/// gallery's cards and the one picked, if Settings has made them, and the theme file in use
/// only if its palette changed. Nothing when the folder is as it was, nor when the window is
/// hidden again by the time the read is in: the next restore reads it again.
pub fn reload_themes(ctx: &Rc<Ctx>) {
    let read = palettes::reader(featherplay_store::Paths::resolve().themes());
    ctx.load(
        move |_| async move {
            featherplay_controller::task::blocking(read)
                .await
                .ok()
                .flatten()
        },
        |ctx, ui, scan| {
            let Some(scan) = scan else { return };
            if crate::memory::is_hidden() {
                return;
            }
            let before = palettes::chosen().map(|c| c.def);
            palettes::install(scan);
            let data = ui.global::<SettingsData>();
            let made = data.get_colour_themes().row_count() > 0;
            if made {
                data.set_colour_themes(colour_theme_cards());
            }
            let theme = SETTINGS.with(|s| s.borrow().colour_theme);
            if theme == ColourTheme::Custom && palettes::chosen().map(|c| c.def) != before {
                apply_colour_theme(ctx, theme);
            } else if made {
                data.set_colour_theme(colour_theme_index(theme));
                show_theme_note(&data);
            }
        },
    );
}

/// An example theme, written into the themes folder the first time it's opened empty.
const EXAMPLE: &str = r##"# A featherplay theme: one .toml file in this folder is one theme on Settings' Theme row.
# Settings reads the folder again when it opens, when the window comes back, or on Reload.
#
# Start from a theme and change what you like: extends names catppuccin-mocha,
# catppuccin-latte, dracula, nord, gruvbox-dark, gruvbox-light, default-dark or default-light.
# Without extends, give every colour below and dark = true or false.
name = "My theme"
extends = "catppuccin-mocha"

# Colours are "#RRGGBB" or "#RGB". All of them:
#   ground (the page), sidebar, bar (the player bar and the panels), card, menu, toast,
#   field (inputs), cover-empty, text1, text2, text3, solid (the filled button), on-solid,
#   ink (hover and selection), accent, error, ok.
# Text and the accent should keep 4.5:1 against what they're on; Settings says where not.
accent = "#F5C2E7"
"##;

/// "Open themes folder": the folder (made if it isn't there, with `example.toml` in it while
/// it holds no theme), off the UI thread, as the shell call can take a moment.
pub(super) fn open_themes_folder() {
    let dir = featherplay_store::Paths::resolve().themes();
    let opened = std::thread::Builder::new()
        .name("featherplay-open-themes".into())
        .spawn(move || {
            let made = std::fs::create_dir_all(&dir).map_err(|e| e.to_string());
            let empty = palettes::load_is_empty(&dir);
            if made.is_ok() && empty {
                let _ = std::fs::write(dir.join("example.toml"), EXAMPLE);
            }
            if let Err(e) = made.and_then(|()| featherplay_platform::open::path(&dir)) {
                log!("open the themes folder {}: {e}", dir.display());
            }
        });
    if let Err(e) = opened {
        log!("open the themes folder: {e}");
    }
}

/// The preset accents for the page's swatches (`Accent::COLOURS`), between "From the cover"
/// and the custom colour, which the page draws itself.
pub(super) fn accent_swatches() -> ModelRc<AccentSwatch> {
    let colour = |hex: u32| slint::Color::from_argb_encoded(0xFF00_0000 | hex);
    let swatches: Vec<AccentSwatch> = Accent::COLOURS
        .iter()
        .map(|&a| {
            let (dark, light) = follow::preset(a);
            AccentSwatch {
                name: accent_name(a).into(),
                dark: colour(dark),
                light: colour(light),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(swatches))
}

fn accent_name(a: Accent) -> &'static str {
    match a {
        Accent::Cover => tr!("From the cover"),
        Accent::Red => tr!("Red"),
        Accent::Rose => tr!("Rose"),
        Accent::Amber => tr!("Amber"),
        Accent::Teal => tr!("Teal"),
        Accent::Violet => tr!("Violet"),
        Accent::Custom => tr!("Custom colour"),
    }
}

/// The accent's place on the page: 0 is "From the cover", then the swatches.
pub(super) fn accent_index(a: Accent) -> i32 {
    Accent::ALL.iter().position(|&x| x == a).unwrap_or(0) as i32
}

/// The close choice's place in the page's list.
pub(super) fn close_action_index(action: CloseAction) -> i32 {
    CLOSE_ACTIONS.iter().position(|&a| a == action).unwrap_or(0) as i32
}

pub(super) fn pick_accent(ctx: &Rc<Ctx>, i: i32) {
    let (accent, theme_accent, themed) = SETTINGS.with(|s| {
        let s = s.borrow();
        (
            s.accent,
            s.theme_accent,
            s.colour_theme != ColourTheme::Default,
        )
    });
    if i == FROM_THEME {
        // The theme's own: the user's accent stays for the Default.
        if !theme_accent {
            commit(ctx, Change::ThemeAccent(true));
        }
        show_accent(ctx);
        return;
    }
    let Some(&picked) = usize::try_from(i).ok().and_then(|i| Accent::ALL.get(i)) else {
        return;
    };
    let leaves_theme = themed && theme_accent;
    if picked == accent && !leaves_theme {
        return;
    }
    if leaves_theme {
        commit(ctx, Change::ThemeAccent(false));
    }
    if picked != accent {
        commit(ctx, Change::Accent(picked));
    }
    if let Some(ui) = ctx.window() {
        // The picker opens on the saved colour, not a half-typed one.
        show_custom(
            &ui.global::<SettingsData>(),
            SETTINGS.with(|s| s.borrow().custom_accent),
        );
    }
    show_accent(ctx);
}

/// The custom picker's fields for `c`.
pub(super) fn show_custom(data: &SettingsData, c: AccentColour) {
    data.set_custom_hex(c.to_string().into());
    data.set_custom_hue(follow::hue(c));
    data.set_custom_error("".into());
    show_custom_notes(data, c);
}

fn show_custom_notes(data: &SettingsData, c: AccentColour) {
    let (d, l) = follow::custom(c);
    show_custom_notes_for(data, c, AccentColour(d), AccentColour(l));
}

fn show_custom_notes_for(
    data: &SettingsData,
    c: AccentColour,
    dark: AccentColour,
    light: AccentColour,
) {
    data.set_custom_note_dark(custom_note_for(c, dark, true).into());
    data.set_custom_note_light(custom_note_for(c, light, false).into());
}

fn color_to_accent(color: slint::Color) -> AccentColour {
    AccentColour(
        (u32::from(color.red()) << 16) | (u32::from(color.green()) << 8) | u32::from(color.blue()),
    )
}

/// What the picker says under the colour when the theme shows it differently: empty, or
/// the colour it shows and why.
fn custom_note_for(c: AccentColour, shown: AccentColour, dark: bool) -> String {
    if shown == c {
        return String::new();
    }
    if dark {
        tr!(
            "On the dark theme it shows as {}, so it stays easy to see.",
            shown
        )
    } else {
        tr!(
            "On the light theme it shows as {}, so it stays easy to see.",
            shown
        )
    }
}

#[cfg(test)]
fn custom_note(c: AccentColour, dark: bool) -> String {
    let (d, l) = follow::custom(c);
    custom_note_for(c, AccentColour(if dark { d } else { l }), dark)
}

/// The hue slider moved to `degrees`: the accent follows at once; `done` (the button let
/// go, or a key step) saves it.
pub(super) fn custom_hue_moved(ctx: &Rc<Ctx>, degrees: f32, done: bool) {
    let c = follow::hue_colour(degrees);
    // Compute the adjusted dark/light pair once inside `follow::set_accent`, then reuse them
    // from `Theme` for the picker notes instead of recomputing `follow::custom(c)` 3× per tick.
    follow::set_accent(ctx, Accent::Custom, c, false);
    if let Some(ui) = ctx.window() {
        let data = ui.global::<SettingsData>();
        let theme = ui.global::<Theme>();
        data.set_custom_hue(degrees.rem_euclid(360.0));
        data.set_custom_hex(c.to_string().into());
        data.set_custom_error("".into());
        show_custom_notes_for(
            &data,
            c,
            color_to_accent(theme.get_preset_dark()),
            color_to_accent(theme.get_preset_light()),
        );
    }
    if done {
        save_custom(ctx, c);
    }
}

/// A colour typed into the hex field (Enter, or leaving it).
pub(super) fn custom_hex_entered(ctx: &Rc<Ctx>, text: &str) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    let Some(c) = AccentColour::parse(text) else {
        data.set_custom_error(
            tr!("Type a colour as # and 6 letters or digits, like #4390EE.").into(),
        );
        return;
    };
    follow::set_accent(ctx, Accent::Custom, c, false);
    let theme = ui.global::<Theme>();
    data.set_custom_hex(c.to_string().into());
    data.set_custom_hue(follow::hue(c));
    data.set_custom_error("".into());
    show_custom_notes_for(
        &data,
        c,
        color_to_accent(theme.get_preset_dark()),
        color_to_accent(theme.get_preset_light()),
    );
    save_custom(ctx, c);
}

fn save_custom(ctx: &Ctx, c: AccentColour) {
    let saved = SETTINGS.with(|s| {
        let s = s.borrow();
        s.accent == Accent::Custom && s.custom_accent == c
    });
    if !saved {
        commit(ctx, Change::CustomAccent(c));
    }
}

pub(super) fn appearance(mode: ThemeMode) -> Appearance {
    match mode {
        ThemeMode::Dark => Appearance::Dark,
        ThemeMode::Light => Appearance::Light,
        ThemeMode::System => Appearance::System,
    }
}

pub(super) fn theme_mode(a: Appearance) -> ThemeMode {
    match a {
        Appearance::Dark => ThemeMode::Dark,
        Appearance::Light => ThemeMode::Light,
        Appearance::System => ThemeMode::System,
    }
}

/// Fills the empty hotkey fields with the suggested keys.
pub(super) fn fill_default_hotkeys(data: &SettingsData) {
    let [play_pause, next, previous] = DEFAULT_HOTKEYS.map(SharedString::from);
    if data.get_hotkey_play_pause().trim().is_empty() {
        data.set_hotkey_play_pause(play_pause);
    }
    if data.get_hotkey_next().trim().is_empty() {
        data.set_hotkey_next(next);
    }
    if data.get_hotkey_previous().trim().is_empty() {
        data.set_hotkey_previous(previous);
    }
}

/// A hotkey field was committed (Enter or leaving it): check all three, register them,
/// and save them once they work.
pub(super) fn hotkeys_edited(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<SettingsData>();
    if !data.get_hotkeys() {
        return;
    }
    let wanted = Hotkeys {
        play_pause: data.get_hotkey_play_pause().trim().to_string(),
        next: data.get_hotkey_next().trim().to_string(),
        previous: data.get_hotkey_previous().trim().to_string(),
    };
    let previous = SETTINGS.with(|s| s.borrow().hotkeys.clone());
    if previous.as_ref() == Some(&wanted) {
        data.set_hotkeys_error("".into());
        return;
    }
    if let Err(e) = check_hotkeys(&wanted) {
        data.set_hotkeys_error(e.into());
        return;
    }
    match shell::set_hotkeys(Some(&wanted), previous.as_ref()) {
        Ok(()) => {
            data.set_hotkeys_error("".into());
            commit(ctx, Change::Hotkeys(Some(wanted)));
        }
        Err(_) => data.set_hotkeys_error(
            tr!("Another app already uses one of these keys. Pick other keys.").into(),
        ),
    }
}

/// Each key parses (`parse_hotkey`: it needs a modifier) and the three differ.
pub fn check_hotkeys(h: &Hotkeys) -> Result<(), String> {
    let mut ids = Vec::new();
    for (label, text) in [
        (tr!("Play or pause"), &h.play_pause),
        (tr!("Next"), &h.next),
        (tr!("Previous"), &h.previous),
    ] {
        // The fourth modifier is the Windows key; elsewhere it's called Super.
        let key = parse_hotkey(text).map_err(|_| {
            if cfg!(windows) {
                tr!("{0}: \"{1}\" isn't a key featherplay can use. Write it like Ctrl+Alt+Space; it needs Ctrl, Alt, Shift or Win.", label, text)
            } else {
                tr!("{0}: \"{1}\" isn't a key featherplay can use. Write it like Ctrl+Alt+Space; it needs Ctrl, Alt, Shift or Super.", label, text)
            }
        })?;
        if ids.contains(&key.id()) {
            return Err(tr!("{} uses the same key as another action.", label));
        }
        ids.push(key.id());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(a: &str, b: &str, c: &str) -> Hotkeys {
        Hotkeys {
            play_pause: a.into(),
            next: b.into(),
            previous: c.into(),
        }
    }

    #[test]
    fn every_accent_has_a_place_on_the_page() {
        // The swatches are `Accent::ALL` between these two, then "From the theme".
        assert_eq!(accent_index(Accent::Cover), 0, "From the cover comes first");
        assert_eq!(
            accent_index(Accent::Custom),
            Accent::COLOURS.len() as i32 + 1,
            "the custom colour comes after the swatches"
        );
        assert_eq!(
            FROM_THEME,
            Accent::COLOURS.len() as i32 + 2,
            "From the theme comes after the custom colour (the page's `from-theme`)"
        );
    }

    #[test]
    fn the_picker_says_when_the_colour_is_shown_differently() {
        // The teal preset's dark shade reads on dark as it is.
        assert_eq!(custom_note(AccentColour(0x2DD4BF), true), "");
        let navy = custom_note(AccentColour(0x1A237E), true);
        let (shown, _) = follow::custom(AccentColour(0x1A237E));
        assert_eq!(
            navy,
            format!(
                "On the dark theme it shows as {}, so it stays easy to see.",
                AccentColour(shown)
            )
        );
        assert!(custom_note(AccentColour(0xFFEB3B), false).starts_with("On the light theme"));
    }

    #[test]
    fn hotkeys_are_checked_before_registering() {
        assert!(check_hotkeys(&keys("Ctrl+Alt+Space", "Ctrl+Alt+Right", "Ctrl+Alt+Left")).is_ok());
        let no_modifier = check_hotkeys(&keys("Space", "Ctrl+Alt+Right", "Ctrl+Alt+Left"));
        assert!(no_modifier.unwrap_err().starts_with("Play or pause"));
        let garbage = check_hotkeys(&keys("Ctrl+Alt+Space", "Ctrl+Nope", "Ctrl+Alt+Left"));
        assert!(garbage.unwrap_err().starts_with("Next"));
        let twice = check_hotkeys(&keys("Ctrl+Alt+Space", "Ctrl+Alt+Right", "ctrl+alt+right"));
        assert!(twice.unwrap_err().contains("same key"));
    }
}
