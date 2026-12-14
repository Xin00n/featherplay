//! The colour themes (Settings › Window › Theme, `ColourTheme`): palettes that set every colour
//! the window shows (`Theme.palette`, a `ThemePalette` in `ui/theme.slint`), each light or dark with it. The
//! default theme is the app's own greys and has no palette here.
//!
//! The colours are each theme's own published palette, mapped onto the window's surfaces as
//! the default greys are: the sidebar a step darker than the page, the bar and panels a step
//! lighter, raised cards, menus and the toast lighter again (on light, the reverse where the
//! palette has room). Three text levels from the palette's text colours, and the overlays in
//! its text colour (`ink`), so hover and selection take its tint. The tests hold each to the
//! window's floors: every text level and the accent AA (4.5:1) on every surface.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use featherplay_store::{AccentColour, ColourTheme};
use slint::{Color, ComponentHandle};

use crate::ui::{AppWindow, Theme, ThemePalette};

/// A palette's colours as `0xRRGGBB`, in `ThemePalette`'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Def {
    pub dark: bool,
    pub ground: u32,
    pub sidebar: u32,
    pub bar: u32,
    pub card: u32,
    pub menu: u32,
    pub toast: u32,
    pub field: u32,
    pub cover_empty: u32,
    pub text1: u32,
    pub text2: u32,
    pub text3: u32,
    pub solid: u32,
    pub on_solid: u32,
    pub ink: u32,
    pub accent: u32,
    pub error: u32,
    pub ok: u32,
}

/// Catppuccin's Mocha and Latte (catppuccin.com/palette): the page on Mantle, the sidebar on
/// Crust, the bar and panels on Base, menus, fields and the toast on Surface 0; Latte, the
/// light one, the other way round. The accent is Mauve. Mocha's cards sit a step below
/// Surface 0 (`#282839`) and its empty covers on Surface 0, so a card reads as a surface, not
/// a button; Latte's Mauve is a shade deeper as text, to meet AA. (Macchiato and Frappé were
/// near-twins of Mocha: a settings file naming one reads as Mocha.)
const MOCHA: Def = Def {
    dark: true,
    ground: 0x181825,
    sidebar: 0x11111B,
    bar: 0x1E1E2E,
    card: 0x282839,
    menu: 0x313244,
    toast: 0x313244,
    field: 0x313244,
    cover_empty: 0x313244,
    text1: 0xCDD6F4,
    text2: 0xBAC2DE,
    text3: 0xA6ADC8,
    solid: 0xCDD6F4,
    on_solid: 0x11111B,
    ink: 0xCDD6F4,
    accent: 0xCBA6F7,
    error: 0xF38BA8,
    ok: 0xA6E3A1,
};

const LATTE: Def = Def {
    dark: false,
    ground: 0xEFF1F5,
    sidebar: 0xE6E9EF,
    bar: 0xE6E9EF,
    card: 0xDCE0E8,
    menu: 0xEFF1F5,
    toast: 0xEFF1F5,
    field: 0xDCE0E8,
    cover_empty: 0xCCD0DA,
    text1: 0x4C4F69,
    text2: 0x5C5F77,
    text3: 0x5C5F77,
    solid: 0x4C4F69,
    on_solid: 0xEFF1F5,
    ink: 0x4C4F69,
    accent: 0x7C3DD4,
    error: 0xD20F39,
    ok: 0x40A02B,
};

/// Dracula (draculatheme.com/spec): Background for the page, its darker shade for the sidebar,
/// cards between Background and Current Line (Purple misses AA on Current Line itself); the
/// text levels the Foreground over the Background, and Red lightened for errors. Purple.
const DRACULA: Def = Def {
    dark: true,
    ground: 0x282A36,
    sidebar: 0x21222C,
    bar: 0x2F3141,
    card: 0x393B4C,
    menu: 0x343746,
    toast: 0x343746,
    field: 0x343746,
    cover_empty: 0x44475A,
    text1: 0xF8F8F2,
    text2: 0xCACBC8,
    text3: 0xB4B6BB,
    solid: 0xF8F8F2,
    on_solid: 0x21222C,
    ink: 0xF8F8F2,
    accent: 0xBD93F9,
    error: 0xFF8585,
    ok: 0x50FA7B,
};

