use crate::{
    error::{ScienceError, ScienceResult},
    outbound::ScienceOutbound,
    sources::{
        AcademicSource, PaperCandidate, SourceSearchQuery, SourceSearchWarning,
        candidateIdentityKeys, searchAcademicSources,
    },
    workspace::{
        listPaperMetas, maxJsonReadBytes, nowIsoUtc, readDataRootJson, readWorkspaceText,
        resolveExistingDirectory, writeDataRootAtomic, writeWorkspaceText,
    },
};
use chrono::{DateTime, Utc};
use coda_core::storage::WriteMode;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tokio_util::sync::CancellationToken;

const maxSeenKeysPerFeed: usize = 5000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedSubscription {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub sources: Vec<AcademicSource>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub journal: Option<String>,
    #[serde(default)]
    pub issn: Option<String>,
    #[serde(default)]
    pub sinceDays: Option<u32>,
    #[serde(default)]
    pub lastFetchedAt: Option<String>,
    #[serde(default)]
    pub seenKeys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FeedLedger {
    pub formatVersion: u32,
    #[serde(default)]
    pub subscriptions: HashMap<String, FeedSubscription>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureFeedRequest {
    #[serde(default)]
    pub subscriptionId: Option<String>,
    #[serde(default)]
    pub sources: Vec<AcademicSource>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub journal: Option<String>,
    #[serde(default)]
    pub issn: Option<String>,
    #[serde(default)]
    pub sinceDays: Option<u32>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default = "defaultMarkSeen")]
    pub markSeen: bool,
}

fn defaultMarkSeen() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteratureFeedResponse {
    pub subscriptionId: String,
    pub fetchedAt: String,
    pub effectiveSinceDays: u32,
    pub markSeen: bool,
    pub filteredSeenCount: usize,
    pub totalNew: usize,
    pub items: Vec<PaperCandidate>,
    #[serde(default)]
    pub warnings: Vec<SourceSearchWarning>,
}

pub enum FeedTarget<'a> {
    Host {
        dataRoot: &'a Path,
    },
    Workspace {
        workspace: &'a Path,
        clientId: Option<&'a str>,
    },
}

fn readLedger(target: &FeedTarget<'_>) -> ScienceResult<FeedLedger> {
    match target {
        FeedTarget::Host { dataRoot } => {
            Ok(readDataRootJson(dataRoot, "science/feeds.json")?.unwrap_or(FeedLedger {
                formatVersion: 1,
                subscriptions: HashMap::new(),
            }))
        }
        FeedTarget::Workspace { workspace, .. } => {
            let root = resolveExistingDirectory(workspace)?;
            match readWorkspaceText(&root, ".coda/science/radar.json", maxJsonReadBytes) {
                Ok(raw) => Ok(serde_json::from_str(&raw)?),
                Err(err) if err.code == "NOT_FOUND" => Ok(FeedLedger {
                    formatVersion: 1,
                    subscriptions: HashMap::new(),
                }),
                Err(err) => Err(err),
            }
        }
    }
}

fn writeLedger(target: &FeedTarget<'_>, ledger: &FeedLedger) -> ScienceResult<()> {
    let bytes = serde_json::to_vec_pretty(ledger)?;
    match target {
        FeedTarget::Host { dataRoot } => writeDataRootAtomic(dataRoot, "science/feeds.json", &bytes),
        FeedTarget::Workspace {
            workspace,
            clientId,
        } => {
            let text = String::from_utf8(bytes)
                .map_err(|_| ScienceError::internal("序列化订阅账本失败"))?;
            writeWorkspaceText(
                workspace,
                *clientId,
                ".coda/science/radar.json",
                &text,
                WriteMode::Atomic,
                None,
            )
        }
    }
}

pub fn listSubscriptions(target: &FeedTarget<'_>) -> ScienceResult<Vec<FeedSubscription>> {
    let ledger = readLedger(target)?;
    let mut list: Vec<FeedSubscription> = ledger.subscriptions.into_values().collect();
    list.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(list)
}

