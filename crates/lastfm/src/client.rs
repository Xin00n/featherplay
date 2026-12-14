//! The Last.fm web API: desktop auth flow, now playing and scrobbles.

use std::fmt;
use std::time::Duration;

use featherplay_core::model::Track;
use featherplay_core::scrobble::{Alternates, MetaOptions, scrobble_fields};
use serde_json::Value;

use crate::offline::PendingScrobble;
use crate::sign::api_sig;

const API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
const AUTH_URL: &str = "https://www.last.fm/api/auth/";
const USER_AGENT: &str = concat!("featherplay/", env!("CARGO_PKG_VERSION"));

/// The most scrobbles Last.fm accepts in one `track.scrobble` request.
pub const MAX_BATCH: usize = 50;

#[derive(Debug)]
pub enum LastFmError {
    /// The request didn't complete (network, TLS, timeout, body read), or the HTTP client
    /// couldn't be built.
    Http(reqwest::Error),
    /// Last.fm answered with an error code (see the API docs' error list).
    Api { code: i64, message: String },
    /// An HTTP error status without a Last.fm error code (an HTML error page, say).
    Status(u16),
    /// The response wasn't the JSON shape expected.
    BadResponse(String),
    /// The method needs a session key and there is none.
    NotSignedIn,
    /// The track has no artist, which Last.fm requires.
    MissingArtist,
    /// More than 50 scrobbles were passed to `scrobble`.
    BatchTooLarge(usize),
}

impl fmt::Display for LastFmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(e) => write!(f, "Last.fm request failed: {e}"),
            Self::Api { code, message } => write!(f, "Last.fm error {code}: {message}"),
            Self::Status(status) => write!(f, "Last.fm answered HTTP {status}"),
            Self::BadResponse(why) => write!(f, "unexpected Last.fm response: {why}"),
            Self::NotSignedIn => f.write_str("not signed in to Last.fm"),
            Self::MissingArtist => f.write_str("track has no artist"),
            Self::BatchTooLarge(n) => write!(f, "{n} scrobbles in one batch (max {MAX_BATCH})"),
        }
    }
}

impl LastFmError {
    /// Last.fm refuses the API key itself, so no call with it can succeed: an invalid (10)
    /// or suspended (26) key, an error that names the key or a paid plan, or HTTP 401, 402
    /// or 403 without an error code. An invalid session key (9) isn't the API key: signing
    /// in again fixes it. Today an unknown key gets HTTP 403 with
    /// `{"error":10,"message":"Invalid API key - You must be granted a valid key by last.fm"}`.
    pub fn is_key_refused(&self) -> bool {
        match self {
            Self::Api { code: 10 | 26, .. } => true,
            Self::Api { code: 9, .. } => false,
            Self::Api { message, .. } => names_key_or_plan(message),
            Self::Status(status) => matches!(status, 401..=403),
            _ => false,
        }
    }
}

/// The message names the API key (not the session key) or a subscription, payment, paid tier,
/// Premium or Pro.
fn names_key_or_plan(message: &str) -> bool {
    let lower = message.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, w)| match *w {
        "pro" | "premium" | "paid" | "payment" | "apikey" => true,
        "key" => i == 0 || words[i - 1] != "session",
        w => w.starts_with("subscri"),
    })
}

impl std::error::Error for LastFmError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Http(e) => Some(e),
            _ => None,
        }
    }
}

impl From<reqwest::Error> for LastFmError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(e)
    }
}

impl PendingScrobble {
    /// A scrobble of `track` that started at `timestamp` (UTC Unix time), with the fields
    /// `scrobble_fields` picks. `None` if the track has no artist.
    pub fn from_track(
        track: &Track,
        alt: &Alternates,
        o: MetaOptions,
        timestamp: i64,
    ) -> Option<Self> {
        let f = scrobble_fields(track, alt, o)?;
        Some(Self {
            artist: f.artist,
            track: f.track,
            album: f.album,
            timestamp,
            duration_s: f.duration_s,
            video_id: Some(track.id.0.clone()),
        })
    }
}

type Params = Vec<(String, String)>;

fn param(name: impl Into<String>, value: impl Into<String>) -> (String, String) {
    (name.into(), value.into())
}

/// A Last.fm API client. `session` is the key from `get_session`, if signed in.
pub struct LastFm {
    api_url: String,
    api_key: String,
    secret: String,
    session: Option<String>,
    timeout: Duration,
}

