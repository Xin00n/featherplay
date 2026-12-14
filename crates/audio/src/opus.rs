//! Opus (YouTube's format 251, in WebM), decoded straight to interleaved `f32` samples.
//! symphonia 0.5 demuxes the WebM but has no Opus decoder; this wraps the pure-Rust
//! `opus-decoder` (vendored with a fast FFT and unclipped float output,
//! `vendor/opus-decoder/VENDORED.md`).

use opus_decoder::{OpusDecoder, OpusError};
use rodio::Sample;
use symphonia::core::codecs::{CODEC_TYPE_OPUS, CodecParameters};
use symphonia::core::errors::{Error, Result, decode_error, unsupported_error};
use symphonia::core::formats::Packet;
use symphonia::core::units::TimeBase;

/// The output rate: Opus's own, which its pre-skip and granule positions count in (RFC 7845 §4).
pub(crate) const RATE: u32 = 48_000;

/// The frames of a 20 ms packet, the length YouTube's Opus streams use.
const FIRST_FRAMES: usize = RATE as usize / 50;

/// What the `OpusHead` (RFC 7845 §5.1, a WebM track's `CodecPrivate`) says.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Head {
    channels: u8,
    /// Frames at 48 kHz to drop from the start of the decoded stream.
    pre_skip: u16,
}

impl Head {
    fn parse(extra: &[u8]) -> Option<Head> {
        if extra.len() < 19 || !extra.starts_with(b"OpusHead") {
            return None;
        }
        Some(Head {
            channels: extra[9],
            pre_skip: u16::from_le_bytes([extra[10], extra[11]]),
        })
    }
}

/// The frames to drop from the start of an Opus track (its pre-skip); 0 for another codec.
pub(crate) fn pre_skip(params: &CodecParameters) -> u64 {
    if params.codec != CODEC_TYPE_OPUS {
        return 0;
    }
    params
        .extra_data
        .as_deref()
        .and_then(Head::parse)
        .map_or(0, |h| u64::from(h.pre_skip))
}

/// Decodes Opus packets directly into an interleaved `f32` buffer without going through
/// symphonia's planar `AudioBuffer`.
pub(crate) struct OpusTrack {
    decoder: OpusDecoder,
    channels: usize,
    time_base: Option<TimeBase>,
    /// Interleaved samples of the last decoded packet (`pcm[..len]`). Room for a 20 ms
    /// packet, YouTube's, at first (7.5 KB in stereo); a longer one grows it, up to Opus's
    /// 120 ms (46 KB), which every decoder held before (2026-12-04).
    pcm: Vec<Sample>,
    len: usize,
}

impl OpusTrack {
    pub(crate) fn try_new(params: &CodecParameters) -> Result<Self> {
        let head = params
            .extra_data
            .as_deref()
            .and_then(Head::parse)
            .ok_or(Error::DecodeError("opus: no OpusHead"))?;
        // Mono and stereo are one stream (mapping family 0); more channels are multistream.
        if !matches!(head.channels, 1 | 2) {
            return unsupported_error("opus: more than two channels");
        }
        let channels = usize::from(head.channels);
        let decoder = OpusDecoder::new(RATE, channels)
            .map_err(|_| Error::Unsupported("opus: decoder setup"))?;
        Ok(OpusTrack {
            decoder,
            channels,
            time_base: params.time_base,
            pcm: vec![0.0; FIRST_FRAMES * channels],
            len: 0,
        })
    }

    pub(crate) fn channels(&self) -> u16 {
        self.channels as u16
    }

    pub(crate) fn time_base(&self) -> Option<TimeBase> {
        self.time_base
    }

    pub(crate) fn reset(&mut self) {
        self.decoder.reset();
        self.len = 0;
    }

    /// Decodes `packet` directly into the interleaved buffer; returns decoded frames.
    pub(crate) fn decode(&mut self, packet: &Packet) -> Result<usize> {
        let mut decoded = self
            .decoder
            .decode_float(packet.buf(), &mut self.pcm, false);
        if matches!(decoded, Err(OpusError::BufferTooSmall)) {
            // A packet longer than 20 ms: room for the longest there is. Nothing was decoded.
            let max = self.decoder.max_frame_size_per_channel() * self.channels;
            self.pcm.resize(max, 0.0);
            decoded = self
                .decoder
                .decode_float(packet.buf(), &mut self.pcm, false);
        }
        let frames = match decoded {
            Ok(n) => n,
            Err(_) => {
                self.len = 0;
                return decode_error("opus: invalid packet");
            }
        };
        self.len = frames * self.channels;
        Ok(frames)
    }

    pub(crate) fn samples(&self) -> &[Sample] {
        &self.pcm[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use symphonia::core::codecs::CodecParameters;

    use super::*;

    fn track() -> OpusTrack {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 2, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0, 0, 0]);
        let mut params = CodecParameters::new();
        params
            .for_codec(CODEC_TYPE_OPUS)
            .with_extra_data(head.into());
        OpusTrack::try_new(&params).expect("an Opus track")
    }

    /// A CELT fullband packet of `frames` 20 ms frames (TOC config 31, stereo, code 0 or
    /// 1), each frame the same bytes: any CELT bytes decode to something.
    fn packet(frames: u8) -> Packet {
        let code = if frames == 2 { 1 } else { 0 };
        let mut data = vec![(31 << 3) | 0b100 | code];
        for _ in 0..frames {
            data.extend_from_slice(&[0x5A; 40]);
        }
        Packet::new_from_slice(0, 0, 0, &data)
    }

    #[test]
    fn a_packet_longer_than_twenty_ms_grows_the_buffer_and_decodes_whole() {
        let mut t = track();
        assert_eq!(t.pcm.len(), 960 * 2, "room for 20 ms at first");
        assert_eq!(t.decode(&packet(1)).expect("20 ms"), 960);
        assert_eq!(t.decode(&packet(2)).expect("40 ms"), 1920);
        assert_eq!(t.samples().len(), 1920 * 2);
        assert_eq!(t.decode(&packet(1)).expect("20 ms again"), 960);
    }
}
