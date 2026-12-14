//! The window's background (Settings › Window › Background, Windows 11 22H2 and later): Solid,
//! or a system backdrop that DWM draws under the window (`featherplay_platform::window::
//! backdrop`), which the sidebar and the top row show raw and the page under one layer
//! (`Theme.page-layer`, `ui/theme.slint`). A pick shows at once, on either renderer. With
//! Windows' Transparency effects off, or a contrast theme on, the window shows Solid until
//! they change (the first says so under the row). Nothing runs per frame: DWM draws the
//! material.

use featherplay_platform::window::{Backdrop as Material, Handle};
use featherplay_store::Backdrop;
use slint::ComponentHandle;

use crate::app::NativeWindow;
use crate::ui::{AppWindow, SettingsData, Theme};

/// The chips in the page's order, which `Theme.backdrop` and `SettingsData.backdrop` number.
pub const CHOICES: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::MicaAlt];

/// `b`'s place in `CHOICES`.
pub fn index(b: Backdrop) -> i32 {
    CHOICES.iter().position(|&c| c == b).unwrap_or(0) as i32
}

/// The `Theme.backdrop` code for `material`: 0 Solid, 1 Mica, 2 Mica Alt, 3 Acrylic.
pub fn code(material: Option<Material>) -> i32 {
    match material {
        None => 0,
        Some(Material::Mica) => 1,
        Some(Material::MicaAlt) => 2,
        Some(Material::Acrylic) => 3,
    }
}

/// What DWM is to draw for `setting`: none on Solid, where the system has no backdrops
/// (`offered`), with Windows' Transparency effects off, or under a contrast theme, whose
/// colours must stay as they are.
pub fn shown(
    setting: Backdrop,
    offered: bool,
    transparency: bool,
    contrast: bool,
) -> Option<Material> {
    if !offered || !transparency || contrast {
        return None;
    }
    match setting {
        Backdrop::Solid => None,
        Backdrop::Mica => Some(Material::Mica),
        Backdrop::MicaAlt => Some(Material::MicaAlt),
    }
}

/// What DWM is to draw under a borderless popup (Mini Player, Quick Search): Mica and Mica Alt
/// follow `setting`; on Solid, frosted glass gives Acrylic so transient popups blur what sits
/// behind them. None when backdrops aren't offered, Transparency effects are off, or a contrast
/// theme is on.
pub fn popup_material(
    setting: Backdrop,
    frosted: bool,
    offered: bool,
    transparency: bool,
    contrast: bool,
) -> Option<Material> {
    if !offered || !transparency || contrast {
        return None;
    }
    match setting {
        Backdrop::Mica => Some(Material::Mica),
        Backdrop::MicaAlt => Some(Material::MicaAlt),
        Backdrop::Solid if frosted => Some(Material::Acrylic),
        Backdrop::Solid => None,
    }
}

/// The window has been made, hidden: its ground before the first frame, in the order a pick
/// of Background sets it. Blur-behind off first (`opaque`: winit turned it on for a
/// see-through window), then the caption's dark or light mode, which picks the material's
/// variant, then the saved background. With blur-behind turned off after the backdrop went
/// in, the window started on the frame's plain colour until Background was picked again.
/// Background is offered where the system has backdrops; Solid touches nothing more.
pub fn install(ui: &AppWindow, window: &dyn NativeWindow, setting: Backdrop) {
    if let Err(e) = window.opaque() {
        log!("opaque window: {e}");
    }
    crate::title_bar::colours(ui, window);
    ui.global::<SettingsData>()
        .set_offer_backdrop(window.backdrop_conditions().0);
    if setting != Backdrop::Solid {
        apply(ui, Some(window), setting);
    }
}

