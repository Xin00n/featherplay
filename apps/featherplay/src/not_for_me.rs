//! "Not for me": the thumbs-down beside the heart, in the bar, on Now playing and in the mini
//! player. It rates the song Dislike (one write, as the song menu's Dislike) and skips to the
//! next one, then a toast offers Undo: the rating goes back to what it was (no rating, or a
//! like) and the player returns to the song where it was (`Action::BackTo`). On a song that
//! shows it already (the thumbs-down filled) it's a toggle, as the heart is: the press only
//! takes the dislike off, and the song plays on.

use std::rc::Rc;
use std::time::Duration;

use featherplay_core::model::{LikeStatus, Track};
use featherplay_core::tr;
use slint::ComponentHandle;

use crate::app::Ctx;
use crate::controller::Action;
use crate::ui::{Frame, Player};
use crate::{bar, song_menu, toast};

/// What Undo puts back.
#[derive(Clone, Debug)]
pub struct Undo {
    track: Track,
    /// The rating before "Not for me".
    was: LikeStatus,
    /// Where the song was when "Not for me" skipped it.
    at: Duration,
}

impl Undo {
    /// The rating back (when "Not for me" changed it), then the song at `at`.
    pub fn actions(&self) -> Vec<Action> {
        let rate = (self.was != LikeStatus::Dislike)
            .then(|| Action::Rate(self.track.id.clone(), self.was));
        let back = Action::BackTo {
            track: self.track.clone(),
            at: self.at,
        };
        rate.into_iter().chain([back]).collect()
    }
}

/// What "Not for me" does to `track`, playing at `at`: rate it Dislike, then skip it. A song
/// already disliked is only skipped (the tray's item, which doesn't show the rating): rating
/// it again would be one more write to the account for nothing. The `Undo` keeps its rating
/// from before.
pub fn actions(track: &Track, at: Duration) -> (Vec<Action>, Undo) {
    let undo = Undo {
        track: track.clone(),
        was: track.like,
        at,
    };
    let rate = (track.like != LikeStatus::Dislike)
        .then(|| Action::Rate(track.id.clone(), LikeStatus::Dislike));
    (rate.into_iter().chain([Action::Next]).collect(), undo)
}

/// What a press of the thumbs-down button does.
#[derive(Debug)]
pub enum Press {
    /// Rate it Dislike and skip it (`actions`); the toast offers the `Undo`.
    Mark(Vec<Action>, Undo),
    /// The song shows the dislike: take it off (no rating), and stay on the song.
    Unmark(Action),
}

/// What the thumbs-down button does to `track`, its `like` as the button shows it, playing
/// at `at`.
pub fn press(track: &Track, at: Duration) -> Press {
    if track.like == LikeStatus::Dislike {
        Press::Unmark(Action::Rate(track.id.clone(), LikeStatus::Indifferent))
    } else {
        let (now, undo) = actions(track, at);
        Press::Mark(now, undo)
    }
}

/// The thumbs-down button (the bar, Now playing, the mini player): the current track is not
/// for me or, when the button shows it is already, no longer.
pub fn start(ctx: &Rc<Ctx>) {
    if ctx.needs_account(tr!("Sign in to rate songs")) {
        return;
    }
    let Some(state) = ctx.player() else { return };
    let Some(mut track) = state.current else {
        return;
    };
    // The rating as the button shows it: one just made is there at once, before its write
    // comes back to the controller's state.
    if let Some(ui) = ctx.window() {
        let p = ui.global::<Player>();
        if p.get_track_id().as_str() == track.id.0 {
            track.like = if p.get_disliked() {
                LikeStatus::Dislike
            } else if p.get_liked() {
                LikeStatus::Like
            } else {
                LikeStatus::Indifferent
            };
        }
    }
    match press(&track, bar::position().unwrap_or(state.position)) {
        Press::Mark(now, undo) => mark_with_undo(ctx, now, undo),
        Press::Unmark(rate) => send(ctx, vec![rate]),
    }
}

/// The mini player's thumbs-down: a toggle as the bar's; its first press goes the tray's way
/// (the main window may be hidden behind it, with nobody to see the toast).
pub fn from_mini(ctx: &Rc<Ctx>) {
    let shown = ctx.window().is_some_and(|ui| {
        let p = ui.global::<Player>();
        p.get_has_track() && p.get_disliked()
    });
    if shown {
        start(ctx);
    } else {
        from_tray(ctx);
    }
}

