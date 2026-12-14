//! The sign-in's one request: music.youtube.com's page, read only as far as the web client
//! version it names (`INNERTUBE_CLIENT_VERSION`), which every API request then sends.
//!
//! ytmapi-rs 0.3.3's `BrowserToken::from_str` reads the whole page (~670 KB) before it looks.
//! The version is in its first ~25 KB, which the server sends at once; the rest (the page's
//! own data) follows several hundred ms later. Stopping at the version signs in that much
//! sooner and leaves the link to the requests the start waits for. The answers are
//! `from_str`'s as `map_error` sorts them.

use ytmapi_rs::auth::BrowserToken;

use crate::ApiError;

/// The page `from_str` reads.
pub(super) const PAGE_URL: &str = "https://music.youtube.com";
/// `from_str`'s user agent (ytmapi-rs 0.3.3's `USER_AGENT`, which isn't public): the page
/// differs by browser, and this one's carries the version.
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:88.0) Gecko/20100101 Firefox/88.0";
const MARKER: &[u8] = b"INNERTUBE_CLIENT_VERSION\":\"";
/// The page a browser the service won't serve gets (`from_str`'s `InvalidUserAgent`).
const UNSUPPORTED: &[u8] = b"Sorry, YouTube Music is not optimised for your browser. Check for updates or try Google Chrome.";

