use super::{
    ephemeral::{self, EphemeralEntry},
    store::{columns, entry},
    *,
};
use icu_normalizer::ComposingNormalizer;
use regex::Regex;
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

const cjk: &str = r"[\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Hangul}]";
static cjkRegex: LazyLock<Regex> = LazyLock::new(|| Regex::new(cjk).expect("固定的 CJK 正则"));
static wordRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"{cjk}+|[\p{{L}}\p{{N}}_]+")).expect("固定的记忆分词正则")
});

#[derive(Clone, Copy, Debug)]
pub struct SearchOptions {
    pub crossSession: bool,
    pub includeEphemeral: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            crossSession: true,
            includeEphemeral: true,
        }
    }
}

pub enum SearchItem {
    High(MemoryEntry),
    Ephemeral(EphemeralEntry),
    SessionSummary {
        botFile: String,
        botName: String,
        l0Abstract: String,
    },
    SkillRef {
        botFile: Option<String>,
        skillName: String,
        skillPath: String,
        abstractText: String,
    },
}

impl SearchItem {
    fn textLen(&self) -> usize {
        match self {
            Self::High(r) => jsLength(&r.content),
            Self::Ephemeral(r) => jsLength(&r.content),
            Self::SessionSummary { l0Abstract, .. } => jsLength(l0Abstract),
            Self::SkillRef { abstractText, .. } => jsLength(abstractText),
        }
    }

    pub(super) fn toJson(&self, context: &MemoryContext) -> Value {
        match self {
            Self::High(row) => context.show(row),
            Self::Ephemeral(row) => context.showEphemeral(row),
            Self::SessionSummary {
                botFile,
                botName,
                l0Abstract,
            } => {
                let title = if botName.is_empty() {
                    botFile.as_str()
                } else {
                    botName.as_str()
                };
                let label = if botFile.starts_with("workspace:") {
                    if title.starts_with("工程「") {
                        format!("{title}档案")
                    } else {
                        format!("工作区档案「{title}」")
                    }
                } else {
                    format!("会话档案「{title}」")
                };
                json!({
                    "id": format!("digest:{botFile}"),
                    "scope": label,
                    "tier": "digest",
                    "kind": "summary",
                    "content": l0Abstract,
                })
            }
            Self::SkillRef {
                botFile,
                skillName,
                skillPath,
                abstractText,
            } => json!({
                "id": format!("skill:{skillPath}"),
                "scope": match botFile.as_deref() {
                    Some(k) if k.starts_with("workspace:") => "工作区沉淀技能",
                    Some("__science__") => "本论文工作区沉淀技能",
                    Some(super::context::qqChatDigestKey) => "本 QQ 会话沉淀技能",
                    Some(_) => "会话沉淀技能",
                    None => "全局共享技能",
                },
                "tier": "skill",
                "kind": "procedure",
                "skillName": skillName,
                "skillPath": skillPath,
                "content": abstractText,
            }),
        }
    }
}

