//! The Stats page (`pages::stats`) over a record of the test's own: its period chips, the
//! line it shows with nothing played, the artists' photos and the songs known by name only.

use featherplay::snapshot::Scene;
use featherplay::ui::{CardItem, ListenBrainzState, SettingsData, SongMenu, StatsData};
use featherplay_controller::fixtures::Fixtures;
use featherplay_controller::stats::Now;
use featherplay_store::Paths;
use featherplay_store::stats::{self, Artist, PlayRecord};

use image::{Rgb, RgbImage};
use slint::{ComponentHandle, Model};

use crate::support::{self, label};

/// A play of `id` this long ago, in local time (the offset 0, so the start is the wall
/// clock's).
fn play(id: &str, ago: i64) -> PlayRecord {
    PlayRecord {
        v: stats::VERSION,
        start: Now::current().0 - ago,
        id: id.into(),
        title: id.into(),
        artists: vec![Artist {
            name: "Artist".into(),
            id: None,
        }],
        duration: Some(200),
        heard: 200,
        ..PlayRecord::default()
    }
}

fn stats_page() -> Scene {
    let scene = Scene::new(1100, 900, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("stats").expect("stats");
    scene.settle();
    scene
}

/// It opens on Month, with this month's play; All time counts last year's too.
#[test]
fn the_period_chips_change_what_is_counted() {
    let dir = stats::dir(&Paths::resolve());
    stats::append(&dir, &play("old", 400 * 86_400)).expect("a play last year");
    stats::append(&dir, &play("new", 60)).expect("a play now");
    let scene = stats_page();
    assert!(label::shows(&scene, "Plays: 1"), "this month's play");
    label::press(&scene, "All time");
    assert!(label::shows(&scene, "Plays: 2"), "every play");
    assert!(!label::shows(&scene, "Earlier"), "all time has no stepper");
    label::press(&scene, "Month");
    label::press(&scene, "Earlier");
    assert!(
        label::shows(&scene, "Nothing played in this period."),
        "last month had none"
    );
}

/// With nothing recorded, the page is its title and the empty state: no chips.
#[test]
fn nothing_played_is_a_line_of_text() {
    let scene = stats_page();
    assert!(label::shows(&scene, "Nothing played yet"));
    assert!(label::shows(&scene, "Go to Home"));
    assert!(!label::shows(&scene, "Month"), "no chips");
}

/// A period without a song new to you leaves that figure out rather than show a 0.
#[test]
fn no_songs_new_to_you_leaves_the_figure_out() {
    let dir = stats::dir(&Paths::resolve());
    stats::append(&dir, &play("old", 400 * 86_400)).expect("a play last year");
    stats::append(&dir, &play("old", 60)).expect("the same song now");
    let scene = stats_page();
    assert!(label::shows(&scene, "Plays: 1"), "this month's play");
    assert!(!label::shows(&scene, "Songs new to you: 0"));
    label::press(&scene, "All time");
    assert!(label::shows(&scene, "Songs new to you: 1"));
}

/// The Stats page over one play of the recorded artist, credited as `credit`, with the
/// artist's photo a stand-in: the top artist's tile.
fn artist_tile(home: &str, credit: impl FnOnce(&featherplay_ytm::Artist) -> Artist) -> CardItem {
    let artist = Fixtures::load()
        .expect("fixtures")
        .artist()
        .expect("the artist");
    let url = artist.summary.thumbnail.clone().expect("a photo");
    support::home_with_covers(
        home,
        &[(
            url.as_str(),
            RgbImage::from_pixel(64, 64, Rgb([200, 40, 40])),
        )],
    );
    let mut r = play("song", 60);
    r.artists = vec![credit(&artist)];
    stats::append(&stats::dir(&Paths::resolve()), &r).expect("a play");
    let scene = stats_page();
    scene
        .ui
        .global::<StatsData>()
        .get_artists()
        .row_data(0)
        .expect("the artist's tile")
}

/// A top artist's tile shows the photo from the artist's page, asked off the UI thread as
/// nothing had shown that artist yet. The play credits the artist as its songs link it:
/// by the page's id, which the page's header doesn't name (it names the artist's channel).
#[test]
fn an_artist_tile_gets_the_photo_from_its_page() {
    let mut linked = String::new();
    let card = artist_tile("stats-photo", |a| {
        let by = a.top_songs[0].artists[0].clone();
        linked = by.id.expect("a linked artist").0;
        Artist {
            name: by.name,
            id: Some(linked.clone()),
        }
    });
    assert_eq!(card.id.as_str(), linked);
    assert!(card.cover.size().width > 0, "no photo on the tile");
}

/// An artist known by name only (a listen brought in) gets the photo of the artist a
/// search for that name finds.
#[test]
fn an_artist_known_by_name_gets_the_photo_a_search_finds() {
    let card = artist_tile("stats-photo-named", |a| Artist {
        name: a.summary.name.to_uppercase(),
        id: None,
    });
    assert!(card.id.is_empty());
    assert!(card.cover.size().width > 0, "no photo on the tile");
}

/// A listen brought in by name only: its menu offers a search, nothing that needs a video.
#[test]
fn a_song_known_by_name_only_offers_a_search() {
    let mut r = play("lb:Artist – Song", 60);
    r.src = Some(stats::BROUGHT_IN.into());
    stats::append(&stats::dir(&Paths::resolve()), &r).expect("a listen");
    let scene = stats_page();
    let row = scene
        .ui
        .global::<StatsData>()
        .get_songs()
        .row_data(0)
        .expect("the song");
    scene
        .ui
        .global::<SongMenu>()
        .invoke_show(row, 300.0, 300.0, 300.0);
    scene.settle();
    assert!(label::shows(&scene, "Search for this song"));
    assert!(
        !label::shows(&scene, "Play next"),
        "an action needing a video"
    );
    assert!(
        !label::shows(&scene, "Start radio"),
        "an action needing a video"
    );
}

/// With a ListenBrainz token, the empty page offers to bring its listens in.
#[test]
fn nothing_played_offers_the_listenbrainz_listens() {
    let scene = Scene::new(1100, 900, true, false).expect("scene");
    scene
        .ui
        .global::<SettingsData>()
        .set_listenbrainz_state(ListenBrainzState::SignedIn);
    scene.open("stats").expect("stats");
    scene.settle();
    assert!(label::shows(
        &scene,
        "Bring in past listens from ListenBrainz"
    ));
}

/// Disabling "Listening stats" hides the Stats entry in the sidebar, moves Liked songs up
/// cleanly with no gap, drops Stats from Back history, and suppresses song-menu play counts.
#[test]
fn disabling_listening_stats_hides_the_sidebar_entry_and_play_counts() {
    use featherplay::ui::{Nav, PageKind, SettingKey, TrackRow};

    let dir = stats::dir(&Paths::resolve());
    stats::append(&dir, &play("vid1", 60)).expect("a play");
    let scene = Scene::new(1100, 900, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.settle();

    assert!(label::shows(&scene, "Stats"), "Stats shows by default");
    let liked_before = label::rect(&label::find(&scene, "Liked songs").expect("Liked songs"))
        .origin
        .y;

    // Visit Stats, then open Settings and turn Listening stats off.
    scene.open("stats").expect("stats");
    scene.open("settings").expect("settings");
    scene.settle();

    scene
        .ui
        .global::<SettingsData>()
        .invoke_toggled(SettingKey::KeepListeningStats, false);
    scene.settle();

    assert!(
        !label::shows(&scene, "Stats"),
        "Stats disappears from the sidebar when disabled"
    );
    let liked_after = label::rect(&label::find(&scene, "Liked songs").expect("Liked songs"))
        .origin
        .y;
    assert!(
        liked_before - liked_after >= 39.0,
        "Liked songs shifts up cleanly (before={liked_before}, after={liked_after})"
    );

    // Back skips the removed Stats entry and lands on Home.
    scene.ui.global::<Nav>().invoke_back();
    scene.settle();
    assert_eq!(scene.ui.global::<Nav>().get_page(), PageKind::Home);

    // Song menu shows no play-count line while disabled.
    scene.ui.global::<SongMenu>().invoke_show(
        TrackRow {
            id: "vid1".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            ..Default::default()
        },
        300.0,
        300.0,
        300.0,
    );
    scene.settle();
    assert!(
        scene.ui.global::<SongMenu>().get_stats_line().is_empty(),
        "play counts stay hidden while disabled"
    );

    // Turning it back on restores the sidebar entry.
    scene
        .ui
        .global::<SettingsData>()
        .invoke_toggled(SettingKey::KeepListeningStats, true);
    scene.settle();
    assert!(
        label::shows(&scene, "Stats"),
        "Stats returns when re-enabled"
    );
}
