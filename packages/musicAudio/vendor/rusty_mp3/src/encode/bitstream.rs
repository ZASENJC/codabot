//! Frame assembly + the encoder-side bit reservoir, and the side-info /
//! scalefactor serializers (bricks **B5**, **B6**, **B7**, **B8**).
//!
//! Writes the header (+ optional CRC), the side-information block, and the main
//! data. The reservoir lets a granule borrow unused bits donated by earlier
//! frames: `main_data_begin` records how far back this frame's main data starts,
//! so a complex granule can spend more than its nominal budget.

use crate::bitio::BitWriter;
use crate::decode::scalefactors::ScaleFactors;
use crate::frame::{BlockType, SideInfo};
use crate::header::{FrameHeader, MpegVersion};
use crate::tables;

/// scfsi band groups (long blocks) — the encode twin of decode's `SCFSI_GROUPS`.
const SCFSI_GROUPS: [(usize, usize); 4] = [(0, 6), (6, 11), (11, 16), (16, 21)];

// ── B5: side-information serializer ───────────────────────────────────────────

/// **B5** — serialize the side-information block, the exact inverse of
/// `decode/sideinfo.rs`. Produces exactly `header.side_info_len()` bytes (every
/// bit of the block is a defined field, so there is no padding). MPEG-1 only.
#[must_use]
pub fn serialize_side_info(header: &FrameHeader, si: &SideInfo) -> Vec<u8> {
    // Exactly `side_info_len()` bytes, every time -- see the doc comment above.
    let mut w = BitWriter::with_capacity(header.side_info_len());
    let nch = header.channel_mode.channels();
    let mpeg1 = matches!(header.version, MpegVersion::V1);

    if mpeg1 {
        w.write(u32::from(si.main_data_begin), 9);
        w.write(0, if nch == 1 { 5 } else { 3 }); // private bits
        for ch in 0..nch {
            for band in 0..4 {
                w.write(u32::from(si.scfsi[ch][band]), 1);
            }
        }
    } else {
        w.write(u32::from(si.main_data_begin), 8);
        w.write(0, if nch == 1 { 1 } else { 2 });
    }

    for gr in 0..header.version.granules() {
        for ch in 0..nch {
            let g = &si.granules[gr][ch];
            w.write(u32::from(g.part2_3_length), 12);
            w.write(u32::from(g.big_values), 9);
            w.write(u32::from(g.global_gain), 8);
            w.write(u32::from(g.scalefac_compress), if mpeg1 { 4 } else { 9 });
            w.write(u32::from(g.window_switching), 1);
            if g.window_switching {
                let bt = match g.block_type {
                    BlockType::Start => 1,
                    BlockType::Short => 2,
                    BlockType::Stop => 3,
                    // Long with window switching is invalid; the encoder never emits it.
                    BlockType::Long => 0,
                };
                w.write(bt, 2);
                w.write(u32::from(g.mixed_block), 1);
                for t in g.table_select.iter().take(2) {
                    w.write(u32::from(*t), 5);
                }
                for sg in &g.subblock_gain {
                    w.write(u32::from(*sg), 3);
                }
            } else {
                for t in &g.table_select {
                    w.write(u32::from(*t), 5);
                }
                w.write(u32::from(g.region0_count), 4);
                w.write(u32::from(g.region1_count), 3);
            }
            if mpeg1 {
                w.write(u32::from(g.preflag), 1);
            }
            w.write(u32::from(g.scalefac_scale), 1);
            w.write(u32::from(g.count1table_select), 1);
        }
    }
    w.finish()
}

// ── B6: scalefactor serializer ────────────────────────────────────────────────

