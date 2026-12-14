//! Scrobbling for the controller: now playing and scrobbles to Last.fm and ListenBrainz.
//! Each service has its own offline queue (`{config}/scrobble-queue.json` for Last.fm,
//! `{config}/listenbrainz-queue.json`), so a track is scrobbled once to each, and a
//! service that is down doesn't hold up the other. Requests run on tokio; their outcome
//! comes back to the controller's loop as `Sent`, so the queues are only touched from there.
//!
//! The Last.fm API key and secret are the user's own when they entered them (Settings,
//! "API settings"), else the build's (`LASTFM_API_KEY`, `LASTFM_API_SECRET`). Keys, the
//! session key and the ListenBrainz token are never logged.
//!
//! A key Last.fm refuses (`LastFmError::is_key_refused`) gets no more calls: its fingerprint
//! goes to `{config}/lastfm-refused.json` (`Refused`), so a restart doesn't ask again, and
//! Last.fm's scrobbles queue offline meanwhile. Saving a key of the user's own
//! takes that key off the list.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use featherplay_core::model::{Track, TrackId};
use featherplay_core::scrobble::{Alternates, MetaOptions, eligible};
use featherplay_core::tr;
use featherplay_lastfm::{LastFm, LastFmError, OfflineQueue, PendingScrobble};
use featherplay_listenbrainz::{Listen, ListenBrainz};
use featherplay_store::{Paths, SecretKey, Settings, get_secret, write_atomic};
use serde::{Deserialize, Serialize};

/// Where the Last.fm API key in use comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeySource {
    /// Entered by the user in Settings; stored in Credential Manager.
    User,
    /// Compiled into this build.
    Build,
}

/// A Last.fm API key and secret. `Debug` never shows them.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LastfmKeys {
    pub key: String,
    pub secret: String,
    pub source: KeySource,
}

impl fmt::Debug for LastfmKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LastfmKeys({:?})", self.source)
    }
}

/// The compiled-in Last.fm API key and secret, if this build has them.
pub fn build_keys() -> Option<(&'static str, &'static str)> {
    // A match, not `zip`: in a build missing either key, that side is `None` at compile time,
    // and clippy's `option_zip_none` takes the zip for a mistake.
    match (
        option_env!("LASTFM_API_KEY"),
        option_env!("LASTFM_API_SECRET"),
    ) {
        (Some(key), Some(secret)) if !key.is_empty() && !secret.is_empty() => Some((key, secret)),
        _ => None,
    }
}

/// Which keys to use: the user's when both their key and secret are set (blank counts as
/// unset), else the build's, else none.
pub(crate) fn pick_keys(
    user_key: Option<String>,
    user_secret: Option<String>,
    build: Option<(&str, &str)>,
) -> Option<LastfmKeys> {
    let filled = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let (Some(key), Some(secret)) = (filled(user_key), filled(user_secret)) {
        return Some(LastfmKeys {
            key,
            secret,
            source: KeySource::User,
        });
    }
    build.map(|(key, secret)| LastfmKeys {
        key: key.to_string(),
        secret: secret.to_string(),
        source: KeySource::Build,
    })
}

/// Why Last.fm can't be connected with a refused key of `source`.
pub(crate) fn key_refused_text(source: KeySource) -> &'static str {
    match source {
        KeySource::Build => tr!(
            "Last.fm refused featherplay's key. Add your own API key under API settings, or use ListenBrainz below."
        ),
        KeySource::User => tr!(
            "Last.fm refused this API key. Check it under API settings, or use ListenBrainz below."
        ),
    }
}

/// A key's fingerprint: a keyed MD5 of it, cut to 64 bits. Enough to tell keys apart, and
/// not the key.
pub(crate) fn fingerprint(key: &str) -> String {
    let mut fp = featherplay_lastfm::api_sig(&[("featherplay-key", key.trim())], "refused");
    fp.truncate(16);
    fp
}

/// The Last.fm keys Last.fm refused, by fingerprint (`{config}/lastfm-refused.json`), and
/// whether the window has said the built-in key was (`told`, set when the window says it
/// showed the message: until then each start asks it again).
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Refused {
    keys: Vec<String>,
    told: bool,
    #[serde(skip)]
    path: PathBuf,
}

