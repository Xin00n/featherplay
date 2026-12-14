//! Now playing shows the playing song's cover, never the last song's.
//!
//! Opened on a song that started while another page showed: the page used to keep the last
//! song's cover in its slot; opened again, the slot's art came back from memory at once and
//! was held for its colours, and the half second's wait then landed it over the new song's,
//! which had come in the meantime (2026-12-03: Paparazzi shown with the cover of the song
//! before it). And a new song whose cover can't be loaded at the page's size: the page used
//! to hear nothing and kept the last song's art; it shows the bar's smaller copy of the new
//! one, or no art when there's none.
//! On the offscreen platform with the fixtures' art, the clock frozen; no window is shown.

use featherplay::snapshot::Scene;
use featherplay::ui::NowPlayingData;
use featherplay_controller::fixtures::Fixtures;
use slint::{ComponentHandle, Image};

use crate::support::{self, idle, scene_at, settle_in_frames, show};

/// `url`'s cover square at `px`, from the in-memory cache (or loaded into it).
fn cached(scene: &Scene, url: &str, px: u32) -> Image {
    let got = std::rc::Rc::new(std::cell::RefCell::new(None));
    let into = got.clone();
    scene
        .ctx
        .covers
        .load(url, px, move |img| *into.borrow_mut() = Some(img));
    settle_in_frames(scene);
    got.borrow_mut().take().expect("the cover loaded")
}

/// The playing song's cover at the size Now playing asks for (`now_playing::COVER` and
/// `COVER_WIDE`), from the in-memory cache.
fn playing_cover(scene: &Scene) -> (String, Image) {
    let url = scene
        .ctx
        .with_player(|s| s.and_then(|s| s.current.as_ref()?.thumbnail.clone()))
        .expect("a cover");
    let px = if scene.ui.global::<NowPlayingData>().get_cover_wide() {
        560
    } else {
        440
    };
    let img = cached(scene, &url, px);
    (url, img)
}

#[test]
fn now_playing_opens_on_the_cover_of_the_song_that_started_elsewhere() {
    let scene = scene_at(1600, 1000, 1.0, "now-playing", false);
    // A song on the page: its cover is the page's and stays in memory.
    scene.play_track(false, 1).expect("track");
    settle_in_frames(&scene);
    idle(&scene, 240);
    let (before_url, before) = playing_cover(&scene);
    assert!(
        scene.ui.global::<NowPlayingData>().get_cover() == before,
        "the first song's cover isn't on the page"
    );

    // Another song starts while Home shows.
    show(&scene, "home");
    scene.play_track(false, 3).expect("track");
    settle_in_frames(&scene);
    idle(&scene, 240);
    let (after_url, after) = playing_cover(&scene);
    assert_ne!(before_url, after_url, "the two songs share a cover");

    // Back on Now playing, well past the half second a cover waits for its colours.
    scene.open("now-playing").expect("now playing");
    settle_in_frames(&scene);
    idle(&scene, 360);
    let shown = scene.ui.global::<NowPlayingData>().get_cover();
    assert!(
        shown != before,
        "Now playing shows the last song's cover again"
    );
    assert!(
        shown == after,
        "Now playing doesn't show the playing song's cover"
    );
}

/// Makes the art the fixtures give `url` (`support::home_with_covers`) unreadable: its loads
/// from now on fail, as a download does.
fn break_art(url: &str) {
    use sha1::{Digest, Sha1};
    let hex: String = Sha1::digest(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let file = support::own_home()
        .join("design-covers")
        .join(format!("{}.jpg", &hex[..12]));
    std::fs::write(file, b"not a picture").expect("broken art");
}

#[test]
fn a_cover_that_fails_to_load_leaves_no_art_of_the_last_song() {
    let radio = Fixtures::load().expect("fixtures").radio().expect("radio");
    let url = |i: usize| radio[i].thumbnail.clone().expect("a cover");
    let (first, second, third) = (url(1), url(3), url(4));
    assert!(first != second && second != third && first != third);
    let art = |shade: u8| image::RgbImage::from_pixel(120, 120, image::Rgb([shade, 90, 40]));
    support::home_with_covers(
        "np-cover-failed",
        &[(&first, art(200)), (&second, art(120)), (&third, art(40))],
    );
    // Broken from the start: the next song's cover is fetched ahead at the page's size too.
    break_art(&third);
    let scene = scene_at(1600, 1000, 1.0, "now-playing", false);
    scene.play_track(false, 1).expect("track");
    settle_in_frames(&scene);
    idle(&scene, 240);
    let (_, last) = playing_cover(&scene);
    let page = scene.ui.global::<NowPlayingData>();
    assert!(
        page.get_cover() == last,
        "the first song's cover isn't on the page"
    );

    // The bar has the next song's cover; at the page's size it fails: the page draws the
    // bar's copy.
    let bar_px = featherplay::bar::cover_px(&scene.ui);
    let small = cached(&scene, &second, bar_px);
    break_art(&second);
    scene.play_track(false, 3).expect("track");
    settle_in_frames(&scene);
    idle(&scene, 240);
    assert!(page.get_cover() != last, "the last song's cover stayed");
    assert!(
        page.get_cover() == small,
        "the page doesn't show the bar's copy"
    );

    // A cover that fails at every size: no art, as for a song without one.
    scene.play_track(false, 4).expect("track");
    settle_in_frames(&scene);
    idle(&scene, 240);
    assert_eq!(page.get_cover().size().width, 0, "the page kept other art");
}
