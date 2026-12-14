//! What the lyrics servers' clients share (LRCLIB, Lyrictified, Unison): a client naming
//! featherplay, with a timeout, no cookies and redirects only within the server's own domain;
//! and one `GET` with a cap on the body, a 404 being no answer. Translation (`enrich`) reads
//! its answers with the same cap (`capped_body`).

use std::sync::Arc;
use std::time::Duration;

use reqwest::{StatusCode, Url, redirect};

/// Sent with every request.
const USER_AGENT: &str = concat!(
    "featherplay/",
    env!("CARGO_PKG_VERSION"),
    " (a desktop music player)"
);

/// Why a request came to nothing.
#[derive(Debug)]
pub(crate) enum Failed {
    /// It didn't complete, or the server answered with an error status.
    Network(String),
    /// The answer was too large, or not text.
    Body(String),
}

/// A server's `Error`: `Network` when a request didn't complete or the server answered with
/// an error status, `Parse` when the answer wasn't what was expected (`Failed::Body` too),
/// each said with the server's name.
macro_rules! server_error {
    ($server:literal) => {
        #[doc = concat!("Why a request to ", $server, " came to nothing.")]
        #[derive(Debug)]
        pub enum Error {
            #[doc = concat!(
                "The request didn't complete, or ", $server, " answered with an error status."
            )]
            Network(String),
            /// The answer wasn't what was expected.
            Parse(String),
        }

        impl std::fmt::Display for Error {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    Error::Network(e) => write!(f, concat!($server, " request failed: {}"), e),
                    Error::Parse(e) => {
                        write!(f, concat!("unexpected ", $server, " response: {}"), e)
                    }
                }
            }
        }

        impl std::error::Error for Error {}

        impl From<crate::http::Failed> for Error {
            fn from(f: crate::http::Failed) -> Error {
                match f {
                    crate::http::Failed::Network(e) => Error::Network(e),
                    crate::http::Failed::Body(e) => Error::Parse(e),
                }
            }
        }
    };
}
pub(crate) use server_error;

/// A route-tracking client for the server at `domain` (and its subdomains): its TLS and
/// proxy are `featherplay_proxy`'s, as for every client; at most two redirects, over HTTPS,
/// within `domain`, rebuilt automatically when the route or proxy changes.
pub(crate) fn client(
    domain: &'static str,
    timeout: Duration,
) -> Result<Arc<featherplay_proxy::Fresh>, String> {
    featherplay_proxy::Fresh::new(move || {
        featherplay_proxy::client()
            .user_agent(USER_AGENT)
            .timeout(timeout)
            .pool_max_idle_per_host(0)
            .redirect(redirect::Policy::custom(move |attempt| {
                let url = attempt.url();
                let host = url.host_str().unwrap_or_default();
                let within = host == domain
                    || host
                        .strip_suffix(domain)
                        .is_some_and(|sub| sub.ends_with('.'));
                if attempt.previous().len() >= 2 {
                    attempt.error("too many redirects")
                } else if url.scheme() != "https" || !within {
                    attempt.error(format!("redirect away from {domain} refused"))
                } else {
                    attempt.follow()
                }
            }))
            .build()
    })
    .map(Arc::new)
    .map_err(|e| e.to_string())
}

/// The body of `GET {base}{path}?{params}`, or `None` on a 404; no more than `max_body` bytes,
/// read no further than that when the server doesn't say its length.
pub(crate) async fn get(
    client: &featherplay_proxy::Fresh,
    base: &str,
    path: &str,
    params: &[(&str, &str)],
    max_body: usize,
) -> Result<Option<String>, Failed> {
    let url = Url::parse_with_params(&format!("{base}{path}"), params)
        .map_err(|e| Failed::Network(e.to_string()))?;
    let net = |e: reqwest::Error| Failed::Network(e.without_url().to_string());
    let response = client.client().get(url).send().await.map_err(net)?;
    match response.status() {
        StatusCode::NOT_FOUND => return Ok(None),
        s if !s.is_success() => return Err(Failed::Network(format!("status {s}"))),
        _ => {}
    }
    let body = capped_body(response, max_body).await.map_err(|e| match e {
        BodyError::TooLarge => Failed::Body("the answer is too large".into()),
        BodyError::Read(e) => net(e),
    })?;
    String::from_utf8(body)
        .map(Some)
        .map_err(|e| Failed::Body(e.to_string()))
}

/// Why `capped_body` came to nothing.
pub(crate) enum BodyError {
    /// The body is longer than the cap.
    TooLarge,
    /// Reading it failed.
    Read(reqwest::Error),
}

/// `response`'s body, no more than `max` bytes: refused at once when the server says it's
/// longer, and read no further than that when it doesn't say.
pub(crate) async fn capped_body(
    mut response: reqwest::Response,
    max: usize,
) -> Result<Vec<u8>, BodyError> {
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err(BodyError::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(BodyError::Read)? {
        if body.len() + chunk.len() > max {
            return Err(BodyError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
