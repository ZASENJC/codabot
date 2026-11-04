//! `rusty_mp3` — an in-house, pure-Rust MP3 (MPEG-1/2/2.5 Audio Layer III)
//! decoder **and** encoder. Zero dependencies, no C, no FFI.
//!
//! Why in-house: the robust Rust MP3 crate (Symphonia) is MPL-2.0, which trips
//! a no-copyleft license gate; the permissive one (puremp3) is incomplete, and
//! every existing Rust MP3 *encoder* option is an FFI binding to LAME. MP3's
//! patents expired in 2017 and Layer III is exhaustively documented, so we
//! built our own.
//!
//! ## Layout (the framework, built brick by brick)
//!
//! * shared: [`header`] (frame header), [`frame`] (side-info + types),
//!   [`bitio`] (MSB-first bit I/O), [`tables`] (ISO constant tables)
//! * [`decode`]: side-info → reservoir → Huffman → scalefactors → requantize →
//!   stereo → antialias → IMDCT → synthesis filterbank → PCM
//! * [`encode`]: analysis filterbank → MDCT → psychoacoustic model → two-loop
//!   quantizer → Huffman → bitstream
//!
//! ## Stream API
//!
//! [`Mp3Decoder`] and [`Mp3Encoder`] are the packet-level entry points:
//! push bytes/PCM in, pull frames/packets out. The pull calls follow FFmpeg's
//! EAGAIN/EOF drain protocol via [`Error::Again`] / [`Error::Eof`] — see
//! [`error`]. The frame-level engines ([`Mp3Decode`] / [`Mp3Encode`]) are also
//! public for callers that do their own framing.
#![allow(dead_code)] // A few stage helpers are wired for lab/diagnostic use only.

use std::collections::VecDeque;

pub mod bitio;
pub mod decode;
pub mod encode;
pub mod error;
pub mod frame;
pub mod header;
pub mod tables;

/// MP3 encoder experiment harness — brick tracking, corpus, metrics, variant
/// sweeps. Opt-in behind the `lab` feature.
#[cfg(feature = "lab")]
pub mod lab;

/// Prometheus telemetry hooks — samplers for the psychoacoustic model's
/// signal-independent curves (ATH, spreading, Bark), for offline formula
/// discovery by the private Prometheus refinery. Opt-in behind the
/// `prometheus-telemetry` feature; the production build is byte-identical
/// without it.
#[cfg(feature = "prometheus-telemetry")]
pub mod prometheus_telemetry {
    pub use crate::encode::psychoacoustic::prometheus::*;
}

pub use decode::Mp3Decode;
pub use encode::Mp3Encode;
pub use error::{Error, Result};
use header::FrameHeader;

/// One decoded chunk of PCM — the output of [`Mp3Decoder::next_frame`].
/// `samples` is interleaved f32 in `[-1, 1]`, `samples.len()` =
/// per-channel samples × `channels`.
#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

/// Stream-level MP3 decoder: [`push`](Mp3Decoder::push) raw bytes (packets may
/// split/join frames — the decoder frame-syncs internally, skipping ID3 and
/// garbage), then drain decoded PCM with [`next_frame`](Mp3Decoder::next_frame).
#[derive(Default)]
pub struct Mp3Decoder {
    state: Mp3Decode,
    /// Accumulated bytes awaiting frame-sync (packets may split/join frames).
    buf: Vec<u8>,
    queue: VecDeque<DecodedAudio>,
    eof: bool,
}

/// `MP3_CENSUS=1`: print the kernel-reach census when a decoder is dropped, so the
/// SHIPPING binary (the rff CLI, any embedding application) can prove which
/// kernel arms its decode actually took -- not only this crate's examples.
impl Drop for Mp3Decoder {
    fn drop(&mut self) {
        if std::env::var_os("MP3_CENSUS").is_some() {
            eprintln!("rusty_mp3 {}", decode::prof::kernel_census());
        }
    }
}