/// "Not for me" in the tray icon's menu: as the bar's first press while the window is on
/// screen, toast and Undo included; hidden in the tray or minimized, nobody would see the
/// toast, so the song is just rated and skipped. Never a toggle: the menu doesn't show the
/// rating, so it always sets the song aside.
pub fn from_tray(ctx: &Rc<Ctx>) {
    let on_screen = ctx
        .window()
        .is_some_and(|ui| !ui.global::<Frame>().get_hidden() && !ui.window().is_minimized());
    if on_screen {
        if ctx.needs_account(tr!("Sign in to rate songs")) {
            return;
        }
        let Some(state) = ctx.player() else { return };
        let Some(track) = state.current else { return };
        let (now, undo) = actions(&track, bar::position().unwrap_or(state.position));
        mark_with_undo(ctx, now, undo);
        return;
    }
    // Hidden, nobody would see the toast asking to sign in.
    if ctx.signed_out() {
        return;
    }
    let Some(state) = ctx.player() else { return };
    let Some(track) = state.current else { return };
    let (now, _) = actions(&track, bar::position().unwrap_or(state.position));
    send(ctx, now);
}

/// Sends the first press's actions, then the toast with Undo.
fn mark_with_undo(ctx: &Rc<Ctx>, now: Vec<Action>, undo: Undo) {
    send(ctx, now);
    toast::show_with(ctx, tr!("Marked as not for me"), tr!("Undo"), move |c| {
        send(c, undo.actions())
    });
}

