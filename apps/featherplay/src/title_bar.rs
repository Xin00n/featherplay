//! The window's own title bar (Windows): the row at the window's top (`ui/top_bar.slint`)
//! takes the caption's place, and the window procedure (`featherplay_platform::window::
//! own_title_bar`) leaves the frame, the hit test and the window buttons' clicks to it. This is
//! the glue: the row's controls go to the hit test, the buttons' hover and press and the
//! window's active and maximised states come back to the row, and Settings › Window › Title
//! bar switches to Windows' own title bar and back, live.

use std::rc::Rc;
use std::time::Duration;

use featherplay_platform::window::{self, CaptionButton, CaptionState, Handle, TitleBar};
use featherplay_platform::{Feature, supports};
use slint::{ComponentHandle, Model};

use crate::app::{Ctx, NativeWindow};
use crate::ui::{AppWindow, Frame, Theme};

/// Whether the window draws its own title bar: where the system lets it, unless Settings ›
/// Window › Title bar says System.
pub fn wanted(system_title_bar: bool) -> bool {
    supports(Feature::OwnTitleBar) && !system_title_bar
}

/// A screen reader's press on a window button does what a click does.
pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let c = Rc::downgrade(ctx);
    ui.global::<Frame>().on_caption(move |i| {
        let Some(h) = c.upgrade().and_then(|c| c.handle()) else {
            return;
        };
        let button = match i {
            0 => CaptionButton::Minimise,
            1 => CaptionButton::Maximise,
            _ => CaptionButton::Close,
        };
        window::caption_button(h, button);
    });
}

/// The window has been made, hidden: Windows' caption goes if the row takes its place, before
/// the window is first shown, and the hit test and the buttons' states follow the row from now
/// on.
pub fn install(ui: &AppWindow, h: Handle) {
    if !supports(Feature::OwnTitleBar) {
        return;
    }
    let on = ui.global::<Frame>().get_own_bar();
    let height = ui.global::<Theme>().get_top_bar_h();
    let read = ui.as_weak();
    let show = ui.as_weak();
    let installed = window::own_title_bar(
        h,
        on,
        height,
        move || read.upgrade().map(|ui| bar(&ui)).unwrap_or_default(),
        // From the window procedure: the row hears of it on the event loop's next turn.
        move |state| {
            let show = show.clone();
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(ui) = show.upgrade() {
                    shown(&ui, state);
                }
            });
        },
    );
    if let Err(e) = installed {
        log!("title bar: {e}");
        ui.global::<Frame>().set_own_bar(false);
    }
}

/// Settings › Window › Title bar: Integrated (`own`, featherplay's) or System (Windows'). The window keeps its
/// place and outer size; the caption's colours follow.
pub fn switch(ctx: &Ctx, own: bool) {
    let Some(ui) = ctx.window() else { return };
    let own = own && supports(Feature::OwnTitleBar);
    ui.global::<Frame>().set_own_bar(own);
    let Some(h) = ctx.handle() else { return };
    if let Err(e) = window::set_own_title_bar(h, own) {
        log!("title bar: {e}");
    }
    if let Some(native) = ctx.native() {
        colours(&ui, &*native);
    }
    log!("title bar: {}", if own { "integrated" } else { "system" });
}

/// The caption in the window's colours as they are: with Windows' title bar the ground and
/// the text, dark or light buttons; with the row, or on a system backdrop (`backdrop`), only
/// dark or light (the window menu, the frame, the material's variant), the caption's colours
/// left to Windows so the backdrop can run through. Dark or light is the app's theme, not
/// Windows' app mode: a dark app on a light Windows gets dark Mica.
pub fn colours(ui: &AppWindow, window: &dyn NativeWindow) {
    let theme = ui.global::<Theme>();
    let own = ui.global::<Frame>().get_own_bar();
    let colours =
        (!own && theme.get_backdrop() == 0).then(|| (theme.get_ground(), theme.get_text1()));
    if let Err(e) = window.title_bar(theme.get_shade() >= 0.5, colours) {
        log!("title bar: {e}");
    }
}

/// The row as the hit test reads it, physical pixels: its controls (`caption-hits`) and the
/// window buttons at the right. Asked on pointer moves inside the bar (points below `top-bar-h`
/// return `HTCLIENT` in the window procedure without calling this): the controls go into one
/// allocation of the size they need, rather than a list grown as they come.
fn bar(ui: &AppWindow) -> TitleBar {
    let window = ui.window();
    let scale = window.scale_factor();
    let px = |l: f32| (l * scale).round() as i32;
    let theme = ui.global::<Theme>();
    let hits = ui.get_caption_hits();
    let pairs = hits.row_count() / 2;
    let mut controls = Vec::with_capacity(pairs);
    for i in 0..pairs {
        if let (Some(x), Some(w)) = (hits.row_data(2 * i), hits.row_data(2 * i + 1))
            && w > 0.0
        {
            controls.push((px(x), px(x + w)));
        }
    }
    let width = window.size().width as f32 / scale;
    let button = theme.get_caption_w();
    TitleBar {
        height: px(theme.get_top_bar_h()),
        buttons_x: px(width - 3.0 * button),
        button_w: px(button),
        controls,
    }
}

/// The window buttons' states, the window's, and a contrast theme's colours, in the row.
fn shown(ui: &AppWindow, state: CaptionState) {
    let index = |b: Option<CaptionButton>| match b {
        None => -1,
        Some(CaptionButton::Minimise) => 0,
        Some(CaptionButton::Maximise) => 1,
        Some(CaptionButton::Close) => 2,
    };
    let frame = ui.global::<Frame>();
    let contrast = window::contrast();
    let contrast_changed = frame.get_contrast() != contrast.is_some();
    frame.set_contrast(contrast.is_some());
    if let Some(c) = contrast {
        let colour = |c: window::Rgb| slint::Color::from_rgb_u8(c.red, c.green, c.blue);
        frame.set_hc_ground(colour(c.ground));
        frame.set_hc_text(colour(c.text));
        frame.set_hc_highlight(colour(c.highlight));
        frame.set_hc_on_highlight(colour(c.on_highlight));
    }
    if contrast_changed {
        crate::backdrop::sync_visual_effects(ui);
    }
    frame.set_caption_hover(index(state.hover));
    frame.set_caption_down(index(state.pressed));
    frame.set_active(state.active);
    frame.set_maximised(state.maximised);
}
