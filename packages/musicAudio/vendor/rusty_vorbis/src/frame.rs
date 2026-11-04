//! Vorbis audio-packet assembly.
//!
//! Inverts lewton's decode path step for step: window + forward MDCT → a fitted floor-1
//! spectral envelope ([`super::floor`], brick 3) → forward channel coupling → rate-distortion
//! residue-2 partition/classify/cascade-VQ (brick 4) → the packet bitstream. Brick 5 adds the
//! perceptual (masking-driven) bit allocation on top of the `LAMBDA` / floor-scale knobs.

use crate::{Error, Result};

use super::mdct::{apply_window, mdct_forward, vorbis_window_bs, window_bounds};
use super::setup::{Codebook, Floor, Mapping, Residue, SetupTables};
use super::{floor, psy, BitWriter};

/// Long-block size (mode 1) and its output hop (n/2), and the short-block size (mode 0).
const LONG: usize = 2048;
const HOP: usize = LONG / 2; // 1024 — one "long period" of PCM output
const SHORT: usize = 256;

/// vorbis `ilog`.
fn ilog(v: u32) -> u32 {
    32 - v.leading_zeros()
}

/// Residue-class shortlist half-width: `2·W+1` classes trialed around the energy-predicted centre
/// (plus class 0, always a candidate) instead of trialing all classifications. **Default 3** — a
/// PEAQ-validated speed/quality operating point (2.3× faster classify; ΔODG ≤ 0.03 vs trialing all
/// 10, i.e. perceptually neutral, on the CC0/PD music corpus at q 0.6–0.8). A large value (e.g.
/// `VORBIS_CLASS_WINDOW=100`) restores the exhaustive RD baseline; smaller trades quality for speed.
fn class_window() -> usize {
    use std::sync::OnceLock;
    static W: OnceLock<usize> = OnceLock::new();
    *W.get_or_init(|| {
        std::env::var("VORBIS_CLASS_WINDOW")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(3)
    })
}

/// Predict the residue class whose typical energy matches a partition of residual energy `energy`
/// (linear scale). Fitted to the codebook-determined class energy ladder (medians ≈ 0.47·dB−2.3
/// classes, monotone in energy); the shortlist window absorbs the residual + `lambda` dependence.
fn predict_class(energy: f32, nclasses: usize) -> usize {
    let db = 10.0 * (energy + 1e-20).log10();
    (0.47 * db - 2.3).round().clamp(0.0, (nclasses - 1) as f32) as usize
}

/// Forward channel coupling: given the two per-channel residues `(m_out, a_out)` that
/// the decoder must reconstruct, return the encoded `(m, a)`. Exact inverse of lewton's
/// `inverse_couple` (verified in tests).
fn forward_couple(m_out: f32, a_out: f32) -> (f32, f32) {
    if m_out > 0.0 {
        if a_out < m_out {
            (m_out, m_out - a_out)
        } else {
            (a_out, m_out - a_out)
        }
    } else if a_out > m_out {
        (m_out, a_out - m_out)
    } else {
        (a_out, a_out - m_out)
    }
}

/// Write the codeword for entry `e` of `book`. Errors if the entry is unused (length 0).
fn write_entry(bw: &mut BitWriter, book: &Codebook, e: u32) -> Result<()> {
    let (cw, len) = book.encode(e);
    if len == 0 {
        return Err(Error::invalid(
            "vorbis encode: tried to emit an unused codebook entry",
        ));
    }
    bw.write(cw, len as u32);
    Ok(())
}

/// VQ-encode one partition segment with a book across one cascade pass: for each `dim`-wide
/// chunk, pick the (rate-distortion) best entry, optionally write its codeword, and subtract
/// the reconstructed vector (so later passes refine the residual — the decode ADDs). Returns
/// the number of codeword bits (written or simulated).
fn vq_pass(
    seg: &mut [f32],
    book: &Codebook,
    lambda: f32,
    mut bw: Option<&mut BitWriter>,
) -> Result<u32> {
    let dim = book.dimensions as usize;
    let vq = book
        .vq
        .as_ref()
        .expect("residue book must have a VQ lookup");
    let mut bits = 0u32;
    let mut i = 0;
    while i + dim <= seg.len() {
        let e = book.quantize_vector(&seg[i..i + dim], lambda) as usize;
        bits += book.lengths[e] as u32;
        if let Some(bw) = bw.as_deref_mut() {
            write_entry(bw, book, e as u32)?;
        }
        for d in 0..dim {
            seg[i + d] -= vq[e * dim + d];
        }
        i += dim;
    }
    Ok(bits)
}