/// Shows `setting` now, and again when Windows' colours or Transparency effects change
/// (`when_colours_change`). Without a window of its own (`None`: tests, snapshots) it's Solid.
/// The caption's colours follow (`title_bar::colours`), and the whole window repaints: every
/// pixel's alpha changes.
pub fn apply(ui: &AppWindow, window: Option<&dyn NativeWindow>, setting: Backdrop) {
    let (offered, transparency, contrast) =
        window.map_or((false, false, false), |w| w.backdrop_conditions());
    // A colour theme draws its own solid colours (`palettes`).
    let setting = if ui.global::<Theme>().get_themed() {
        Backdrop::Solid
    } else {
        setting
    };
    let mut material = shown(setting, offered, transparency, contrast);
    let theme = ui.global::<Theme>();
    let was = theme.get_backdrop();
    if let Some(w) = window
        && offered
        && (material.is_some() || was != 0)
        && let Err(e) = w.backdrop(material)
    {
        log!("background: {e}");
        material = None;
    }
    let now = code(material);
    ui.global::<SettingsData>()
        .set_transparency_off(offered && setting != Backdrop::Solid && !transparency);
    if now != was {
        log!("background: {material:?}");
        show(ui, now);
        if let Some(w) = window {
            crate::title_bar::colours(ui, w);
        }
    }
    crate::mini::backdrop_changed();
    crate::quick_search::backdrop_changed();
    crate::pages::sign_in::backdrop_changed();
}

/// Applies a system backdrop (Mica, Mica Alt, or Acrylic when Solid with frosted glass on) to a
/// borderless popup window (`MiniPlayer`, `QuickSearch`) and sets its DWM dark mode so Windows
/// tints the material to match the app's theme. Popups always render in software (softbuffer),
/// so unlike the main GPU window they never call `window::fill(handle, None)` on their GDI DC.
pub fn apply_popup(
    theme: &Theme,
    handle: Handle,
    window: Option<&dyn NativeWindow>,
    setting: Backdrop,
    frosted: bool,
) {
    let (offered, transparency, contrast) =
        window.map_or((false, false, false), |w| w.backdrop_conditions());
    if window.is_some() {
        let _ = featherplay_platform::window::dark_mode(handle, theme.get_dark());
    }
    let gpu = crate::app::draws_on_gpu();
    let mut material = popup_material(setting, frosted && gpu, offered, transparency, contrast);
    let was = theme.get_backdrop();
    if offered
        && (material.is_some() || was != 0)
        && let Err(e) = featherplay_platform::window::backdrop(handle, material)
    {
        log!("popup background: {e}");
        material = None;
    }
    let now = code(material);
    theme.set_backdrop(now);
}

/// Applies the main window's system backdrop (`Mica` / `MicaAlt`, never `Acrylic`) to the framed
/// `SignInWindow` and sets its DWM dark mode.
pub fn apply_sign_in(
    theme: &Theme,
    handle: Handle,
    window: Option<&dyn NativeWindow>,
    setting: Backdrop,
) {
    let (offered, transparency, contrast) =
        window.map_or((false, false, false), |w| w.backdrop_conditions());
    if window.is_some() {
        let _ = featherplay_platform::window::dark_mode(handle, theme.get_dark());
    }
    let mut material = shown(setting, offered, transparency, contrast);
    let was = theme.get_backdrop();
    if offered
        && (material.is_some() || was != 0)
        && let Err(e) = featherplay_platform::window::backdrop(handle, material)
    {
        log!("sign-in background: {e}");
        material = None;
    }
    let now = code(material);
    theme.set_backdrop(now);
}

/// Syncs the GPU-gated visual effects (`Theme.frosted` and `LyricsData.effects`) with the
/// current settings, renderer (`SettingsData.gpu-drawing`), and contrast mode
/// (`Frame.contrast`), repaints the whole window when either flips, and updates open popups live.
pub fn sync_visual_effects(ui: &AppWindow) {
    let gpu = ui.global::<SettingsData>().get_gpu_drawing();
    let contrast = ui.global::<crate::ui::Frame>().get_contrast();
    let frosted = crate::pages::settings::frosted_glass() && gpu && !contrast;
    let effects = crate::pages::settings::lyrics_effects() && gpu && !contrast;
    let theme = ui.global::<Theme>();
    let lyrics = ui.global::<crate::ui::LyricsData>();
    let changed = theme.get_frosted() != frosted || lyrics.get_effects() != effects;
    theme.set_frosted(frosted);
    lyrics.set_effects(effects);
    if changed {
        crate::repaint::all(ui.window());
    }
    crate::mini::backdrop_changed();
    crate::quick_search::backdrop_changed();
}