impl Mp3Decoder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed more compressed bytes; any whole frames they complete are decoded
    /// and queued for [`next_frame`](Mp3Decoder::next_frame).
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        self.parse_frames();
    }

    /// Pull the next decoded frame. `Err(Again)` = feed more input;
    /// `Err(Eof)` = flushed and fully drained.
    ///
    /// # Errors
    /// [`Error::Again`] when more input is needed; [`Error::Eof`] once
    /// [`flush`](Self::flush) was called and every frame has been drained.
    pub fn next_frame(&mut self) -> Result<DecodedAudio> {
        if let Some(frame) = self.queue.pop_front() {
            return Ok(frame);
        }
        if self.eof {
            Err(Error::Eof)
        } else {
            Err(Error::Again)
        }
    }

    /// Signal end of input: once the queue drains, [`next_frame`](Mp3Decoder::next_frame)
    /// returns `Err(Eof)` instead of `Err(Again)`.
    pub fn flush(&mut self) {
        self.eof = true;
    }

    /// Frame-sync the buffer: for each complete frame, split header / side-info /
    /// main-data, decode it, and queue a [`DecodedAudio`]. Leaves a trailing partial
    /// frame in `buf` for the next push.
    fn parse_frames(&mut self) {
        let mut pos = 0;
        while pos + 4 <= self.buf.len() {
            // Sync = 11 set bits: 0xFF then top 3 bits of the next byte.
            if self.buf[pos] != 0xFF || self.buf[pos + 1] & 0xE0 != 0xE0 {
                pos += 1;
                continue;
            }
            let hb = [
                self.buf[pos],
                self.buf[pos + 1],
                self.buf[pos + 2],
                self.buf[pos + 3],
            ];
            let Ok(header) = FrameHeader::parse(hb) else {
                pos += 1;
                continue;
            };
            let frame_size = header.frame_size();
            if frame_size < 4 {
                pos += 1;
                continue;
            }
            if pos + frame_size > self.buf.len() {
                break; // incomplete frame — wait for more data
            }

            let crc = if header.crc_protected { 2 } else { 0 };
            let si_start = pos + 4 + crc;
            let si_len = header.side_info_len();
            let main_start = si_start + si_len;
            if main_start > pos + frame_size {
                pos += 1;
                continue;
            }
            // The decoder reads both parts straight out of the sync buffer (it
            // used to copy each into its own `Vec` first, two per frame).
            let side_info = &self.buf[si_start..main_start];
            let main_data = &self.buf[main_start..pos + frame_size];

            if let Ok(pcm) = self.state.decode_frame(&header, side_info, main_data) {
                let channels = header.channel_mode.channels().max(1);
                self.queue.push_back(DecodedAudio {
                    sample_rate: header.sample_rate,
                    channels: channels as u16,
                    samples: pcm,
                });
            }
            pos += frame_size;
        }
        self.buf.drain(0..pos);
    }
}

