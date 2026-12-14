//! Settings › Window › Background, on the offscreen platform: there's no window of its own, so
//! the row isn't offered (as on Windows 10, before 22H2 and on Linux) and the window stays
//! Solid; offered, a chip's pick is saved, and the window still shows Solid without one. With
//! a stand-in for the window's Win32 side, the start puts the saved one under the window in
//! the order a pick does, and the caption's mode, which picks the material's dark or light
//! variant, follows the app's theme.

use std::cell::RefCell;
use std::rc::Rc;

use featherplay::app::NativeWindow;
use featherplay::snapshot::Scene;
use featherplay::ui::{SettingsData, Theme};
use featherplay_platform::window::Backdrop as Material;
use featherplay_store::Backdrop;
use i_slint_core::accessibility::AccessibilityAction;
use i_slint_core::items::AccessibleRole;
use slint::ComponentHandle;

use crate::support::{self, label};

/// The window's Win32 side on Windows 11 22H2 with Transparency effects on: what it's asked,
/// in order.
#[derive(Default)]
struct Dwm(RefCell<Vec<String>>);

impl NativeWindow for Dwm {
    fn minimise(&self) {}
    fn is_minimised(&self) -> bool {
        false
    }
    fn bring_forward(&self) {}
    fn animations_enabled(&self) -> bool {
        true
    }
    fn opaque(&self) -> Result<(), String> {
        self.0.borrow_mut().push("opaque".into());
        Ok(())
    }
    fn title_bar(&self, dark: bool, _: Option<(slint::Color, slint::Color)>) -> Result<(), String> {
        self.0
            .borrow_mut()
            .push(if dark { "dark" } else { "light" }.into());
        Ok(())
    }
    fn backdrop_conditions(&self) -> (bool, bool, bool) {
        (true, true, false)
    }
    fn backdrop(&self, material: Option<Material>) -> Result<(), String> {
        self.0.borrow_mut().push(format!("{material:?}"));
        Ok(())
    }
}

#[test]
fn the_saved_background_goes_under_the_window_at_start_after_blur_behind_goes() {
    let scene = Scene::new(1100, 800, true, false).expect("scene");
    scene.theme(true);
    scene.settle();
    let dwm = Dwm::default();
    featherplay::backdrop::install(&scene.ui, &dwm, Backdrop::Mica);
    // Blur-behind off before the backdrop goes in, as when it's picked: turned off after, it
    // left the window on the frame's plain colour. The caption dark before the material and
    // after the ground turns see-through.
    assert_eq!(*dwm.0.borrow(), ["opaque", "dark", "Some(Mica)", "dark"]);
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 1);
    assert!(scene.ui.global::<SettingsData>().get_offer_backdrop());
}

#[test]
fn on_a_backdrop_the_caption_and_the_material_follow_the_apps_theme() {
    let scene = Scene::new(1100, 800, true, false).expect("scene");
    scene.theme(true);
    scene.settle();
    let dwm = Rc::new(Dwm::default());
    scene.ctx.set_native(dwm.clone());
    featherplay::backdrop::install(&scene.ui, &*dwm, Backdrop::MicaAlt);
    assert_eq!(dwm.0.borrow().last().map(String::as_str), Some("dark"));
    // Light in the app (whatever Windows' app mode is): light Mica Alt, and dark again.
    for (dark, want) in [(false, "light"), (true, "dark")] {
        dwm.0.borrow_mut().clear();
        scene.theme(dark);
        scene.settle();
        assert_eq!(dwm.0.borrow().last().map(String::as_str), Some(want));
    }
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 2);
}