impl LastFm {
    /// Fails only if the HTTP client can't be built (no TLS backend).
    pub fn new(
        api_key: &str,
        secret: &str,
        session: Option<String>,
    ) -> Result<LastFm, LastFmError> {
        LastFm::with_api_url(api_key, secret, session, API_URL)
    }

    /// A client that sends its calls to `api_url` instead of Last.fm's (a test server).
    pub fn with_api_url(
        api_key: &str,
        secret: &str,
        session: Option<String>,
        api_url: &str,
    ) -> Result<LastFm, LastFmError> {
        Ok(LastFm {
            api_url: api_url.to_string(),
            api_key: api_key.to_string(),
            secret: secret.to_string(),
            session,
            timeout: TIMEOUT,
        })
    }

    /// Step 1 of the desktop auth flow: a request token for `auth_url`.
    pub async fn get_token(&self) -> Result<String, LastFmError> {
        let reply = self.call("auth.getToken", Params::new(), None).await?;
        string_at(&reply, &["token"])
    }

    /// Step 2: the page the user opens in the browser to approve `token`.
    pub fn auth_url(&self, token: &str) -> String {
        reqwest::Url::parse_with_params(AUTH_URL, [("api_key", &*self.api_key), ("token", token)])
            .map(String::from)
            .unwrap_or_else(|_| format!("{AUTH_URL}?api_key={}&token={token}", self.api_key))
    }

    /// Step 3, after the user approved: the session key to store.
    pub async fn get_session(&self, token: &str) -> Result<String, LastFmError> {
        let reply = self
            .call("auth.getSession", vec![param("token", token)], None)
            .await?;
        string_at(&reply, &["session", "key"])
    }

    /// `track.updateNowPlaying`, sent when a track starts playing. `s.timestamp` is unused.
    pub async fn now_playing(&self, s: &PendingScrobble) -> Result<(), LastFmError> {
        let sk = self.session_key()?;
        let mut params = vec![param("artist", &*s.artist), param("track", &*s.track)];
        if let Some(album) = &s.album {
            params.push(param("album", &**album));
        }
        if let Some(d) = s.duration_s {
            params.push(param("duration", d.to_string()));
        }
        self.call("track.updateNowPlaying", params, Some(sk))
            .await?;
        Ok(())
    }

    /// `track.scrobble` for up to 50 scrobbles. An empty batch sends nothing.
    pub async fn scrobble(&self, batch: &[PendingScrobble]) -> Result<(), LastFmError> {
        if batch.len() > MAX_BATCH {
            return Err(LastFmError::BatchTooLarge(batch.len()));
        }
        if batch.is_empty() {
            return Ok(());
        }
        let sk = self.session_key()?;
        let mut params = Params::new();
        for (i, s) in batch.iter().enumerate() {
            params.push(param(format!("artist[{i}]"), &*s.artist));
            params.push(param(format!("track[{i}]"), &*s.track));
            params.push(param(format!("timestamp[{i}]"), s.timestamp.to_string()));
            if let Some(album) = &s.album {
                params.push(param(format!("album[{i}]"), &**album));
            }
            if let Some(d) = s.duration_s {
                params.push(param(format!("duration[{i}]"), d.to_string()));
            }
        }
        self.call("track.scrobble", params, Some(sk)).await?;
        Ok(())
    }

    fn session_key(&self) -> Result<&str, LastFmError> {
        self.session.as_deref().ok_or(LastFmError::NotSignedIn)
    }

    /// A signed POST of `method` with `params`, returning the JSON reply.
    async fn call(
        &self,
        method: &str,
        mut params: Params,
        session: Option<&str>,
    ) -> Result<Value, LastFmError> {
        params.push(param("method", method));
        params.push(param("api_key", &*self.api_key));
        if let Some(sk) = session {
            params.push(param("sk", sk));
        }
        let signed: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let sig = api_sig(&signed, &self.secret);
        params.push(param("api_sig", sig));
        // `format` is not part of the signature.
        params.push(param("format", "json"));

        // Last.fm sends error bodies with 4xx/5xx statuses, so parse the body before the status.
        // Every call POSTs the API key, the signature and the session key in the body; the
        // shared API client uses `Policy::none()`, so a 307/308 never forwards them elsewhere.
        let response = post_request(&self.api_url, self.timeout)
            .form(&params)
            .send()
            .await?;
        let status = response.status();
        let body = response.text().await?;
        let reply = serde_json::from_str::<Value>(&body);
        if let Ok(reply) = &reply
            && let Some(code) = reply.get("error").and_then(Value::as_i64)
        {
            let message = reply
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            return Err(LastFmError::Api { code, message });
        }
        if !status.is_success() {
            return Err(LastFmError::Status(status.as_u16()));
        }
        reply.map_err(|e| LastFmError::BadResponse(format!("HTTP {status}: {e}")))
    }
}

