//! An artist that 0.8.0 and earlier knew by the channel its page's header names, not by
//! the page's own id (fixtures, offscreen): once the page opens, what was kept under the
//! channel names the page, once.

use featherplay::library_list::Kind;
use featherplay::sidebar;
use featherplay::snapshot::Scene;
use featherplay_controller::fixtures::Fixtures;
use featherplay_controller::place::Place;

#[test]
fn a_pin_and_a_play_kept_under_the_channel_name_the_page_once_it_opens() {
    let artist = Fixtures::load()
        .expect("fixtures")
        .artist()
        .expect("the artist");
    let (page, channel) = (
        artist.summary.id.0.clone(),
        artist.channel.clone().expect("the header names another id"),
    );
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    // As 0.8.0 kept them: a play from the artist's page, then a pin from Shortcuts.
    sidebar::played(
        &Place::Artist(channel.clone()),
        &artist.summary.name,
        &artist.top_songs[0],
    );
    sidebar::toggle_pin(&scene.ctx, Kind::Artist, &channel.0);
    scene.open("artist").expect("artist");
    scene.settle();
    assert!(
        sidebar::is_pinned(Kind::Artist, &page),
        "the pin names the page"
    );
    assert!(!sidebar::is_pinned(Kind::Artist, &channel.0));
    let artists: Vec<String> = sidebar::shortcuts(true)
        .into_iter()
        .filter(|s| s.entry.kind == Kind::Artist)
        .map(|s| s.entry.id)
        .collect();
    assert_eq!(artists, [page], "one shortcut, under the page's id");
}