/// A press on the chip labelled `name`, as a screen reader makes it (it may lie below the
/// page's fold).
fn pick(scene: &Scene, name: &str) {
    let chips = label::any_where(scene, |i, l| {
        l == name && i.accessible_role() == AccessibleRole::Tab
    });
    assert_eq!(chips.len(), 1, "{name}");
    chips[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
}

#[test]
fn background_is_offered_only_with_a_window_of_its_own_and_a_pick_is_saved() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    // The Window section's rows are made a tick each after the page's first frame.
    support::settle_settings(&scene);
    let data = scene.ui.global::<SettingsData>();
    let theme = scene.ui.global::<Theme>();
    assert!(!data.get_offer_backdrop());
    assert!(label::any_where(&scene, |_, l| l == "Background").is_empty());
    assert!(!theme.get_see_through());

    // Offered (the real window on Windows 11 22H2 and later): Mica is picked and kept.
    data.set_offer_backdrop(true);
    support::settle_settings(&scene);
    assert!(!label::any_where(&scene, |_, l| l == "Background").is_empty());
    pick(&scene, "Mica");
    assert_eq!(data.get_backdrop(), 1);
    assert_eq!(featherplay::pages::settings::backdrop(), Backdrop::Mica);
    // Without a window for DWM to draw under, the ground stays solid.
    assert_eq!(theme.get_backdrop(), 0);
    assert!(!data.get_transparency_off());
    pick(&scene, "Solid");
    assert_eq!(featherplay::pages::settings::backdrop(), Backdrop::Solid);
}

/// The window on Mica, as it reaches DWM (the PNG's alpha is what the material shows through):
/// the sidebar and the row at the top are the raw material, the page sits on one layer from
/// the sidebar's edge; folding, the sidebar stays raw and nothing of the page shows under it,
/// the layer's edge following the sidebar's.
#[test]
fn the_frame_is_the_raw_material_and_the_page_on_a_layer_that_follows_the_fold() {
    use std::time::Duration;

    use featherplay::offscreen;

    let scene = Scene::new(1100, 800, false, false).expect("scene");
    let theme = scene.ui.global::<Theme>();
    theme.set_motion(true);
    scene.open("home").expect("home");
    scene.theme(true);
    theme.set_backdrop(1);
    scene.settle();
    offscreen::freeze_clock();
    let alpha = |x: u32, y: u32| {
        let shot = scene.ui.window().take_snapshot().expect("snapshot");
        shot.as_slice()[(y * shot.width() + x) as usize].a
    };
    // At rest: the sidebar and the row raw, the layer (dark: #3A3A3A at 15 % on Mica) beside them.
    assert_eq!(alpha(200, 640), 0, "the sidebar");
    assert_eq!(alpha(250, 30), 0, "the row at the top");
    assert!((30..=46).contains(&alpha(250, 70)), "the page's layer");

    // Folding, 100 ms in: the labels gone, the sidebar part-way to the rail.
    label::act(&scene, "Sidebar");
    for _ in 0..25 {
        offscreen::advance(Duration::from_millis(4));
        scene.run_queued();
    }
    let shot = scene.ui.window().take_snapshot().expect("snapshot");
    let w = shot.width();
    let px = shot.as_slice();
    let a = |x: u32, y: u32| px[(y * w + x) as usize].a;
    // The layer's left edge, on a row below the sidebar's list (its covers are on the rail).
    let edge = (72..w).find(|&x| a(x, 650) > 0).expect("the layer");
    assert!(edge > 100 && edge < 230, "the sidebar's edge at {edge}");
    // The list's rows (their labels gone, the covers on the rail), above the hairline over the
    // account.
    for y in (360..600).step_by(5) {
        for x in 76..edge - 2 {
            assert_eq!(a(x, y), 0, "under the sliding sidebar at {x},{y}");
        }
    }
}

/// On Mica with Up next open, the frame runs round the page: the panel beside it and the strip
/// the bar floats in are the raw material, the page's layer ends 10 px above the bar, and the
/// bar is a layer too (see-through, no shadow, an 8 px corner). On Solid they're opaque.
#[test]
fn up_next_and_the_bars_strip_are_the_frame_and_the_bar_floats_as_a_layer() {
    use featherplay::ui::Frame;

    let scene = Scene::new(1568, 980, true, false).expect("scene");
    scene.play(true).expect("play");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.ui.global::<Frame>().set_queue_open(true);
    scene.settle();
    let alpha = |x: u32, y: u32| {
        let shot = scene.ui.window().take_snapshot().expect("snapshot");
        shot.as_slice()[(y * shot.width() + x) as usize].a
    };
    // The bar: 10 px in from the window's edges, its top at 980 - 98.
    assert_eq!(alpha(1300, 700), 255, "Solid: the panel");
    assert_eq!(alpha(400, 895), 255, "Solid: the bar");

    scene.ui.global::<Theme>().set_backdrop(1);
    scene.settle();
    assert_eq!(alpha(1300, 700), 0, "the panel, below its rows");
    assert_eq!(alpha(1300, 976), 0, "under the bar");
    assert_eq!(alpha(700, 877), 0, "between the page's layer and the bar");
    assert!((30..=46).contains(&alpha(700, 860)), "the page's layer");
    let bar = alpha(400, 895);
    assert!(bar > 30 && bar < 255, "the bar's layer: {bar}");
    // Its corner: 8 px, so the pixel just inside the corner of its box is outside it.
    assert!(alpha(10, 969) < 40, "the bar's corner");
}