/// The window shows backdrop `now` (`Theme.backdrop`'s number): the whole window repaints,
/// as every pixel's alpha changes, and on the GPU the bitmap under its frames is cleared
/// (`clear_under`).
pub fn show(ui: &AppWindow, now: i32) {
    ui.global::<Theme>().set_backdrop(now);
    clear_under();
    crate::repaint::all(ui.window());
}

/// On a system backdrop, a GPU surface's frames are see-through, and DWM composes them over
/// the window's own bitmap: what GDI or the processor last put there (a frame drawn before a
/// switch to the GPU, a restore's ground) would show through every frame, a still ghost of
/// it. While the window shows a backdrop and draws on the GPU, that bitmap is cleared, each
/// time either starts: a new GPU surface (`app::drawn_with`) or a backdrop picked (`show`).
/// On Solid the frames are opaque and hide it, and the processor's frames are the bitmap.
pub fn clear_under() {
    let Some(ctx) = crate::app::Ctx::get() else {
        return;
    };
    let (Some(ui), Some(native)) = (ctx.window(), ctx.native()) else {
        return;
    };
    if ui.global::<Theme>().get_see_through()
        && crate::app::draws_on_gpu()
        && let Err(e) = native.paint(None)
    {
        log!("background: clearing the window's bitmap: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backdrop_shows_only_where_windows_can_draw_it() {
        let mica = Some(Material::Mica);
        assert_eq!(shown(Backdrop::Mica, true, true, false), mica);
        assert_eq!(
            shown(Backdrop::MicaAlt, true, true, false),
            Some(Material::MicaAlt)
        );
        assert_eq!(shown(Backdrop::Solid, true, true, false), None);
        // Not offered (Windows 10, before 22H2, Linux), transparency effects off, a contrast
        // theme: Solid.
        assert_eq!(shown(Backdrop::Mica, false, true, false), None);
        assert_eq!(shown(Backdrop::Mica, true, false, false), None);
        assert_eq!(shown(Backdrop::Mica, true, true, true), None);
        for (i, b) in CHOICES.into_iter().enumerate() {
            assert_eq!(index(b), i as i32);
        }
    }

    #[test]
    fn popup_material_uses_acrylic_on_solid_when_frosted_and_respects_conditions() {
        assert_eq!(
            popup_material(Backdrop::Mica, true, true, true, false),
            Some(Material::Mica)
        );
        assert_eq!(
            popup_material(Backdrop::Mica, false, true, true, false),
            Some(Material::Mica)
        );
        assert_eq!(
            popup_material(Backdrop::MicaAlt, true, true, true, false),
            Some(Material::MicaAlt)
        );
        assert_eq!(
            popup_material(Backdrop::MicaAlt, false, true, true, false),
            Some(Material::MicaAlt)
        );
        assert_eq!(
            popup_material(Backdrop::Solid, true, true, true, false),
            Some(Material::Acrylic)
        );
        assert_eq!(
            popup_material(Backdrop::Solid, false, true, true, false),
            None
        );
        // Not offered, transparency off, or contrast theme: always None.
        assert_eq!(
            popup_material(Backdrop::Solid, true, false, true, false),
            None
        );
        assert_eq!(
            popup_material(Backdrop::Solid, true, true, false, false),
            None
        );
        assert_eq!(
            popup_material(Backdrop::Solid, true, true, true, true),
            None
        );
        assert_eq!(
            popup_material(Backdrop::Mica, true, true, false, false),
            None
        );
        assert_eq!(
            popup_material(Backdrop::MicaAlt, true, true, true, true),
            None
        );
        assert_eq!(code(None), 0);
        assert_eq!(code(Some(Material::Mica)), 1);
        assert_eq!(code(Some(Material::MicaAlt)), 2);
        assert_eq!(code(Some(Material::Acrylic)), 3);
    }
}