/// **B6** — write one granule/channel's scalefactors into the main-data bitstream,
/// the inverse of `decode/scalefactors.rs`. Mirrors the band-major short-block
/// layout and the granule-1 `scfsi` reuse (skipped bands are not written). MPEG-1.
pub fn serialize_scalefactors(
    w: &mut BitWriter,
    header: &FrameHeader,
    si: &SideInfo,
    gr: usize,
    ch: usize,
    sf: &ScaleFactors,
) {
    if !matches!(header.version, MpegVersion::V1) {
        return; // brick: MPEG-2/2.5 scalefactor scheme
    }
    let gi = &si.granules[gr][ch];
    let (slen1, slen2) = tables::SCALEFAC_COMPRESS_V1[gi.scalefac_compress as usize & 0xF];
    let (s1, s2) = (u32::from(slen1), u32::from(slen2));

    if gi.window_switching && gi.block_type == BlockType::Short {
        // Band-major: for each sfb, its three windows (the decode-side gotcha).
        let start = if gi.mixed_block {
            for b in 0..8 {
                w.write(u32::from(sf.long[b]), s1);
            }
            3
        } else {
            0
        };
        for sfb in start..12 {
            let slen = if sfb < 6 { s1 } else { s2 };
            for window in 0..3 {
                w.write(u32::from(sf.short[window][sfb]), slen);
            }
        }
    } else {
        for (g, &(lo, hi)) in SCFSI_GROUPS.iter().enumerate() {
            for b in lo..hi {
                let slen = if b < 11 { s1 } else { s2 };
                // Granule 1 reuses granule 0's bands per scfsi — those aren't coded.
                if gr == 1 && si.scfsi[ch][g] {
                    continue;
                }
                w.write(u32::from(sf.long[b]), slen);
            }
        }
    }
}

// ── R3: Xing/Info tag frame ───────────────────────────────────────────────────

/// **R3** — build the Xing/Info header frame to prepend to a CBR stream so players
/// read an exact frame count (accurate duration + seeking) instead of estimating
/// from the bitrate. It is a valid, silent MPEG frame carrying the ASCII tag
/// (`Info` for CBR) right after the side info, at the canonical Xing offset.
///
/// `frame_count` and `byte_count` describe the whole file *including* this frame.
/// `vbr` selects the `Xing` tag (variable bitrate) over `Info` (constant).
#[must_use]
pub fn info_frame(header: &FrameHeader, frame_count: u32, byte_count: u32, vbr: bool) -> Vec<u8> {
    let mut out = header.to_bytes().to_vec();
    if header.crc_protected {
        out.extend_from_slice(&[0, 0]);
    }
    // Silent side info (all zero: main_data_begin 0, part2_3_length 0 → no audio).
    out.resize(out.len() + header.side_info_len(), 0);

    // The tag, at offset 4 + side_info_len (the canonical Xing position).
    out.extend_from_slice(if vbr { b"Xing" } else { b"Info" });
    out.extend_from_slice(&0x0000_0003u32.to_be_bytes()); // flags: frames | bytes
    out.extend_from_slice(&frame_count.to_be_bytes());
    out.extend_from_slice(&byte_count.to_be_bytes());

    out.resize(header.frame_size(), 0); // pad to a full frame
    out
}

/// Smallest MPEG-1 bitrate (kbps) whose frame can hold `main_data_bytes`, capped
/// at 320. Lets VBR size each frame to its content.
#[must_use]
pub fn smallest_bitrate_for(header: &FrameHeader, main_data_bytes: usize) -> u32 {
    for &br in &tables::BITRATE_V1_L3[1..15] {
        let mut h = header.clone();
        h.bitrate_kbps = br;
        if region_capacity(&h) >= main_data_bytes {
            return br;
        }
    }
    320
}

// ── B7: single-frame assembly (reservoir-free) ────────────────────────────────

/// Encoder-side reservoir: how many spare main-data bytes are banked.
#[derive(Debug, Clone, Default)]
pub struct EncReservoir {
    /// Spare bytes carried forward for future frames to borrow.
    pub spare_bytes: usize,
}

