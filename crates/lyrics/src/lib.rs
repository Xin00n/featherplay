//! Lyrics: the LRC format (`lrc`), the LRCLIB lookup (`lrclib`), the Lyrictified lookup
//! (`lyrictified`), word-timed lyrics from Unison (`unison`) and the formats they come in
//! (`words`), song titles made fit to look lyrics up by (`title`), whether two sources' lines
//! are the same lyrics timed alike (`agree`), and optional translation and romanization
//! (`enrich`).
//!
//! The app asks for the current track's lyrics only while its lyrics view is open; this
//! crate holds no cache and never retries.

pub mod agree;
pub mod enrich;
mod http;
pub mod lrc;
pub mod lrclib;
pub mod lyrictified;
mod title;
pub mod unison;
pub mod words;

pub use lrc::{Line, Lyrics};
pub use words::{Part, WordLine};
