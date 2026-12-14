//! ListenBrainz client: `submit-listens` (now playing, single listens, imports from the
//! offline queue), `validate-token`, and a user's listens read back (`listens`).
//!
//! The user token is passed in by the caller and never logged or shown by `Debug`.

mod client;
mod listens;
mod payload;

pub use client::{API_ROOT, ListenBrainz, ListenBrainzError, MAX_BATCH};
pub use listens::{Listened, ListensPage, MAX_COUNT, parse_listens, video_id};
pub use payload::{Listen, ListenType, payload};