/// Nord (nordtheme.com/docs/colors-and-palettes): Polar Night for the surfaces, Snow Storm for
/// the text, Frost for the accent. Snow Storm's three are too close to tell apart as text
/// levels, so the second is its darkest and the third a step below it (`#B4BCCB`); empty covers
/// sit on Polar Night's third.
const NORD: Def = Def {
    dark: true,
    ground: 0x2E3440,
    sidebar: 0x292E39,
    bar: 0x3B4252,
    card: 0x3E4657,
    menu: 0x3B4252,
    toast: 0x3B4252,
    field: 0x3B4252,
    cover_empty: 0x434C5E,
    text1: 0xECEFF4,
    text2: 0xD8DEE9,
    text3: 0xB4BCCB,
    solid: 0xECEFF4,
    on_solid: 0x2E3440,
    ink: 0xECEFF4,
    accent: 0x88C0D0,
    error: 0xE5A0A6,
    ok: 0xA3BE8C,
};

/// Gruvbox (github.com/morhetz/gruvbox): bg0 for the page, bg0_h for the sidebar, bg0_s and
/// bg1 above it; fg, fg2 and fg3 for the text. Orange.
const GRUVBOX_DARK: Def = Def {
    dark: true,
    ground: 0x282828,
    sidebar: 0x1D2021,
    bar: 0x32302F,
    card: 0x3C3836,
    menu: 0x32302F,
    toast: 0x32302F,
    field: 0x3C3836,
    cover_empty: 0x504945,
    text1: 0xEBDBB2,
    text2: 0xD5C4A1,
    text3: 0xBDAE93,
    solid: 0xEBDBB2,
    on_solid: 0x1D2021,
    ink: 0xEBDBB2,
    accent: 0xFE8019,
    error: 0xFC7F6E,
    ok: 0xB8BB26,
};

/// Gruvbox's light mode: its faded colours, as its light theme uses them, the orange a shade
/// deeper as text, and the third text level fg3 (`#665C54`), so the three can be told apart.
const GRUVBOX_LIGHT: Def = Def {
    dark: false,
    ground: 0xFBF1C7,
    sidebar: 0xF2E5BC,
    bar: 0xF2E5BC,
    card: 0xEBDBB2,
    menu: 0xF9F5D7,
    toast: 0xF9F5D7,
    field: 0xEBDBB2,
    cover_empty: 0xD5C4A1,
    text1: 0x3C3836,
    text2: 0x504945,
    text3: 0x665C54,
    solid: 0x3C3836,
    on_solid: 0xFBF1C7,
    ink: 0x3C3836,
    accent: 0xA93A06,
    error: 0x9D0006,
    ok: 0x79740E,
};

/// The default theme's greys as a palette, dark and light: what a theme file can extend
/// (`default-dark`, `default-light`). The window draws the default without one.
const DEFAULT_DARK: Def = Def {
    dark: true,
    ground: 0x0F0F0F,
    sidebar: 0x030303,
    bar: 0x181818,
    card: 0x212121,
    menu: 0x1F1F1F,
    toast: 0x262626,
    field: 0x262626,
    cover_empty: 0x272727,
    text1: 0xFFFFFF,
    text2: 0xAAAAAA,
    text3: 0x909090,
    solid: 0xFFFFFF,
    on_solid: 0x0F0F0F,
    ink: 0xFFFFFF,
    accent: 0xFF3B55,
    error: 0xFF99A4,
    ok: 0x30D158,
};

const DEFAULT_LIGHT: Def = Def {
    dark: false,
    ground: 0xFFFFFF,
    sidebar: 0xF7F7F7,
    bar: 0xF7F7F7,
    card: 0xF2F2F2,
    menu: 0xFFFFFF,
    toast: 0xFFFFFF,
    field: 0xF2F2F2,
    cover_empty: 0xE5E5E5,
    text1: 0x0F0F0F,
    text2: 0x606060,
    text3: 0x6B6B6B,
    solid: 0x0F0F0F,
    on_solid: 0xFFFFFF,
    ink: 0x000000,
    accent: 0xCC1036,
    error: 0xC42B1C,
    ok: 0x248A3D,
};

