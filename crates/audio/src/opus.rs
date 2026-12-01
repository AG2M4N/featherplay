//! Opus (YouTube's format 251, in WebM), decoded straight to interleaved `f32` samples.
//! symphonia 0.5 demuxes the WebM but has no Opus decoder; this wraps the pure-Rust
//! `opus-decoder` (vendored with a fast FFT and unclipped float output,
//! `vendor/opus-decoder/VENDORED.md`).

use opus_decoder::OpusDecoder;
use rodio::Sample;
use symphonia::core::codecs::{CODEC_TYPE_OPUS, CodecParameters};
use symphonia::core::errors::{Error, Result, decode_error, unsupported_error};
use symphonia::core::formats::Packet;
use symphonia::core::units::TimeBase;

/// The output rate: Opus's own, which its pre-skip and granule positions count in (RFC 7845 §4).
pub(crate) const RATE: u32 = 48_000;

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
    /// Interleaved samples of the last decoded packet (`pcm[..len]`).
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
        let max = decoder.max_frame_size_per_channel();
        Ok(OpusTrack {
            decoder,
            channels,
            time_base: params.time_base,
            pcm: vec![0.0; max * channels],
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
        let frames = match self
            .decoder
            .decode_float(packet.buf(), &mut self.pcm, false)
        {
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
