//! Settings' field dialogs (Last.fm API settings, the ListenBrainz token) on the offscreen
//! platform: the first field has the keys as the dialog opens, Tab reaches the second, what's
//! typed lands in the settings' fields, and Enter in a field is OK (here refused, with its
//! line, as the text is no key).

use featherplay::snapshot::Scene;
use featherplay::ui::{SettingsData, SettingsDialog};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString};

fn tap(w: &slint::Window, text: SharedString) {
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

fn type_text(w: &slint::Window, text: &str) {
    for c in text.chars() {
        tap(w, c.to_string().into());
    }
}

#[test]
fn the_fields_take_the_keys_and_enter_is_ok() {
    let scene = Scene::new(1100, 760, true, false).expect("scene");
    scene.ui.show().expect("show");
    scene.open("settings").expect("settings");
    scene.settle();
    let data = scene.ui.global::<SettingsData>();
    let w = scene.ui.window();

    data.invoke_open_dialog(SettingsDialog::LastfmKeys);
    scene.settle();
    type_text(w, "abc");
    tap(w, Key::Tab.into());
    type_text(w, "xyz");
    assert_eq!(
        data.get_dialog_key(),
        "abc",
        "the key field didn't have the keys"
    );
    assert_eq!(
        data.get_dialog_secret(),
        "xyz",
        "Tab didn't reach the secret"
    );
    tap(w, Key::Return.into());
    scene.settle();
    assert_eq!(data.get_dialog(), SettingsDialog::LastfmKeys);
    assert!(
        data.get_dialog_error().contains("32 letters"),
        "Enter didn't check the keys: {:?}",
        data.get_dialog_error()
    );
    tap(w, Key::Escape.into());
    scene.settle();
    assert_eq!(
        data.get_dialog(),
        SettingsDialog::None,
        "Escape didn't close it"
    );

    data.invoke_open_dialog(SettingsDialog::ListenbrainzToken);
    scene.settle();
    tap(w, Key::Return.into());
    scene.settle();
    assert_eq!(data.get_dialog(), SettingsDialog::ListenbrainzToken);
    assert!(
        !data.get_dialog_error().is_empty(),
        "Enter in the empty token field didn't ask for one"
    );
    type_text(w, "tok");
    assert_eq!(
        data.get_dialog_token(),
        "tok",
        "the token field didn't have the keys"
    );
}