/// The palette of `theme`; none for the default greys, and for a custom theme whose file is
/// missing or can't be used (the window shows the default then).
pub fn def(theme: ColourTheme) -> Option<Def> {
    Some(*match theme {
        ColourTheme::Default => return None,
        ColourTheme::Custom => return chosen().and_then(|c| c.def.ok()),
        ColourTheme::CatppuccinMocha => &MOCHA,
        ColourTheme::CatppuccinLatte => &LATTE,
        ColourTheme::Dracula => &DRACULA,
        ColourTheme::Nord => &NORD,
        ColourTheme::GruvboxDark => &GRUVBOX_DARK,
        ColourTheme::GruvboxLight => &GRUVBOX_LIGHT,
    })
}

/// The default theme's dark greys as a palette: the Default's tile on the Theme row.
pub fn default_dark() -> Def {
    DEFAULT_DARK
}

/// The palette a theme file's `extends` names: a built-in theme by its key, or the default's
/// greys (`default-dark`, `default-light`).
fn base(key: &str) -> Option<Def> {
    match key {
        "default-dark" => Some(DEFAULT_DARK),
        "default-light" => Some(DEFAULT_LIGHT),
        _ => ColourTheme::ALL
            .into_iter()
            .filter(|&t| t != ColourTheme::Default && key == self::key(t))
            .find_map(def),
    }
}

/// `theme` as `--snapshot --palette` names it: the settings file's name for it.
pub fn key(theme: ColourTheme) -> &'static str {
    match theme {
        ColourTheme::Default => "default",
        ColourTheme::CatppuccinMocha => "catppuccin-mocha",
        ColourTheme::CatppuccinLatte => "catppuccin-latte",
        ColourTheme::Dracula => "dracula",
        ColourTheme::Nord => "nord",
        ColourTheme::GruvboxDark => "gruvbox-dark",
        ColourTheme::GruvboxLight => "gruvbox-light",
        ColourTheme::Custom => "custom",
    }
}

/// The name Settings shows for `theme`.
pub fn name(theme: ColourTheme) -> &'static str {
    match theme {
        ColourTheme::Default => "Default",
        ColourTheme::CatppuccinMocha => "Catppuccin Mocha",
        ColourTheme::CatppuccinLatte => "Catppuccin Latte",
        ColourTheme::Dracula => "Dracula",
        ColourTheme::Nord => "Nord",
        ColourTheme::GruvboxDark => "Gruvbox Dark",
        ColourTheme::GruvboxLight => "Gruvbox Light",
        ColourTheme::Custom => "Custom",
    }
}

/// The one-line label the Theme row's gallery shows for `theme` (its full name on the row's
/// head and for screen readers).
pub fn label(theme: ColourTheme) -> &'static str {
    match theme {
        ColourTheme::CatppuccinMocha => "Mocha",
        ColourTheme::CatppuccinLatte => "Latte",
        other => name(other),
    }
}

/// Puts `theme`'s palette on the window, or takes it off for the default greys. A palette
/// brings its own light or dark; the default leaves the Appearance setting's (the caller
/// applies it).
pub fn apply(ui: &AppWindow, theme: ColourTheme) {
    let t = ui.global::<Theme>();
    let Some(d) = def(theme) else {
        t.set_themed(false);
        return;
    };
    t.set_palette(palette(&d));
    t.set_themed(true);
}

/// Where `d` misses the window's floors: each text level AA (4.5:1) on every surface, the
/// accent on the ones it marks, the solid's text on it, and the error on the toast. The built-in palettes have
/// none (the tests hold them to it); a theme file's are shown as warnings, and it's used anyway.
pub fn problems(d: &Def) -> Vec<String> {
    let surfaces = [
        ("ground", d.ground),
        ("sidebar", d.sidebar),
        ("bar", d.bar),
        ("card", d.card),
        ("menu", d.menu),
        ("toast", d.toast),
        ("field", d.field),
    ];
    let mut out = Vec::new();
    let mut check = |what: &str, fg: u32, on: &str, bg: u32| {
        let ratio = contrast(rgb(fg), rgb(bg));
        if ratio < 4.5 {
            out.push(format!("{what} on {on}: {ratio:.1}:1"));
        }
    };
    for (on, bg) in surfaces {
        for (what, fg) in [("text1", d.text1), ("text2", d.text2), ("text3", d.text3)] {
            check(what, fg, on, bg);
        }
        // The accent's rule (`Theme.accent`): a mark on the page, the bar, the panels and
        // the cards; the toast and the fields don't show it as one.
        if !matches!(on, "toast" | "field") {
            check("accent", d.accent, on, bg);
        }
    }
    check("on-solid", d.on_solid, "solid", d.solid);
    check("error", d.error, "toast", d.toast);
    out
}