/// Distortion (residual energy) and bit cost of coding `seg` with class `c`'s full cascade.
/// `work` is a caller-owned scratch buffer (reused across the classify trials to avoid a
/// per-trial allocation); its prior contents are overwritten.
fn cascade_cost(
    seg: &[f32],
    resid: &Residue,
    codebooks: &[Codebook],
    c: usize,
    lambda: f32,
    work: &mut Vec<f32>,
) -> Result<(f32, u32)> {
    work.clear();
    work.extend_from_slice(seg);
    let mut bits = 0u32;
    for pass in 0..8 {
        let book = resid.books[c][pass];
        if book >= 0 {
            bits += vq_pass(work, &codebooks[book as usize], lambda, None)?;
        }
    }
    Ok((work.iter().map(|x| x * x).sum(), bits))
}

/// Encode a residue-2 submap: interleave the channel vectors, partition, classify each
/// partition by rate-distortion, then emit classifications + cascade VQ in lewton's exact order.
fn encode_residue2(
    bw: &mut BitWriter,
    resid: &Residue,
    codebooks: &[Codebook],
    channels: &[Vec<f32>],
    m: usize,
    lambda: f32,
) -> Result<()> {
    let ch = channels.len();
    // Interleave: v[ch*i + j] = channel j at bin i.
    let mut v = vec![0.0f32; ch * m];
    for (j, chan) in channels.iter().enumerate() {
        for i in 0..m {
            v[ch * i + j] = chan[i];
        }
    }

    let begin = (resid.begin as usize).min(v.len());
    let end = (resid.end as usize).min(v.len());
    let psize = resid.partition_size as usize;
    let n_to_read = end - begin;
    let partitions = n_to_read / psize;
    if partitions == 0 {
        return Ok(());
    }
    let classbook = &codebooks[resid.classbook as usize];
    let cpw = classbook.dimensions as usize;
    let nclasses = resid.classifications as u32;

    // 1. Classify each partition by rate-distortion: min (distortion + λ·bits).

    let nclasses_us = resid.classifications as usize;
    let window = class_window();
    let mut classes = vec![0u8; partitions];
    let mut work = Vec::with_capacity(psize);
    for (p, cl) in classes.iter_mut().enumerate() {
        let seg = &v[begin + p * psize..begin + (p + 1) * psize];
        // Class 0 has no books: its RD cost is exactly the partition residual energy (0 bits).
        let energy: f32 = seg.iter().map(|x| x * x).sum();
        let mut best_c = 0usize;
        let mut best_cost = energy;
        // Which non-zero classes to trial: all of them (byte-identical RD baseline), or a window
        // around the energy-predicted class (the shortlist speed lever).
        let (lo, hi) = if window >= nclasses_us {
            (1, nclasses_us - 1)
        } else {
            let center = predict_class(energy, nclasses_us);
            (
                center.saturating_sub(window).max(1),
                (center + window).min(nclasses_us - 1),
            )
        };
        for c in lo..=hi {
            let (dist, bits) = cascade_cost(seg, resid, codebooks, c, lambda, &mut work)?;
            let cost = dist + lambda * bits as f32;
            if cost < best_cost {
                best_cost = cost;
                best_c = c;
            }
        }
        *cl = best_c as u8;

    }


    // 2. Emit — exactly mirroring residue_packet_decode_inner's pass/partition order.

    let mut work = v.clone();
    for pass in 0..8 {
        let mut pc = 0;
        while pc < partitions {
            if pass == 0 {
                // One classbook word covers `cpw` partitions (base-`nclasses` digits,
                // most-significant first). Pad past the end with class 0.
                let mut entry = 0u32;
                for i in 0..cpw {
                    let c = if pc + i < partitions {
                        classes[pc + i] as u32
                    } else {
                        0
                    };
                    entry = entry * nclasses + c;
                }
                write_entry(bw, classbook, entry)?;
            }
            for _ in 0..cpw {
                if pc >= partitions {
                    break;
                }
                let c = classes[pc] as usize;
                let book = resid.books[c][pass];
                if book >= 0 {
                    let seg = &mut work[begin + pc * psize..begin + (pc + 1) * psize];
                    vq_pass(seg, &codebooks[book as usize], lambda, Some(bw))?;
                }
                pc += 1;
            }
        }
    }

    Ok(())
}

/// Test-only phase counters for profiling the residue coder (the encode hot path).


/// Test-only collector: `(partition residual energy, RD-chosen class)` pairs, for studying how
/// well energy predicts the class (the premise of an energy-bucket class shortlist).