impl Refused {
    /// A missing or unreadable file is an empty list.
    pub fn load(paths: &Paths) -> Refused {
        let path = paths.config.join("lastfm-refused.json");
        let mut r: Refused = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        r.path = path;
        r
    }

    fn save(&self) {
        let written = serde_json::to_vec(self)
            .map_err(std::io::Error::other)
            .and_then(|json| write_atomic(&self.path, &json));
        if let Err(e) = written {
            log!("saving the refused Last.fm keys failed: {e}");
        }
    }

    pub fn has(&self, fingerprint: &str) -> bool {
        self.keys.iter().any(|k| k == fingerprint)
    }

    /// The fingerprints, for the sign-in's check off the loop.
    pub fn keys(&self) -> Vec<String> {
        self.keys.clone()
    }
}

/// Last.fm refused a key just now: whether it's the built-in one, and whether the window
/// is to say so (a connected built-in key whose refusal the window hasn't shown yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyRefusal {
    pub builtin: bool,
    pub tell: bool,
}

/// The keys in use now. Reads Credential Manager, so it blocks briefly.
pub(crate) fn lastfm_keys() -> Option<LastfmKeys> {
    pick_keys(
        get_secret(SecretKey::LastfmApiKey),
        get_secret(SecretKey::LastfmApiSecret),
        build_keys(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Service {
    Lastfm,
    ListenBrainz,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Service::Lastfm => "Last.fm",
            Service::ListenBrainz => "ListenBrainz",
        }
    }
}

#[derive(Clone)]
enum Client {
    Lastfm(Arc<LastFm>),
    ListenBrainz(Arc<ListenBrainz>),
}

/// What becomes of a batch that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// Queued for a retry.
    Retry,
    /// Dropped: no retry can succeed.
    Drop,
    /// Queued, and the key gets no more calls.
    KeyRefused,
}

/// On failure: what becomes of the batch, and the error text.
type Outcome = Result<(), (Fate, String)>;

impl Client {
    async fn now_playing(&self, s: &PendingScrobble) -> Outcome {
        match self {
            Client::Lastfm(c) => c.now_playing(s).await.map_err(lastfm_failure),
            Client::ListenBrainz(c) => c.playing_now(&listen(s)).await.map_err(lb_failure),
        }
    }

    async fn submit(&self, batch: &[PendingScrobble]) -> Outcome {
        match self {
            Client::Lastfm(c) => c.scrobble(batch).await.map_err(lastfm_failure),
            Client::ListenBrainz(c) => {
                let listens: Vec<Listen> = batch.iter().map(listen).collect();
                c.submit(&listens).await.map_err(lb_failure)
            }
        }
    }
}

fn lastfm_failure(e: LastFmError) -> (Fate, String) {
    let fate = if e.is_key_refused() {
        Fate::KeyRefused
    } else if retryable(&e) {
        Fate::Retry
    } else {
        Fate::Drop
    };
    (fate, e.to_string())
}

fn lb_failure(e: featherplay_listenbrainz::ListenBrainzError) -> (Fate, String) {
    let fate = if e.retryable() {
        Fate::Retry
    } else {
        Fate::Drop
    };
    (fate, e.to_string())
}

fn listen(s: &PendingScrobble) -> Listen {
    Listen {
        artist: s.artist.clone(),
        track: s.track.clone(),
        album: s.album.clone(),
        duration_s: s.duration_s,
        video_id: s.video_id.clone(),
        listened_at: s.timestamp,
    }
}

/// The outcome of one scrobble request.
pub(crate) struct Sent {
    service: Service,
    batch: Vec<PendingScrobble>,
    result: Outcome,
    /// From the offline queue (as opposed to a live scrobble).
    flush: bool,
}

/// Hands a `Sent` back to the controller's loop.
pub(crate) type Reply = Arc<dyn Fn(Sent) + Send + Sync>;

/// One service: its client and its offline queue.
struct Sender {
    service: Service,
    client: Client,
    queue: OfflineQueue,
    path: PathBuf,
    /// A batch from the queue is on its way; don't take another.
    flushing: bool,
    /// The service refused the key: scrobbles only queue, and nothing is sent.
    refused: bool,
    reply: Reply,
}

