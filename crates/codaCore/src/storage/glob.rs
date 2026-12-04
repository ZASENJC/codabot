//! Pure-Rust ReDoS-free glob matcher and bounded iterative `cap_std::fs::Dir` walker.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::storage::{StorageError, dirEntryNames, isInternalTempName, isLink};
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const maxPatternUtf16: usize = 4096;
const maxBraceExpansions: usize = 64;
const maxBraceDepth: usize = 4;
const maxGlobDepth: usize = 64;
const maxVisitedNodes: usize = 100_000;
const hardResultLimit: usize = 10_000;

#[derive(Clone)]
enum SegToken {
    Literal(char),
    AnyChar,
    AnySeq,
    CharClass {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

#[derive(Clone)]
enum PatternSeg {
    GlobStar,
    Segment(Vec<SegToken>),
}

struct CompiledPattern {
    segments: Vec<PatternSeg>,
}

fn validateRawPattern(pattern: &str) -> Result<(), StorageError> {
    if pattern.is_empty()
        || pattern.starts_with('/')
        || pattern.contains('\\')
        || pattern.contains('\0')
        || pattern.encode_utf16().count() > maxPatternUtf16
    {
        return Err(StorageError::Invalid);
    }
    Ok(())
}

/// Expand `{a,b}` brace expressions with strict depth and output count caps.
fn expandBraces(input: &str, depth: usize) -> Result<Vec<String>, StorageError> {
    if depth > maxBraceDepth {
        return Err(StorageError::Invalid);
    }
    let chars: Vec<char> = input.chars().collect();
    let mut openIdx = None;
    let mut braceLevel = 0usize;
    let mut inClass = false;
    let mut closeIdx = None;
    let mut commaIndices = Vec::new();

    for (i, &c) in chars.iter().enumerate() {
        if inClass {
            if c == ']' {
                inClass = false;
            }
            continue;
        }
        match c {
            '[' => inClass = true,
            '{' => {
                if braceLevel == 0 {
                    openIdx = Some(i);
                }
                braceLevel += 1;
            }
            ',' if braceLevel == 1 => {
                commaIndices.push(i);
            }
            '}' => {
                if braceLevel == 0 {
                    return Err(StorageError::Invalid);
                }
                braceLevel -= 1;
                if braceLevel == 0 {
                    closeIdx = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }

    if braceLevel != 0 {
        return Err(StorageError::Invalid);
    }
    let (Some(start), Some(end)) = (openIdx, closeIdx) else {
        return Ok(vec![input.to_owned()]);
    };

    let prefix: String = chars[..start].iter().collect();
    let suffix: String = chars[end + 1..].iter().collect();
    let mut alternatives = Vec::new();
    let mut prev = start + 1;
    for comma in commaIndices {
        alternatives.push(chars[prev..comma].iter().collect::<String>());
        prev = comma + 1;
    }
    alternatives.push(chars[prev..end].iter().collect::<String>());

    let expandedSuffixes = expandBraces(&suffix, depth + 1)?;
    let mut out = Vec::new();
    for alt in alternatives {
        let expandedAlts = expandBraces(&alt, depth + 1)?;
        for ea in &expandedAlts {
            for es in &expandedSuffixes {
                if out.len() >= maxBraceExpansions {
                    return Err(StorageError::Invalid);
                }
                let mut combined = String::with_capacity(prefix.len() + ea.len() + es.len());
                combined.push_str(&prefix);
                combined.push_str(ea);
                combined.push_str(es);
                out.push(combined);
            }
        }
    }
    Ok(out)
}

fn compileSegment(seg: &str) -> Result<Vec<SegToken>, StorageError> {
    let chars: Vec<char> = seg.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if !matches!(tokens.last(), Some(SegToken::AnySeq)) {
                    tokens.push(SegToken::AnySeq);
                }
                i += 1;
            }
            '?' => {
                tokens.push(SegToken::AnyChar);
                i += 1;
            }
            '[' => {
                i += 1;
                let mut negated = false;
                if i < chars.len() && (chars[i] == '!' || chars[i] == '^') {
                    negated = true;
                    i += 1;
                }
                let mut ranges = Vec::new();
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == ']' && !ranges.is_empty() {
                        closed = true;
                        i += 1;
                        break;
                    }
                    let startCh = chars[i];
                    if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
                        let endCh = chars[i + 2];
                        if startCh > endCh {
                            return Err(StorageError::Invalid);
                        }
                        ranges.push((startCh, endCh));
                        i += 3;
                    } else {
                        ranges.push((startCh, startCh));
                        i += 1;
                    }
                }
                if !closed {
                    return Err(StorageError::Invalid);
                }
                tokens.push(SegToken::CharClass { negated, ranges });
            }
            c => {
                tokens.push(SegToken::Literal(c));
                i += 1;
            }
        }
    }
    Ok(tokens)
}

fn compilePattern(raw: &str) -> Result<Vec<CompiledPattern>, StorageError> {
    validateRawPattern(raw)?;
    let expanded = expandBraces(raw, 0)?;
    let mut compiled = Vec::with_capacity(expanded.len());
    for pat in expanded {
        if pat.starts_with('/') || pat.contains('\\') || pat.contains('\0') {
            return Err(StorageError::Invalid);
        }
        let mut segments = Vec::new();
        for part in pat.split('/').filter(|s| !s.is_empty() && *s != ".") {
            if part == ".." {
                return Err(StorageError::Invalid);
            }
            if part == "**" {
                if !matches!(segments.last(), Some(PatternSeg::GlobStar)) {
                    segments.push(PatternSeg::GlobStar);
                }
            } else {
                segments.push(PatternSeg::Segment(compileSegment(part)?));
            }
        }
        if segments.is_empty() {
            return Err(StorageError::Invalid);
        }
        compiled.push(CompiledPattern { segments });
    }
    Ok(compiled)
}