/// Encode one long block (mode 1, n=2048) for all channels into a Vorbis audio packet.
/// `ch_blocks[c]` is the raw (un-windowed) 2048-sample block for channel `c`. `quality` in
/// [0, 1] drives the masking threshold + residue rate-distortion `lambda`.
pub fn encode_long_packet(
    setup: &SetupTables,
    ch_blocks: &[Vec<f32>],
    sample_rate: u32,
    quality: f32,
) -> Result<Vec<u8>> {
    let mode_idx = setup
        .modes
        .iter()
        .position(|m| m.blockflag)
        .ok_or_else(|| Error::invalid("vorbis encode: no long-block mode"))?;
    encode_block(setup, ch_blocks, mode_idx, true, true, sample_rate, quality)
}

/// Encode one block of any size/mode for all channels into a Vorbis audio packet. `mode_idx`
/// selects long (blockflag) or short; `prev_long`/`next_long` are the neighbour sizes, driving the
/// long block's transition window + its emitted window flags (short blocks are always symmetric and
/// emit no flags). `ch_blocks[c]` is the raw block of `1<<blocksize` samples for channel `c`.
pub fn encode_block(
    setup: &SetupTables,
    ch_blocks: &[Vec<f32>],
    mode_idx: usize,
    prev_long: bool,
    next_long: bool,
    sample_rate: u32,
    quality: f32,
) -> Result<Vec<u8>> {
    let mode = &setup.modes[mode_idx];
    let mapping: &Mapping = &setup.mappings[mode.mapping as usize];
    let n = ch_blocks[0].len();
    let m = n / 2;
    let window = vorbis_window_bs(n, prev_long, next_long);
    let channels = ch_blocks.len();

    // Window + forward MDCT per channel.

    let mut spectra = Vec::with_capacity(channels);
    for block in ch_blocks {
        let mut w = block.clone();
        apply_window(&mut w, &window);
        spectra.push(mdct_forward(&w));
    }


    // Bitstream header.
    let mut bw = BitWriter::new();
    bw.write(0, 1); // audio packet
    let mode_bits = ilog(setup.modes.len() as u32 - 1);
    bw.write(mode_idx as u32, mode_bits);
    if mode.blockflag {
        bw.write(prev_long as u32, 1); // previous window flag (1 = prev is long)
        bw.write(next_long as u32, 1); // next window flag (1 = next is long)
    }

    // Per-channel floor-1: fit the floor to the masking threshold, emit its bits, then
    // residue = spectrum / floor curve.

    let mut residue = vec![vec![0.0f32; m]; channels];
    for c in 0..channels {
        let submap = mapping.mux[c] as usize;
        let floor_cfg = &setup.floors[mapping.submap_floors[submap] as usize];
        let Floor::One(fl) = floor_cfg else {
            return Err(Error::invalid("vorbis encode: expected floor type 1"));
        };
        let target = psy::masking_curve(&spectra[c], sample_rate, quality);
        let curve = floor::fit_and_encode_floor(&mut bw, &target, fl, &setup.codebooks, m)?;
        for i in 0..m {
            residue[c][i] = if curve[i] > 0.0 {
                spectra[c][i] / curve[i]
            } else {
                0.0
            };
        }
    }


    // Forward channel coupling (in order; decode inverse-couples in reverse).
    for &(mag, angle) in &mapping.coupling {
        let (mag, angle) = (mag as usize, angle as usize);
        // Borrow the two distinct channel rows simultaneously (mag != angle per spec).
        let (left, right) = residue.split_at_mut(mag.max(angle));
        let (m_row, a_row) = if mag < angle {
            (&mut left[mag], &mut right[0])
        } else {
            (&mut right[0], &mut left[angle])
        };
        for (mv, av) in m_row.iter_mut().zip(a_row.iter_mut()) {
            let (nm, na) = forward_couple(*mv, *av);
            *mv = nm;
            *av = na;
        }
    }

    // Point stereo: collapse the coupling angle above the perceptual cutoff (high-frequency
    // stereo is poorly localized). Saves bits on wide stereo at lower `-q`; a no-op for
    // correlated stereo (the angle is already ~0) and for high `-q` (cutoff ≥ Nyquist).
    let point_bin = psy::point_stereo_bin(quality, m, sample_rate);
    if point_bin < m {
        for &(_, angle) in &mapping.coupling {
            for a in residue[angle as usize][point_bin..].iter_mut() {
                *a = 0.0;
            }
        }
    }

    // Residue per submap (q4 has a single submap covering all channels).
    let resid = &setup.residues[mapping.submap_residues[0] as usize];
    let lambda = psy::lambda_for_quality(quality);
    encode_residue2(&mut bw, resid, &setup.codebooks, &residue, m, lambda)?;

    Ok(bw.into_bytes())
}

