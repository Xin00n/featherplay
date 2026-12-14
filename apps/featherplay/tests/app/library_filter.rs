//! Library's filter and sort: the rows show the songs whose title holds what's typed, in the
//! order picked, and a play from them plays what shows, in that order. Another tab starts
//! without the filter; the sort stays. Escape in the field empties it. Offscreen platform with fixture data; no window is
//! shown.

use featherplay::controller::{Action, QueueAction};
use featherplay::snapshot::Scene;
use featherplay::ui::{ChoiceMenu, LibraryData};
use featherplay_core::model::Track;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, SharedString};

use crate::support::label;

/// The titles of the rows shown.
fn titles(data: &LibraryData) -> Vec<String> {
    data.get_liked()
        .iter()
        .map(|r| r.title.to_string())
        .collect()
}

/// The tracks of the last play sent.
fn played(scene: &Scene) -> (Vec<Track>, usize) {
    let actions = scene.take_actions();
    actions
        .into_iter()
        .rev()
        .find_map(|a| match a {
            Action::Play { tracks, start, .. }
            | Action::Queue(QueueAction::PlayFrom { tracks, start, .. }) => Some((tracks, start)),
            _ => None,
        })
        .expect("a play")
}

#[test]
fn a_play_from_a_filtered_sorted_list_plays_what_shows() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("library").expect("library");
    scene.settle();
    let data = scene.ui.global::<LibraryData>();
    let all = titles(&data);
    assert!(all.len() > 10, "the fixture's liked songs: {}", all.len());

    // "E", any case: only the titles holding an e, in the service's order.
    data.set_filter(" E ".into());
    data.invoke_filter_changed();
    scene.settle();
    let kept: Vec<String> = all
        .iter()
        .filter(|t| t.to_lowercase().contains('e'))
        .cloned()
        .collect();
    assert!(kept.len() > 1 && kept.len() < all.len(), "{kept:?}");
    assert_eq!(titles(&data), kept);

    // Z to A, from its menu: the same songs, by title.
    scene
        .ui
        .global::<ChoiceMenu>()
        .invoke_library_sort_picked(2);
    scene.settle();
    let mut sorted = kept.clone();
    sorted.sort_by_key(|t| std::cmp::Reverse(t.to_lowercase()));
    assert_eq!(titles(&data), sorted);

    // The second row played: the queue is the rows as they show, from it.
    scene.take_actions();
    data.invoke_play(1);
    let (tracks, start) = played(&scene);
    let queued: Vec<String> = tracks.iter().map(|t| t.display_title().into()).collect();
    assert_eq!((queued, start), (sorted.clone(), 1));

    // Songs: the filter is Liked's alone, the sort stays.
    scene.open("library-songs").expect("songs");
    scene.settle();
    assert_eq!(data.get_filter(), "");
    assert_eq!(data.get_order(), 2);
    // Back on Liked: every song, still Z to A.
    scene.open("library").expect("library");
    scene.settle();
    let mut every = all.clone();
    every.sort_by_key(|t| std::cmp::Reverse(t.to_lowercase()));
    assert_eq!(titles(&data), every);

    // Typed into the field: the rows follow each key. Escape empties it, as the top bar's
    // search field's first Escape does.
    label::click(&scene, "Filter songs by title");
    let w = scene.ui.window();
    for k in ["E", "Escape"] {
        let text: SharedString = if k == "Escape" {
            Key::Escape.into()
        } else {
            k.into()
        };
        if k == "Escape" {
            assert_eq!(titles(&data).len(), kept.len(), "typing didn't filter");
        }
        w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text });
        scene.settle();
    }
    assert_eq!(data.get_filter(), "");
    assert_eq!(titles(&data), every);
}
