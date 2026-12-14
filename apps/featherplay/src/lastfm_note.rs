//! Last.fm refused featherplay's built-in key while connected with it
//! (`UiEvent::LastfmKeyRefused`): once, a dialog says so and offers the two ways on
//! (ui/lastfm_note.slint): a key of the user's own or ListenBrainz. It waits
//! while the window is in the tray (`window_shown`) or another dialog holds it (a retry);
//! when it shows, the controller hears it (`LastfmRefusalShown`) and doesn't ask again.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;

use crate::app::Ctx;
use crate::controller::{AccountAction, Action};
use crate::ui::{
    AccountPicker, AgeNote, CloseChoice, Frame, LastfmNote, SettingsData, SettingsDialog,
};

/// How soon it looks again while another dialog holds the window.
const RETRY: Duration = Duration::from_secs(2);

thread_local! {
    /// The controller asked for it, and it hasn't shown yet.
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let note = ui.global::<LastfmNote>();
    let c = ctx.clone();
    note.on_add_key(move || crate::pages::settings::open_service(&c, true));
    let c = ctx.clone();
    note.on_use_listenbrainz(move || crate::pages::settings::open_service(&c, false));
}

/// The controller's word: the built-in key was refused, and the window hasn't said so yet.
pub fn refused(ctx: &Rc<Ctx>) {
    PENDING.set(true);
    try_show(ctx);
}

/// The window is back from the tray: a dialog held for it shows.
pub fn window_shown(ctx: &Rc<Ctx>) {
    if PENDING.get() {
        try_show(ctx);
    }
}

fn try_show(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let note = ui.global::<LastfmNote>();
    if note.get_open() {
        PENDING.set(false);
        return;
    }
    // In the tray: `window_shown` brings it.
    if !ui.window().is_visible() || ui.global::<Frame>().get_hidden() {
        return;
    }
    let other = ui.global::<CloseChoice>().get_open()
        || ui.global::<AccountPicker>().get_open()
        || ui.global::<AgeNote>().get_open()
        || ui.global::<SettingsData>().get_dialog() != SettingsDialog::None;
    if other {
        slint::Timer::single_shot(RETRY, || {
            if let Some(c) = Ctx::get() {
                window_shown(&c);
            }
        });
        return;
    }
    PENDING.set(false);
    log!("Last.fm refused the built-in key: the dialog says so");
    note.set_open(true);
    ctx.send(Action::Account(AccountAction::LastfmRefusalShown));
}

/// `--snapshot lastfm-dialog`: the dialog.
pub fn show_for_snapshot(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    ui.global::<LastfmNote>().set_open(true);
}