/// Ratings go through the song menu's path, so every page's heart follows at once.
fn send(ctx: &Ctx, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Rate(id, status) => song_menu::rate(ctx, &id, status),
            other => ctx.send(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::{Duration, SystemTime};

    use featherplay_core::model::{LikeStatus, Track, TrackId, VideoType};
    use featherplay_core::player::{Input, PlaybackPrefs, Player, StreamInfo};

    use super::{Press, actions, press};
    use crate::controller::{Action, back_to_inputs, with_likes};

    fn track(id: &str) -> Track {
        Track {
            id: TrackId(id.into()),
            title: format!("Title {id}"),
            artists: Vec::new(),
            album: None,
            duration: Some(Duration::from_secs(200)),
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            counterpart: None,
            library: None,
        }
    }

    fn player_with(ids: &[&str]) -> Player {
        let mut player = Player::new(PlaybackPrefs {
            prefer_song_versions: true,
            skip_non_music_in_radio: true,
            scrobble_other_media: false,
            list_end: Default::default(),
            skip_disliked: true,
            crossfade: None,
            fade_on_skip: false,
            speed_percent: 100,
        });
        player.handle(Input::PlayTracks {
            tracks: ids.iter().map(|id| track(id)).collect(),
            start: 0,
            radio: false,
        });
        player
    }

    fn current(player: &Player) -> Option<&str> {
        player.queue().current().map(|t| t.id.0.as_str())
    }

    fn upcoming(player: &Player) -> Vec<&str> {
        player
            .queue()
            .upcoming()
            .iter()
            .map(|t| t.id.0.as_str())
            .collect()
    }

    /// What the controller does with the actions that move the player.
    fn run(player: &mut Player, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Next => {
                    player.handle(Input::Next);
                }
                Action::BackTo { track, at } => {
                    for input in back_to_inputs(player.queue(), &track, at) {
                        player.handle(input);
                    }
                }
                _ => {}
            }
        }
    }

    const AT: Duration = Duration::from_secs(83);

    /// A first press on a song not disliked: rate it Dislike, then skip it, whatever its rating.
    #[test]
    fn not_for_me_dislikes_the_song_then_skips_it() {
        for like in [LikeStatus::Indifferent, LikeStatus::Like] {
            let mut player = player_with(&["a", "b", "c"]);
            let mut song = track("a");
            song.like = like;
            let Press::Mark(now, _) = press(&song, AT) else {
                panic!("a first press on a song rated {like:?} took a dislike off");
            };
            assert!(
                matches!(
                    &now[..],
                    [Action::Rate(id, LikeStatus::Dislike), Action::Next] if id.0 == "a"
                ),
                "a song rated {like:?}: {now:?}"
            );
            run(&mut player, now);
            assert_eq!(
                current(&player),
                Some("b"),
                "a song rated {like:?} wasn't skipped"
            );
        }
    }

    /// The tray's item, which doesn't show the rating.
    #[test]
    fn a_song_already_disliked_is_only_skipped_and_undo_writes_no_rating() {
        let mut player = player_with(&["a", "b", "c"]);
        let mut disliked = track("a");
        disliked.like = LikeStatus::Dislike;
        let (now, undo) = actions(&disliked, AT);
        assert!(matches!(&now[..], [Action::Next]), "{now:?}");
        run(&mut player, now);
        assert_eq!(current(&player), Some("b"));

        let back = undo.actions();
        assert!(matches!(&back[..], [Action::BackTo { .. }]), "{back:?}");
        run(&mut player, back);
        assert_eq!(current(&player), Some("a"));
    }

    #[test]
    fn undo_puts_the_like_back_and_returns_to_the_song_where_it_was() {
        let mut player = player_with(&["a", "b", "c"]);
        player.handle(Input::SeekTo(AT));
        let mut liked = track("a");
        liked.like = LikeStatus::Like;
        let (now, undo) = actions(&liked, AT);
        run(&mut player, now);

        let back = undo.actions();
        assert!(
            matches!(&back[0], Action::Rate(id, LikeStatus::Like) if id.0 == "a"),
            "{back:?}"
        );
        run(&mut player, back);
        assert_eq!(current(&player), Some("a"));
        assert_eq!(player.position(), AT);
        assert_eq!(upcoming(&player), ["b", "c"]);
    }

    #[test]
    fn undo_after_moving_on_plays_the_song_again_where_it_was() {
        let mut player = player_with(&["a", "b", "c"]);
        let (now, undo) = actions(&track("a"), AT);
        run(&mut player, now);
        // The user skipped once more before pressing Undo.
        player.handle(Input::Next);

        let back = undo.actions();
        assert!(
            matches!(&back[0], Action::Rate(id, LikeStatus::Indifferent) if id.0 == "a"),
            "{back:?}"
        );
        run(&mut player, back);
        assert_eq!(current(&player), Some("a"));
        assert_eq!(player.position(), AT);
    }

    /// As `run`, with the rating's write going through: the queue and the session's ratings
    /// take it, as the controller does on `Msg::Rated`.
    fn run_rated(
        player: &mut Player,
        likes: &mut HashMap<TrackId, LikeStatus>,
        actions: Vec<Action>,
    ) {
        for action in actions {
            match action {
                Action::Rate(id, status) => {
                    player.handle(Input::SetLike(id.clone(), status));
                    likes.insert(id, status);
                }
                Action::Next => {
                    player.handle(Input::Next);
                }
                _ => {}
            }
        }
    }

    /// The current track `id` loads, starts and plays to its end.
    fn play_to_the_end(player: &mut Player, id: &str) {
        player.handle(Input::Resolved {
            id: TrackId(id.into()),
            result: Ok(StreamInfo {
                expires_at: SystemTime::now() + Duration::from_secs(6 * 3600),
                duration: Some(Duration::from_secs(200)),
            }),
        });
        player.handle(Input::AudioStarted);
        player.handle(Input::AudioEnded);
    }

    /// A list's page plays its tracks as they were fetched, before any rating made since.
    fn play_page(player: &mut Player, likes: &HashMap<TrackId, LikeStatus>, ids: &[&str]) {
        let play = Input::PlayTracks {
            tracks: ids.iter().map(|id| track(id)).collect(),
            start: 0,
            radio: false,
        };
        player.handle(with_likes(play, likes));
    }

    #[test]
    fn a_song_set_aside_stays_passed_over_when_its_list_is_played_again() {
        // "Not for me" on the second song, then the first one picked again on the playlist's page.
        let mut player = player_with(&["a", "b", "c"]);
        let mut likes = HashMap::new();
        player.handle(Input::Next);
        let (now, _) = actions(&track("b"), AT);
        run_rated(&mut player, &mut likes, now);
        play_page(&mut player, &likes, &["a", "b", "c"]);

        play_to_the_end(&mut player, "a");
        assert_eq!(current(&player), Some("c"));
    }

    #[test]
    fn a_song_set_aside_still_plays_when_picked_on_its_page() {
        let mut player = player_with(&["a", "b", "c"]);
        let mut likes = HashMap::new();
        let (now, _) = actions(&track("a"), AT);
        run_rated(&mut player, &mut likes, now);
        play_page(&mut player, &likes, &["a", "b", "c"]);

        assert_eq!(current(&player), Some("a"));
        assert_eq!(
            player.queue().current().map(|t| t.like),
            Some(LikeStatus::Dislike)
        );
    }

    #[test]
    fn a_press_on_a_song_shown_disliked_only_takes_the_dislike_off() {
        let mut player = player_with(&["a", "b", "c"]);
        player.handle(Input::SeekTo(AT));
        let mut disliked = track("a");
        disliked.like = LikeStatus::Dislike;
        let Press::Unmark(action) = press(&disliked, AT) else {
            panic!("a press on a song shown disliked marked it again");
        };
        assert!(
            matches!(&action, Action::Rate(id, LikeStatus::Indifferent) if id.0 == "a"),
            "{action:?}"
        );
        let mut likes = HashMap::new();
        run_rated(&mut player, &mut likes, vec![action]);
        // No skip, and nothing moves back: the song plays on where it was.
        assert_eq!(current(&player), Some("a"));
        assert_eq!(player.position(), AT);
        assert_eq!(upcoming(&player), ["b", "c"]);
        assert_eq!(
            player.queue().current().map(|t| t.like),
            Some(LikeStatus::Indifferent)
        );
    }
}