impl Sender {
    fn new(service: Service, client: Client, path: PathBuf, reply: Reply) -> Sender {
        let queue = OfflineQueue::load(&path);
        log!(
            "{} on, {} scrobbles queued offline",
            service.name(),
            queue.len()
        );
        Sender {
            service,
            client,
            queue,
            path,
            flushing: false,
            refused: false,
            reply,
        }
    }

    /// A failure is only logged, except a refused API key which stops further calls too:
    /// now playing isn't queued.
    fn now_playing(&self, s: PendingScrobble) {
        if self.refused {
            return;
        }
        let (client, reply, service, name) = (
            self.client.clone(),
            self.reply.clone(),
            self.service,
            self.service.name(),
        );
        crate::task::spawn_detached(async move {
            if let Err((fate, e)) = client.now_playing(&s).await {
                if fate == Fate::KeyRefused {
                    reply(Sent {
                        service,
                        batch: Vec::new(),
                        result: Err((fate, e)),
                        flush: false,
                    });
                } else {
                    log!("{name} now playing failed: {e}");
                }
            }
        });
    }

    /// Sends `s`, or queues it while the key is refused.
    fn scrobble(&mut self, s: PendingScrobble) {
        if self.refused {
            self.queue.push(s);
            self.save();
        } else {
            self.send(vec![s], false);
        }
    }

    fn flush(&mut self) {
        if self.flushing || self.refused {
            return;
        }
        let batch = self.queue.take_batch(unix(SystemTime::now()));
        if batch.is_empty() {
            return;
        }
        log!(
            "{}: sending {} queued scrobbles",
            self.service.name(),
            batch.len()
        );
        self.flushing = true;
        self.send(batch, true);
    }

    /// A failed batch goes (back) into the queue. `true` when this reply is the first to
    /// say the key is refused.
    fn sent(&mut self, sent: Sent) -> bool {
        let name = self.service.name();
        if sent.flush {
            self.flushing = false;
        }
        match sent.result {
            Ok(()) => {
                log!("{name}: {} scrobble(s) sent", sent.batch.len());
                if sent.flush {
                    // The batch left the queue only in memory until now.
                    self.save();
                    self.flush();
                }
            }
            Err((Fate::KeyRefused, e)) => {
                if sent.batch.is_empty() {
                    log!("{name} refused the API key ({e}); no more calls with it");
                } else {
                    log!(
                        "{name} refused the API key ({e}); {} queued, no more calls with it",
                        sent.batch.len()
                    );
                    for s in sent.batch {
                        self.queue.push(s);
                    }
                    self.save();
                }
                return !std::mem::replace(&mut self.refused, true);
            }
            Err((Fate::Drop, e)) => {
                // A permanent rejection would otherwise block the queue for 14 days.
                log!(
                    "{name} rejected {} scrobble(s) ({e}); dropped",
                    sent.batch.len()
                );
                if sent.flush {
                    self.save();
                    self.flush();
                }
            }
            Err((Fate::Retry, e)) => {
                log!(
                    "{name} scrobble failed ({e}); {} queued for later",
                    sent.batch.len()
                );
                for s in sent.batch {
                    self.queue.push(s);
                }
                self.save();
            }
        }
        false
    }

    fn send(&self, batch: Vec<PendingScrobble>, flush: bool) {
        let (client, reply, service) = (self.client.clone(), self.reply.clone(), self.service);
        crate::task::spawn_detached(async move {
            let result = client.submit(&batch).await;
            reply(Sent {
                service,
                batch,
                result,
                flush,
            });
        });
    }

    fn save(&self) {
        if let Err(e) = self.queue.save(&self.path) {
            log!("saving the {} queue failed: {e}", self.service.name());
        }
    }
}

/// Every scrobbling service that is on, and the rules they share.
#[derive(Default)]
pub(crate) struct Scrobblers {
    lastfm: Option<Sender>,
    listenbrainz: Option<Sender>,
    meta: Option<MetaOptions>,
    other_media: bool,
    /// The current track's alternates, kept from when it started for its scrobble.
    current: Option<(TrackId, Alternates)>,
    /// The Last.fm keys Last.fm refused.
    refused: Refused,
    /// The fingerprint and source of `lastfm`'s key.
    lastfm_key: Option<(String, KeySource)>,
}