fn rgb(hex: u32) -> crate::follow::colour::Rgb {
    [(hex >> 16) & 0xFF, (hex >> 8) & 0xFF, hex & 0xFF].map(|v| v as f32 / 255.0)
}

fn contrast(a: crate::follow::colour::Rgb, b: crate::follow::colour::Rgb) -> f32 {
    crate::follow::colour::contrast(a, b)
}

/// A theme file of the user's, as read (`load`): its name, and its palette or why it can't
/// be used, with the floors it misses.
#[derive(Clone, Debug)]
pub struct CustomTheme {
    /// The file's name without `.toml`: what the settings keep.
    pub stem: String,
    /// Its `name`, else the file's.
    pub name: String,
    pub def: Result<Def, String>,
    pub warnings: Vec<String>,
}

/// A theme file as `load` saw it: its path, change time and size.
type Seen = (PathBuf, Option<SystemTime>, u64);

thread_local! {
    static CUSTOM: RefCell<Vec<CustomTheme>> = RefCell::default();
    static CHOSEN: RefCell<Option<String>> = RefCell::default();
    /// The folder as `load` last saw it: each theme file's path, change time and size.
    static SEEN: RefCell<Option<Vec<Seen>>> = RefCell::default();
}

/// A theme file larger than this isn't read: a theme is a few hundred bytes.
const MAX_FILE: u64 = 64 * 1024;
/// Names, keys and values a problem repeats are cut to this many characters.
const MAX_SHOWN: usize = 40;

/// `text` cut to `MAX_SHOWN` characters, with "…" if it was longer.
pub fn clip(text: &str) -> String {
    match text.char_indices().nth(MAX_SHOWN) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// Reads every `.toml` in `dir` (the themes folder), by name; none when it doesn't exist.
/// They're what `customs` and `ColourTheme::Custom` see until the next load. Only regular
/// files up to `MAX_FILE` are read. When no file was added, removed or changed since the last
/// load (their change times and sizes), nothing is read again and it returns false. On the
/// UI thread only where the window can't go on without it (tests); elsewhere `reader`.
pub fn load(dir: &Path) -> bool {
    match reader(dir.to_path_buf())() {
        Some(scan) => {
            install(scan);
            true
        }
        None => false,
    }
}

/// The themes folder as a `reader` found it, for `install`.
pub struct Scan {
    listing: Vec<Seen>,
    found: Vec<CustomTheme>,
}

/// `load`'s reading, to run on another thread: the folder's theme files, or `None` when none
/// was added, removed or changed since the last `install`. `install` keeps what it found.
pub fn reader(dir: PathBuf) -> impl FnOnce() -> Option<Scan> + Send + 'static {
    let seen = SEEN.with(|s| s.borrow().clone());
    move || scan(&dir, seen.as_deref())
}

/// What a `reader` found becomes what `customs` and `ColourTheme::Custom` see.
pub fn install(scan: Scan) {
    CUSTOM.with(|c| *c.borrow_mut() = scan.found);
    SEEN.with(|s| *s.borrow_mut() = Some(scan.listing));
}