/// Transient-detection attack ratio: a 128-sample sub-block whose energy jumps by more than this
/// factor over the previous one marks the long period for a short-block run. `VORBIS_TRANSIENT`
/// overrides it; a huge value disables block switching (all long blocks).
fn transient_ratio() -> f32 {
    use std::sync::OnceLock;
    static R: OnceLock<f32> = OnceLock::new();
    *R.get_or_init(|| {
        std::env::var("VORBIS_TRANSIENT")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(6.0)
    })
}

/// Flag each `HOP`-sample long period that contains a transient attack (a sudden energy rise in a
/// 128-sample sub-block vs the preceding one, summed over channels) — those periods are coded with
/// short blocks to time-localize the attack and avoid pre-echo.
fn detect_transients(channels: &[Vec<f32>], total: usize) -> Vec<bool> {
    let ratio = transient_ratio();
    let nsub = total.div_ceil(SHORT / 2); // 128-sample sub-blocks
    let mut sub_e = vec![0.0f32; nsub + 1];
    for ch in channels {
        for (s, &x) in ch.iter().enumerate() {
            sub_e[s / (SHORT / 2)] += x * x;
        }
    }
    let peak = sub_e.iter().fold(0.0f32, |a, &e| a.max(e));
    let floor = peak * 1e-3; // ignore attacks in near-silence
    let n_periods = total.div_ceil(HOP);
    let mut out = vec![false; n_periods];
    for (p, o) in out.iter_mut().enumerate() {
        let base = p * (HOP / (SHORT / 2)); // 8 sub-blocks per period
        for k in 0..(HOP / (SHORT / 2)) {
            let i = base + k;
            if i == 0 || i >= nsub {
                continue;
            }
            if sub_e[i] > ratio * (sub_e[i - 1] + 1e-9) && sub_e[i] > floor {
                *o = true;
            }
        }
    }
    out
}

/// Encode a whole multi-channel signal into Vorbis audio packets **with block switching**: long
/// blocks by default, a short-block run bracketed by long start/stop transition blocks over each
/// transient period. Returns one packet per block. Positions follow lewton's window geometry
/// ([`window_bounds`]) via an output cursor, so the packets overlap-add to the original PCM.
pub fn encode_stream_bs(
    setup: &SetupTables,
    channels: &[Vec<f32>],
    sample_rate: u32,
    quality: f32,
) -> Result<Vec<Vec<u8>>> {
    let total = channels[0].len();
    let long_mode = setup
        .modes
        .iter()
        .position(|m| m.blockflag)
        .ok_or_else(|| Error::invalid("vorbis encode: no long-block mode"))?;
    let short_mode = setup
        .modes
        .iter()
        .position(|m| !m.blockflag)
        .ok_or_else(|| Error::invalid("vorbis encode: no short-block mode"))?;
    let trans = detect_transients(channels, total);
    let n_periods = total.div_ceil(HOP);

    // Build the block-size sequence (true = long). A transient period becomes a short-block run
    // bracketed by a long start (→short) and long stop (short→): [L, S×8, L], spanning 3 periods.
    let mut sizes: Vec<bool> = Vec::new();
    let mut p = 0;
    while p < n_periods {
        // Trigger one period early so the short run covers the attack, not the long-start's tail.
        let transient_soon =
            trans.get(p + 1).copied().unwrap_or(false) || trans.get(p).copied().unwrap_or(false);
        if transient_soon && p + 3 <= n_periods {
            sizes.push(true); // long start
            sizes.resize(sizes.len() + 8, false); // short run (8 shorts = one long period)
            sizes.push(true); // long stop
            p += 3;
        } else {
            sizes.push(true);
            p += 1;
        }
    }

    // Encode each block at its cursor-driven position.
    let mut packets = Vec::with_capacity(sizes.len());
    let mut cursor: i64 = 0;
    for i in 0..sizes.len() {
        let is_long = sizes[i];
        let prev_long = if i == 0 { true } else { sizes[i - 1] };
        let next_long = if i + 1 == sizes.len() {
            true
        } else {
            sizes[i + 1]
        };
        let (n, mode_idx) = if is_long {
            (LONG, long_mode)
        } else {
            (SHORT, short_mode)
        };
        let (lws, rws) = window_bounds(n, prev_long, next_long);
        let pos = cursor - lws as i64;
        let ch_blocks: Vec<Vec<f32>> = channels
            .iter()
            .map(|ch| {
                (0..n)
                    .map(|k| {
                        let s = pos + k as i64;
                        if s >= 0 && (s as usize) < total {
                            ch[s as usize]
                        } else {
                            0.0
                        }
                    })
                    .collect()
            })
            .collect();
        packets.push(encode_block(
            setup,
            &ch_blocks,
            mode_idx,
            prev_long,
            next_long,
            sample_rate,
            quality,
        )?);
        cursor += (rws - lws) as i64;
    }
    Ok(packets)
}