impl Scrobblers {
    /// The services the settings and the stored secrets turn on; the reasons for any that
    /// stay off are logged. Reads Credential Manager.
    pub fn new(settings: &Settings, paths: &Paths, reply: Reply) -> Scrobblers {
        let mut s = Scrobblers {
            refused: Refused::load(paths),
            ..Scrobblers::default()
        };
        s.set_options(settings);
        if !settings.scrobbling {
            log!("scrobbling off in the settings");
            return s;
        }
        if let Some((sender, keys)) = lastfm_sender(settings, paths, reply.clone()) {
            let fp = fingerprint(&keys.key);
            s.lastfm = Some(sender);
            s.lastfm_key = Some((fp.clone(), keys.source));
            s.mark_sender(&fp);
        }
        s.listenbrainz = listenbrainz_sender(settings, paths, reply);
        s
    }

    /// Picks up the settings that need no new connection.
    pub fn set_options(&mut self, settings: &Settings) {
        self.meta = Some(MetaOptions {
            alternative_titles: settings.alternative_titles,
            alternative_artists: settings.alternative_artists,
        });
        self.other_media = settings.scrobble_other_media;
    }

    /// Keeps the current track's alternates from the scrobblers these replace.
    pub fn carry_over(&mut self, old: &mut Scrobblers) {
        self.current = old.current.take();
    }

    pub fn is_on(&self) -> bool {
        self.lastfm.is_some() || self.listenbrainz.is_some()
    }

    /// Whether either enabled service has scrobbles waiting in its offline queue to retry.
    pub fn has_pending(&self) -> bool {
        self.senders().any(|s| !s.refused && !s.queue.is_empty())
    }

    /// `track` started; `alt` is its stream's alternates (default if unknown).
    pub fn now_playing(&mut self, track: &Track, alt: Alternates) {
        let s = self.pending(track, &alt, 0);
        self.current = Some((track.id.clone(), alt));
        if !eligible(track.video_type, self.other_media) {
            return;
        }
        let Some(s) = s else { return };
        for sender in self.senders() {
            sender.now_playing(s.clone());
        }
    }

    /// Scrobbles `track`, which started at `started`, to every service; queued offline
    /// per service if it fails.
    pub fn scrobble(&mut self, track: &Track, started: SystemTime) {
        if !self.is_on() {
            return;
        }
        let alt = match &self.current {
            Some((id, alt)) if *id == track.id => alt.clone(),
            _ => Alternates::default(),
        };
        let Some(s) = self.pending(track, &alt, unix(started)) else {
            log!("not scrobbled: {} has no artist", track.id.0);
            return;
        };
        for sender in [&mut self.lastfm, &mut self.listenbrainz]
            .into_iter()
            .flatten()
        {
            sender.scrobble(s.clone());
        }
    }

    /// Sends the oldest queued scrobbles of each service (up to 50 each).
    pub fn flush(&mut self) {
        for sender in [&mut self.lastfm, &mut self.listenbrainz]
            .into_iter()
            .flatten()
        {
            sender.flush();
        }
    }

    /// A request's outcome; `Some` when it's the first to say Last.fm refused the key.
    pub fn sent(&mut self, sent: Sent) -> Option<KeyRefusal> {
        let sender = match sent.service {
            Service::Lastfm => self.lastfm.as_mut(),
            Service::ListenBrainz => self.listenbrainz.as_mut(),
        };
        if !sender.is_some_and(|s| s.sent(sent)) {
            return None;
        }
        let (fp, source) = self.lastfm_key.clone()?;
        Some(self.refuse(fp, source, true))
    }

    /// Last.fm refused the key with `fingerprint` (the sign-in's calls, or a scrobble's):
    /// it goes on the list, and Last.fm's sender stops if it uses it. `connected`: it was a
    /// connected key's (a scrobble's), not a sign-in's, which says it on the Settings card.
    pub fn refuse(
        &mut self,
        fingerprint: String,
        source: KeySource,
        connected: bool,
    ) -> KeyRefusal {
        if !self.refused.has(&fingerprint) {
            self.refused.keys.push(fingerprint.clone());
        }
        self.mark_sender(&fingerprint);
        let builtin = source == KeySource::Build;
        self.refused.save();
        KeyRefusal {
            builtin,
            tell: builtin && connected && !self.refused.told,
        }
    }

