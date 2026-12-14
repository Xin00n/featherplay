//! The system's Now Playing (Control Center's and the lock screen's media widget, the media
//! keys, AirPods' and the Touch Bar's controls) through souvlaki, which drives
//! `MPNowPlayingInfoCenter` and `MPRemoteCommandCenter`. The window isn't needed: Now Playing
//! is the app's, not a window's.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use souvlaki::{
    MediaControlEvent, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection,
};

pub use crate::common::media_controls::*;
use crate::window::Handle;

pub struct MediaControls {
    controls: souvlaki::MediaControls,
    /// What Now Playing shows, so Play and Pause only toggle when they'd change something.
    playing: Arc<AtomicBool>,
    /// The metadata last sent; the artwork is only re-set when the track changes.
    shown: Option<MediaState>,
}

impl MediaControls {
    /// Makes featherplay the Now Playing app. Call on the main thread. `on_event` is called
    /// on the main thread, from the remote command center.
    pub fn attach(
        _window: Handle,
        on_event: impl Fn(MediaEvent) + Send + 'static,
    ) -> Result<MediaControls, String> {
        let mut controls = souvlaki::MediaControls::new(PlatformConfig {
            display_name: "featherplay",
            dbus_name: "featherplay",
            hwnd: None,
        })
        .map_err(|e| format!("media controls: {e:?}"))?;
        let playing = Arc::new(AtomicBool::new(false));
        let state = playing.clone();
        controls
            .attach(move |ev: MediaControlEvent| {
                let is_playing = state.load(Ordering::Relaxed);
                let event = match ev {
                    MediaControlEvent::Toggle => Some(MediaEvent::PlayPause),
                    MediaControlEvent::Play => (!is_playing).then_some(MediaEvent::PlayPause),
                    MediaControlEvent::Pause | MediaControlEvent::Stop => {
                        is_playing.then_some(MediaEvent::PlayPause)
                    }
                    MediaControlEvent::Next => Some(MediaEvent::Next),
                    MediaControlEvent::Previous => Some(MediaEvent::Previous),
                    MediaControlEvent::Raise => Some(MediaEvent::Show),
                    MediaControlEvent::Quit => Some(MediaEvent::Quit),
                    // The widget's scrubber.
                    MediaControlEvent::SetPosition(MediaPosition(at)) => {
                        Some(MediaEvent::SeekTo(at))
                    }
                    MediaControlEvent::SeekBy(SeekDirection::Forward, by) => {
                        Some(MediaEvent::SeekForward(by))
                    }
                    MediaControlEvent::SeekBy(SeekDirection::Backward, by) => {
                        Some(MediaEvent::SeekBack(by))
                    }
                    _ => None,
                };
                if let Some(event) = event {
                    on_event(event);
                }
            })
            .map_err(|e| format!("media controls attach: {e:?}"))?;
        Ok(MediaControls {
            controls,
            playing,
            shown: None,
        })
    }

    /// Shows `np` in Now Playing.
    pub fn update(&mut self, np: MediaState) {
        let same_track = self.shown.as_ref().is_some_and(|s| {
            s.title == np.title
                && s.artist == np.artist
                && s.album == np.album
                && s.art_url == np.art_url
                && s.duration == np.duration
        });
        if !same_track {
            let res = self.controls.set_metadata(MediaMetadata {
                title: Some(&np.title),
                artist: Some(&np.artist),
                album: np.album.as_deref(),
                cover_url: np.art_url.as_deref(),
                duration: np.duration,
            });
            if let Err(e) = res {
                log::warn!("now playing: set_metadata: {e:?}");
            }
        }
        let same_playback = self
            .shown
            .as_ref()
            .is_some_and(|s| same_track && s.playing == np.playing && s.position == np.position);
        if !same_playback {
            let progress = Some(MediaPosition(np.position));
            let playback = if np.playing {
                MediaPlayback::Playing { progress }
            } else {
                MediaPlayback::Paused { progress }
            };
            if let Err(e) = self.controls.set_playback(playback) {
                log::warn!("now playing: set_playback: {e:?}");
            }
        }
        self.playing.store(np.playing, Ordering::Relaxed);
        self.shown = Some(np);
    }
}

impl Drop for MediaControls {
    fn drop(&mut self) {
        let _ = self.controls.detach();
    }
}