/// Decode a complete MP3 stream with a **two-stage pipeline** across two threads.
///
/// FFmpeg's MP3 decoder is single-threaded per stream, and MP3 resists the usual
/// frame-parallel trick because the bit reservoir makes each frame's main data
/// depend on its predecessors. But the decoder's STATE divides cleanly in two
/// and nothing is shared between the halves:
///
/// * **entropy** — frame sync, reservoir, Huffman, scalefactors, requantize,
///   joint stereo. Owns the reservoir. Serial across frames.
/// * **transform** — alias reduction, hybrid IMDCT, polyphase synthesis. Owns
///   the IMDCT overlap and the synthesis FIFO. Serial across granules.
///
/// Neither half can be parallelised internally, but they can overlap in TIME, so
/// wall-clock approaches `max(entropy, transform)` instead of their sum. Measured
/// on this decoder the two halves are ~50.7% and ~48.4% of the work — close to
/// the ideal split for a two-stage pipeline.
///
/// Output is identical to the serial path: the same code runs in the same order
/// on each half, only on different threads. `std::thread` only — this crate has
/// no dependencies and does not acquire one for this.
#[must_use]
pub fn decode_pipelined(bytes: &[u8]) -> Vec<DecodedAudio> {
    // No threads on `wasm32-unknown-unknown`: spawning traps, so a browser caller
    // reaching this function aborted the module. The two-stage split is a SPEED
    // optimisation whose output is identical to the serial path -- that equality is
    // a standing test (`pipelined_decode_matches_serial_exactly`) -- so where there
    // is no thread to give it, degrade instead of failing.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        let mut dec = Mp3Decoder::new();
        dec.push(bytes);
        dec.flush();
        let mut out = Vec::new();
        while let Ok(f) = dec.next_frame() {
            out.push(f);
        }
        return out;
    }

    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        use std::sync::mpsc::sync_channel;

        // Bounded so a fast entropy stage cannot buffer the whole file's spectra
        // into memory ahead of the transform stage; this is the pipeline depth.
        let (tx, rx) = sync_channel::<(FrameHeader, Vec<decode::GranuleWork>)>(32);
        let mut out: Vec<DecodedAudio> = Vec::new();

        std::thread::scope(|scope| {
            scope.spawn(move || {
                let mut state = Mp3Decode::new();
                let mut pos = 0usize;
                while pos + 4 <= bytes.len() {
                    if bytes[pos] != 0xFF || bytes[pos + 1] & 0xE0 != 0xE0 {
                        pos += 1;
                        continue;
                    }
                    let hb = [bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]];
                    let Ok(header) = FrameHeader::parse(hb) else {
                        pos += 1;
                        continue;
                    };
                    let frame_size = header.frame_size();
                    if frame_size < 4 || pos + frame_size > bytes.len() {
                        if frame_size < 4 {
                            pos += 1;
                            continue;
                        }
                        break; // trailing partial frame
                    }
                    let crc = if header.crc_protected { 2 } else { 0 };
                    let si_start = pos + 4 + crc;
                    let main_start = si_start + header.side_info_len();
                    if main_start > pos + frame_size {
                        pos += 1;
                        continue;
                    }
                    let side = &bytes[si_start..main_start];
                    let main = &bytes[main_start..pos + frame_size];
                    if let Ok(work) = state.decode_frame_entropy(&header, side, main) {
                        if tx.send((header, work)).is_err() {
                            break; // receiver gone
                        }
                    }
                    pos += frame_size;
                }
            });

            // Transform stage runs on this thread, owning the overlap and the FIFO.
            let mut tstate = decode::TransformState::new();
            for (header, work) in rx {
                let channels = header.channel_mode.channels().max(1);
                let mut pcm =
                    Vec::with_capacity(work.len() * crate::frame::GRANULE_LINES * channels);
                for mut g in work {
                    tstate.granule_to_pcm(&g.side, &mut g.spectrum, channels, &mut pcm);
                }
                out.push(DecodedAudio {
                    sample_rate: header.sample_rate,
                    channels: channels as u16,
                    samples: pcm,
                });
            }
        });
        out
    }
}

/// The largest input magnitude the encoder accepts: 8x (+18 dB over) full scale.
/// Ordinary PCM, f32 overs included, is far inside it and passes through
/// untouched. Beyond it, input is clamped -- the rate loop was measured to fit
/// up to 4096x full scale and to fail by 65536x, which used to surface as a
/// panic in the reservoir assembly on hostile PCM (integer-valued "f32" samples,
/// random bit patterns).
pub const MAX_INPUT_AMPLITUDE: f32 = 8.0;

/// Admit one input sample: NaN becomes silence, everything else (infinities
/// included) is clamped to [`MAX_INPUT_AMPLITUDE`]. The identity on every
/// finite sample within range, so valid input encodes byte-for-byte as before.
#[inline]
fn sanitize_sample(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-MAX_INPUT_AMPLITUDE, MAX_INPUT_AMPLITUDE)
    }
}