fn scan(dir: &Path, seen: Option<&[Seen]>) -> Option<Scan> {
    let mut listing: Vec<Seen> = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        // Followed through a link: what counts is what it points to.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_file() {
            listing.push((path, meta.modified().ok(), meta.len()));
        }
    }
    listing.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if seen == Some(listing.as_slice()) {
        return None;
    }
    let mut found: Vec<CustomTheme> = Vec::new();
    // A plain loop: the iterator chain it replaced was 8 KB of the exe.
    for (path, _, len) in &listing {
        let Some(stem) = path.file_stem() else {
            continue;
        };
        let stem = stem.to_string_lossy().into_owned();
        let read = if *len > MAX_FILE {
            Err(format!(
                "it's {} KB; a theme is a few hundred bytes",
                len / 1024
            ))
        } else {
            std::fs::read_to_string(path).map_err(|e| format!("can't read it: {e}"))
        };
        found.push(match read {
            Ok(text) => parse(&stem, &text),
            Err(why) => CustomTheme {
                name: stem.clone(),
                stem,
                def: Err(why),
                warnings: Vec::new(),
            },
        });
    }
    Some(Scan { listing, found })
}

/// Whether `dir` holds no theme file; off the UI thread, it reads only the folder.
pub fn load_is_empty(dir: &Path) -> bool {
    !std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.path().extension().is_some_and(|x| x == "toml"))
}

/// The theme files as last loaded.
pub fn customs() -> Vec<CustomTheme> {
    CUSTOM.with(|c| c.borrow().clone())
}

/// The file `ColourTheme::Custom` uses (`Settings::custom_theme`).
pub fn choose(stem: Option<&str>) {
    CHOSEN.with(|c| *c.borrow_mut() = stem.map(str::to_owned));
}

/// The chosen theme file, as last loaded; none if it's gone.
pub fn chosen() -> Option<CustomTheme> {
    let stem = CHOSEN.with(|c| c.borrow().clone())?;
    CUSTOM.with(|c| c.borrow().iter().find(|t| t.stem == stem).cloned())
}

/// The keys a theme file sets colours with, and where each goes.
const KEYS: [&str; 17] = [
    "ground",
    "sidebar",
    "bar",
    "card",
    "menu",
    "toast",
    "field",
    "cover-empty",
    "text1",
    "text2",
    "text3",
    "solid",
    "on-solid",
    "ink",
    "accent",
    "error",
    "ok",
];

fn slot<'a>(d: &'a mut Def, key: &str) -> Option<&'a mut u32> {
    Some(match key {
        "ground" => &mut d.ground,
        "sidebar" => &mut d.sidebar,
        "bar" => &mut d.bar,
        "card" => &mut d.card,
        "menu" => &mut d.menu,
        "toast" => &mut d.toast,
        "field" => &mut d.field,
        "cover-empty" => &mut d.cover_empty,
        "text1" => &mut d.text1,
        "text2" => &mut d.text2,
        "text3" => &mut d.text3,
        "solid" => &mut d.solid,
        "on-solid" => &mut d.on_solid,
        "ink" => &mut d.ink,
        "accent" => &mut d.accent,
        "error" => &mut d.error,
        "ok" => &mut d.ok,
        _ => return None,
    })
}