/// A call is a few KB each way (a batch of 50 scrobbles at most), so 20 s is room for a
/// slow link; past it the connection is likely dead, and the scrobble stays queued.
const TIMEOUT: Duration = Duration::from_secs(20);

fn post_request(url: &str, timeout: Duration) -> reqwest::RequestBuilder {
    featherplay_proxy::shared_api_client()
        .post(url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .timeout(timeout)
}

fn string_at(reply: &Value, path: &[&str]) -> Result<String, LastFmError> {
    path.iter()
        .try_fold(reply, |v, key| v.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| LastFmError::BadResponse(format!("missing {}", path.join("."))))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    use super::*;

    /// A local port that takes connections and never answers.
    fn silent_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/2.0/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for conn in listener.incoming() {
                held.push(conn);
            }
        });
        url
    }

    fn api(code: i64, message: &str) -> LastFmError {
        LastFmError::Api {
            code,
            message: message.into(),
        }
    }

    #[test]
    fn a_refused_key_is_told_from_other_errors() {
        for e in [
            api(
                10,
                "Invalid API key - You must be granted a valid key by last.fm",
            ),
            api(
                26,
                "Suspended API key - Access for your account has been suspended",
            ),
            api(4, "This API key needs a Last.fm Pro subscription"),
            api(4, "This method requires a Premium account"),
            api(4, "Paid tier required for API access"),
            api(8, "Payment required"),
            api(6, "Invalid api_key"),
            LastFmError::Status(401),
            LastFmError::Status(402),
            LastFmError::Status(403),
        ] {
            assert!(e.is_key_refused(), "{e}");
        }
        for e in [
            api(9, "Invalid session key - Please re-authenticate"),
            api(4, "Invalid session key"),
            api(11, "Service Offline - This service is temporarily offline"),
            api(29, "Rate limit exceeded"),
            api(13, "Invalid method signature supplied"),
            api(6, "Track not found: a problem with the provided parameters"),
            LastFmError::Status(500),
            LastFmError::Status(429),
            LastFmError::BadResponse("HTTP 200: not json".into()),
            LastFmError::NotSignedIn,
        ] {
            assert!(!e.is_key_refused(), "{e}");
        }
    }

    proptest::proptest! {
        /// Whatever the message says: 10 and 26 are always the key, 9 never is.
        #[test]
        fn the_key_codes_decide_whatever_the_message(message in ".{0,80}") {
            proptest::prop_assert!(api(10, &message).is_key_refused());
            proptest::prop_assert!(api(26, &message).is_key_refused());
            proptest::prop_assert!(!api(9, &message).is_key_refused());
        }
    }

    #[tokio::test]
    async fn a_server_that_never_answers_times_out() {
        let url = silent_server();
        let t = Instant::now();
        let sent = tokio::time::timeout(
            Duration::from_secs(5),
            post_request(&url, Duration::from_millis(300))
                .form(&[("method", "track.scrobble")])
                .send(),
        )
        .await;
        let err = sent
            .expect("neither an answer nor an error within 5 s")
            .expect_err("an answer from a silent server");
        assert!(err.is_timeout(), "{err}");
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    }

    /// Answers one request on a local port with `reply`; the handle says whether a
    /// request came.
    fn serve_once(reply: String) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/2.0/", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            stream.write_all(reply.as_bytes()).unwrap();
        });
        (url, served)
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed_with_the_signed_body() {
        let ok = "HTTP/1.1 200 OK
Content-Length: 2
Connection: close

{}";
        let (elsewhere, other) = serve_once(ok.into());
        let (url, served) = serve_once(format!(
            "HTTP/1.1 307 Temporary Redirect
Location: {elsewhere}
Content-Length: 0
Connection: close

"
        ));
        let response = post_request(&url, TIMEOUT)
            .form(&[("sk", "session-key"), ("api_sig", "sig")])
            .send()
            .await
            .unwrap();
        served.join().unwrap();
        assert_eq!(response.status(), 307);
        assert!(!other.is_finished(), "the redirect target got the body");
    }
}