pub async fn runLiteratureFeed(
    outbound: &ScienceOutbound,
    target: &FeedTarget<'_>,
    request: LiteratureFeedRequest,
    cancel: &CancellationToken,
) -> ScienceResult<LiteratureFeedResponse> {
    let subId = request
        .subscriptionId
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_owned();

    let mut ledger = readLedger(target)?;
    ledger.formatVersion = 1;
    let existing = ledger.subscriptions.get(&subId).cloned();

    let sources = if !request.sources.is_empty() {
        request.sources.clone()
    } else if let Some(sub) = &existing
        && !sub.sources.is_empty()
    {
        sub.sources.clone()
    } else {
        vec![AcademicSource::Arxiv, AcademicSource::Biorxiv, AcademicSource::Pubmed]
    };

    let queryText = request
        .query
        .clone()
        .or_else(|| existing.as_ref().and_then(|s| s.query.clone()));
    let category = request
        .category
        .clone()
        .or_else(|| existing.as_ref().and_then(|s| s.category.clone()));
    let journal = request
        .journal
        .clone()
        .or_else(|| existing.as_ref().and_then(|s| s.journal.clone()));
    let issn = request
        .issn
        .clone()
        .or_else(|| existing.as_ref().and_then(|s| s.issn.clone()));

    let effectiveSinceDays = request
        .sinceDays
        .or_else(|| existing.as_ref().and_then(|s| s.sinceDays))
        .unwrap_or_else(|| {
            existing
                .as_ref()
                .and_then(|s| s.lastFetchedAt.as_deref())
                .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
                .map(|last| {
                    let days = (Utc::now() - last.with_timezone(&Utc)).num_days().max(0) as u32;
                    days.saturating_add(1).clamp(1, 30)
                })
                .unwrap_or(3)
        });

    let searchQuery = SourceSearchQuery {
        sources: sources.clone(),
        query: queryText.clone(),
        category: category.clone(),
        journal: journal.clone(),
        issn: issn.clone(),
        sinceDays: Some(effectiveSinceDays),
        sortBy: Some("date".to_owned()),
        limit: Some(request.limit.unwrap_or(20).clamp(1, 50)),
        ..Default::default()
    };

    let result = searchAcademicSources(outbound, &searchQuery, cancel).await?;

    let mut seenSet: HashSet<String> = existing
        .as_ref()
        .map(|s| s.seenKeys.iter().cloned().collect())
        .unwrap_or_default();

    // 工作区级文献雷达额外排除工作区 literature/ 已入库文献
    if let FeedTarget::Workspace { workspace, .. } = target
        && let Ok(papers) = listPaperMetas(workspace)
    {
        for p in papers {
            if let Some(d) = p.doi.as_deref() {
                seenSet.insert(format!("doi:{}", d.trim().to_ascii_lowercase()));
            }
            if let Some(ax) = p.arxivId.as_deref() {
                seenSet.insert(format!(
                    "arxiv:{}",
                    crate::sources::stripArxivVersion(ax).to_ascii_lowercase()
                ));
            }
            if let Some(pm) = p.pmid.as_deref() {
                seenSet.insert(format!("pmid:{}", pm.trim()));
            }
            if let Some(oa) = p.openalexId.as_deref() {
                seenSet.insert(format!("openalex:{}", oa.trim()));
            }
        }
    }

    let mut newItems = Vec::new();
    let mut filteredSeenCount = 0usize;
    for item in result.items {
        let keys = candidateIdentityKeys(&item);
        if keys.iter().any(|k| seenSet.contains(k)) {
            filteredSeenCount += 1;
        } else {
            newItems.push(item);
        }
    }

    let now = nowIsoUtc();
    if request.markSeen {
        let mut sub = existing.unwrap_or_else(|| FeedSubscription {
            id: subId.clone(),
            name: None,
            sources: sources.clone(),
            query: queryText.clone(),
            category: category.clone(),
            journal: journal.clone(),
            issn: issn.clone(),
            sinceDays: request.sinceDays,
            lastFetchedAt: None,
            seenKeys: Vec::new(),
        });
        sub.sources = sources;
        if queryText.is_some() {
            sub.query = queryText;
        }
        if category.is_some() {
            sub.category = category;
        }
        if journal.is_some() {
            sub.journal = journal;
        }
        if issn.is_some() {
            sub.issn = issn;
        }
        if request.sinceDays.is_some() {
            sub.sinceDays = request.sinceDays;
        }
        sub.lastFetchedAt = Some(now.clone());

        let mut existingVecKeys: HashSet<String> = sub.seenKeys.iter().cloned().collect();
        for item in &newItems {
            for k in candidateIdentityKeys(item) {
                if existingVecKeys.insert(k.clone()) {
                    sub.seenKeys.push(k);
                }
            }
        }
        if sub.seenKeys.len() > maxSeenKeysPerFeed {
            let excess = sub.seenKeys.len() - maxSeenKeysPerFeed;
            sub.seenKeys.drain(..excess);
        }
        ledger.subscriptions.insert(subId.clone(), sub);
        writeLedger(target, &ledger)?;
    }

    Ok(LiteratureFeedResponse {
        subscriptionId: subId,
        fetchedAt: now,
        effectiveSinceDays,
        markSeen: request.markSeen,
        filteredSeenCount,
        totalNew: newItems.len(),
        items: newItems,
        warnings: result.warnings,
    })
}
