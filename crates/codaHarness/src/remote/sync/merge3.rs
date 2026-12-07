//! 基于行的三方合并（设计 §6.6 自动合并）：以基准内容为参照，把本机与远端的改动按行合并。
//! 两侧改动的基准范围不重叠且不相邻时各自生效；两侧做了相同改动视为干净；其余一律返回冲突，不做任何猜测。
//! 行含各自的换行符，因此 CRLF / LF 风格与末尾是否有换行都原样保留；结果只取决于三份输入，确定可复现。

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// 一侧相对基准的一处改动：基准行区间 `[start, end)` 被替换为该侧的 `[newStart, newEnd)` 行。
#[derive(Clone, Copy, Debug)]
struct Hunk {
    start: usize,
    end: usize,
    newStart: usize,
    newEnd: usize,
}

/// 合并结果。
pub(crate) enum Merge {
    /// 干净合并：内容与相对本机版本的行统计（新增、删除）。
    Clean { bytes: Vec<u8>, added: u32, removed: u32 },
    Conflict,
}

fn lines(data: &[u8]) -> Vec<&[u8]> {
    data.split_inclusive(|b| *b == b'\n').collect()
}

fn hunksOf(ops: Vec<DiffOp>) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    let mut open: Option<Hunk> = None;
    for op in ops {
        let (oldRange, newRange) = (op.old_range(), op.new_range());
        if matches!(op, DiffOp::Equal { .. }) {
            out.extend(open.take());
            continue;
        }
        match open.as_mut() {
            Some(h) => (h.end, h.newEnd) = (oldRange.end, newRange.end),
            None => open = Some(Hunk { start: oldRange.start, end: oldRange.end, newStart: newRange.start, newEnd: newRange.end }),
        }
    }
    out.extend(open);
    out
}

fn hunksBetween<'a>(base: &[&'a [u8]], other: &[&'a [u8]]) -> Vec<Hunk> {
    hunksOf(capture_diff_slices(Algorithm::Myers, base, other))
}

/// 一组相互重叠（或相邻）的改动：基准区间与两侧各自的改动。
struct Group {
    start: usize,
    end: usize,
    local: Vec<Hunk>,
    remote: Vec<Hunk>,
}

/// 按基准位置排序后，把跨侧重叠或相邻的改动归为一组；同侧改动之间必有未改动的行，不会互相连成一组。
fn groupHunks(local: &[Hunk], remote: &[Hunk]) -> Vec<Group> {
    let mut all: Vec<(Hunk, bool)> = local.iter().map(|h| (*h, true)).chain(remote.iter().map(|h| (*h, false))).collect();
    all.sort_by_key(|(h, isLocal)| (h.start, h.end, !*isLocal));
    let mut groups: Vec<Group> = Vec::new();
    for (h, isLocal) in all {
        match groups.last_mut() {
            Some(g) if h.start <= g.end => {
                g.end = g.end.max(h.end);
                if isLocal { g.local.push(h) } else { g.remote.push(h) }
            }
            _ => groups.push(Group { start: h.start, end: h.end, local: if isLocal { vec![h] } else { Vec::new() }, remote: if isLocal { Vec::new() } else { vec![h] } }),
        }
    }
    groups
}

/// 一侧在某个基准区间内的结果行。
fn render<'a>(base: &[&'a [u8]], side: &[&'a [u8]], hunks: &[Hunk], start: usize, end: usize) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut pos = start;
    for h in hunks {
        out.extend_from_slice(&base[pos..h.start]);
        out.extend_from_slice(&side[h.newStart..h.newEnd]);
        pos = h.end;
    }
    out.extend_from_slice(&base[pos..end]);
    out
}

fn stats(local: &[&[u8]], merged: &[&[u8]]) -> (u32, u32) {
    hunksBetween(local, merged).iter().fold((0, 0), |(a, r), h| (a + (h.newEnd - h.newStart) as u32, r + (h.end - h.start) as u32))
}

/// 三方合并：`base` 为上次两端一致的内容，`local` 与 `remote` 为两端当前内容。
pub(crate) fn merge3(base: &[u8], local: &[u8], remote: &[u8]) -> Merge {
    if local == remote || remote == base {
        return Merge::Clean { bytes: local.to_vec(), added: 0, removed: 0 };
    }
    let (b, l, r) = (lines(base), lines(local), lines(remote));
    let (lh, rh) = if local == base { (Vec::new(), hunksBetween(&b, &r)) } else { (hunksBetween(&b, &l), hunksBetween(&b, &r)) };
    let mut merged: Vec<&[u8]> = Vec::new();
    let mut pos = 0;
    for g in groupHunks(&lh, &rh) {
        merged.extend_from_slice(&b[pos..g.start]);
        let (lr, rr) = (render(&b, &l, &g.local, g.start, g.end), render(&b, &r, &g.remote, g.start, g.end));
        if g.local.is_empty() {
            merged.extend(rr);
        } else if g.remote.is_empty() || lr == rr {
            merged.extend(lr);
        } else {
            return Merge::Conflict;
        }
        pos = g.end;
    }
    merged.extend_from_slice(&b[pos..]);
    let (added, removed) = stats(&l, &merged);
    Merge::Clean { bytes: merged.concat(), added, removed }
}