/// Switching between Solid, Mica and Mica Alt commits the new setting before `backdrop::apply`
/// runs, so open popups (the mini player, quick search, sign-in) read the new material instead
/// of falling back on the stale one.
#[test]
fn switching_background_saves_before_applying_so_popups_see_the_new_material() {
    struct CheckingDwm(RefCell<Vec<(Option<Material>, Backdrop)>>);

    impl NativeWindow for CheckingDwm {
        fn minimise(&self) {}
        fn is_minimised(&self) -> bool {
            false
        }
        fn bring_forward(&self) {}
        fn animations_enabled(&self) -> bool {
            true
        }
        fn opaque(&self) -> Result<(), String> {
            Ok(())
        }
        fn title_bar(
            &self,
            _: bool,
            _: Option<(slint::Color, slint::Color)>,
        ) -> Result<(), String> {
            Ok(())
        }
        fn backdrop_conditions(&self) -> (bool, bool, bool) {
            (true, true, false)
        }
        fn backdrop(&self, material: Option<Material>) -> Result<(), String> {
            self.0
                .borrow_mut()
                .push((material, featherplay::pages::settings::backdrop()));
            Ok(())
        }
    }

    let scene = Scene::new(1280, 800, true, false).expect("scene");
    let dwm = Rc::new(CheckingDwm(RefCell::new(Vec::new())));
    scene.ctx.set_native(dwm.clone());
    scene.open("settings").expect("settings");
    scene.settle();
    support::settle_settings(&scene);
    scene.ui.global::<SettingsData>().set_offer_backdrop(true);
    support::settle_settings(&scene);

    pick(&scene, "Mica");
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 1);
    pick(&scene, "Mica Alt");
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 2);
    pick(&scene, "Solid");
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 0);

    assert_eq!(
        *dwm.0.borrow(),
        [
            (Some(Material::Mica), Backdrop::Mica),
            (Some(Material::MicaAlt), Backdrop::MicaAlt),
            (None, Backdrop::Solid),
        ]
    );
}

/// Dark and Light combine cleanly with Solid, Mica and Mica Alt whether Frosted glass is on or
/// off: the frame stays raw on Mica/Mica Alt and opaque on Solid, and the frosted bar layer
/// stays translucent across both themes.
#[test]
fn frosted_glass_combines_cleanly_with_dark_light_solid_mica_and_mica_alt() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(true).expect("play");
    scene.open("home").expect("home");
    let theme = scene.ui.global::<Theme>();

    for dark in [true, false] {
        scene.theme(dark);
        for frosted in [false, true] {
            theme.set_frosted(frosted);
            for backdrop in [0, 1, 2] {
                theme.set_backdrop(backdrop);
                scene.settle();
                assert_eq!(theme.get_dark(), dark);
                assert_eq!(theme.get_frosted(), frosted);
                assert_eq!(theme.get_see_through(), backdrop > 0);
                let shot = scene.ui.window().take_snapshot().expect("snapshot");
                let w = shot.width();
                let a = |x: u32, y: u32| shot.as_slice()[(y * w + x) as usize].a;
                let tag = format!("dark={dark} frosted={frosted} backdrop={backdrop}");
                if backdrop == 0 {
                    assert_eq!(a(200, 640), 255, "sidebar on {tag}");
                    assert_eq!(a(250, 30), 255, "top bar on {tag}");
                } else {
                    assert_eq!(a(200, 640), 0, "raw sidebar on {tag}");
                    assert_eq!(a(250, 30), 0, "raw top bar on {tag}");
                    let bar = a(400, 740);
                    assert!(bar > 20 && bar < 255, "translucent bar ({bar}) on {tag}");
                }
            }
        }
    }
}

