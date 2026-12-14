use std::time::Duration;

use featherplay_core::model::{RepeatMode, Track};
use featherplay_core::queue::{BackAction, Queue};

use crate::support::{track, tracks};

fn ids(tracks: &[Track]) -> Vec<&str> {
    tracks.iter().map(|t| t.id.0.as_str()).collect()
}

fn current_id(queue: &Queue) -> Option<&str> {
    queue.current().map(|t| t.id.0.as_str())
}

/// `advance` from near the end of a list, by repeat mode.
#[test]
fn advance_follows_the_repeat_mode() {
    // (mode, the current track's index, what each advance gives, then current, upcoming)
    type Case = (
        RepeatMode,
        usize,
        &'static [Option<&'static str>],
        &'static str,
        &'static [&'static str],
    );
    let cases: [Case; 3] = [
        // Off at the end: nothing, and the last track stays current, so a later
        // continuation can still follow it.
        (RepeatMode::Off, 1, &[Some("c"), None], "c", &[]),
        (RepeatMode::All, 2, &[Some("a")], "a", &["b", "c"]),
        (RepeatMode::One, 1, &[Some("b"), Some("b")], "b", &["c"]),
    ];
    for (mode, start, advances, current, upcoming) in cases {
        let mut q = Queue::new();
        q.replace(tracks(&["a", "b", "c"]), start, false);
        q.set_repeat(mode);
        for want in advances {
            assert_eq!(q.advance().map(|t| t.id.0.as_str()), *want, "{mode:?}");
        }
        assert_eq!(current_id(&q), Some(current), "{mode:?}");
        assert_eq!(ids(q.upcoming()), upcoming, "{mode:?}");
    }
}

/// The tracks that will play next, in the order `advance_past` would reach them.
#[test]
fn peek_ahead_follows_the_play_order() {
    let ahead = |q: &Queue, n| -> Vec<String> {
        q.peek_ahead_past(n, |t| t.id.0 == "c")
            .iter()
            .map(|t| t.id.0.clone())
            .collect()
    };
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d", "e"]), 2, false);
    assert_eq!(ahead(&q, 3), ["d", "e"], "the end of the list");
    q.set_repeat(RepeatMode::All);
    assert_eq!(ahead(&q, 3), ["d", "e", "a"], "round to the start, past c");
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    assert_eq!(ahead(&q, 5), ["b", "a"], "one lap at most");
    q.set_repeat(RepeatMode::One);
    assert_eq!(ahead(&q, 3), ["a"], "the current track again");
}

#[test]
fn back_after_3s_restarts() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 1, false);
    assert_eq!(q.back(Duration::from_millis(3001)), BackAction::Restart);
    assert_eq!(current_id(&q), Some("b"));
    assert_eq!(q.back(Duration::from_secs(2)), BackAction::Previous);
    assert_eq!(current_id(&q), Some("a"));
}

#[test]
fn shuffle_keeps_current_and_is_permutation() {
    let original = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    let mut q = Queue::new();
    q.replace(tracks(&original), 2, false);

    q.set_shuffle(true, 42);
    assert_eq!(current_id(&q), Some("c"));
    let shuffled = ids(q.upcoming());
    assert_ne!(
        shuffled,
        &original[3..],
        "seed 42 should reorder the upcoming tracks"
    );
    let mut sorted = shuffled.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, &original[3..]);

    q.set_shuffle(false, 0);
    assert_eq!(current_id(&q), Some("c"));
    assert_eq!(ids(q.upcoming()), &original[3..]);
}

#[test]
fn move_and_remove_adjust_upcoming() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d", "e"]), 0, false);
    assert_eq!(ids(q.upcoming()), ["b", "c", "d", "e"]);

    q.move_item(0, 2);
    assert_eq!(ids(q.upcoming()), ["c", "d", "b", "e"]);
    q.move_item(3, 0);
    assert_eq!(ids(q.upcoming()), ["e", "c", "d", "b"]);

    q.remove(1);
    assert_eq!(ids(q.upcoming()), ["e", "d", "b"]);
    // Out-of-range indices are ignored.
    q.remove(9);
    q.move_item(0, 9);
    assert_eq!(ids(q.upcoming()), ["e", "d", "b"]);
    assert_eq!(current_id(&q), Some("a"));
}