/// Physical main-data capacity of a frame (bytes after header/CRC/side-info).
#[must_use]
pub fn region_capacity(header: &FrameHeader) -> usize {
    let crc = if header.crc_protected { 2 } else { 0 };
    header
        .frame_size()
        .saturating_sub(4 + crc + header.side_info_len())
}

/// **B7** — assemble one complete MP3 frame: header (+ optional CRC) + side info +
/// main data, padded to the frame size.
///
/// This runs **reservoir-free** (`main_data_begin = 0`): each frame's main data
/// must fit within its own region, and the unused tail is zero stuffing. That is a
/// fully valid, decodable CBR frame. [`assemble_stream`] (**B8**) layers the
/// bit-reservoir *borrowing* on top when the whole frame sequence is known.
/// MP3 CRC-16 (ISO 11172-3 §2.4.3.1): computed over the last two header bytes
/// (bytes 2–3) followed by the whole side-information block, MSB-first, polynomial
/// `0x8005`, initial value `0xFFFF`. Written big-endian between header and side info
/// when `protection_bit` (our `crc_protected`) is set.
fn crc16(header_tail: [u8; 2], side_info: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &byte in header_tail.iter().chain(side_info) {
        for i in (0..8).rev() {
            let bit = u16::from((byte >> i) & 1);
            let msb = crc >> 15;
            crc <<= 1;
            if (msb ^ bit) & 1 == 1 {
                crc ^= 0x8005;
            }
        }
    }
    crc
}

pub fn format(
    header: &FrameHeader,
    side_info: &SideInfo,
    main_data: &[u8],
    reservoir: &mut EncReservoir,
) -> Vec<u8> {
    let mut si = side_info.clone();
    si.main_data_begin = 0;

    let hdr = header.to_bytes();
    let si_bytes = serialize_side_info(header, &si);
    // The frame's final size is fixed by the header; growing into it from four
    // bytes costs several reallocs per frame for nothing.
    let mut out = Vec::with_capacity(header.frame_size());
    out.extend_from_slice(&hdr);
    if header.crc_protected {
        out.extend_from_slice(&crc16([hdr[2], hdr[3]], &si_bytes).to_be_bytes());
    }
    out.extend_from_slice(&si_bytes);

    let region_cap = region_capacity(header);
    let used = main_data.len().min(region_cap);
    out.extend_from_slice(&main_data[..used]);
    out.resize(header.frame_size(), 0); // zero stuffing fills the rest

    reservoir.spare_bytes = region_cap - used;
    out
}

// ── B8: reservoir-aware stream assembly ───────────────────────────────────────

/// **B8** — assemble a whole sequence of frames using the bit reservoir.
///
/// The main data of all frames forms one continuous stream `MD`; each frame's
/// fixed-size physical region holds the next `C_n` bytes of `MD`, so a frame whose
/// data is shorter than its region leaves room that the *following* frame's data
/// flows into. `main_data_begin_n = P_n − S_n` (physical-region start minus the
/// frame's start in `MD`) tells the decoder how far back to reach. This is the
/// exact inverse of the decoder's rolling-buffer `Reservoir::assemble`, so the
/// stream round-trips; it also lets a complex frame spend more than its own
/// region by borrowing the slack earlier frames banked.
///
/// Each item is `(header, side_info, main_data)`; `side_info.main_data_begin` is
/// overwritten. Requires the cumulative data never to outrun cumulative capacity
/// (the rate loop's job) and `main_data_begin ≤ 511`.
#[must_use]
pub fn assemble_stream(frames: &[(FrameHeader, SideInfo, Vec<u8>)]) -> Vec<u8> {
    let (md, begins, caps) = reservoir_layout(frames);
    let mut out = Vec::with_capacity(frames.iter().map(|(h, _, _)| h.frame_size()).sum());
    let mut p = 0usize;
    for (n, (header, side_info, _)) in frames.iter().enumerate() {
        write_reservoir_frame(&mut out, header, side_info, begins[n], &md[p..p + caps[n]]);
        p += caps[n];
    }
    out
}

