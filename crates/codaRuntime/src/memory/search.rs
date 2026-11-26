use super::{
    store::{columns, entry},
    *,
};
use icu_normalizer::ComposingNormalizer;
use regex::Regex;
use rusqlite::params;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

const cjk: &str = r"[\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Hangul}]";
static cjkRegex: LazyLock<Regex> = LazyLock::new(|| Regex::new(cjk).expect("固定的 CJK 正则"));
static wordRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"{cjk}+|[\p{{L}}\p{{N}}_]+")).expect("固定的记忆分词正则")
});

// 分支顺序与 JS 相同：拉丁字母开头的连续混合词也可能含 CJK，旧实现对整词做 UTF-16 滑窗。
fn rawTerms(text: &str) -> Vec<Vec<u16>> {
    let text = ComposingNormalizer::new_nfkc()
        .normalize(text)
        .to_lowercase();
    let mut terms = Vec::new();
    for word in wordRegex.find_iter(&text) {
        let units: Vec<_> = word.as_str().encode_utf16().collect();
        if units.len() == 1 || !cjkRegex.is_match(word.as_str()) {
            terms.push(units);
        } else {
            terms.extend(units.windows(2).map(<[u16]>::to_vec));
        }
    }
    terms
}

pub fn searchTerms(text: &str) -> Vec<String> {
    rawTerms(text)
        .into_iter()
        .map(|s| String::from_utf16_lossy(&s))
        .collect()
}

pub(super) fn keywordRows(
    db: &Connection,
    scopes: &[String],
    query: &str,
    limit: usize,
) -> MemoryResult<Vec<MemoryEntry>> {
    if scopes.is_empty() {
        return Ok(Vec::new());
    }
    let scopes = serde_json::json!(scopes).to_string();
    let mut seen = HashSet::new();
    let terms: Vec<_> = rawTerms(query)
        .into_iter()
        .filter(|w| seen.insert(w.clone()))
        .take(32)
        .map(|w| format!("\"{}\"", String::from_utf16_lossy(&w).replace('"', "\"\"")))
        .collect();
    if terms.is_empty() {
        let sql = format!(
            "select {columns} from memories m where invalidAt is null and scope in (select value from json_each(?)) order by updatedAt desc limit ?"
        );
        return Ok(db
            .prepare(&sql)?
            .query_map(params![scopes, limit], entry)?
            .collect::<Result<_, _>>()?);
    }
    let sql = format!(
        "select {columns} from memoriesFts f join memories m on m.seq = f.rowid where memoriesFts match ? and m.invalidAt is null and m.scope in (select value from json_each(?)) order by bm25(memoriesFts) limit ?"
    );
    Ok(db
        .prepare(&sql)?
        .query_map(params![terms.join(" OR "), scopes, limit], entry)?
        .collect::<Result<_, _>>()?)
}

pub(super) fn limitResults(rows: Vec<MemoryEntry>) -> Vec<MemoryEntry> {
    let mut total = 0;
    rows.into_iter()
        .take(8)
        .enumerate()
        .take_while(|(i, row)| {
            total += jsLength(&row.content);
            *i == 0 || total <= 2000
        })
        .map(|(_, row)| row)
        .collect()
}

fn vectorCandidates(
    db: &Connection,
    scopes: &[String],
    model: &str,
    vector: &[f32],
) -> MemoryResult<Vec<(String, f64)>> {
    let mut stmt = db.prepare("select id, embedding from memories where invalidAt is null and embeddingModel = ? and embedding is not null and scope in (select value from json_each(?)) limit 20000")?;
    let mut rows = stmt.query(params![model, serde_json::json!(scopes).to_string()])?;
    let mut similar = Vec::new();
    while let Some(row) = rows.next()? {
        let blob = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| MemoryError::new(500, "记忆向量格式无效"))?;
        let (values, remainder) = blob.as_chunks::<4>();
        if !remainder.is_empty() {
            return Err(MemoryError::new(500, "记忆向量字节长度无效"));
        }
        if values.len() != vector.len() {
            continue;
        }
        // JS 读取 Float32 后用 Number（双精度）逐项相乘、求和，边界分数也保持一致。
        let score: f64 = values
            .iter()
            .zip(vector)
            .map(|(bytes, query)| f64::from(f32::from_ne_bytes(*bytes)) * f64::from(*query))
            .sum();
        if score >= 0.2 {
            similar.push((row.get(0)?, score));
        }
    }
    similar.sort_by(|left, right| right.1.total_cmp(&left.1));
    similar.truncate(20);
    Ok(similar)
}

impl MemoryStore {
    pub fn searchMemories(&self, scopes: &[String], query: &str) -> MemoryResult<Vec<MemoryEntry>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        Ok(limitResults(keywordRows(state.db()?, scopes, query, 8)?))
    }

    pub fn hybridSearch(
        &self,
        scopes: &[String],
        query: &str,
        model: &str,
        vector: &[f32],
    ) -> MemoryResult<Vec<MemoryEntry>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        let db = state.db()?;
        if state.settings.model.as_deref() != Some(model) {
            return Err(MemoryError::new(409, "所选的向量模型已变更"));
        }
        if scopes.is_empty() {
            return Ok(Vec::new());
        }
        let keyword = keywordRows(db, scopes, query, 20)?;
        let similar = vectorCandidates(db, scopes, model, vector)?;
        // JS Map 按首次插入保序。词排先于向量排，分数相等时稳定排序沿用这个顺序。
        let mut ranks: Vec<(&str, f64)> = Vec::with_capacity(40);
        for (index, id) in keyword
            .iter()
            .map(|r| r.id.as_str())
            .enumerate()
            .chain(similar.iter().map(|(id, _)| id.as_str()).enumerate())
        {
            let weight = 1.0 / (61 + index) as f64;
            if let Some((_, rank)) = ranks.iter_mut().find(|(key, _)| *key == id) {
                *rank += weight;
            } else {
                ranks.push((id, weight));
            }
        }
        ranks.sort_by(|left, right| right.1.total_cmp(&left.1));
        let ids: Vec<_> = ranks
            .into_iter()
            .take(8)
            .map(|(id, _)| id.to_owned())
            .collect();
        let mut byId: HashMap<_, _> = keyword.into_iter().map(|r| (r.id.clone(), r)).collect();
        let missing: Vec<_> = ids.iter().filter(|id| !byId.contains_key(*id)).collect();
        if !missing.is_empty() {
            let sql = format!(
                "select {columns} from memories m where id in (select value from json_each(?))"
            );
            let mut stmt = db.prepare(&sql)?;
            for row in stmt.query_map([serde_json::json!(missing).to_string()], entry)? {
                let row = row?;
                byId.insert(row.id.clone(), row);
            }
        }
        Ok(limitResults(
            ids.iter().filter_map(|id| byId.remove(id)).collect(),
        ))
    }
}