#[test]
fn needs_continuation_only_for_radio() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    assert!(!q.needs_continuation());

    q.replace(tracks(&["a", "b", "c", "d", "e", "f", "g"]), 0, true);
    assert!(!q.needs_continuation());
    q.advance();
    assert!(q.needs_continuation());
}

#[test]
fn append_continuation_skips_duplicates() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 1, true);
    q.append_continuation(tracks(&["a", "c", "d", "e", "d"]));
    assert_eq!(ids(q.upcoming()), ["c", "d", "e"]);
}

/// A long playlist's later pages, arriving after a play from it started: they follow the
/// list's own upcoming tracks, before what autoplay added once the list ran short.
#[test]
fn a_list_extended_after_it_started_goes_on_before_autoplay() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 1, false);
    q.append_continuation(tracks(&["x", "y"]));
    q.extend_list(tracks(&["c", "d"]), None);
    assert_eq!(ids(q.upcoming()), ["c", "d", "x", "y"]);
    assert_eq!(q.autoplay_start(), Some(2));
}

/// Songs added to the queue while a long playlist's later pages still arrive go after the
/// whole list, as they would had it all been read: the pages go in before them. Play next
/// stays right after the current song, and autoplay after all of it.
#[test]
fn a_list_extended_after_songs_were_added_goes_on_before_them() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 0, false);
    q.enqueue(tracks(&["x"]));
    q.play_next(track("n"));
    q.append_continuation(tracks(&["auto"]));
    q.extend_list(tracks(&["c", "d"]), None);
    assert_eq!(ids(q.upcoming()), ["n", "b", "c", "d", "x", "auto"]);
}

/// The same with shuffle on: the pages are mixed in among the list's own songs, never
/// after a song added to the queue; turned off, the queued order has them before it too.
#[test]
fn a_shuffled_list_extended_after_songs_were_added_keeps_them_last() {
    let mut q = Queue::new();
    q.set_shuffle(true, 7);
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    q.enqueue(tracks(&["x"]));
    q.extend_list(tracks(&["d", "e"]), None);
    assert_eq!(ids(q.upcoming()).last(), Some(&"x"));
    q.set_shuffle(false, 0);
    assert_eq!(ids(q.upcoming()).last(), Some(&"x"));
}

/// Up next cleared while a long playlist's later pages still arrive: they don't fill it
/// again. A new play from a list takes them once more.
#[test]
fn a_list_cleared_after_it_started_takes_no_more_of_its_tracks() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    q.clear_upcoming();
    q.extend_list(tracks(&["d", "e"]), None);
    assert!(q.upcoming().is_empty(), "{:?}", ids(q.upcoming()));

    q.replace(tracks(&["a", "b"]), 0, false);
    q.extend_list(tracks(&["c"]), None);
    assert_eq!(ids(q.upcoming()), ["b", "c"]);
}

/// After Shuffle, the songs still to come are mixed in among the upcoming ones, never
/// before the current track nor after autoplay's.
#[test]
fn a_shuffled_list_extended_after_it_started_mixes_the_new_tracks_in() {
    let names = |prefix: &str| (0..20).map(|i| format!("{prefix}{i}")).collect::<Vec<_>>();
    let (first, more) = (names("a"), names("b"));
    let first: Vec<&str> = first.iter().map(String::as_str).collect();
    let more: Vec<&str> = more.iter().map(String::as_str).collect();
    let mut q = Queue::new();
    q.replace(tracks(&first), 0, false);
    q.append_continuation(tracks(&["x"]));
    q.extend_list(tracks(&more), Some(7));

    assert_eq!(current_id(&q), Some("a0"));
    let upcoming = ids(q.upcoming());
    assert_eq!(upcoming.last(), Some(&"x"), "autoplay stays last");
    let list = &upcoming[..upcoming.len() - 1];
    let mut got = list.to_vec();
    got.sort_unstable();
    let mut want: Vec<&str> = first[1..].iter().chain(&more).copied().collect();
    want.sort_unstable();
    assert_eq!(got, want);
    let old = |id: &&str| id.starts_with('a');
    assert!(
        !list[..19].iter().all(old),
        "the new tracks all went after the old ones: {list:?}"
    );
}

