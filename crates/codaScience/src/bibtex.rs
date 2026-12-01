use crate::{
    error::ScienceResult,
    workspace::{PaperMeta, listPaperMetas, writeWorkspaceText},
};
use coda_core::storage::WriteMode;
use std::{collections::HashSet, path::Path};

pub fn escapeBibtexValue(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '&' => out.push_str("\\&"),
            '%' => out.push_str("\\%"),
            '#' => out.push_str("\\#"),
            '$' => out.push_str("\\$"),
            '_' => out.push_str("\\_"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            '\r' | '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn deriveCiteKey(
    authors: &[String],
    year: Option<i32>,
    title: &str,
    existing: &HashSet<String>,
) -> String {
    let firstAuthor = authors
        .first()
        .map(|raw| {
            let surname = if let Some((beforeComma, _)) = raw.split_once(',') {
                beforeComma.trim()
            } else {
                raw.split_whitespace().last().unwrap_or(raw)
            };
            surname
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "anon".to_owned());

    let yearPart = year.map(|y| y.to_string()).unwrap_or_default();

    let stopWords = ["the", "a", "an", "of", "in", "on", "for", "and", "with", "to"];
    let titleWord = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .find(|w| !w.is_empty() && !stopWords.contains(&w.as_str()))
        .unwrap_or_else(|| "paper".to_owned());

    let mut base = format!("{firstAuthor}{yearPart}{titleWord}");
    if base.len() > 48 {
        base.truncate(48);
    }
    if !existing.contains(&base) {
        return base;
    }
    for suffix in b'a'..=b'z' {
        let candidate = format!("{base}{}", suffix as char);
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    for n in 2..=999 {
        let candidate = format!("{base}{n}");
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    format!("{base}x")
}

pub fn formatBibtexEntry(meta: &PaperMeta) -> String {
    let citeKey = if meta.citeKey.trim().is_empty() {
        &meta.paperSlug
    } else {
        meta.citeKey.trim()
    };
    let safeKey: String = citeKey
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':'))
        .collect();
    let finalKey = if safeKey.is_empty() {
        "entry".to_owned()
    } else {
        safeKey
    };

    let mut lines = Vec::new();
    lines.push(format!("@article{{{finalKey},"));
    lines.push(format!("  title = {{{{{}}}}},", escapeBibtexValue(&meta.title)));

    if !meta.authors.is_empty() {
        let authors = meta
            .authors
            .iter()
            .map(|a| escapeBibtexValue(a))
            .filter(|a| !a.is_empty())
            .collect::<Vec<_>>()
            .join(" and ");
        if !authors.is_empty() {
            lines.push(format!("  author = {{{authors}}},"));
        }
    }
    if let Some(year) = meta.year {
        lines.push(format!("  year = {{{year}}},"));
    }
    if let Some(venue) = meta.venue.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("  journal = {{{}}},", escapeBibtexValue(venue)));
    }
    if let Some(doi) = meta.doi.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("  doi = {{{}}},", escapeBibtexValue(doi)));
    }
    if let Some(arxivId) = meta
        .arxivId
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("  eprint = {{{}}},", escapeBibtexValue(arxivId)));
        lines.push("  archiveprefix = {arXiv},".to_owned());
    }
    if let Some(pmid) = meta.pmid.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("  pmid = {{{}}},", escapeBibtexValue(pmid)));
    }
    if let Some(url) = meta.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("  url = {{{}}},", escapeBibtexValue(url)));
    }
    if let Some(abs) = meta
        .abstractText
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("  abstract = {{{}}},", escapeBibtexValue(abs)));
    }

    if let Some(last) = lines.last_mut()
        && last.ends_with(',')
    {
        last.pop();
    }
    lines.push("}".to_owned());
    lines.join("\n")
}

pub fn renderReferencesBib(papers: &[PaperMeta]) -> String {
    let mut sorted: Vec<&PaperMeta> = papers.iter().collect();
    sorted.sort_by(|a, b| a.citeKey.cmp(&b.citeKey).then(a.paperSlug.cmp(&b.paperSlug)));

    let mut out = String::from("% BibTeX bibliography synchronized by Coda for Science\n");
    for meta in sorted {
        out.push('\n');
        out.push_str(&formatBibtexEntry(meta));
        out.push('\n');
    }
    out
}

pub fn syncReferencesBib(workspace: &Path, clientId: Option<&str>) -> ScienceResult<usize> {
    let papers = listPaperMetas(workspace)?;
    let content = renderReferencesBib(&papers);
    writeWorkspaceText(
        workspace,
        clientId,
        "literature/references.bib",
        &content,
        WriteMode::Atomic,
        None,
    )?;
    Ok(papers.len())
}