    /// Whether the window still has the built-in key's refusal to show: Last.fm's sender
    /// uses the built-in key, it's refused, and the window hasn't shown it.
    pub fn untold(&self) -> bool {
        !self.refused.told
            && self.lastfm.as_ref().is_some_and(|s| s.refused)
            && self
                .lastfm_key
                .as_ref()
                .is_some_and(|(_, source)| *source == KeySource::Build)
    }

    /// The window showed the built-in key's refusal: not again.
    pub fn told(&mut self) {
        if !std::mem::replace(&mut self.refused.told, true) {
            self.refused.save();
        }
    }

    /// The user saved `key` as their own: it's tried again, even if Last.fm refused it
    /// before (it may work again).
    pub fn forgive(&mut self, key: &str) {
        let fp = fingerprint(key);
        if self.refused.has(&fp) {
            self.refused.keys.retain(|k| *k != fp);
            self.refused.save();
        }
    }

    /// The scrobbles waiting in Last.fm's queue while its key is refused; `None` when
    /// Last.fm's sender is off or its key isn't refused.
    pub fn lastfm_waiting(&self) -> Option<usize> {
        self.lastfm
            .as_ref()
            .filter(|s| s.refused)
            .map(|s| s.queue.len())
    }

    /// Last.fm refused featherplay's built-in key (the Settings card says so).
    pub fn builtin_refused(&self) -> bool {
        build_keys().is_some_and(|(key, _)| self.refused.has(&fingerprint(key)))
    }

    pub fn refused(&self) -> &Refused {
        &self.refused
    }

    /// Stops Last.fm's sender if its key is `fingerprint` and refused.
    fn mark_sender(&mut self, fingerprint: &str) {
        let same = self
            .lastfm_key
            .as_ref()
            .is_some_and(|(fp, _)| fp == fingerprint);
        if let Some(sender) = self.lastfm.as_mut()
            && same
            && self.refused.has(fingerprint)
            && !std::mem::replace(&mut sender.refused, true)
        {
            log!(
                "Last.fm: the API key is refused; {} scrobbles kept queued, no calls",
                sender.queue.len()
            );
        }
    }

    fn pending(&self, track: &Track, alt: &Alternates, timestamp: i64) -> Option<PendingScrobble> {
        let meta = self.meta?;
        PendingScrobble::from_track(track, alt, meta, timestamp)
    }

    fn senders(&self) -> impl Iterator<Item = &Sender> {
        self.lastfm.iter().chain(self.listenbrainz.iter())
    }
}

fn lastfm_sender(settings: &Settings, paths: &Paths, reply: Reply) -> Option<(Sender, LastfmKeys)> {
    if !settings.lastfm_enabled {
        log!("Last.fm off: disabled in the settings");
        return None;
    }
    let Some(keys) = lastfm_keys() else {
        log!("Last.fm off: no API key (this build has none, and none was entered)");
        return None;
    };
    let Some(session) = get_secret(SecretKey::LastfmSession) else {
        log!("Last.fm off: not signed in");
        return None;
    };
    let client = match LastFm::new(&keys.key, &keys.secret, Some(session)) {
        Ok(c) => c,
        Err(e) => {
            log!("Last.fm off: {e}");
            return None;
        }
    };
    let sender = Sender::new(
        Service::Lastfm,
        Client::Lastfm(Arc::new(client)),
        paths.config.join("scrobble-queue.json"),
        reply,
    );
    Some((sender, keys))
}

fn listenbrainz_sender(settings: &Settings, paths: &Paths, reply: Reply) -> Option<Sender> {
    if !settings.listenbrainz_enabled {
        log!("ListenBrainz off: disabled in the settings");
        return None;
    }
    let Some(token) = get_secret(SecretKey::ListenbrainzToken).filter(|t| !t.trim().is_empty())
    else {
        log!("ListenBrainz off: no user token");
        return None;
    };
    let client = match ListenBrainz::new(&token) {
        Ok(c) => c,
        Err(e) => {
            log!("ListenBrainz off: {e}");
            return None;
        }
    };
    Some(Sender::new(
        Service::ListenBrainz,
        Client::ListenBrainz(Arc::new(client)),
        paths.config.join("listenbrainz-queue.json"),
        reply,
    ))
}