#[test]
fn autoplay_starts_at_the_first_continued_track() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, true);
    assert!(q.is_radio());
    assert_eq!(q.autoplay_start(), None);

    q.append_continuation(tracks(&["d", "e"]));
    assert_eq!(ids(q.upcoming()), ["b", "c", "d", "e"]);
    assert_eq!(q.autoplay_start(), Some(2));

    // Play next goes before the radio; the divider moves down with it.
    q.play_next(track("x"));
    assert_eq!(q.autoplay_start(), Some(3));
    q.advance();
    q.advance();
    q.advance();
    assert_eq!(ids(q.upcoming()), ["d", "e"]);
    assert_eq!(q.autoplay_start(), Some(0));

    // A new queue has no continuation yet.
    q.replace(tracks(&["a", "b"]), 0, false);
    assert!(!q.is_radio());
    assert_eq!(q.autoplay_start(), None);
}

#[test]
fn moving_an_autoplay_track_above_the_divider_promotes_it() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, true);
    q.append_continuation(tracks(&["d", "e"]));
    assert_eq!(ids(q.upcoming()), ["b", "c", "d", "e"]);
    assert_eq!(q.autoplay_start(), Some(2));

    // Moving an autoplay track above the user's queue keeps the divider above the rest.
    q.move_item(2, 0);
    assert_eq!(ids(q.upcoming()), ["d", "b", "c", "e"]);
    assert_eq!(q.autoplay_start(), Some(3));

    // Moving within autoplay when everything upcoming is autoplay keeps the divider at 0.
    q.replace(tracks(&["a"]), 0, true);
    q.append_continuation(tracks(&["d", "e"]));
    assert_eq!(q.autoplay_start(), Some(0));
    q.move_item(1, 0);
    assert_eq!(ids(q.upcoming()), ["e", "d"]);
    assert_eq!(q.autoplay_start(), Some(0));
}

/// Play next on an Up next row moves it to the top, without a copy, and makes it the user's
/// pick: Add to queue goes after it, even when every song to come was autoplay's.
#[test]
fn play_next_on_an_autoplay_row_moves_it_out_of_autoplay() {
    let mut q = Queue::new();
    q.replace(tracks(&["a"]), 0, true);
    q.append_continuation(tracks(&["d", "e", "f"]));
    assert_eq!(q.autoplay_start(), Some(0));

    q.play_next_upcoming(2);
    assert_eq!(ids(q.upcoming()), ["f", "d", "e"]);
    assert_eq!(q.autoplay_start(), Some(1));
    q.enqueue(tracks(&["x"]));
    assert_eq!(ids(q.upcoming()), ["f", "x", "d", "e"]);

    // Already on top, it still stops being autoplay's, and the session saves that.
    let revision = q.revision();
    q.play_next_upcoming(2);
    q.play_next_upcoming(0);
    assert_eq!(ids(q.upcoming()), ["d", "f", "x", "e"]);
    assert_eq!(q.autoplay_start(), Some(3));
    assert_ne!(q.revision(), revision);
    q.play_next_upcoming(9);
    assert_eq!(ids(q.upcoming()), ["d", "f", "x", "e"]);
}

/// With shuffle on, Add to queue goes before autoplay's songs in queued order too, after the
/// songs queued before it, even with an autoplay song already played: turned off, the order
/// is still Play next's, then Add to queue's, then autoplay's.
#[test]
fn shuffled_queue_keeps_its_queued_order_around_autoplay() {
    let mut q = Queue::new();
    q.set_shuffle(true, 7);
    q.replace(tracks(&["a"]), 0, true);
    q.append_continuation(tracks(&["d", "e", "f"]));
    q.advance();
    assert_eq!(current_id(&q), Some("d"));
    q.play_next(track("p"));
    q.enqueue(tracks(&["x", "y"]));
    assert_eq!(ids(q.upcoming()), ["p", "x", "y", "e", "f"]);
    assert_eq!(q.autoplay_start(), Some(3));

    q.set_shuffle(false, 0);
    assert_eq!(ids(q.upcoming()), ["p", "x", "y", "e", "f"]);
    assert_eq!(q.autoplay_start(), Some(3));
}