/// [`assemble_stream`], one `Vec` per frame -- the same bytes, cut at the frame
/// boundaries during assembly rather than by copying them out afterwards.
pub(crate) fn assemble_frames(frames: &[(FrameHeader, SideInfo, Vec<u8>)]) -> Vec<Vec<u8>> {
    let (md, begins, caps) = reservoir_layout(frames);
    let mut out = Vec::with_capacity(frames.len());
    let mut p = 0usize;
    for (n, (header, side_info, _)) in frames.iter().enumerate() {
        let mut frame = Vec::with_capacity(header.frame_size());
        write_reservoir_frame(
            &mut frame,
            header,
            side_info,
            begins[n],
            &md[p..p + caps[n]],
        );
        out.push(frame);
        p += caps[n];
    }
    out
}

/// Append one assembled frame: header, CRC, side info with its back-reference,
/// and the frame's physical main-data region.
fn write_reservoir_frame(
    out: &mut Vec<u8>,
    header: &FrameHeader,
    side_info: &SideInfo,
    begin: usize,
    region: &[u8],
) {
    let mut si = side_info.clone();
    si.main_data_begin = begin as u16;
    let hdr = header.to_bytes();
    let si_bytes = serialize_side_info(header, &si);
    out.extend_from_slice(&hdr);
    if header.crc_protected {
        out.extend_from_slice(&crc16([hdr[2], hdr[3]], &si_bytes).to_be_bytes());
    }
    out.extend_from_slice(&si_bytes);
    out.extend_from_slice(region);
}

/// The continuous main-data stream `MD`, each frame's `main_data_begin`, and
/// each frame's region capacity -- the layout half of [`assemble_stream`].
fn reservoir_layout(
    frames: &[(FrameHeader, SideInfo, Vec<u8>)],
) -> (Vec<u8>, Vec<usize>, Vec<usize>) {
    const MAX_BEGIN: usize = 511; // the 9-bit main_data_begin field

    let caps: Vec<usize> = frames.iter().map(|(h, _, _)| region_capacity(h)).collect();

    // Build the continuous main-data stream, recording each frame's begin. When
    // banked slack would exceed 511, insert stuffing so the back-reference fits
    // (the standard reservoir cap — the wasted bytes are unreferenced ancillary).
    // Reserve both whole-stream buffers up front. A `Vec` grown from empty by
    // appending pays for its contents TWICE -- once for the append and again in
    // realloc traffic, since doubling to N copies ~N bytes on the way -- and that
    // second cost is invisible to a copy census because it happens inside `Vec`,
    // in the allocator, not in this symbol. Both totals are known exactly here:
    // the main-data stream is the sum of the region capacities already computed
    // above, and the output is the sum of the frame sizes.
    let mut md = Vec::with_capacity(caps.iter().sum::<usize>());
    let mut begins = Vec::with_capacity(frames.len());
    let mut p = 0usize; // P_n
    for (n, (_, _, data)) in frames.iter().enumerate() {
        if p > md.len() + MAX_BEGIN {
            md.resize(p - MAX_BEGIN, 0); // stuffing → begin == MAX_BEGIN
        }
        let begin = if let Some(begin) = p.checked_sub(md.len()) {
            begin
        } else {
            // The banked data outran the capacity behind it. The rate loop does
            // not let that happen for any input the push boundary admits
            // (finite, |x| <= MAX_INPUT_AMPLITUDE: measured clean up to 4096x
            // full scale, i.e. a 512x margin). This used to `expect` -- a panic
            // reachable from hostile PCM. If it ever happens, drop the overflow
            // instead: the preceding frame is damaged, the stream stays valid.
            md.truncate(p);
            0
        };
        begins.push(begin);
        md.extend_from_slice(data);
        p += caps[n];
    }
    if md.len() < p {
        md.resize(p, 0); // pad the final region
    }
    (md, begins, caps)
}