/// UTC Unix seconds.
fn unix(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Whether a failed scrobble is worth queueing: network trouble, Last.fm being down or
/// rate-limiting (11, 16, 29), or an invalid session (9) that signing in again fixes.
fn retryable(e: &LastFmError) -> bool {
    match e {
        LastFmError::Api { code, .. } => matches!(code, 9 | 11 | 16 | 29),
        LastFmError::Http(_) | LastFmError::BadResponse(_) | LastFmError::NotSignedIn => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A stand-in Last.fm that refuses every key as Last.fm does today (HTTP 403, error
    /// 10); the count is the requests it got.
    fn refusing_server() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/2.0/", listener.local_addr().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = h.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let _ = reader.read_exact(&mut vec![0; length]);
                counted.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"message":"Invalid API key - You must be granted a valid key by last.fm","error":10}"#;
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, calls)
    }

    /// Scrobblers as `Scrobblers::new` makes them, with only Last.fm on, connected with
    /// `key` from `source` to `url`; the replies come on `rx`.
    fn connected(
        paths: &Paths,
        key: &str,
        source: KeySource,
        url: &str,
    ) -> (Scrobblers, std::sync::mpsc::Receiver<Sent>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let reply: Reply = Arc::new(move |sent| {
            let _ = tx.send(sent);
        });
        let client = LastFm::with_api_url(key, "secret", Some("session".into()), url).unwrap();
        let mut s = Scrobblers {
            refused: Refused::load(paths),
            ..Scrobblers::default()
        };
        s.set_options(&Settings::default());
        s.lastfm = Some(Sender::new(
            Service::Lastfm,
            Client::Lastfm(Arc::new(client)),
            paths.config.join("scrobble-queue.json"),
            reply,
        ));
        let fp = fingerprint(key);
        s.lastfm_key = Some((fp.clone(), source));
        s.mark_sender(&fp);
        (s, rx)
    }

    fn track(n: u32) -> Track {
        use featherplay_core::model::{ArtistRef, LikeStatus, VideoType};
        Track {
            id: TrackId(format!("video{n}")),
            title: format!("Song {n}"),
            artists: vec![ArtistRef {
                id: None,
                name: "Artist".into(),
            }],
            album: None,
            duration: None,
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            counterpart: None,
            library: None,
        }
    }

    fn queued(paths: &Paths) -> usize {
        OfflineQueue::load(&paths.config.join("scrobble-queue.json")).len()
    }

    #[tokio::test]
    async fn a_refused_built_in_key_stops_its_calls_keeps_the_scrobbles_and_is_told_once() {
        let home = crate::test_home("lastfm-refused");
        let paths = Paths::from_home(&home);
        let (url, calls) = refusing_server();
        let (mut s, rx) = connected(&paths, "built-in", KeySource::Build, &url);

        s.scrobble(&track(1), SystemTime::now());
        let sent = tokio::task::spawn_blocking(move || {
            let sent = rx.recv().unwrap();
            (sent, rx)
        });
        let (sent, _rx) = sent.await.unwrap();
        let refusal = s.sent(sent);
        assert_eq!(
            refusal,
            Some(KeyRefusal {
                builtin: true,
                tell: true
            })
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 1, "the refused scrobble stays queued");

        // No more calls: a new scrobble queues, a flush sends nothing.
        s.scrobble(&track(2), SystemTime::now());
        s.flush();
        assert_eq!(queued(&paths), 2);
        assert!(s.untold());
        s.told();
        assert!(!s.untold());

        // After a restart the same key is known refused, and not asked again; the window
        // has shown it.
        let (mut again, _rx) = connected(&paths, "built-in", KeySource::Build, &url);
        again.flush();
        again.scrobble(&track(3), SystemTime::now());
        assert!(!again.untold());
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 3);
        let _ = std::fs::remove_dir_all(home);
    }

    #[tokio::test]
    async fn a_refused_key_on_now_playing_stops_further_calls() {
        let home = crate::test_home("lastfm-refused-np");
        let paths = Paths::from_home(&home);
        let (url, calls) = refusing_server();
        let (mut s, rx) = connected(&paths, "built-in-np", KeySource::Build, &url);

        s.now_playing(&track(1), Alternates::default());
        let (sent, _rx) = tokio::task::spawn_blocking(move || {
            let sent = rx.recv().unwrap();
            (sent, rx)
        })
        .await
        .unwrap();
        let refusal = s.sent(sent);
        assert_eq!(
            refusal,
            Some(KeyRefusal {
                builtin: true,
                tell: true
            })
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 0, "now playing is not queued");
        assert!(s.untold());

        // Subsequent calls stop immediately: now_playing is skipped and scrobble queues offline.
        s.now_playing(&track(2), Alternates::default());
        s.scrobble(&track(2), SystemTime::now());
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 1);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_new_user_key_is_tried_again_and_a_sign_in_refusal_is_not_told() {
        let home = crate::test_home("lastfm-forgive");
        let paths = Paths::from_home(&home);
        let mut s = Scrobblers {
            refused: Refused::load(&paths),
            ..Scrobblers::default()
        };
        // The sign-in's refusal: the Settings card says it, not the one-time message.
        let r = s.refuse(fingerprint("user-key"), KeySource::User, false);
        assert_eq!(
            r,
            KeyRefusal {
                builtin: false,
                tell: false
            }
        );
        let r = s.refuse(fingerprint("built-in"), KeySource::Build, false);
        assert!(r.builtin && !r.tell);
        assert!(Refused::load(&paths).has(&fingerprint("user-key")));

        // Saved again as the user's own: off the list; the
        // built-in key stays on it. The file has fingerprints only.
        s.forgive(" user-key ");
        let stored = Refused::load(&paths);
        assert!(!stored.has(&fingerprint("user-key")));
        assert!(stored.has(&fingerprint("built-in")));
        let file = std::fs::read_to_string(paths.config.join("lastfm-refused.json")).unwrap();
        assert!(
            !file.contains("user-key") && !file.contains("built-in"),
            "{file}"
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn only_temporary_failures_are_retried() {
        let api = |code| LastFmError::Api {
            code,
            message: String::new(),
        };
        assert!(retryable(&api(11)) && retryable(&api(29)) && retryable(&api(9)));
        assert!(!retryable(&api(6)) && !retryable(&LastFmError::MissingArtist));
    }

    #[test]
    fn user_keys_win_over_the_build_keys_only_as_a_pair() {
        let some = |s: &str| Some(s.to_string());
        let build = Some(("build-key", "build-secret"));

        let user = pick_keys(some("user-key"), some("user-secret"), build).unwrap();
        assert_eq!(user.source, KeySource::User);
        assert_eq!(
            (user.key.as_str(), user.secret.as_str()),
            ("user-key", "user-secret")
        );

        // Half a pair, or blanks, fall back to the build's keys.
        for (k, s) in [
            (some("user-key"), None),
            (None, some("user-secret")),
            (some("  "), some("user-secret")),
            (None, None),
        ] {
            let picked = pick_keys(k, s, build).unwrap();
            assert_eq!(picked.source, KeySource::Build);
            assert_eq!(picked.key, "build-key");
        }

        // A build without keys works with the user's, and has none otherwise.
        assert_eq!(
            pick_keys(some(" user-key "), some("user-secret"), None)
                .unwrap()
                .key,
            "user-key"
        );
        assert!(pick_keys(some("user-key"), None, None).is_none());
    }

    #[test]
    fn keys_debug_hides_the_values() {
        let k = pick_keys(Some("kkkk".into()), Some("ssss".into()), None).unwrap();
        let shown = format!("{k:?}");
        assert!(!shown.contains("kkkk") && !shown.contains("ssss"));
    }

    #[test]
    fn has_pending_tracks_retryable_queue_and_ignores_refused_key() {
        let home = crate::test_home("scrobbler-pending");
        let paths = Paths::from_home(&home);
        let (mut s, _rx) = connected(&paths, "k", KeySource::User, "http://127.0.0.1:9/2.0/");
        assert!(!s.has_pending(), "empty queue");

        let pending = PendingScrobble {
            artist: "Artist".into(),
            track: "Song".into(),
            album: None,
            timestamp: 1_800_000_000,
            duration_s: Some(200),
            video_id: Some("vid1".into()),
        };
        s.sent(Sent {
            service: Service::Lastfm,
            batch: vec![pending],
            result: Err((Fate::Retry, "network down".into())),
            flush: false,
        });
        assert!(s.has_pending(), "queued after retryable failure");

        // Refusing the active key stops retries, so the 5-min timer stays gated off.
        s.refuse(fingerprint("k"), KeySource::User, true);
        assert!(!s.has_pending(), "refused key does not schedule retries");
        let _ = std::fs::remove_dir_all(home);
    }
}