fn srgb_to_linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: slint::Color) -> f64 {
    0.2126 * srgb_to_linear(c.red())
        + 0.7152 * srgb_to_linear(c.green())
        + 0.0722 * srgb_to_linear(c.blue())
}

fn contrast_ratio(a: slint::Color, b: slint::Color) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn composite_over(base: slint::Color, top: slint::Color) -> slint::Color {
    let a = f64::from(top.alpha()) / 255.0;
    let inv = 1.0 - a;
    let blend = |b: u8, t: u8| (f64::from(b) * inv + f64::from(t) * a).round() as u8;
    slint::Color::from_rgb_u8(
        blend(base.red(), top.red()),
        blend(base.green(), top.green()),
        blend(base.blue(), top.blue()),
    )
}

fn hex_color(rgb: u32) -> slint::Color {
    slint::Color::from_rgb_u8(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

fn chroma_spread(c: slint::Color) -> u8 {
    let hi = c.red().max(c.green()).max(c.blue());
    let lo = c.red().min(c.green()).min(c.blue());
    hi - lo
}

/// Frosted glass preserves both cover-extracted and manual accent colours across glass surfaces
/// while staying neutral for neutral covers, keeps Now Playing's glass translucent enough for the
/// cover field to shine through, and holds WCAG AA contrast across all accent presets.
#[test]
fn frosted_glass_preserves_cover_and_manual_accent_colours_with_aa_contrast() {
    use featherplay::follow;
    use featherplay_store::Accent;

    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("home").expect("home");
    let theme = scene.ui.global::<Theme>();
    theme.set_frosted(true);

    let (teal_dark, teal_light) = follow::preset(Accent::Teal);
    let teal_d = hex_color(teal_dark);
    let teal_l = hex_color(teal_light);

    for dark in [true, false] {
        scene.theme(dark);
        theme.set_backdrop(1);
        scene.settle();
        let tag = if dark { "dark" } else { "light" };
        let teal = if dark { teal_d } else { teal_l };

        // Now Playing glass tokens stay translucent enough for the cover field to shine through.
        let bar_now = theme.get_glass_bar_now();
        let sheet_now = theme.get_glass_sheet_now();
        assert!(
            bar_now.alpha() > 0 && bar_now.alpha() <= 135,
            "{tag}: glass-bar-now alpha {} out of range",
            bar_now.alpha()
        );
        assert!(
            sheet_now.alpha() > 0 && sheet_now.alpha() <= 135,
            "{tag}: glass-sheet-now alpha {} out of range",
            sheet_now.alpha()
        );

        // Neutral cover: frosted surfaces stay neutral and tint overlays turn transparent.
        theme.set_follow(true);
        theme.set_follow_accent(teal);
        theme.set_follow_neutral(true);
        scene.settle();
        assert_eq!(
            theme.get_glass_bar_tint().alpha(),
            0,
            "{tag}: neutral glass-bar-tint should be transparent"
        );
        assert_eq!(
            theme.get_bar_tint().alpha(),
            0,
            "{tag}: neutral bar-tint should be transparent"
        );
        let neutral_menu = theme.get_glass_menu();
        let neutral_toast = theme.get_glass_toast();
        let neutral_sheet = theme.get_glass_sheet();
        assert!(chroma_spread(neutral_menu) <= 4, "{tag}: neutral menu");
        assert!(chroma_spread(neutral_toast) <= 4, "{tag}: neutral toast");
        assert!(chroma_spread(neutral_sheet) <= 4, "{tag}: neutral sheet");

        // Both "From the cover" (non-neutral) and manual Accent (Teal preset) tint all frosted
        // surfaces visibly toward the active accent.
        for (mode, follow_on) in [("cover", true), ("manual", false)] {
            theme.set_follow(follow_on);
            theme.set_follow_neutral(false);
            theme.set_follow_accent(teal);
            theme.set_preset_dark(teal_d);
            theme.set_preset_light(teal_l);
            scene.settle();

            let bar_tint = theme.get_glass_bar_tint();
            let mica_tint = theme.get_bar_tint();
            assert!(
                bar_tint.alpha() >= 30,
                "{tag} {mode}: glass-bar-tint alpha {}",
                bar_tint.alpha()
            );
            assert!(
                mica_tint.alpha() >= 30,
                "{tag} {mode}: bar-tint alpha {}",
                mica_tint.alpha()
            );

            for (name, got, base) in [
                ("glass-menu", theme.get_glass_menu(), neutral_menu),
                ("glass-toast", theme.get_glass_toast(), neutral_toast),
                ("glass-sheet", theme.get_glass_sheet(), neutral_sheet),
            ] {
                assert!(
                    chroma_spread(got) > chroma_spread(base) + 4,
                    "{tag} {mode} {name}: expected visible tint ({got:?} vs neutral {base:?})"
                );
                assert!(
                    got.green() > got.red() && got.blue() > got.red(),
                    "{tag} {mode} {name}: expected Teal shift, got {got:?}"
                );
            }
        }

        // WCAG AA contrast floors (>= 4.5:1) for text1 and text2 on the composited frosted bar
        // across every Accent preset.
        theme.set_backdrop(0);
        theme.set_follow(false);
        for preset in [
            Accent::Red,
            Accent::Rose,
            Accent::Amber,
            Accent::Teal,
            Accent::Violet,
        ] {
            let (d, l) = follow::preset(preset);
            theme.set_preset_dark(hex_color(d));
            theme.set_preset_light(hex_color(l));
            scene.settle();

            let bar_base = composite_over(theme.get_ground(), theme.get_glass_bar());
            let bar_bg = composite_over(bar_base, theme.get_glass_bar_tint());
            let c1 = contrast_ratio(theme.get_text1(), bar_bg);
            let c2 = contrast_ratio(theme.get_text2(), bar_bg);
            assert!(
                c1 >= 4.5,
                "{tag} {preset:?}: text1 contrast {c1:.2} < 4.5 on {bar_bg:?}"
            );
            assert!(
                c2 >= 4.5,
                "{tag} {preset:?}: text2 contrast {c2:.2} < 4.5 on {bar_bg:?}"
            );
        }
    }
}

/// A Windows contrast theme forces both `Theme.frosted` and `LyricsData.effects` off even when
/// their settings are on and GPU drawing is enabled, and Settings says why under each row.
#[test]
fn contrast_theme_disables_frosted_glass_and_lyrics_effects_and_says_so_in_settings() {
    use featherplay::ui::{Frame, LyricsData};

    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    let data = scene.ui.global::<SettingsData>();
    let frame = scene.ui.global::<Frame>();
    let theme = scene.ui.global::<Theme>();
    let lyrics = scene.ui.global::<LyricsData>();

    data.set_on_windows(true);
    data.set_gpu_drawing(true);
    assert!(featherplay::pages::settings::frosted_glass());
    assert!(featherplay::pages::settings::lyrics_effects());
    support::settle_settings(&scene);

    frame.set_contrast(false);
    featherplay::backdrop::sync_visual_effects(&scene.ui);
    scene.settle();
    assert!(theme.get_frosted());
    assert!(lyrics.get_effects());

    frame.set_contrast(true);
    featherplay::backdrop::sync_visual_effects(&scene.ui);
    scene.settle();
    assert!(
        !theme.get_frosted(),
        "contrast theme must disable frosted glass"
    );
    assert!(
        !lyrics.get_effects(),
        "contrast theme must disable lyrics glow and depth"
    );
    assert!(
        !label::any_where(&scene, |_, l| {
            l == "Solid for now: a contrast theme is on in Windows."
        })
        .is_empty(),
        "Settings > Window > Frosted glass should explain why it is solid"
    );
    assert!(
        !label::any_where(&scene, |_, l| {
            l == "Off for now: a contrast theme is on in Windows."
        })
        .is_empty(),
        "Settings > Lyrics > Lyrics glow and depth should explain why it is off"
    );

    frame.set_contrast(false);
    featherplay::backdrop::sync_visual_effects(&scene.ui);
    scene.settle();
    assert!(theme.get_frosted());
    assert!(lyrics.get_effects());
}