// 分支顺序与 JS 相同：拉丁字母开头的连续混合词也可能含 CJK，旧实现对整词做 UTF-16 滑窗。
pub(super) fn rawTerms(text: &str) -> Vec<Vec<u16>> {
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

fn buildFtsMatch(query: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    rawTerms(query)
        .into_iter()
        .filter(|w| seen.insert(w.clone()))
        .take(32)
        .map(|w| format!("\"{}\"", String::from_utf16_lossy(&w).replace('"', "\"\"")))
        .collect()
}

pub(super) fn keywordRows(
    db: &Connection,
    scopes: &[String],
    query: &str,
    limit: usize,
) -> MemoryResult<Vec<MemoryEntry>> {
    keywordRowsWithCross(db, scopes, false, query, limit)
}

fn keywordRowsWithCross(
    db: &Connection,
    scopes: &[String],
    crossSession: bool,
    query: &str,
    limit: usize,
) -> MemoryResult<Vec<MemoryEntry>> {
    if scopes.is_empty() && !crossSession {
        return Ok(Vec::new());
    }
    let scopesJson = serde_json::json!(scopes).to_string();
    let terms = buildFtsMatch(query);
    let scopeWhere = if crossSession {
        "(m.scope in (select value from json_each(?)) or m.scope like 'agent:%' or m.scope like 'workspace:%')"
    } else {
        "m.scope in (select value from json_each(?))"
    };
    if terms.is_empty() {
        let sql = format!(
            "select {columns} from memories m where m.invalidAt is null and {scopeWhere} order by case when m.tier = 'S' then 0 else 1 end, m.updatedAt desc limit ?"
        );
        return Ok(db
            .prepare(&sql)?
            .query_map(params![scopesJson, limit as i64], entry)?
            .collect::<Result<_, _>>()?);
    }
    let sql = format!(
        "select {columns} from memoriesFts f join memories m on m.seq = f.rowid where memoriesFts match ? and m.invalidAt is null and {scopeWhere} order by bm25(memoriesFts) limit ?"
    );
    Ok(db
        .prepare(&sql)?
        .query_map(params![terms.join(" OR "), scopesJson, limit as i64], entry)?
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

fn limitMixed(items: Vec<SearchItem>) -> Vec<SearchItem> {
    let mut total = 0;
    items
        .into_iter()
        .take(8)
        .enumerate()
        .take_while(|(i, item)| {
            total += item.textLen();
            *i == 0 || total <= 2000
        })
        .map(|(_, item)| item)
        .collect()
}

fn cosineBlob(blob: &[u8], vector: &[f32]) -> Option<f64> {
    let (values, remainder) = blob.as_chunks::<4>();
    if !remainder.is_empty() || values.len() != vector.len() {
        return None;
    }
    let score: f64 = values
        .iter()
        .zip(vector)
        .map(|(bytes, query)| f64::from(f32::from_ne_bytes(*bytes)) * f64::from(*query))
        .sum();
    score.is_finite().then_some(score)
}

pub(super) fn maxSimilarityInScope(
    db: &Connection,
    scope: &str,
    model: &str,
    vector: &[f32],
) -> MemoryResult<Option<(MemoryEntry, f64)>> {
    let sql = format!(
        "select {columns}, m.embedding from memories m where m.invalidAt is null and m.scope = ? and m.embeddingModel = ? and m.embedding is not null limit 5000"
    );
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query(params![scope, model])?;
    let mut best: Option<(MemoryEntry, f64)> = None;
    while let Some(row) = rows.next()? {
        let item = entry(row)?;
        let Ok(blob) = row.get_ref(14)?.as_blob() else {
            continue;
        };
        if let Some(score) = cosineBlob(blob, vector)
            && best.as_ref().is_none_or(|(_, prev)| score > *prev)
        {
            best = Some((item, score));
        }
    }
    Ok(best)
}

fn vectorCandidates(
    db: &Connection,
    scopes: &[String],
    crossSession: bool,
    model: &str,
    vector: &[f32],
) -> MemoryResult<Vec<(String, f64)>> {
    let scopeWhere = if crossSession {
        "(scope in (select value from json_each(?)) or scope like 'agent:%' or scope like 'workspace:%')"
    } else {
        "scope in (select value from json_each(?))"
    };
    let sql = format!(
        "select id, embedding from memories where invalidAt is null and embeddingModel = ? and embedding is not null and {scopeWhere} limit 20000"
    );
    let mut stmt = db.prepare(&sql)?;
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
        if let Some(score) = cosineBlob(blob, vector)
            && values.len() == vector.len()
            && score >= 0.2
        {
            similar.push((row.get(0)?, score));
        }
    }
    similar.sort_by(|left, right| right.1.total_cmp(&left.1));
    similar.truncate(20);
    Ok(similar)
}

fn searchAuxiliary(
    db: &Connection,
    selfBotFile: Option<&str>,
    query: &str,
    vector: Option<(&str, &[f32])>,
) -> MemoryResult<Vec<(SearchItem, f64)>> {
    let raw = searchTerms(query);
    let mut out = Vec::new();
    // 1. 跨会话 L0 摘要匹配
    let mut stmt = db.prepare(
        "select botFile, botName, l0Abstract, embedding, embeddingModel from sessionDigests where botFile != '__shared__' and l0Abstract != ''",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let botFile: String = row.get(0)?;
        if selfBotFile == Some(botFile.as_str()) {
            continue;
        }
        let botName: String = row.get(1)?;
        let l0: String = row.get(2)?;
        let mut score = 0.0;
        if let Some((model, qVec)) = vector
            && row.get::<_, Option<String>>(4)?.as_deref() == Some(model)
            && let Ok(Some(blob)) = row.get_ref(3).map(|r| r.as_blob().ok())
            && let Some(sim) = cosineBlob(blob, qVec)
            && sim >= 0.25
        {
            score += sim * 0.02;
        }
        if !raw.is_empty() {
            let haystack = format!("{} {}", botName.to_lowercase(), l0.to_lowercase());
            let matched = raw
                .iter()
                .filter(|term| !term.is_empty() && haystack.contains(term.as_str()))
                .count();
            if matched > 0 {
                score += (matched as f64 / raw.len().max(1) as f64) * 0.015;
            }
        }
        if score > 0.0 {
            out.push((
                SearchItem::SessionSummary {
                    botFile,
                    botName,
                    l0Abstract: l0,
                },
                score,
            ));
        }
    }
    // 2. 会话/全局沉淀技能索引匹配
    let mut skillStmt = db.prepare(
        "select botFile, skillName, skillPath, abstractText, terms, embedding, embeddingModel from skillIndex where abstractText != ''",
    )?;
    let mut skillRows = skillStmt.query([])?;
    while let Some(row) = skillRows.next()? {
        let botFile: Option<String> = row.get(0)?;
        let skillName: String = row.get(1)?;
        let skillPath: String = row.get(2)?;
        let abstractText: String = row.get(3)?;
        let termsText: String = row.get(4)?;
        let mut score = 0.0;
        if let Some((model, qVec)) = vector
            && row.get::<_, Option<String>>(6)?.as_deref() == Some(model)
            && let Ok(Some(blob)) = row.get_ref(5).map(|r| r.as_blob().ok())
            && let Some(sim) = cosineBlob(blob, qVec)
            && sim >= 0.25
        {
            score += sim * 0.02;
        }
        if !raw.is_empty() {
            let haystack = format!("{} {}", skillName.to_lowercase(), termsText.to_lowercase());
            let matched = raw
                .iter()
                .filter(|term| !term.is_empty() && haystack.contains(term.as_str()))
                .count();
            if matched > 0 {
                score += (matched as f64 / raw.len().max(1) as f64) * 0.015;
            }
        }
        if score > 0.0 {
            out.push((
                SearchItem::SkillRef {
                    botFile,
                    skillName,
                    skillPath,
                    abstractText,
                },
                score,
            ));
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(3);
    Ok(out)
}

impl MemoryStore {
    pub fn searchMemories(&self, scopes: &[String], query: &str) -> MemoryResult<Vec<MemoryEntry>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        Ok(limitResults(keywordRows(state.db()?, scopes, query, 8)?))
    }

    pub(super) fn searchCombined(
        &self,
        scopes: &[String],
        selfBotFile: Option<&str>,
        query: &str,
        options: SearchOptions,
        vector: Option<(&str, &[f32])>,
    ) -> MemoryResult<Vec<SearchItem>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        let retentionDays = state.settings.ephemeralRetentionDays;
        if let Some((model, _)) = vector
            && state.settings.model.as_deref() != Some(model)
        {
            return Err(MemoryError::new(409, "所选的向量模型已变更"));
        }
        if scopes.is_empty() && !options.crossSession {
            return Ok(Vec::new());
        }
        let directSet: HashSet<&str> = scopes.iter().map(String::as_str).collect();

        // 1. 高熵主库候选（关键词 + 可选向量）
        let highKeywords =
            keywordRowsWithCross(state.db()?, scopes, options.crossSession, query, 20)?;
        let highVectors = if let Some((model, qVec)) = vector {
            vectorCandidates(state.db()?, scopes, options.crossSession, model, qVec)?
        } else {
            Vec::new()
        };

        let mut highById: HashMap<String, MemoryEntry> = highKeywords
            .iter()
            .cloned()
            .map(|r| (r.id.clone(), r))
            .collect();
        let missingHigh: Vec<String> = highVectors
            .iter()
            .filter(|(id, _)| !highById.contains_key(id))
            .map(|(id, _)| id.clone())
            .collect();
        if !missingHigh.is_empty() {
            let sql = format!(
                "select {columns} from memories m where id in (select value from json_each(?)) and invalidAt is null"
            );
            let mut stmt = state.db()?.prepare(&sql)?;
            for row in stmt.query_map([serde_json::json!(missingHigh).to_string()], entry)? {
                let row = row?;
                highById.insert(row.id.clone(), row);
            }
        }

        // 2. 低熵临时库候选（仅查当前授权直读作用域，不跨私人临时会话）
        let ephKeywords = if options.includeEphemeral && !scopes.is_empty() {
            ephemeral::keywordCandidates(state.ephDb()?, scopes, query, retentionDays, 20)?
        } else {
            Vec::new()
        };
        let ephVectors = if options.includeEphemeral
            && !scopes.is_empty()
            && let Some((model, qVec)) = vector
        {
            ephemeral::vectorCandidates(state.ephDb()?, scopes, model, qVec, retentionDays)?
        } else {
            Vec::new()
        };
        let mut ephById: HashMap<String, EphemeralEntry> = ephKeywords
            .iter()
            .cloned()
            .map(|r| (r.id.clone(), r))
            .collect();
        for (item, _) in &ephVectors {
            ephById.entry(item.id.clone()).or_insert_with(|| item.clone());
        }

        // 3. 加权 RRF 融合排序
        let mut scores: HashMap<String, (bool, f64)> = HashMap::new();
        for (idx, row) in highKeywords.iter().enumerate() {
            let rrf = 1.0 / (61 + idx) as f64;
            scores.entry(row.id.clone()).or_insert((true, 0.0)).1 += rrf;
        }
        for (idx, (id, _)) in highVectors.iter().enumerate() {
            let rrf = 1.0 / (61 + idx) as f64;
            scores.entry(id.clone()).or_insert((true, 0.0)).1 += rrf;
        }
        for (idx, row) in ephKeywords.iter().enumerate() {
            let rrf = 1.0 / (61 + idx) as f64;
            scores.entry(row.id.clone()).or_insert((false, 0.0)).1 += rrf;
        }
        for (idx, (row, _)) in ephVectors.iter().enumerate() {
            let rrf = 1.0 / (61 + idx) as f64;
            scores.entry(row.id.clone()).or_insert((false, 0.0)).1 += rrf;
        }

        let mut ranked: Vec<(SearchItem, f64)> = Vec::with_capacity(scores.len() + 4);
        for (id, (isHigh, rawScore)) in scores {
            if isHigh {
                if let Some(row) = highById.remove(&id) {
                    let tierWeight = if row.tier == "S" { 1.25 } else { 1.0 };
                    let scopeWeight = if directSet.contains(row.scope.as_str()) {
                        1.05
                    } else {
                        0.95
                    };
                    ranked.push((SearchItem::High(row), rawScore * tierWeight * scopeWeight));
                }
            } else if let Some(row) = ephById.remove(&id) {
                let retentionNorm = (row.retention / ephemeral::defaultInitialScore).clamp(0.0, 1.0);
                let tierWeight = 0.60 + 0.40 * retentionNorm;
                ranked.push((SearchItem::Ephemeral(row), rawScore * tierWeight));
            }
        }

        if options.crossSession && !jsTrim(query).is_empty() {
            let aux = searchAuxiliary(state.db()?, selfBotFile, query, vector)?;
            ranked.extend(aux);
        }

        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let finalItems = limitMixed(ranked.into_iter().map(|(item, _)| item).collect());

        // 4. 对实际返回的高/低熵条目更新命中计数与强化时间（无查询词的最近浏览除外）
        if !jsTrim(query).is_empty() {
            let hitHigh: Vec<String> = finalItems
                .iter()
                .filter_map(|item| match item {
                    SearchItem::High(r) => Some(r.id.clone()),
                    _ => None,
                })
                .collect();
            let hitEph: Vec<String> = finalItems
                .iter()
                .filter_map(|item| match item {
                    SearchItem::Ephemeral(r) => Some(r.id.clone()),
                    _ => None,
                })
                .collect();
            if !hitHigh.is_empty()
                && let Some(db) = state.db.as_ref()
            {
                let _ = store::recordHits(db, &hitHigh);
            }
            if !hitEph.is_empty()
                && let Some(ephDb) = state.ephDb.as_ref()
            {
                let _ = ephemeral::recordHits(ephDb, &hitEph);
            }
        }

        Ok(finalItems)
    }

    pub fn hybridSearch(
        &self,
        scopes: &[String],
        query: &str,
        model: &str,
        vector: &[f32],
    ) -> MemoryResult<Vec<MemoryEntry>> {
        let items = self.searchCombined(
            scopes,
            None,
            query,
            SearchOptions {
                crossSession: false,
                includeEphemeral: false,
            },
            Some((model, vector)),
        )?;
        Ok(items
            .into_iter()
            .filter_map(|item| match item {
                SearchItem::High(row) => Some(row),
                _ => None,
            })
            .collect())
    }
}

#[cfg(feature = "harness")]
impl MemoryStore {
    /// 外部内核只读视图。排除群作用域，也排除来源为群的个人记忆和档案。
    pub(crate) async fn recallForBot(
        self: &Arc<Self>,
        context: &MemoryContext,
        query: &str,
        model: Option<&crate::model::BoundModel>,
        bots: &Value,
    ) -> MemoryResult<Vec<Value>> {
        let allowed = |file: &str| {
            file.starts_with("workspace:")
                || file == "__shared__"
                || (bots[file].is_object() && !bots[file]["members"].is_array())
        };
        let scopes = context
            .readable(None)
            .into_iter()
            .filter(|s| !s.starts_with("room:"))
            .collect::<Vec<_>>();
        let options = SearchOptions {
            crossSession: context.canReadCrossSession(None),
            includeEphemeral: true,
        };
        let embedder = match model {
            Some(m) => self.embedder(m).await?,
            None => None,
        };
        let (items, _, _) = self
            .searchHybridItems(
                &scopes,
                context.sessionSource(),
                query,
                options,
                embedder,
                context.leaseClient(),
            )
            .await?;
        let visible = |scope: &str, source: &Option<String>| {
            let origin = source.as_deref();
            if let Some(file) = scope.strip_prefix("agent:") {
                // 旧版个人条目可能是群内以成员身份写入，无法证明来源时不向 CLI 返回。
                return allowed(file) && origin.and_then(|v| v.strip_prefix("solo:")) == Some(file);
            }
            (scope == "owner" || scope.starts_with("workspace:"))
                && origin.is_none_or(|v| allowed(v.strip_prefix("solo:").unwrap_or(v)))
        };
        // 只返回正文。同文强化会更新 why 等证据，来源可能不同于原始正文。
        Ok(items
            .into_iter()
            .filter_map(|item| match item {
                SearchItem::High(row) if visible(&row.scope, &row.source) => Some(row.content),
                SearchItem::Ephemeral(row) if visible(&row.scope, &row.source) => Some(row.content),
                // 个人摘要与派生技能可能混合多个来源，只有独立工程档案可直接交接。
                SearchItem::SessionSummary {
                    botFile,
                    l0Abstract,
                    ..
                } if botFile.starts_with("workspace:") => Some(l0Abstract),
                SearchItem::SkillRef {
                    botFile: Some(file),
                    abstractText,
                    ..
                } if file.starts_with("workspace:") => Some(abstractText),
                _ => None,
            })
            .map(|content| json!({"content":content}))
            .collect())
    }
}
