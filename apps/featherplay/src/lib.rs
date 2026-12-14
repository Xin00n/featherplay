//! featherplay: a light native player for the YouTube Music catalogue, in Rust and Slint.
//!
//! Threads: Slint owns the main thread (`app`, the window, the integrations in `shell`).
//! The controller runs on `featherplay-controller` and shares one tokio runtime with the
//! UI's background loads (the controller crate's `catalog`, `covers`).
//!
//! The window: `app` (context, startup), `router` (pages and history), `pages` (one module
//! per page), `sidebar`, `top_bar` (search), `bar`, `queue_panel`, `ui_bridge` (model to Slint
//! rows). `mini` is the tray's mini player and `quick_search` the quick search box, windows of
//! their own (`popup` places the mini player); the tray
//! icon's hover text and right-click menu are Windows' own (`shell`). The Slint side is in `ui/`;
//! `ui/README.md` says which file owns what.

// The GPU renderer is the Windows build's (Direct3D 12); the Linux build draws in software.
#[cfg(all(feature = "gpu", not(windows)))]
compile_error!("the `gpu` feature is for Windows builds only");

/// `log!` writes a line to the log file (the controller crate's `diagnostics`), in every
/// module here.
#[macro_use]
extern crate featherplay_controller;

/// The Slint components, globals and structs (`ui/app.slint`).
pub mod ui {
    slint::include_modules!();
}

pub mod account_menu;
pub mod account_picker;
pub mod age_note;
pub mod album_actions;
pub mod app;
pub mod autostart;
pub mod backdrop;
pub mod bar;
pub mod busy;
pub mod chrome;
pub mod close;
pub mod covers;
pub mod desktop_lyrics;
pub mod follow;
pub mod fonts;
pub mod frame_log;
pub mod identity;
pub mod instance;
pub mod item_menu;
pub mod language;
pub mod lastfm_note;
pub mod library_list;
pub mod link;
pub mod live_resize;
pub mod lyrics;
pub mod memory;
pub mod mini;
pub mod mouse_nav;
pub mod not_for_me;
pub mod offscreen;
pub mod pages;
pub mod palettes;
#[cfg(feature = "perf-harness")]
pub mod perf;
pub mod playlist_menu;
pub mod popup;
pub mod prepare;
pub mod queue_panel;
pub mod quick_search;
pub mod refused;
pub mod repaint;
pub mod router;
pub mod saves;
pub mod share;
pub mod shell;
pub mod sidebar;
pub mod sleep;
pub mod snapshot;
pub mod song_menu;
pub mod suggest;
#[cfg(test)]
mod testing;
pub mod title_bar;
pub mod toast;
pub mod top_bar;
pub mod turn;
pub mod ui_bridge;
pub mod updates;
pub mod visualizer;
pub mod wheel;
pub mod window_place;

/// The controller crate's interface (`Action`, `UiEvent`, `PlayerState`, `Options`, `UiLink`),
/// under the name the pages have always used.
pub use featherplay_controller::controller;

#[cfg(test)]
mod repo_checks {
    /// The installer script (`packaging/windows/featherplay.iss`) repeats a few of the app's
    /// names, since Inno Setup can't read them from the code: the Start menu shortcut and its
    /// AppUserModelID, which the app checks at every start, and the end-session window the
    /// uninstaller closes the app through. These keep the two in step.
    #[cfg(windows)]
    mod installer {
        use featherplay_platform::{identity, session_end};

        fn script() -> String {
            let path = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../packaging/windows/featherplay.iss"
            );
            std::fs::read_to_string(path).expect("read the installer script")
        }

        #[test]
        fn the_shortcut_carries_the_apps_identity() {
            let iss = script();
            assert!(
                iss.contains(&format!("#define AppUserModelId \"{}\"", identity::AUMID)),
                "the installer's AppUserModelId isn't {}",
                identity::AUMID
            );
            // `{userprograms}\{#AppName}` makes `featherplay.lnk` in the Start menu's Programs
            // folder, the file the app looks for.
            assert_eq!(identity::SHORTCUT_FILE, "featherplay.lnk");
            assert!(iss.contains("#define AppName \"featherplay\""));
            assert!(iss.contains(
                r#"Name: "{userprograms}\{#AppName}"; Filename: "{app}\featherplay.exe""#
            ));
        }