/// A theme file's text, `stem.toml`. `extends` starts from a built-in theme (its key, or
/// `default-dark`, `default-light`) and the keys change what they name; without it, `dark`
/// and every colour are needed. Colours are `"#RRGGBB"` or `"#RGB"`. Keys may use `-` or `_`.
/// Everything wrong is said at once, and then the file isn't used. A file whose text or
/// accent misses the floors is used, its misses listed (`warnings`, `problems`).
pub fn parse(stem: &str, text: &str) -> CustomTheme {
    let mut errors: Vec<String> = Vec::new();
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            let why = e.message().to_owned();
            return CustomTheme {
                stem: stem.to_owned(),
                name: stem.to_owned(),
                def: Err(format!("not TOML: {why}")),
                warnings: Vec::new(),
            };
        }
    };
    let name = match table.get("name") {
        None => stem.to_owned(),
        Some(toml::Value::String(n)) if !n.trim().is_empty() => clip(n.trim()),
        Some(_) => {
            errors.push("name: a name in quotes".into());
            stem.to_owned()
        }
    };
    let base = match table.get("extends") {
        None => None,
        Some(v) => {
            let found = v.as_str().and_then(base);
            if found.is_none() {
                let mut keys: Vec<&str> = ColourTheme::ALL
                    .into_iter()
                    .filter(|&t| t != ColourTheme::Default)
                    .map(key)
                    .collect();
                keys.extend(["default-dark", "default-light"]);
                errors.push(format!(
                    "extends: {} isn't a theme; one of {}",
                    shown(v),
                    keys.join(", ")
                ));
            }
            found
        }
    };
    let mut d = base.unwrap_or(DEFAULT_DARK);
    let mut set: Vec<String> = Vec::new();
    let colour = |v: &toml::Value| v.as_str().and_then(AccentColour::parse).map(|c| c.0);
    for (k, v) in &table {
        let key = k.replace('_', "-");
        let k = clip(k);
        match key.as_str() {
            "name" | "extends" => continue,
            "dark" => match v.as_bool() {
                Some(b) => d.dark = b,
                None => errors.push(format!("{k}: true or false, not {}", shown(v))),
            },
            other => match (slot(&mut d, other), colour(v)) {
                (Some(s), Some(c)) => *s = c,
                (Some(_), None) => errors.push(format!(
                    "{k}: {} isn't a colour; write \"#RRGGBB\"",
                    shown(v)
                )),
                (None, _) => errors.push(format!("{k}: not a key a theme has")),
            },
        }
        set.push(key);
    }
    if base.is_none() {
        let missing: Vec<&str> = KEYS
            .iter()
            .chain(&["dark"])
            .copied()
            .filter(|k| !set.iter().any(|s| s == k))
            .collect();
        if !missing.is_empty() {
            errors.push(format!(
                "missing {} (or start from a theme with extends = \"catppuccin-mocha\")",
                missing.join(", ")
            ));
        }
    }
    let warnings = if errors.is_empty() {
        problems(&d)
    } else {
        Vec::new()
    };
    CustomTheme {
        stem: stem.to_owned(),
        name,
        def: if errors.is_empty() {
            Ok(d)
        } else {
            Err(errors.join("; "))
        },
        warnings,
    }
}

/// A value as a problem names it: a string in quotes, else what it is ("integer", "array"):
/// enough to find it, without TOML's whole writer in the exe for it.
fn shown(v: &toml::Value) -> String {
    match v.as_str() {
        Some(s) => format!("\"{}\"", clip(s)),
        None => v.type_str().to_owned(),
    }
}

/// Whether `theme` is a light palette; none for the default, which follows Appearance.
pub fn dark(theme: ColourTheme) -> Option<bool> {
    def(theme).map(|d| d.dark)
}