/// Linear-time DP matching of a single path segment against compiled segment tokens.
fn matchSegment(tokens: &[SegToken], text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let m = tokens.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;

    for token in tokens.iter().take(m) {
        let mut next = vec![false; n + 1];
        match token {
            SegToken::AnySeq => {
                let mut seen = false;
                for j in 0..=n {
                    if dp[j] {
                        seen = true;
                    }
                    next[j] = seen;
                }
            }
            SegToken::AnyChar => {
                for j in 0..n {
                    if dp[j] {
                        next[j + 1] = true;
                    }
                }
            }
            SegToken::Literal(expected) => {
                for j in 0..n {
                    if dp[j] && chars[j] == *expected {
                        next[j + 1] = true;
                    }
                }
            }
            SegToken::CharClass { negated, ranges } => {
                for j in 0..n {
                    if dp[j] {
                        let c = chars[j];
                        let inRange = ranges.iter().any(|&(lo, hi)| c >= lo && c <= hi);
                        if inRange != *negated {
                            next[j + 1] = true;
                        }
                    }
                }
            }
        }
        dp = next;
    }
    dp[n]
}

/// DP matching of relative path segments against compiled `PatternSeg`s (with `**` support).
fn matchPathSegments(pattern: &CompiledPattern, pathSegs: &[String]) -> bool {
    let n = pathSegs.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;

    for seg in &pattern.segments {
        let mut next = vec![false; n + 1];
        match seg {
            PatternSeg::GlobStar => {
                let mut seen = false;
                for j in 0..=n {
                    if dp[j] {
                        seen = true;
                    }
                    next[j] = seen;
                }
            }
            PatternSeg::Segment(tokens) => {
                for j in 0..n {
                    if dp[j] && matchSegment(tokens, &pathSegs[j]) {
                        next[j + 1] = true;
                    }
                }
            }
        }
        dp = next;
    }
    dp[n]
}

fn matchesAny(patterns: &[CompiledPattern], pathSegs: &[String]) -> bool {
    patterns.iter().any(|p| matchPathSegments(p, pathSegs))
}

/// 编译一次供工作区 glob 和 grep 在同一次遍历中复用。
pub struct PathPattern {
    patterns: Vec<CompiledPattern>,
    basenameOnly: bool,
}

impl PathPattern {
    pub fn new(pattern: &str) -> Result<Self, StorageError> {
        Ok(Self {
            patterns: compilePattern(pattern)?,
            basenameOnly: !pattern.contains('/'),
        })
    }

    pub fn matches(&self, relative: &str) -> bool {
        let relative = if self.basenameOnly {
            relative.rsplit('/').next().unwrap_or(relative)
        } else {
            relative
        };
        let segments = relative.split('/').map(str::to_owned).collect::<Vec<_>>();
        matchesAny(&self.patterns, &segments)
    }
}

struct WalkFrame {
    dir: Dir,
    dirPath: PathBuf,
    relSegs: Vec<String>,
    depth: usize,
}

pub(crate) fn globDir(
    baseDir: &Dir,
    basePath: &Path,
    basePrefixParts: &[&str],
    pattern: &str,
    limit: usize,
) -> Result<Vec<String>, StorageError> {
    let effectiveLimit = limit.min(hardResultLimit);
    let patterns = compilePattern(pattern)?;
    if effectiveLimit == 0 {
        return Ok(Vec::new());
    }

    let mut stack = vec![WalkFrame {
        dir: baseDir.try_clone()?,
        dirPath: basePath.to_path_buf(),
        relSegs: Vec::new(),
        depth: 0,
    }];
    let mut visited = 0usize;
    let mut matches = BTreeSet::new();

    while let Some(frame) = stack.pop() {
        if matches.len() >= effectiveLimit || visited >= maxVisitedNodes {
            break;
        }
        let mut names = Vec::new();
        for entryName in dirEntryNames(&frame.dir, &frame.dirPath)? {
            let Some(name) = entryName.to_str().map(str::to_owned) else {
                continue;
            };
            if isInternalTempName(&name) {
                continue;
            }
            names.push(name);
        }
        // Sort lexicographically so deterministic DFS visits in sorted order
        names.sort();

        let mut subDirs = Vec::new();
        for name in names {
            visited += 1;
            if visited > maxVisitedNodes {
                break;
            }
            let meta = match frame.dir.symlink_metadata(&name) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            if isLink(&meta) || (!meta.is_file() && !meta.is_dir()) {
                continue;
            }

            let mut nextRel = frame.relSegs.clone();
            nextRel.push(name.clone());

            if matchesAny(&patterns, &nextRel) {
                let mut full = Vec::with_capacity(basePrefixParts.len() + nextRel.len());
                for p in basePrefixParts {
                    full.push((*p).to_owned());
                }
                full.extend(nextRel.iter().cloned());
                matches.insert(full.join("/"));
                if matches.len() >= effectiveLimit {
                    break;
                }
            }

            if meta.is_dir() && frame.depth < maxGlobDepth {
                subDirs.push((name, nextRel));
            }
        }

        // Push in reverse so lexicographically earliest subdir is popped first
        for (name, nextRel) in subDirs.into_iter().rev() {
            match frame.dir.open_dir_nofollow(&name) {
                Ok(sub) => stack.push(WalkFrame {
                    dir: sub,
                    dirPath: frame.dirPath.join(&name),
                    relSegs: nextRel,
                    depth: frame.depth + 1,
                }),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    Ok(matches.into_iter().collect())
}