/// Configuration for [`Mp3Encoder`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Mp3EncoderConfig {
    /// CBR target in kbps, snapped to the nearest valid Layer III value for the
    /// MPEG version ([`snap_bitrate`]). `0` ⇒ default (128 for MPEG-1, 64 for
    /// MPEG-2/2.5).
    pub bitrate_kbps: u32,
    /// VBR **target average bitrate in kbps**. `Some` ⇒ VBR, `None` ⇒ CBR. To
    /// map an ffmpeg/LAME-style `-q:a` 0–9 quality index, use
    /// [`vbr_quality_index`].
    ///
    /// Was a peak-NMR target through 0.5.1; that path is gone (see
    /// [`vbr_quality_index`] for why).
    pub vbr_quality: Option<f32>,
}

/// Map an ffmpeg/LAME-style VBR quality index (`-q:a`, 0 = best … 9 = smallest)
/// to the peak-NMR target [`Mp3EncoderConfig::vbr_quality`] expects.
#[must_use]
pub fn vbr_quality_index(q: f32) -> f32 {
    // Returns a TARGET AVERAGE BITRATE in kbps, not a noise-to-mask ratio.
    //
    // Until 0.5.1 this returned an NMR target that drove a separate gain search.
    // That search was measured at 3.5 ODG behind LAME at matched bitrate, and
    // worse at 268 kbps than the CBR path was at 192 kbps -- the criterion was
    // dimensionless but unanchored, so it settled on a globally too-coarse
    // quantizer. Rate now drives quality through the SAME two-loop quantizer CBR
    // uses, which PEAQ puts within ~0.3 ODG of LAME.
    //
    // The ladder tracks LAME's own V0..V9 average rates, so `-q:a N` lands near
    // where users expect it to.
    const KBPS: [f32; 10] = [
        245.0, 225.0, 190.0, 175.0, 165.0, 130.0, 115.0, 100.0, 85.0, 65.0,
    ];
    let q = q.clamp(0.0, 9.0);
    let lo = q.floor() as usize;
    let hi = (lo + 1).min(9);
    let t = q - lo as f32;
    KBPS[lo] * (1.0 - t) + KBPS[hi] * t
}

/// Stream-level MP3 encoder: accumulates per-channel PCM, emits one MP3 frame per
/// 1152 samples per channel (576 for MPEG-2/2.5). MPEG-1/2/2.5, CBR or VBR,
/// psychoacoustic noise shaping; mono, stereo, or per-frame mid/side joint
/// stereo. Configured via [`Mp3EncoderConfig`].
///
/// Push PCM with [`push_pcm_f32`](Mp3Encoder::push_pcm_f32) /
/// [`push_pcm_s16`](Mp3Encoder::push_pcm_s16) (the first push fixes the header
/// from the sample rate + channel count), drain with
/// [`next_packet`](Mp3Encoder::next_packet), and call
/// [`finish`](Mp3Encoder::finish) at end of input (tail padding, reservoir
/// assembly, Xing/Info header).
#[derive(Default)]
pub struct Mp3Encoder {
    state: Mp3Encode,
    header: Option<FrameHeader>,
    /// Accumulated samples per channel awaiting a full frame.
    pcm: [Vec<f32>; 2],
    queue: VecDeque<Vec<u8>>,
    /// Audio frames emitted and their total byte length (for the Info header).
    total_frames: u32,
    total_bytes: usize,
    /// CBR target (kbps); 0 ⇒ default 128.
    cbr_kbps: u32,
    /// VBR quality target (peak NMR). `Some` ⇒ VBR, `None` ⇒ CBR.
    quality: Option<f32>,
    /// **3R1** — CBR reservoir-RD mode (buffer all frames, allocate bits across them by
    /// perceptual entropy, assemble with the bit reservoir at flush). Gated by
    /// `MP3_RESERVOIR`; `resv_gain` (`MP3_RESV_GAIN`, 0 ⇒ flat/byte-identical) is the knob.
    reservoir: bool,
    resv_gain: f32,
    /// **3R1 lookahead** (opt-in, `MP3_RESV_LOOKAHEAD=1`): buffer all frame PCM and allocate
    /// against the GLOBAL perceptual-entropy distribution (two-pass) instead of the default
    /// causal running average. Off by default — on representative-length content the causal
    /// EMA tracks the short-term (≤511 B) reservoir better; the buffer holds `(header, PCM)`.
    resv_lookahead: bool,
    resv_frames_pcm: Vec<(FrameHeader, Vec<Vec<f32>>)>,
    eof: bool,
}