        #[test]
        fn the_uninstaller_finds_the_end_session_window() {
            let iss = script();
            assert!(
                iss.contains(&format!(
                    "#define EndSessionClass \"{}\"",
                    session_end::CLASS
                )),
                "the installer's EndSessionClass isn't {}",
                session_end::CLASS
            );
            assert!(
                iss.contains(&format!(
                    "#define EndSessionTitle \"{}\"",
                    session_end::TITLE
                )),
                "the installer's EndSessionTitle isn't {}",
                session_end::TITLE
            );
        }

        #[test]
        fn an_update_the_app_starts_relaunches_it() {
            use crate::updates::install::SETUP_ARGS;

            let iss = script();
            // The app starts the setup silently with /RELAUNCH; the script reads that flag to close
            // the app first and to start the new version after.
            assert!(SETUP_ARGS.contains(&"/VERYSILENT") && SETUP_ARGS.contains(&"/RELAUNCH"));
            assert!(iss.contains("CompareText(ParamStr(I), '/RELAUNCH') = 0"));
            assert!(
                iss.contains(
                    r#"Filename: "{app}\featherplay.exe"; Flags: nowait; Check: Relaunch"#
                )
            );
            assert!(iss.contains("if Relaunch() then begin"));
        }
    }

    /// The window draws the Tri-vane with `Path`s (`ui/logo.slint`), copied from the SVG
    /// drawings the build renders the icons from (`ui/logo/`). This keeps the two in step.
    mod logo {
        fn read(file: &str) -> String {
            let path = format!("{}/ui/{file}", env!("CARGO_MANIFEST_DIR"));
            std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("read {path}: {e}"))
                .replace('\r', "")
        }

        /// Each `<path>` of the drawing, in order: its id, fill and `d`.
        fn paths(svg: &str) -> Vec<(String, String, String)> {
            svg.split("<path ")
                .skip(1)
                .map(|p| {
                    let attr = |name: &str| {
                        let key = format!(" {name}=\"");
                        let start = format!(" {p}").find(&key).expect(name) + key.len() - 1;
                        p[start..start + p[start..].find('"').expect("quote")].to_string()
                    };
                    (attr("id"), attr("fill"), attr("d"))
                })
                .collect()
        }

        /// `component`'s paths, drawn in the order of `light`'s (the dark drawing on a ring that only
        /// light grounds fill).
        fn check(slint: &str, component: &str, light: &str) {
            let start = slint
                .find(&format!("export component {component} {{"))
                .unwrap_or_else(|| panic!("{component} in logo.slint"));
            let body = &slint[start..];
            let body = &body[..body[1..]
                .find("export component")
                .map_or(body.len(), |i| i + 1)];
            let mut at = 0;
            for (id, fill, d) in paths(&read(&format!("logo/{light}"))) {
                let fill = if id == "ring" {
                    format!("Theme.pick(transparent, {fill})")
                } else {
                    fill
                };
                let drawn = format!("fill: {fill};\n        commands: \"{d}\";");
                let found = body[at..]
                    .find(&drawn)
                    .unwrap_or_else(|| panic!("{light}'s {id} isn't {component}'s next path"));
                at += found + drawn.len();
            }
        }

        #[test]
        fn logo_paths_match_the_svgs() {
            let slint = read("logo.slint");
            check(&slint, "Logo", "tri-vane-light.svg");
            check(&slint, "SmallLogo", "tri-vane-light-16.svg");
            // The dark drawings are the light ones without the ring.
            for (dark, light) in [
                ("tri-vane.svg", "tri-vane-light.svg"),
                ("tri-vane-16.svg", "tri-vane-light-16.svg"),
            ] {
                let mut ringed = paths(&read(&format!("logo/{light}")));
                ringed.retain(|(id, _, _)| id != "ring");
                assert_eq!(paths(&read(&format!("logo/{dark}"))), ringed, "{dark}");
            }
        }
    }
}
