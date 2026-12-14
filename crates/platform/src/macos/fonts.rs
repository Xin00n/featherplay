//! The fallback font families. fontique asks CoreText for each script's fallback, which on
//! macOS covers every script the system ships a font for; these fill the two gaps the app's
//! `fonts.rs` describes (the Common script's styled letters, and Han outside the one family
//! picked for the system's language) with families every macOS has.

/// The families to fall back to, in order: Apple's math font for the Mathematical
/// Alphanumeric Symbols, then the Chinese, Japanese and Korean system families, then emoji.
pub fn fallback_families() -> &'static [&'static str] {
    &[
        "STIX Two Math",
        "PingFang SC",
        "PingFang TC",
        "Hiragino Sans",
        "Apple SD Gothic Neo",
        "Apple Color Emoji",
    ]
}
