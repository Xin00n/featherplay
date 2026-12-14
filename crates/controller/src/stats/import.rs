//! Bringing a user's ListenBrainz listens in, once (Settings › Stats, "Past listens"): the
//! listens from before featherplay's own first line, read a page at a time from the newest
//! back (`max_ts`), each one line of the record marked as brought in (`src`), one play with
//! its length as time heard. Those featherplay sent carry the video id, so they play again;
//! the others keep their names. A second run takes the last one's out first, and "Take them
//! out" removes them all (`super::remove`).

use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use featherplay_listenbrainz::{Listened, ListensPage};
use featherplay_store::stats::{self, Album, Artist, BROUGHT_IN, End, Kind, PlayRecord};

/// A source of pages of listens: ListenBrainz, or a test's fake.
pub trait Pages {
    /// Up to `count` listens from before `max_ts` (none: the newest), newest first.
    fn page(
        &self,
        max_ts: Option<i64>,
        count: u32,
    ) -> impl Future<Output = Result<ListensPage, String>> + Send;
}

/// How many times a page refused for the rate limit is asked for again.
const RETRIES: u32 = 5;

/// Brings the listens in, `count` a page, saying how many so far after each page, until
/// they run out or `stop` is set. The listens kept stay when it stops or fails.
pub async fn bring_in(
    pages: &impl Pages,
    dir: &Path,
    count: u32,
    tz: i16,
    stop: &AtomicBool,
    mut progress: impl FnMut(u32),
) -> Result<u32, String> {
    let from = dir.to_path_buf();
    let mut max_ts = off_worker(move || {
        super::remove(&from, Some(&|r: &PlayRecord| r.src.is_some()))?;
        // From before featherplay's own first line: what came after is in the record already.
        let mut oldest: Option<i64> = None;
        stats::visit_index(&from, |r| {
            oldest = Some(oldest.map_or(r.start, |o| o.min(r.start)));
        });
        Ok(oldest)
    })
    .await?;
    let (mut brought, mut refused) = (0u32, 0u32);
    while !stop.load(Ordering::Relaxed) {
        let page = pages.page(max_ts, count).await?;
        if page.limited {
            refused += 1;
            if refused > RETRIES {
                return Err("ListenBrainz kept refusing: too many requests".into());
            }
            tokio::time::sleep(page.wait.unwrap_or(Duration::from_secs(10))).await;
            continue;
        }
        refused = 0;
        let Some(oldest) = page.listens.iter().map(|l| l.listened_at).min() else {
            break;
        };
        let rows: Vec<PlayRecord> = page.listens.iter().map(|l| record(l, tz)).collect();
        brought += rows.len() as u32;
        let to = dir.to_path_buf();
        off_worker(move || super::save(&to, &rows)).await?;
        progress(brought);
        if page.listens.len() < count as usize {
            break;
        }
        max_ts = Some(oldest);
        if let Some(wait) = page.wait {
            tokio::time::sleep(wait).await;
        }
    }
    Ok(brought)
}

/// `work` on tokio's blocking pool: rewriting the record and reading all of it takes a while
/// for a long history, and the runtime has only a few workers. Boxed (`task::blocking`).
async fn off_worker<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, String> {
    match crate::task::blocking(work).await {
        Ok(done) => done.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// The line for a listen brought in.
pub fn record(l: &Listened, tz: i16) -> PlayRecord {
    PlayRecord {
        v: stats::VERSION,
        start: l.listened_at,
        tz,
        // Without a video id, a name: it can't play, and the page searches for it instead.
        id: l
            .video_id
            .clone()
            .unwrap_or_else(|| format!("{NAMED}{} – {}", l.artist, l.track)),
        title: l.track.clone(),
        artists: vec![Artist {
            name: l.artist.clone(),
            id: None,
        }],
        album: l.album.as_ref().map(|title| Album {
            id: format!("{NAMED}{title}"),
            title: title.clone(),
        }),
        duration: l.duration_s,
        kind: Kind::Song,
        heard: l.duration_s.unwrap_or(0),
        end: End::Ended,
        src: Some(BROUGHT_IN.into()),
        ..PlayRecord::default()
    }
}

/// The start of the ids of songs and albums brought in by name only (no video or album id).
pub const NAMED: &str = "lb:";

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Listens at 1000, 999, … down to 1001 - `n`; pages as ListenBrainz gives them.
    struct Fake {
        n: i64,
        asked: Mutex<Vec<Option<i64>>>,
        /// The first ask is refused for the rate limit.
        limit_first: bool,
    }

    impl Pages for Fake {
        async fn page(&self, max_ts: Option<i64>, count: u32) -> Result<ListensPage, String> {
            let mut asked = self.asked.lock().unwrap();
            asked.push(max_ts);
            if self.limit_first && asked.len() == 1 {
                return Ok(ListensPage {
                    listens: Vec::new(),
                    wait: Some(Duration::from_millis(1)),
                    limited: true,
                });
            }
            let top = max_ts.map_or(1000, |m| m - 1);
            let listens = (0..i64::from(count))
                .map(|i| top - i)
                .filter(|&t| t > 1000 - self.n)
                .map(|t| Listened {
                    listened_at: t,
                    artist: "A".into(),
                    track: format!("t{t}"),
                    duration_s: Some(200),
                    video_id: (t % 2 == 0).then(|| format!("vid{t:08}")),
                    ..Listened::default()
                })
                .collect();
            Ok(ListensPage {
                listens,
                wait: None,
                limited: false,
            })
        }
    }

    /// Five listens two a page: three pages, each from before the last one's oldest, after
    /// one refused for the rate limit; each a play, the named ones marked so.
    #[tokio::test]
    async fn pages_run_back_until_the_listens_run_out() {
        let dir = crate::test_home("stats-import");
        let fake = Fake {
            n: 5,
            asked: Mutex::new(Vec::new()),
            limit_first: true,
        };
        let mut said = Vec::new();
        let stop = AtomicBool::new(false);
        let n = bring_in(&fake, &dir, 2, 60, &stop, |n| said.push(n))
            .await
            .expect("brought in");
        assert_eq!(n, 5);
        assert_eq!(said, [2, 4, 5]);
        assert_eq!(
            *fake.asked.lock().unwrap(),
            [None, None, Some(999), Some(997)]
        );
        let rows = stats::load(&dir, 0, 2000);
        assert_eq!(rows.len(), 5);
        assert!(
            rows.iter()
                .all(|r| r.is_play() && r.src.as_deref() == Some(BROUGHT_IN))
        );
        assert!(rows.iter().any(|r| r.id == "lb:A – t999"));
        // Again: the first run's lines go first, so nothing is counted twice.
        let fake = Fake {
            n: 5,
            asked: Mutex::new(Vec::new()),
            limit_first: false,
        };
        bring_in(&fake, &dir, 2, 60, &stop, |_| {})
            .await
            .expect("brought in again");
        assert_eq!(stats::load(&dir, 0, 2000).len(), 5);
    }
}