/// The autoplay marks saved with a session come back on the same entries; marks past the
/// queue's end (a hand-edited file) are dropped.
#[test]
fn autoplay_marks_come_back_by_position() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b"]), 0, true);
    q.append_continuation(tracks(&["c", "d"]));
    q.advance();
    q.advance();
    let marks = q.continuation_indices();
    assert_eq!(marks, [2, 3]);

    let mut back = Queue::new();
    back.replace(q.all().0.to_vec(), 1, true);
    back.restore_continuation_indices(&[2, 3, 7, usize::MAX]);
    assert_eq!(back.autoplay_start(), Some(0));
    assert_eq!(back.continuation_indices(), [2, 3]);
}

/// The entries to come swap to their other version whole, and back, as
/// `Track::into_video_version` and `into_song_version` make them; a video that learns its
/// song version becomes the song.
#[test]
fn entries_swap_versions_whole() {
    use featherplay_core::model::VideoType;
    let video = |s: &str| Track {
        video_type: VideoType::MusicVideo,
        thumbnail: Some(format!("{s}.jpg")),
        ..track(s)
    };
    let song = |s: &str| Track {
        title: format!("Song {s}"),
        ..track(s)
    };
    let with_song = Track {
        counterpart: Some(Box::new(song("s"))),
        library: None,
        ..video("v")
    };
    let as_song = with_song.clone().into_song_version();
    let mut q = Queue::new();
    q.replace(vec![track("a"), as_song.clone(), video("w")], 0, false);

    assert!(q.set_versions(false));
    assert_eq!(q.upcoming()[0], as_song.clone().into_video_version());
    assert_eq!(q.upcoming()[0], with_song);
    assert!(q.set_versions(true));
    assert_eq!(q.upcoming()[0], as_song);
    assert!(!q.set_versions(true), "nothing left to swap");

    assert!(q.set_song_version(&featherplay_core::model::TrackId("w".into()), &song("t")));
    let w = Track {
        counterpart: Some(Box::new(song("t"))),
        library: None,
        ..video("w")
    };
    assert_eq!(q.upcoming()[1], w.into_song_version());
}

/// The revision moves with every change to the entries and stays while only the current
/// track or the modes change, so the session's queue is written again only when it changed.
#[test]
fn the_revision_moves_with_the_entries_only() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c"]), 0, false);
    let mut other = Queue::new();
    other.replace(tracks(&["a", "b", "c"]), 0, false);
    assert_ne!(q.revision(), other.revision(), "two queues never share one");

    let replaced = q.revision();
    q.advance();
    q.back(Duration::ZERO);
    q.set_repeat(RepeatMode::All);
    assert_eq!(q.revision(), replaced, "moving through the queue, a mode");
    q.set_duration(|t| t.id.0 == "b", Duration::from_secs(1));
    let timed = q.revision();
    assert_ne!(timed, replaced, "a duration learnt");
    q.set_duration(|t| t.id.0 == "b", Duration::from_secs(1));
    q.set_like(&track("a").id, track("a").like);
    assert_eq!(q.revision(), timed, "nothing changed");

    q.enqueue(tracks(&["d"]));
    assert_ne!(q.revision(), timed);
}

/// The window's copy of up next shares the queue's entries (`shared`): moving through the
/// queue keeps them shared, a change copies them first and leaves the shared copy as it was,
/// and nothing that changes nothing copies them.
#[test]
fn shared_entries_are_copied_only_when_they_change() {
    let mut q = Queue::new();
    q.replace(tracks(&["a", "b", "c", "d"]), 0, false);
    let (shown, from) = q.shared();
    assert_eq!((ids(&shown[from..]), from), (vec!["b", "c", "d"], 1));
    q.advance();
    q.set_like(&track("a").id, track("a").like);
    q.set_versions(true);
    let (still, from) = q.shared();
    assert!(std::sync::Arc::ptr_eq(&shown, &still), "nothing changed");
    assert_eq!(from, 2);

    q.remove(0);
    assert_eq!(ids(q.upcoming()), ["d"]);
    assert_eq!(
        ids(&shown),
        ["a", "b", "c", "d"],
        "the shared copy as it was"
    );
    q.clear_upcoming();
    assert!(q.upcoming().is_empty());
    assert_eq!(shown.len(), 4);
}