fn palette(d: &Def) -> ThemePalette {
    let c = |hex: u32| Color::from_rgb_u8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    ThemePalette {
        dark: d.dark,
        ground: c(d.ground),
        sidebar: c(d.sidebar),
        bar: c(d.bar),
        card: c(d.card),
        menu: c(d.menu),
        toast: c(d.toast),
        field: c(d.field),
        cover_empty: c(d.cover_empty),
        text1: c(d.text1),
        text2: c(d.text2),
        text3: c(d.text3),
        solid: c(d.solid),
        on_solid: c(d.on_solid),
        ink: c(d.ink),
        accent: c(d.accent),
        error: c(d.error),
        ok: c(d.ok),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_snapshot_keys_are_the_settings_files_names() {
        for theme in ColourTheme::ALL {
            let toml =
                toml::to_string(&std::collections::BTreeMap::from([("t", theme)])).expect("toml");
            assert_eq!(toml.trim(), format!("t = \"{}\"", key(theme)));
        }
    }

    #[test]
    fn every_theme_but_the_default_has_a_palette_and_a_name() {
        for theme in ColourTheme::ALL {
            assert_eq!(def(theme).is_some(), theme != ColourTheme::Default);
            assert!(!name(theme).is_empty());
        }
    }

    #[test]
    fn every_text_level_and_the_accent_are_aa_on_every_surface() {
        for theme in ColourTheme::ALL {
            let Some(d) = def(theme) else { continue };
            assert_eq!(problems(&d), Vec::<String>::new(), "{theme:?}");
        }
    }

    #[test]
    fn a_theme_file_extends_a_theme_and_changes_what_it_names() {
        let t = parse(
            "pink",
            "name = \"Pink Mocha\"\nextends = \"catppuccin-mocha\"\naccent = \"#F5C2E7\"\non_solid = \"#111\"",
        );
        let d = t.def.expect("usable");
        assert_eq!(t.name, "Pink Mocha");
        assert_eq!(
            (d.accent, d.on_solid, d.ground),
            (0xF5C2E7, 0x111111, MOCHA.ground)
        );
        assert!(t.warnings.is_empty(), "{:?}", t.warnings);
    }

    #[test]
    fn a_whole_theme_needs_every_colour_and_dark() {
        let t = parse("half", "dark = true\nground = \"#000000\"");
        let why = t.def.expect_err("half a theme");
        assert!(
            why.contains("missing sidebar") && why.contains("ok"),
            "{why}"
        );
        assert_eq!(t.name, "half", "named after its file");
    }

    #[test]
    fn everything_wrong_is_said_at_once() {
        let t = parse(
            "bad",
            "extends = \"solarized\"\naccent = \"purple\"\nglow = \"#fff\"\ndark = 1",
        );
        let why = t.def.expect_err("wrong");
        for part in [
            "extends: \"solarized\"",
            "accent: \"purple\"",
            "glow: not a key",
            "dark: true or false",
        ] {
            assert!(why.contains(part), "{part} in {why}");
        }
        assert!(
            parse("x", "accent = ")
                .def
                .unwrap_err()
                .starts_with("not TOML")
        );
    }

    #[test]
    fn a_hard_to_read_theme_is_used_and_warned_about() {
        let t = parse("dim", "extends = \"default-dark\"\ntext3 = \"#333333\"");
        assert!(t.def.is_ok());
        assert!(
            t.warnings.iter().any(|w| w.starts_with("text3 on ground")),
            "{:?}",
            t.warnings
        );
    }

    #[test]
    fn the_folder_is_read_again_only_when_a_file_changed_and_only_small_regular_files() {
        let dir = featherplay_store::Paths::resolve()
            .cache
            .join("test-palettes-load");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder.toml")).expect("dir");
        std::fs::write(
            dir.join("pink.toml"),
            "extends = \"nord\"
",
        )
        .expect("pink");
        std::fs::write(dir.join("big.toml"), "# ".repeat(40_000)).expect("big");
        assert!(load(&dir), "a first look reads");
        let found = customs();
        assert_eq!(found.len(), 2, "a folder named .toml isn't a theme");
        let big = found.iter().find(|t| t.stem == "big").expect("big");
        assert!(big.def.as_ref().is_err_and(|e| e.contains("KB")), "{big:?}");
        assert!(!load(&dir), "nothing changed, nothing read");
        std::fs::write(
            dir.join("pink.toml"),
            "extends = \"dracula\"
",
        )
        .expect("edit");
        assert!(load(&dir), "an edit is read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_problem_repeats_from_the_file_is_cut_short() {
        let long = "x".repeat(500);
        let t = parse(
            "t",
            &format!(
                "extends = \"nord\"
name = \"{long}\"
{long} = \"#fff\"
accent = \"{long}\""
            ),
        );
        assert!(t.name.chars().count() <= MAX_SHOWN + 1, "{}", t.name);
        let why = t.def.expect_err("unknown key, bad colour");
        assert!(why.len() < 300, "{why}");
    }

    #[test]
    fn the_defaults_palettes_meet_the_floors_too() {
        assert_eq!(problems(&DEFAULT_DARK), Vec::<String>::new());
        assert_eq!(problems(&DEFAULT_LIGHT), Vec::<String>::new());
    }

    #[test]
    fn a_light_palette_is_light_and_a_dark_one_dark() {
        use crate::follow::colour::luminance;
        for theme in ColourTheme::ALL {
            let Some(d) = def(theme) else { continue };
            let light = luminance(rgb(d.ground)) > 0.5;
            assert_eq!(light, !d.dark, "{theme:?}");
        }
    }

    mod props {
        use proptest::prelude::*;

        use super::super::*;

        /// Every field of a whole theme, in `KEYS`' order, from a `Def`.
        fn fields(d: &Def) -> [u32; 17] {
            [
                d.ground,
                d.sidebar,
                d.bar,
                d.card,
                d.menu,
                d.toast,
                d.field,
                d.cover_empty,
                d.text1,
                d.text2,
                d.text3,
                d.solid,
                d.on_solid,
                d.ink,
                d.accent,
                d.error,
                d.ok,
            ]
        }

        fn any_def() -> impl Strategy<Value = Def> {
            (any::<bool>(), proptest::array::uniform17(0u32..=0xFF_FFFF)).prop_map(|(dark, c)| {
                Def {
                    dark,
                    ground: c[0],
                    sidebar: c[1],
                    bar: c[2],
                    card: c[3],
                    menu: c[4],
                    toast: c[5],
                    field: c[6],
                    cover_empty: c[7],
                    text1: c[8],
                    text2: c[9],
                    text3: c[10],
                    solid: c[11],
                    on_solid: c[12],
                    ink: c[13],
                    accent: c[14],
                    error: c[15],
                    ok: c[16],
                }
            })
        }

        /// A whole theme file for `d`, keys spelt with `-` or `_` as `underscores` says.
        fn file(d: &Def, underscores: bool) -> String {
            let mut out = format!("name = \"Mine\"\ndark = {}\n", d.dark);
            for (k, v) in KEYS.iter().zip(fields(d)) {
                let k = if underscores {
                    k.replace('-', "_")
                } else {
                    (*k).to_owned()
                };
                out.push_str(&format!("{k} = \"#{v:06X}\"\n"));
            }
            out
        }

        proptest! {
            /// Any text at all: an answer, never a panic.
            #[test]
            fn any_text_is_read_without_a_panic(text in ".{0,400}") {
                let _ = parse("t", &text);
            }

            /// Any TOML-shaped text over the theme's keys: an answer, never a panic.
            #[test]
            fn any_keys_and_values_are_read_without_a_panic(
                lines in proptest::collection::vec(
                    (
                        prop::sample::select(vec![
                            "name", "extends", "dark", "ground", "text1", "on_solid", "cover-empty",
                            "accent", "scope", "glow",
                        ]),
                        prop::sample::select(vec![
                            "\"#123\"", "\"#ABCDEF\"", "\"#GG0000\"", "true", "1", "[\"#fff\"]",
                            "\"nord\"", "\"default-light\"", "\"\"", "{ a = 1 }",
                        ]),
                    ),
                    0..12,
                )
            ) {
                let text: String = lines.iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
                let _ = parse("t", &text);
            }

            /// A whole theme written out reads back as the same palette, whatever its colours.
            #[test]
            fn a_whole_theme_round_trips(d in any_def(), underscores in any::<bool>()) {
                let t = parse("mine", &file(&d, underscores));
                prop_assert_eq!(t.name.as_str(), "Mine");
                prop_assert_eq!(t.def, Ok(d));
            }

            /// The floors: a file's warnings name every text level or accent short of 4.5:1
            /// against a surface it's on, and nothing that isn't.
            #[test]
            fn a_file_is_warned_about_exactly_where_it_misses_the_floors(d in any_def()) {
                let t = parse("mine", &file(&d, false));
                let surfaces = [d.ground, d.sidebar, d.bar, d.card, d.menu, d.toast, d.field];
                let low = |fg: u32, bg: u32| contrast(rgb(fg), rgb(bg)) < 4.5;
                let text_short = [d.text1, d.text2, d.text3]
                    .iter()
                    .any(|&fg| surfaces.iter().any(|&bg| low(fg, bg)));
                let accent_short = surfaces[..5].iter().any(|&bg| low(d.accent, bg));
                let short = text_short
                    || accent_short
                    || low(d.on_solid, d.solid)
                    || low(d.error, d.toast);
                prop_assert_eq!(!t.warnings.is_empty(), short, "{:?}", t.warnings);
                for w in &t.warnings {
                    let ratio: f32 = w
                        .rsplit(": ")
                        .next()
                        .and_then(|r| r.strip_suffix(":1"))
                        .and_then(|r| r.parse().ok())
                        .expect("a ratio");
                    prop_assert!(ratio < 4.55, "{}", w);
                }
            }
        }
    }
}