/// Signs in with `cookies` over `http` (its identity headers go too): one request for
/// `url`'s page, dropped once the version is in. No `SAPISID` cookie or no version on the
/// page: `AuthExpired`; a failed request: `Network`.
pub(super) async fn sign_in(
    http: &reqwest::Client,
    url: &str,
    cookies: &str,
) -> Result<BrowserToken, ApiError> {
    let sapisid = sapisid(cookies).ok_or(ApiError::AuthExpired)?;
    let network = |e: reqwest::Error| ApiError::Network(e.to_string());
    let mut page = http
        .get(url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(reqwest::header::COOKIE, cookies)
        .send()
        .await
        .map_err(network)?;
    let mut scan = VersionScan::default();
    while let Some(piece) = page.chunk().await.map_err(network)? {
        if let Some(found) = scan.push(&piece) {
            return token(cookies, sapisid, &found?);
        }
    }
    Err(scan.end())
}

/// The `SAPISID` cookie's value, as `from_str` reads it.
pub(super) fn sapisid(cookies: &str) -> Option<&str> {
    cookies
        .split_once("SAPISID=")
        .and_then(|(_, rest)| rest.split_once(';'))
        .map(|(value, _)| value)
}

/// A `BrowserToken` from its parts. ytmapi-rs 0.3.3 builds one only from the page's
/// request; its fields are private, but the type is `Deserialize`.
pub(super) fn token(cookies: &str, sapisid: &str, version: &str) -> Result<BrowserToken, ApiError> {
    serde_json::from_value(serde_json::json!({
        "sapisid": sapisid,
        "client_version": version,
        "cookies": cookies,
    }))
    .map_err(|_| ApiError::Parse("building the session token".into()))
}

/// The page as it comes, piece by piece, until the version is in.
#[derive(Default)]
pub(super) struct VersionScan {
    page: Vec<u8>,
    /// Where the version starts, once the marker is in.
    start: Option<usize>,
    /// How far the marker (or, after it, the closing quote) has been looked for.
    looked: usize,
}

impl VersionScan {
    /// Takes the page's next piece: the version once it's all in (`from_str`'s first
    /// `INNERTUBE_CLIENT_VERSION`), or the error for a page that refuses this browser.
    pub(super) fn push(&mut self, piece: &[u8]) -> Option<Result<String, ApiError>> {
        self.page.extend_from_slice(piece);
        let start = match self.start {
            Some(s) => s,
            None => {
                let from = self.looked.saturating_sub(MARKER.len() - 1);
                self.looked = self.page.len();
                let at = find(&self.page[from..], MARKER)? + from;
                let s = at + MARKER.len();
                self.start = Some(s);
                self.looked = s;
                s
            }
        };
        let Some(quote) = self.page[self.looked..].iter().position(|&b| b == b'"') else {
            self.looked = self.page.len();
            return None;
        };
        let end = self.looked + quote;
        // `from_str` turns this page down before it looks for the version; the part read
        // (up to the version's end) is checked, whatever pieces it came in.
        if find(&self.page[..end], UNSUPPORTED).is_some() {
            return Some(Err(unsupported()));
        }
        Some(Ok(
            String::from_utf8_lossy(&self.page[start..end]).into_owned()
        ))
    }

    /// The page ended without a whole version.
    pub(super) fn end(self) -> ApiError {
        if find(&self.page, UNSUPPORTED).is_some() {
            unsupported()
        } else {
            ApiError::AuthExpired
        }
    }
}

fn unsupported() -> ApiError {
    ApiError::Network("user agent rejected".into())
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    use proptest::prelude::*;
    use ytmapi_rs::auth::AuthToken;

    use super::*;

    /// The page read in `pieces`, as `sign_in` reads it.
    fn scan(pieces: &[&[u8]]) -> Result<String, ApiError> {
        let mut scan = VersionScan::default();
        for p in pieces {
            if let Some(found) = scan.push(p) {
                return found;
            }
        }
        Err(scan.end())
    }

    /// ytmapi-rs 0.3.3's `from_str` on the whole page.
    fn whole_page(page: &[u8]) -> Result<String, ApiError> {
        let text = String::from_utf8_lossy(page);
        if text.contains(std::str::from_utf8(UNSUPPORTED).unwrap()) {
            return Err(unsupported());
        }
        text.split_once("INNERTUBE_CLIENT_VERSION\":\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(v, _)| v.to_string())
            .ok_or(ApiError::AuthExpired)
    }

    /// Pages made of the pieces that matter: markers, quotes, versions, the refusal, filler.
    fn page() -> impl Strategy<Value = Vec<u8>> {
        let part = prop_oneof![
            Just(MARKER.to_vec()),
            Just(b"\"".to_vec()),
            Just(b"INNERTUBE_CLIENT".to_vec()),
            "[0-9.]{0,12}".prop_map(String::into_bytes),
            "[a-z{}:, ]{0,40}".prop_map(String::into_bytes),
            Just(UNSUPPORTED.to_vec()),
        ];
        prop::collection::vec(part, 0..12).prop_map(|p| p.concat())
    }

    proptest! {
        /// However the page is split, the answer is the same; and it is `from_str`'s, but
        /// for a refusal after the version, which the scan never reads.
        #[test]
        fn pieces_read_as_from_str_reads_the_whole_page(
            page in page(),
            cuts in prop::collection::vec(any::<prop::sample::Index>(), 0..6),
        ) {
            let mut at: Vec<usize> = cuts.iter().map(|i| i.index(page.len() + 1)).collect();
            at.sort_unstable();
            let mut pieces = Vec::new();
            let mut from = 0;
            for &cut in &at {
                pieces.push(&page[from..cut]);
                from = cut;
            }
            pieces.push(&page[from..]);
            let split = scan(&pieces);
            prop_assert_eq!(&split, &scan(&[&page]));
            let refusal_later = match whole_page(&page) {
                Err(ApiError::Network(_)) => split.is_ok(),
                _ => false,
            };
            if !refusal_later {
                prop_assert_eq!(split, whole_page(&page));
            }
        }
    }

    /// A server that sends the page's head with the version, then holds the rest back.
    fn slow_page() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().expect("accept");
            let mut request = [0u8; 4096];
            let _ = conn.read(&mut request);
            let head =
                b"<html><script>ytcfg.set({\"INNERTUBE_CLIENT_VERSION\":\"1.20261130.07.00\",";
            let _ = write!(
                conn,
                "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 700000\r\n\r\n"
            );
            let _ = conn.write_all(head);
            let _ = conn.flush();
            std::thread::sleep(Duration::from_secs(10));
        });
        url
    }

    #[tokio::test]
    async fn the_sign_in_takes_the_version_without_waiting_for_the_rest_of_the_page() {
        let url = slow_page();
        let http = reqwest::Client::new();
        let t = Instant::now();
        let token = sign_in(&http, &url, "SAPISID=abc; HSID=x;")
            .await
            .expect("signed in");
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "waited for the page's rest"
        );
        assert_eq!(token.client_version(), "1.20261130.07.00");
    }

    #[tokio::test]
    async fn no_sapisid_cookie_is_an_expired_session_without_a_request() {
        let http = reqwest::Client::new();
        let refused = sign_in(&http, "http://127.0.0.1:9/", "HSID=x;").await;
        assert_eq!(refused.err(), Some(ApiError::AuthExpired));
    }
}