/// Snap a requested bitrate (kbps) to the nearest valid Layer III value for the
/// MPEG version (the V1 and V2/2.5 bitrate tables differ).
#[must_use]
pub fn snap_bitrate(version: header::MpegVersion, kbps: u32) -> u32 {
    let v1 = [
        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    let v2 = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let valid: &[u32] = if version == header::MpegVersion::V1 {
        &v1
    } else {
        &v2
    };
    *valid
        .iter()
        .min_by_key(|&&b| b.abs_diff(kbps))
        .unwrap_or(&128)
}

/// Build the frame header from the input's sample rate, channel count, and the
/// configured CBR bitrate (VBR overrides the bitrate per frame later).
///
/// # Errors
/// [`Error::Unsupported`] for a sample rate outside the nine MPEG Layer III rates.
pub fn encoder_header(sample_rate: u32, channels: u16, cbr_kbps: u32) -> Result<FrameHeader> {
    let version = match sample_rate {
        32000 | 44100 | 48000 => header::MpegVersion::V1,
        16000 | 22050 | 24000 => header::MpegVersion::V2,
        8000 | 11025 | 12000 => header::MpegVersion::V2_5,
        _ => {
            return Err(Error::unsupported(
                "mp3 encode: unsupported sample rate (need 8–48 kHz MPEG-1/2/2.5)",
            ))
        }
    };
    let channel_mode = if channels >= 2 {
        frame::ChannelMode::Stereo
    } else {
        frame::ChannelMode::Mono
    };
    // V2/2.5 default to a lower nominal bitrate to fit the smaller frame.
    let default_kbps = if version == header::MpegVersion::V1 {
        128
    } else {
        64
    };
    let bitrate_kbps = snap_bitrate(
        version,
        if cbr_kbps == 0 {
            default_kbps
        } else {
            cbr_kbps
        },
    );
    Ok(FrameHeader {
        version,
        crc_protected: false,
        bitrate_kbps,
        sample_rate,
        padding: false,
        channel_mode,
        copyright: false,
        original: true,
        emphasis: 0,
    })
}

impl Mp3Encoder {
    #[must_use]
    pub fn new(config: Mp3EncoderConfig) -> Self {
        Self {
            cbr_kbps: config.bitrate_kbps,
            quality: config.vbr_quality,
            ..Self::default()
        }
    }

    /// Push interleaved f32 PCM in `[-1, 1]`. The first push fixes the frame
    /// header (MPEG version from `sample_rate`, mono/stereo from `channels`);
    /// if a later push carries fewer channels than the header, the last input
    /// channel is replicated. `interleaved.len()` should be a multiple of
    /// `channels` (a trailing partial sample is ignored).
    ///
    /// # Errors
    /// [`Error::Unsupported`] when the FIRST push carries a sample rate outside
    /// the nine MPEG Layer III rates (it fixes the stream header).
    pub fn push_pcm_f32(
        &mut self,
        interleaved: &[f32],
        channels: u16,
        sample_rate: u32,
    ) -> Result<()> {
        let in_ch = (channels as usize).max(1);
        self.push_with(interleaved.len() / in_ch, channels, sample_rate, |i| {
            interleaved[i]
        })
    }

    /// Push interleaved signed-16-bit PCM. Converts `i16 / 32768.0` — the same
    /// convention the decoder uses — then follows
    /// [`push_pcm_f32`](Mp3Encoder::push_pcm_f32).
    ///
    /// # Errors
    /// [`Error::Unsupported`] when the FIRST push carries a sample rate outside
    /// the nine MPEG Layer III rates (it fixes the stream header).
    pub fn push_pcm_s16(
        &mut self,
        interleaved: &[i16],
        channels: u16,
        sample_rate: u32,
    ) -> Result<()> {
        let in_ch = (channels as usize).max(1);
        self.push_with(interleaved.len() / in_ch, channels, sample_rate, |i| {
            f32::from(interleaved[i]) / 32768.0
        })
    }

    /// Push interleaved **little-endian s16 bytes** — the layout a WAV `data`
    /// chunk or an FFmpeg-style `AudioFrame` plane already has. Same samples as
    /// [`push_pcm_s16`](Mp3Encoder::push_pcm_s16) on the decoded values, without
    /// the caller materialising an `i16` (and then an `f32`) copy of the input
    /// first. A trailing partial sample is ignored.
    ///
    /// # Errors
    /// [`Error::Unsupported`] when the FIRST push carries a sample rate outside
    /// the nine MPEG Layer III rates (it fixes the stream header).
    pub fn push_pcm_s16le(&mut self, bytes: &[u8], channels: u16, sample_rate: u32) -> Result<()> {
        let in_ch = (channels as usize).max(1);
        self.push_with(bytes.len() / 2 / in_ch, channels, sample_rate, |i| {
            f32::from(i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]])) / 32768.0
        })
    }

    /// Push interleaved **little-endian f32 bytes**; the byte-level twin of
    /// [`push_pcm_f32`](Mp3Encoder::push_pcm_f32), as
    /// [`push_pcm_s16le`](Mp3Encoder::push_pcm_s16le) is of `push_pcm_s16`.
    ///
    /// # Errors
    /// [`Error::Unsupported`] when the FIRST push carries a sample rate outside
    /// the nine MPEG Layer III rates (it fixes the stream header).
    pub fn push_pcm_f32le(&mut self, bytes: &[u8], channels: u16, sample_rate: u32) -> Result<()> {
        let in_ch = (channels as usize).max(1);
        self.push_with(bytes.len() / 4 / in_ch, channels, sample_rate, |i| {
            let b = &bytes[4 * i..4 * i + 4];
            f32::from_le_bytes([b[0], b[1], b[2], b[3]])
        })
    }

    /// The one push path: `samples` per-channel sample instants, interleaved
    /// sample `i` read through `get`. Converts and deinterleaves STRAIGHT into
    /// the per-channel staging buffers, one frame at a time, encoding each frame
    /// as it fills — so the staging never holds more than one frame, whatever
    /// the caller hands over.
    ///
    /// It used to stage the whole push first. A demuxer that delivers a whole
    /// file as one frame (WAV does) therefore cost a file-sized `f32` copy per
    /// channel, grown by `push` with no reservation (each regrowth moving
    /// everything so far), and the s16 entry point added an `f32` copy of the
    /// whole input on top. Same samples, same order, same frames: byte-identical.
    fn push_with(
        &mut self,
        samples: usize,
        channels: u16,
        sample_rate: u32,
        get: impl Fn(usize) -> f32,
    ) -> Result<()> {
        if self.header.is_none() {
            self.header = Some(encoder_header(sample_rate, channels, self.cbr_kbps)?);
            // 3R1 reservoir RD — DEFAULT ON for CBR ≤ 256 kbps (2026-07-08). Measured
            // vs LAME on real music (guitar/piano, PEAQ): the bit reservoir closes the
            // whole quality gap — e.g. guitar@128k −0.59→+0.04 (LAME +0.06), piano@128k
            // −0.97→−0.13; +0.5–0.85 ODG across 96–256k, at parity with LAME. (It was
            // gated OFF and mis-judged "does nothing" by prom_qual001 — but that verdict
            // was measured on the SILENT encoder, before the s16-format fix.)
            // ⚠ 320 kbps EXCLUDED: the reservoir assembly produces valid-but-garbled
            // frames at the top bitrate (guitar@320k −0.85→−3.31) and the reservoir
            // barely helps there anyway (little cross-frame headroom to redistribute).
            // Known follow-up bug. `MP3_RESERVOIR=0` forces it off for A/B.
            // ⚠ MPEG-1 (V1) ONLY: the assembler hardcodes the 9-bit `main_data_begin`
            // (MAX_BEGIN=511); MPEG-2/2.5 use an 8-bit field (max 255) + 1 granule/frame,
            // so the reservoir would corrupt LSF streams. V2/2.5 keep the fixed path.
            // Cannot fail: the statement above this comment block assigned `Some`.
            let is_v1 = self.header.as_ref().unwrap().version == crate::header::MpegVersion::V1;
            self.reservoir = self.quality.is_none()
                && is_v1
                && match std::env::var("MP3_RESERVOIR") {
                    Ok(v) => v != "0",              // explicit override (still V1/CBR only)
                    Err(_) => self.cbr_kbps <= 256, // default: on for common bitrates
                };
            // gain 0.2 = the swept corpus optimum (mean ODG +0.029 vs flat, no clip
            // regressed); MP3_RESV_GAIN overrides (0 ⇒ flat, for the neutrality check).
            self.resv_gain = std::env::var("MP3_RESV_GAIN")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.2);
            // CAUSAL by default; lookahead is opt-in (MP3_RESV_LOOKAHEAD=1). On a
            // representative 24 s corpus the causal lagging-EMA BEAT the global-mean
            // lookahead on the dynamic clip (vocal@128 −0.156 vs −0.205) — the 511 B
            // bank is a short-term smoother, so a LOCAL demand signal fits it better;
            // and causal is streaming-friendly (no full-file PCM buffer). See tune-quality.
            self.resv_lookahead = std::env::var("MP3_RESV_LOOKAHEAD").is_ok_and(|v| v != "0");
        }
        // Cannot fail: the block above either found `Some` or assigned it (an
        // unsupported rate returns `Err` from `encoder_header` before this).
        let header = self.header.as_ref().unwrap();
        let nch = header.channel_mode.channels();
        let spf = header.version.samples_per_frame();
        let in_ch = (channels as usize).max(1);
        let mut s = 0;
        while s < samples {
            if self.pcm[0].len() >= spf {
                self.drain_frames();
            }
            let n = (spf - self.pcm[0].len()).min(samples - s);
            // Deinterleave to per-channel f32; if the input has fewer channels
            // than the output, replicate the last one.
            for c in 0..nch {
                let ic = c.min(in_ch - 1);
                let dst = &mut self.pcm[c];
                dst.reserve(spf.saturating_sub(dst.len()));
                dst.extend((s..s + n).map(|k| sanitize_sample(get(k * in_ch + ic))));
            }
            s += n;
        }
        if self.pcm[0].len() >= spf {
            self.drain_frames();
        }
        Ok(())
    }

    /// Pull the next encoded MP3 packet (one frame, or the prepended Xing/Info
    /// frame after [`finish`](Mp3Encoder::finish)). `Err(Again)` = feed more
    /// PCM; `Err(Eof)` = finished and fully drained.
    ///
    /// # Errors
    /// [`Error::Again`] when more PCM is needed; [`Error::Eof`] once
    /// [`finish`](Self::finish) was called and every packet has been drained.
    pub fn next_packet(&mut self) -> Result<Vec<u8>> {
        if let Some(p) = self.queue.pop_front() {
            return Ok(p);
        }
        if self.eof {
            Err(Error::Eof)
        } else {
            Err(Error::Again)
        }
    }

    /// End of input: pad the PCM tail to a whole frame, assemble the bit
    /// reservoir stream (CBR V1), and prepend the Xing/Info header. After this,
    /// [`next_packet`](Mp3Encoder::next_packet) drains to `Err(Eof)`.
    pub fn finish(&mut self) {
        // Pad each channel's tail to a whole frame and encode it.
        if let Some(header) = self.header.clone() {
            let nch = header.channel_mode.channels();
            let spf = header.version.samples_per_frame();
            if (0..nch).any(|c| !self.pcm[c].is_empty()) {
                for c in 0..nch {
                    let padded = self.pcm[c].len().div_ceil(spf) * spf;
                    self.pcm[c].resize(padded, 0.0);
                }
                self.drain_frames();
            }
            // 3R1: all frames are banked — assemble the reservoir stream now and split
            // it back into fixed-size frame packets (B8 output is frame_size-aligned).
            if self.reservoir {
                if self.resv_lookahead {
                    let fsize = header.frame_size();
                    let frames = std::mem::take(&mut self.resv_frames_pcm);
                    let stream = self
                        .state
                        .encode_reservoir_lookahead(&frames, self.resv_gain);
                    for chunk in stream.chunks(fsize) {
                        self.queue.push_back(chunk.to_vec());
                    }
                } else {
                    // Assembled one packet per frame, so nothing is cut back out
                    // of a contiguous stream with a copy apiece.
                    self.queue.extend(self.state.finish_reservoir_frames());
                }
            }
            // Prepend the Xing/Info header now that the totals are known (counts
            // include the Info frame itself). Streaming consumers that drain before
            // finish won't get it first — that case wants two-pass.
            if self.total_frames > 0 {
                // The Info header's counters are 32-bit by format: saturate rather
                // than wrap on a > 4 GiB stream.
                let fsize = u32::try_from(header.frame_size()).unwrap_or(u32::MAX);
                let info = encode::bitstream::info_frame(
                    &header,
                    self.total_frames.saturating_add(1),
                    u32::try_from(self.total_bytes)
                        .unwrap_or(u32::MAX)
                        .saturating_add(fsize),
                    self.quality.is_some(),
                );
                self.queue.push_front(info);
            }
        }
        self.eof = true;
    }

    /// Emit a frame for each full 1152-sample-per-channel block accumulated.
    fn drain_frames(&mut self) {
        let Some(header) = self.header.clone() else {
            return;
        };
        let nch = header.channel_mode.channels();
        let spf = header.version.samples_per_frame();
        // Consume full frames via an advancing OFFSET, then remove the whole
        // consumed prefix ONCE at the end. Front-draining `spf` at a time shifts
        // the entire remaining tail every frame — O(n²) when a demuxer hands us
        // the whole file in one `send_frame` (the WAV path yields the `data`
        // chunk as a single packet). The offset walk is O(n). Byte-identical:
        // the same `[off..off+spf]` samples in the same order.
        let mut off = 0usize;
        while self.pcm[0].len() - off >= spf && (nch == 1 || self.pcm[1].len() - off >= spf) {
            // The frame is BORROWED from the staging buffers: the encoder only
            // reads it. (It used to be copied into a fresh `Vec<Vec<f32>>` per
            // frame -- three allocations and a frame of copying, every frame.)
            let block: [&[f32]; 2] = [
                &self.pcm[0][off..off + spf],
                &self.pcm[nch - 1][off..off + spf],
            ];
            let block = &block[..nch];
            if self.reservoir && self.resv_lookahead {
                // Lookahead: buffer PCM; analyse-all + allocate + assemble at
                // flush. This path must OWN the frame, so it alone copies.
                let owned = block.iter().map(|c| c.to_vec()).collect();
                self.resv_frames_pcm.push((header.clone(), owned));
                self.total_frames = self.total_frames.saturating_add(1);
                self.total_bytes += header.frame_size();
            } else if self.reservoir {
                // Causal: encode now, bank the raw frame; assemble (B8) at flush.
                self.state
                    .encode_frame_reservoir(&header, block, self.resv_gain);
                self.total_frames = self.total_frames.saturating_add(1);
                self.total_bytes += header.frame_size();
            } else if let Ok(bytes) = self.state.encode_frame(&header, block, self.quality) {
                self.total_frames = self.total_frames.saturating_add(1);
                self.total_bytes += bytes.len();
                self.queue.push_back(bytes);
            }
            off += spf;
        }
        // Drop all consumed samples in one shift (O(n) total, not O(n²)); the
        // sub-frame remainder stays at the front for the next call / flush pad.
        if off > 0 {
            for c in 0..nch {
                self.pcm[c].drain(0..off);
            }
        }
    }
}


