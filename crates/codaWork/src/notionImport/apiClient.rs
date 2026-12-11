use crate::{
    error::{WorkError, WorkResult},
    notionImport::mapping::{
        classifySafeAttachment, escapeTableCell, isImageMime, looksLikeTodoColumns,
        maxNotionAttachmentBytes, normalizeNotionId, parseDueDateMs, sanitizeTitle,
    },
    remoteClient::{RemoteWorkspaceClient, apiRequestTimeout},
};
use reqwest::Method;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    pin::Pin,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use url::form_urlencoded;
use zeroize::Zeroizing;

pub const defaultNotionApiBase: &str = "https://api.notion.com";
pub const notionApiVersion: &str = "2025-09-03";
const maxNotionApiResponseBytes: usize = 16 * 1024 * 1024;
const maxPageAttachmentTotalBytes: usize = 64 * 1024 * 1024;
const maxSearchPages: usize = 10;
const maxBlockPagesPerNode: usize = 10;
const maxBlockDepth: usize = 10;
const maxDatabaseQueryPages: usize = 5;
const maxRateLimitRetries: usize = 3;

fn encodePathSegment(raw: &str) -> String {
    form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

#[derive(Debug, Clone)]
pub struct DiscoveredApiItem {
    pub id: String,
    pub notionId: String,
    pub rawObjectId: String,
    pub parentId: Option<String>,
    pub isDatabase: bool,
    pub isDataSource: bool,
    pub databaseContainerId: Option<String>,
    pub title: String,
    pub displayPath: String,
    pub url: Option<String>,
    pub lastEditedAt: Option<String>,
    pub suggestedTodo: bool,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NotionApiDiscovery {
    pub botName: String,
    pub workspaceName: Option<String>,
    pub items: Vec<DiscoveredApiItem>,
    pub dataSourceIds: HashSet<String>,
    pub dbContainerToDataSource: HashMap<String, String>,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NotionApiDbRow {
    pub pageId: String,
    pub notionId: String,
    pub title: String,
    pub url: Option<String>,
    pub lastEditedAt: Option<String>,
    pub cells: HashMap<String, String>,
    pub statusValue: Option<String>,
    pub priorityValue: Option<String>,
    pub tags: Vec<String>,
    pub dueAt: Option<i64>,
}

pub fn resolveNotionApiBase() -> String {
    #[cfg(debug_assertions)]
    {
        if let Ok(raw) = std::env::var("CODA_NOTION_API_BASE") {
            let trimmed = raw.trim().trim_end_matches('/');
            if trimmed.starts_with("http://127.0.0.1:") {
                return trimmed.to_owned();
            }
        }
    }
    defaultNotionApiBase.to_owned()
}

pub async fn notionApiRequest(
    remote: &RemoteWorkspaceClient,
    apiBase: &str,
    method: Method,
    path: &str,
    token: &Zeroizing<String>,
    body: Option<&Value>,
    cancel: &CancellationToken,
) -> WorkResult<Value> {
    let url = format!("{}{}", apiBase.trim_end_matches('/'), path);
    let payload = match body {
        Some(v) => Some(serde_json::to_vec(v)?),
        None => None,
    };
    let ct = body.map(|_| "application/json");
    let headers = [("Notion-Version", notionApiVersion)];

    for attempt in 0..=maxRateLimitRetries {
        let (status, bytes, retryAfter, _) = remote
            .sendRawDetailed(
                method.clone(),
                &url,
                Some(token),
                ct,
                payload.clone(),
                &headers,
                apiRequestTimeout,
                maxNotionApiResponseBytes,
                cancel,
            )
            .await?;

        if status == 429 && attempt < maxRateLimitRetries {
            let waitSecs = retryAfter.unwrap_or(1u64 << attempt).clamp(1, 10);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(WorkError::cancelled()),
                _ = tokio::time::sleep(Duration::from_secs(waitSecs)) => {}
            }
            continue;
        }

        let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        if (200..300).contains(&status) {
            return Ok(val);
        }

        let apiMsg = val
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        return Err(match status {
            401 => WorkError::unauthorized(
                "Notion Integration Token 无效或已失效，请检查后重新粘贴",
            ),
            403 => WorkError::forbidden(
                "Notion 集成缺少读取内容权限，请在 Notion 集成设置中开启「Read content」并授权对应页面",
            ),
            404 => WorkError::notFound(if apiMsg.is_empty() {
                "Notion 目标页面或数据库不存在，或尚未连接此集成".to_owned()
            } else {
                format!("Notion 资源不可访问：{apiMsg}")
            }),
            429 => WorkError::new(429, "RATE_LIMITED", "Notion API 请求过于频繁，请稍后重试"),
            _ => WorkError::badGateway(if apiMsg.is_empty() {
                format!("Notion API 返回异常状态 {status}")
            } else {
                format!("Notion API 错误 ({status})：{apiMsg}")
            }),
        });
    }

    Err(WorkError::new(
        429,
        "RATE_LIMITED",
        "Notion API 限流重试耗尽，请稍后重试",
    ))
}

fn plainTextFromRichText(arr: &[Value]) -> String {
    let mut out = String::new();
    for item in arr {
        if let Some(pt) = item.get("plain_text").and_then(Value::as_str) {
            out.push_str(pt);
        } else if let Some(c) = item
            .get("text")
            .and_then(|t| t.get("content"))
            .and_then(Value::as_str)
        {
            out.push_str(c);
        }
    }
    out
}

fn extractPageTitle(obj: &Value) -> String {
    if let Some(props) = obj.get("properties").and_then(Value::as_object) {
        for prop in props.values() {
            if prop.get("type").and_then(Value::as_str) == Some("title")
                && let Some(arr) = prop.get("title").and_then(Value::as_array)
            {
                let text = sanitizeTitle(&plainTextFromRichText(arr));
                if !text.is_empty() {
                    return text;
                }
            }
        }
    }
    if let Some(arr) = obj.get("title").and_then(Value::as_array) {
        let text = sanitizeTitle(&plainTextFromRichText(arr));
        if !text.is_empty() {
            return text;
        }
    }
    "未命名页面".to_owned()
}

fn isTrashed(obj: &Value) -> bool {
    obj.get("in_trash").and_then(Value::as_bool).unwrap_or(false)
        || obj.get("archived").and_then(Value::as_bool).unwrap_or(false)
}

fn parentPageNotionId(parent: Option<&Value>) -> Option<String> {
    let p = parent?.as_object()?;
    let kind = p.get("type").and_then(Value::as_str)?;
    match kind {
        "page_id" => p.get("page_id").and_then(Value::as_str).map(normalizeNotionId),
        _ => None,
    }
}

/// 连接 Notion API，校验 Token 并分页发现全部已授权页面与数据库（兼容 `2025-09-03` `data_source` 与旧 `database`）。
pub async fn discoverNotionApiWorkspace(
    remote: &RemoteWorkspaceClient,
    apiBase: &str,
    token: &Zeroizing<String>,
    cancel: &CancellationToken,
) -> WorkResult<NotionApiDiscovery> {
    let me = notionApiRequest(remote, apiBase, Method::GET, "/v1/users/me", token, None, cancel)
        .await?;
    let botName = me
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Notion Integration")
        .to_owned();
    let workspaceName = me
        .get("bot")
        .and_then(|b| b.get("workspace_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut rawObjects: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut truncated = false;

    for pageIdx in 0..maxSearchPages {
        let mut body = serde_json::Map::new();
        body.insert("page_size".to_owned(), json!(100));
        if let Some(ref c) = cursor {
            body.insert("start_cursor".to_owned(), json!(c));
        }
        let resp = notionApiRequest(
            remote,
            apiBase,
            Method::POST,
            "/v1/search",
            token,
            Some(&Value::Object(body)),
            cancel,
        )
        .await?;

        if let Some(results) = resp.get("results").and_then(Value::as_array) {
            for item in results {
                if !isTrashed(item) {
                    rawObjects.push(item.clone());
                }
            }
        }
        let hasMore = resp
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let nextCursor = resp
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if hasMore && nextCursor.is_some() {
            if pageIdx + 1 >= maxSearchPages {
                truncated = true;
                break;
            }
            cursor = nextCursor;
        } else {
            break;
        }
    }

    let mut dataSourceIds = HashSet::new();
    let mut databaseIds = HashSet::new();
    let mut dbContainerToDataSource = HashMap::new();
    let mut warnings = Vec::new();
    if truncated {
        warnings.push("Notion 授权对象超过 1000 个，当前仅展示前 1000 项".to_owned());
    }

    // 先收集所有 data_source 与 database 对象 ID，用于过滤属于数据库行的 page
    for obj in &rawObjects {
        let objType = obj.get("object").and_then(Value::as_str).unwrap_or("");
        let Some(rawId) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let nid = normalizeNotionId(rawId);
        if objType == "data_source" {
            dataSourceIds.insert(nid.clone());
            if let Some(dbId) = obj
                .get("parent")
                .and_then(|p| p.get("database_id"))
                .and_then(Value::as_str)
                .map(normalizeNotionId)
            {
                databaseIds.insert(dbId.clone());
                dbContainerToDataSource
                    .entry(dbId)
                    .or_insert_with(|| rawId.to_owned());
            }
        } else if objType == "database" {
            databaseIds.insert(nid);
        }
    }

    // 构建未排序的发现项（过滤已属于已知数据库的行页面，避免预览列表重复）
    let mut itemsByNid: HashMap<String, DiscoveredApiItem> = HashMap::new();
    for obj in &rawObjects {
        let objType = obj.get("object").and_then(Value::as_str).unwrap_or("");
        let Some(rawId) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let nid = normalizeNotionId(rawId);
        if nid.is_empty() || itemsByNid.contains_key(&nid) {
            continue;
        }

        match objType {
            "page" => {
                // 若该页面是某个已知 data_source 或 database 的行记录，归入数据库处理
                if let Some(p) = obj.get("parent").and_then(Value::as_object) {
                    let pType = p.get("type").and_then(Value::as_str).unwrap_or("");
                    if pType == "data_source_id"
                        && p.get("data_source_id")
                            .and_then(Value::as_str)
                            .map(normalizeNotionId)
                            .is_some_and(|id| dataSourceIds.contains(&id))
                    {
                        continue;
                    }
                    if pType == "database_id"
                        && p.get("database_id")
                            .and_then(Value::as_str)
                            .map(normalizeNotionId)
                            .is_some_and(|id| databaseIds.contains(&id))
                    {
                        continue;
                    }
                }
                let title = extractPageTitle(obj);
                let parentNid = parentPageNotionId(obj.get("parent"));
                itemsByNid.insert(
                    nid.clone(),
                    DiscoveredApiItem {
                        id: format!("api-page-{nid}"),
                        notionId: nid,
                        rawObjectId: rawId.to_owned(),
                        parentId: parentNid.map(|p| format!("api-page-{p}")),
                        isDatabase: false,
                        isDataSource: false,
                        databaseContainerId: None,
                        title,
                        displayPath: String::new(),
                        url: obj.get("url").and_then(Value::as_str).map(str::to_owned),
                        lastEditedAt: obj
                            .get("last_edited_time")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        suggestedTodo: false,
                        columns: Vec::new(),
                    },
                );
            }
            "data_source" | "database" => {
                let isDataSource = objType == "data_source";
                let title = extractPageTitle(obj);
                let parentVal = if isDataSource {
                    obj.get("database_parent").or_else(|| obj.get("parent"))
                } else {
                    obj.get("parent")
                };
                let parentNid = parentPageNotionId(parentVal);
                let mut columns = Vec::new();
                let mut hasStatusType = false;
                if let Some(props) = obj.get("properties").and_then(Value::as_object) {
                    for (colName, schema) in props {
                        columns.push(colName.clone());
                        if matches!(
                            schema.get("type").and_then(Value::as_str),
                            Some("status" | "checkbox")
                        ) {
                            hasStatusType = true;
                        }
                    }
                }
                columns.sort();
                let suggestedTodo = looksLikeTodoColumns(&columns, hasStatusType);
                let containerId = if isDataSource {
                    obj.get("parent")
                        .and_then(|p| p.get("database_id"))
                        .and_then(Value::as_str)
                        .map(normalizeNotionId)
                } else {
                    Some(nid.clone())
                };
                itemsByNid.insert(
                    nid.clone(),
                    DiscoveredApiItem {
                        id: format!("api-db-{nid}"),
                        notionId: nid,
                        rawObjectId: rawId.to_owned(),
                        parentId: parentNid.map(|p| format!("api-page-{p}")),
                        isDatabase: true,
                        isDataSource,
                        databaseContainerId: containerId,
                        title,
                        displayPath: String::new(),
                        url: obj.get("url").and_then(Value::as_str).map(str::to_owned),
                        lastEditedAt: obj
                            .get("last_edited_time")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        suggestedTodo,
                        columns,
                    },
                );
            }
            _ => {}
        }
    }

    // 清理指向未授权父页面的悬挂 parentId，并按拓扑顺序排列并生成 displayPath
    let validIds: HashSet<String> = itemsByNid.values().map(|i| i.id.clone()).collect();
    let titleById: HashMap<String, String> = itemsByNid
        .values()
        .map(|i| (i.id.clone(), i.title.clone()))
        .collect();
    let parentById: HashMap<String, Option<String>> = itemsByNid
        .values()
        .map(|i| {
            let pid = i.parentId.clone().filter(|p| validIds.contains(p));
            (i.id.clone(), pid)
        })
        .collect();

    let mut items: Vec<DiscoveredApiItem> = itemsByNid.into_values().collect();
    for item in &mut items {
        item.parentId = parentById.get(&item.id).cloned().flatten();
        let mut chain = vec![item.title.clone()];
        let mut cur = item.parentId.clone();
        let mut guard = HashSet::new();
        while let Some(pid) = cur {
            if !guard.insert(pid.clone()) {
                break;
            }
            if let Some(t) = titleById.get(&pid) {
                chain.push(t.clone());
            }
            cur = parentById.get(&pid).cloned().flatten();
        }
        chain.reverse();
        item.displayPath = chain.join(" / ");
    }

    let sorted = topoSortApiItems(items);
    if sorted.is_empty() {
        warnings.push(
            "该集成目前没有可读取的页面或数据库；请在 Notion 目标页面右上角「··· → Connections」中添加此集成后重试"
                .to_owned(),
        );
    }

    Ok(NotionApiDiscovery {
        botName,
        workspaceName,
        items: sorted,
        dataSourceIds,
        dbContainerToDataSource,
        truncated,
        warnings,
    })
}

fn topoSortApiItems(items: Vec<DiscoveredApiItem>) -> Vec<DiscoveredApiItem> {
    let mut childrenByParent: HashMap<Option<String>, Vec<DiscoveredApiItem>> = HashMap::new();
    for item in items {
        childrenByParent
            .entry(item.parentId.clone())
            .or_default()
            .push(item);
    }
    for group in childrenByParent.values_mut() {
        group.sort_by(|a, b| a.isDatabase.cmp(&b.isDatabase).then_with(|| a.title.cmp(&b.title)));
    }
    let mut out = Vec::new();
    let mut visited = HashSet::new();
    fn dfs(
        parent: Option<String>,
        map: &mut HashMap<Option<String>, Vec<DiscoveredApiItem>>,
        visited: &mut HashSet<String>,
        out: &mut Vec<DiscoveredApiItem>,
    ) {
        if let Some(children) = map.remove(&parent) {
            for item in children {
                let id = item.id.clone();
                if visited.insert(id.clone()) {
                    out.push(item);
                    dfs(Some(id), map, visited, out);
                }
            }
        }
    }
    dfs(None, &mut childrenByParent, &mut visited, &mut out);
    for (_, rest) in childrenByParent {
        for item in rest {
            if visited.insert(item.id.clone()) {
                out.push(item);
            }
        }
    }
    out
}

/// 查询 Notion Data Source 或旧版 Database 下的全部行（上限 500 行）。
pub async fn queryNotionDatabaseRows(
    remote: &RemoteWorkspaceClient,
    apiBase: &str,
    token: &Zeroizing<String>,
    item: &DiscoveredApiItem,
    warnings: &mut Vec<String>,
    cancel: &CancellationToken,
) -> WorkResult<(Vec<String>, Vec<NotionApiDbRow>)> {
    let encodedId = encodePathSegment(&item.rawObjectId);
    let endpoint = if item.isDataSource {
        format!("/v1/data_sources/{encodedId}/query")
    } else {
        format!("/v1/databases/{encodedId}/query")
    };

    let mut rawRows: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;

    for pageIdx in 0..maxDatabaseQueryPages {
        let mut body = serde_json::Map::new();
        body.insert("page_size".to_owned(), json!(100));
        if let Some(ref c) = cursor {
            body.insert("start_cursor".to_owned(), json!(c));
        }
        let resp = notionApiRequest(
            remote,
            apiBase,
            Method::POST,
            &endpoint,
            token,
            Some(&Value::Object(body)),
            cancel,
        )
        .await?;

        if let Some(results) = resp.get("results").and_then(Value::as_array) {
            for r in results {
                if !isTrashed(r) {
                    rawRows.push(r.clone());
                }
            }
        }
        let hasMore = resp
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let nextCursor = resp
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if hasMore && nextCursor.is_some() {
            if pageIdx + 1 >= maxDatabaseQueryPages {
                warnings.push(format!(
                    "数据库「{}」行数超过 500 行，已截断导入前 500 行",
                    item.title
                ));
                break;
            }
            cursor = nextCursor;
        } else {
            break;
        }
    }

    let mut columnOrder = Vec::new();
    let mut seenCols = HashSet::new();
    // 优先把标题列放在第一列
    if let Some(first) = rawRows.first()
        && let Some(props) = first.get("properties").and_then(Value::as_object)
    {
        for (name, prop) in props {
            if prop.get("type").and_then(Value::as_str) == Some("title") && seenCols.insert(name.clone()) {
                columnOrder.push(name.clone());
            }
        }
        let mut others: Vec<String> = props
            .keys()
            .filter(|k| !seenCols.contains(*k))
            .cloned()
            .collect();
        others.sort();
        for name in others {
            if seenCols.insert(name.clone()) {
                columnOrder.push(name);
            }
        }
    }
    for col in &item.columns {
        if seenCols.insert(col.clone()) {
            columnOrder.push(col.clone());
        }
    }

    let mut rows = Vec::with_capacity(rawRows.len());
    for raw in rawRows {
        let Some(pageId) = raw.get("id").and_then(Value::as_str) else {
            continue;
        };
        let notionId = normalizeNotionId(pageId);
        let title = extractPageTitle(&raw);
        let mut cells = HashMap::new();
        let mut statusValue = None;
        let mut priorityValue = None;
        let mut tags = Vec::new();
        let mut dueAt = None;

        if let Some(props) = raw.get("properties").and_then(Value::as_object) {
            for (name, prop) in props {
                let text = formatPropertyValue(prop);
                let pType = prop.get("type").and_then(Value::as_str).unwrap_or("");
                let nameLower = name.trim().to_ascii_lowercase();

                if pType == "status"
                    || (statusValue.is_none()
                        && (pType == "checkbox"
                            || nameLower.contains("status")
                            || nameLower.contains("状态")
                            || nameLower == "done"
                            || nameLower.contains("进度")))
                {
                    if !text.is_empty() {
                        statusValue = Some(text.clone());
                    }
                } else if priorityValue.is_none()
                    && (nameLower.contains("priority")
                        || nameLower.contains("优先级")
                        || nameLower.contains("紧急"))
                {
                    if !text.is_empty() {
                        priorityValue = Some(text.clone());
                    }
                } else if pType == "multi_select" {
                    if let Some(arr) = prop.get("multi_select").and_then(Value::as_array) {
                        for opt in arr {
                            if let Some(n) = opt.get("name").and_then(Value::as_str) {
                                let t = n.trim();
                                if !t.is_empty() && !tags.iter().any(|x| x == t) {
                                    tags.push(t.chars().take(40).collect());
                                }
                            }
                        }
                    }
                } else if pType == "date" && dueAt.is_none()
                    && let Some(start) = prop
                        .get("date")
                        .and_then(|d| d.get("start"))
                        .and_then(Value::as_str)
                {
                    dueAt = parseDueDateMs(start);
                }

                cells.insert(name.clone(), text);
            }
        }

        rows.push(NotionApiDbRow {
            pageId: pageId.to_owned(),
            notionId,
            title,
            url: raw.get("url").and_then(Value::as_str).map(str::to_owned),
            lastEditedAt: raw
                .get("last_edited_time")
                .and_then(Value::as_str)
                .map(str::to_owned),
            cells,
            statusValue,
            priorityValue,
            tags,
            dueAt,
        });
    }

    Ok((columnOrder, rows))
}

fn formatPropertyValue(prop: &Value) -> String {
    let pType = prop.get("type").and_then(Value::as_str).unwrap_or("");
    match pType {
        "title" => prop
            .get("title")
            .and_then(Value::as_array)
            .map(|a| plainTextFromRichText(a))
            .unwrap_or_default(),
        "rich_text" => prop
            .get("rich_text")
            .and_then(Value::as_array)
            .map(|a| plainTextFromRichText(a))
            .unwrap_or_default(),
        "number" => prop
            .get("number")
            .and_then(|v| match v {
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .unwrap_or_default(),
        "select" => prop
            .get("select")
            .and_then(|s| s.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        "status" => prop
            .get("status")
            .and_then(|s| s.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        "multi_select" => prop
            .get("multi_select")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.get("name").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default(),
        "date" => prop
            .get("date")
            .and_then(Value::as_object)
            .map(|d| {
                let start = d.get("start").and_then(Value::as_str).unwrap_or("");
                match d.get("end").and_then(Value::as_str) {
                    Some(end) if !end.is_empty() => format!("{start} → {end}"),
                    _ => start.to_owned(),
                }
            })
            .unwrap_or_default(),
        "checkbox" => {
            if prop.get("checkbox").and_then(Value::as_bool).unwrap_or(false) {
                "Yes".to_owned()
            } else {
                "No".to_owned()
            }
        }
        "url" => prop
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        "email" => prop
            .get("email")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        "phone_number" => prop
            .get("phone_number")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        "people" => prop
            .get("people")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|u| u.get("name").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default(),
        "created_time" => prop
            .get("created_time")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        "last_edited_time" => prop
            .get("last_edited_time")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        "unique_id" => prop
            .get("unique_id")
            .and_then(Value::as_object)
            .map(|u| {
                let num = u
                    .get("number")
                    .and_then(Value::as_i64)
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                match u.get("prefix").and_then(Value::as_str) {
                    Some(prefix) if !prefix.is_empty() => format!("{prefix}-{num}"),
                    _ => num,
                }
            })
            .unwrap_or_default(),
        "formula" => prop
            .get("formula")
            .map(|f| {
                let ft = f.get("type").and_then(Value::as_str).unwrap_or("");
                match ft {
                    "string" => f.get("string").and_then(Value::as_str).unwrap_or("").to_owned(),
                    "number" => f
                        .get("number")
                        .map(|n| n.to_string())
                        .unwrap_or_default(),
                    "boolean" => f
                        .get("boolean")
                        .and_then(Value::as_bool)
                        .map(|b| if b { "Yes" } else { "No" })
                        .unwrap_or("")
                        .to_owned(),
                    "date" => f
                        .get("date")
                        .and_then(|d| d.get("start"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    _ => String::new(),
                }
            })
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// 富文本转 GFM Markdown：把加粗/斜体/删除线标记外侧的前后空格移出，防止 Markdown 渲染失效。
pub fn renderRichTextMd(
    arr: &[Value],
    pageLinkMap: &HashMap<String, (String, String)>,
    dbContainerToDataSource: &HashMap<String, String>,
) -> String {
    let mut out = String::new();
    for rt in arr {
        let rtType = rt.get("type").and_then(Value::as_str).unwrap_or("text");
        let plain = rt.get("plain_text").and_then(Value::as_str).unwrap_or("");

        if rtType == "equation" {
            let expr = rt
                .get("equation")
                .and_then(|e| e.get("expression"))
                .and_then(Value::as_str)
                .unwrap_or(plain);
            out.push('$');
            out.push_str(expr);
            out.push('$');
            continue;
        }
        if rtType == "mention"
            && let Some(mention) = rt.get("mention").and_then(Value::as_object)
        {
            match mention.get("type").and_then(Value::as_str).unwrap_or("") {
                "page" => {
                    if let Some(pid) = mention
                        .get("page")
                        .and_then(|p| p.get("id"))
                        .and_then(Value::as_str)
                        .map(normalizeNotionId)
                        && let Some((title, url)) = pageLinkMap.get(&pid)
                    {
                        let label = if plain.trim().is_empty() { title } else { plain };
                        out.push_str(&format!("[{label}]({url})"));
                        continue;
                    }
                }
                "database" => {
                    if let Some(did) = mention
                        .get("database")
                        .and_then(|d| d.get("id"))
                        .and_then(Value::as_str)
                        .map(normalizeNotionId)
                    {
                        let resolvedDid = dbContainerToDataSource
                            .get(&did)
                            .map(|s| normalizeNotionId(s))
                            .unwrap_or(did);
                        if let Some((title, url)) = pageLinkMap.get(&resolvedDid) {
                            let label = if plain.trim().is_empty() { title } else { plain };
                            out.push_str(&format!("[{label}]({url})"));
                            continue;
                        }
                    }
                }
                "date" => {
                    if let Some(d) = mention.get("date").and_then(Value::as_object) {
                        let start = d.get("start").and_then(Value::as_str).unwrap_or("");
                        match d.get("end").and_then(Value::as_str) {
                            Some(end) if !end.is_empty() => {
                                out.push_str(&format!("{start} → {end}"));
                            }
                            _ => out.push_str(start),
                        }
                        continue;
                    }
                }
                "user" => {
                    let name = if plain.trim().is_empty() { "用户" } else { plain };
                    out.push('@');
                    out.push_str(name);
                    continue;
                }
                _ => {}
            }
        }

        if plain.is_empty() {
            continue;
        }
        let ann = rt.get("annotations");
        let isCode = ann
            .and_then(|a| a.get("code"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let isBold = ann
            .and_then(|a| a.get("bold"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let isItalic = ann
            .and_then(|a| a.get("italic"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let isStrike = ann
            .and_then(|a| a.get("strikethrough"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let href = rt
            .get("href")
            .and_then(Value::as_str)
            .or_else(|| {
                rt.get("text")
                    .and_then(|t| t.get("link"))
                    .and_then(|l| l.get("url"))
                    .and_then(Value::as_str)
            })
            .filter(|s| !s.is_empty());

        if isCode {
            let escaped = plain.replace('`', "\\`");
            let codeSpan = format!("`{escaped}`");
            if let Some(url) = href {
                out.push_str(&format!("[{codeSpan}]({url})"));
            } else {
                out.push_str(&codeSpan);
            }
            continue;
        }

        let leadLen = plain.len() - plain.trim_start().len();
        let trailStart = plain.trim_end().len();
        if leadLen >= trailStart {
            out.push_str(plain);
            continue;
        }
        let lead = &plain[..leadLen];
        let trail = &plain[trailStart..];
        let mut core = plain[leadLen..trailStart].to_owned();
        if isBold {
            core = format!("**{core}**");
        }
        if isItalic {
            core = format!("*{core}*");
        }
        if isStrike {
            core = format!("~~{core}~~");
        }
        if let Some(url) = href {
            core = format!("[{core}]({url})");
        }
        out.push_str(lead);
        out.push_str(&core);
        out.push_str(trail);
    }
    out
}

pub struct BlockRenderContext<'a> {
    pub remote: &'a RemoteWorkspaceClient,
    pub apiBase: &'a str,
    pub token: &'a Zeroizing<String>,
    pub pageLinkMap: &'a HashMap<String, (String, String)>,
    pub dbContainerToDataSource: &'a HashMap<String, String>,
    pub importAttachments: bool,
    pub canUploadAttachments: bool,
    pub pendingUploads: &'a mut Vec<PendingRemoteAttachment>,
    pub downloadedAttachmentBytes: usize,
    pub warnings: &'a mut Vec<String>,
    pub visitedBlocks: HashSet<String>,
}

#[derive(Debug, Clone)]
pub struct PendingRemoteAttachment {
    pub placeholder: String,
    pub alt: String,
    pub isImage: bool,
    pub fileName: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

async fn fetchBlockChildren(
    remote: &RemoteWorkspaceClient,
    apiBase: &str,
    token: &Zeroizing<String>,
    blockId: &str,
    cancel: &CancellationToken,
) -> WorkResult<Vec<Value>> {
    let mut blocks = Vec::new();
    let mut cursor: Option<String> = None;

    let encodedBlockId = encodePathSegment(blockId);
    for _ in 0..maxBlockPagesPerNode {
        let path = match cursor {
            Some(ref c) => {
                let encodedCursor = encodePathSegment(c);
                format!("/v1/blocks/{encodedBlockId}/children?page_size=100&start_cursor={encodedCursor}")
            }
            None => format!("/v1/blocks/{encodedBlockId}/children?page_size=100"),
        };
        let resp =
            notionApiRequest(remote, apiBase, Method::GET, &path, token, None, cancel).await?;
        if let Some(arr) = resp.get("results").and_then(Value::as_array) {
            blocks.extend(arr.iter().cloned());
        }
        let hasMore = resp
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let nextCursor = resp
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if hasMore && nextCursor.is_some() {
            cursor = nextCursor;
        } else {
            break;
        }
    }
    Ok(blocks)
}

fn extractFileBlockUrl(obj: &Value) -> (Option<String>, String) {
    let fType = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let url = match fType {
        "file" => obj
            .get("file")
            .and_then(|f| f.get("url"))
            .and_then(Value::as_str),
        "external" => obj
            .get("external")
            .and_then(|e| e.get("url"))
            .and_then(Value::as_str),
        _ => None,
    }
    .map(str::to_owned);
    let nameHint = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            url.as_deref()
                .and_then(|u| u.split('?').next())
                .and_then(|u| u.rsplit('/').next())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "notionFile".to_owned());
    (url, nameHint)
}

fn indentMultiline(text: &str, prefix: &str) -> String {
    text.lines()
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("{prefix}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 递归拉取 Notion 页面块并转为兼容 Tiptap 与公开页的 GFM Markdown。
pub fn renderBlocksToMarkdown<'a, 'b>(
    ctx: &'b mut BlockRenderContext<'a>,
    blockId: &'b str,
    depth: usize,
    cancel: &'b CancellationToken,
) -> Pin<Box<dyn Future<Output = WorkResult<String>> + Send + 'b>> {
    Box::pin(async move {
        if depth > maxBlockDepth {
            ctx.warnings
                .push("部分 Notion 块嵌套层级超过 10 层，深层内容已折叠跳过".to_owned());
            return Ok(String::new());
        }
        let normId = normalizeNotionId(blockId);
        if !ctx.visitedBlocks.insert(normId) {
            return Ok(String::new());
        }

        let blocks =
            fetchBlockChildren(ctx.remote, ctx.apiBase, ctx.token, blockId, cancel).await?;
        let mut out: Vec<String> = Vec::new();
        let mut numberedIndex = 0usize;

        for block in blocks {
            if cancel.is_cancelled() {
                return Err(WorkError::cancelled());
            }
            if isTrashed(&block) {
                continue;
            }
            let bType = block.get("type").and_then(Value::as_str).unwrap_or("");
            let bId = block.get("id").and_then(Value::as_str).unwrap_or("");
            let hasChildren = block
                .get("has_children")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let data = block.get(bType).unwrap_or(&Value::Null);

            if bType != "numbered_list_item" {
                numberedIndex = 0;
            }

            let richText = |d: &Value,
                            key: &str,
                            map: &HashMap<String, (String, String)>,
                            dbMap: &HashMap<String, String>| {
                d.get(key)
                    .and_then(Value::as_array)
                    .map(|a| renderRichTextMd(a, map, dbMap))
                    .unwrap_or_default()
            };

            match bType {
                "paragraph" => {
                    let text = richText(data, "rich_text", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    if !text.is_empty() {
                        out.push(text);
                    }
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            out.push(sub);
                        }
                    }
                }
                "heading_1" | "heading_2" | "heading_3" => {
                    let prefix = match bType {
                        "heading_1" => "#",
                        "heading_2" => "##",
                        _ => "###",
                    };
                    let text = richText(data, "rich_text", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    if !text.is_empty() {
                        out.push(format!("{prefix} {text}"));
                    }
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            out.push(sub);
                        }
                    }
                }
                "bulleted_list_item" => {
                    let text = richText(data, "rich_text", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    let mut entry = format!("- {text}");
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            entry.push('\n');
                            entry.push_str(&indentMultiline(&sub, "  "));
                        }
                    }
                    out.push(entry);
                }
                "numbered_list_item" => {
                    numberedIndex += 1;
                    let text = richText(data, "rich_text", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    let mut entry = format!("{numberedIndex}. {text}");
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            entry.push('\n');
                            entry.push_str(&indentMultiline(&sub, "   "));
                        }
                    }
                    out.push(entry);
                }
                "to_do" => {
                    let checked = data
                        .get("checked")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let text = richText(data, "rich_text", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    let mark = if checked { "x" } else { " " };
                    let mut entry = format!("- [{mark}] {text}");
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            entry.push('\n');
                            entry.push_str(&indentMultiline(&sub, "  "));
                        }
                    }
                    out.push(entry);
                }
                "toggle" => {
                    // 使用标准 GFM 粗体标题 + 缩进子内容，避免 Tiptap 丢失原生 <details> 标签
                    let text = richText(data, "rich_text", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    let mut entry = if text.is_empty() {
                        "**展开内容**".to_owned()
                    } else {
                        format!("**{text}**")
                    };
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            entry.push('\n');
                            entry.push_str(&indentMultiline(&sub, "> "));
                        }
                    }
                    out.push(entry);
                }
                "quote" | "callout" => {
                    let text = richText(data, "rich_text", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    let mut bodyParts = Vec::new();
                    if !text.is_empty() {
                        bodyParts.push(text);
                    }
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            bodyParts.push(sub);
                        }
                    }
                    let joined = bodyParts.join("\n\n");
                    if !joined.is_empty() {
                        out.push(
                            joined
                                .lines()
                                .map(|l| if l.is_empty() { ">".to_owned() } else { format!("> {l}") })
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                    }
                }
                "code" => {
                    let langRaw = data
                        .get("language")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    let lang = if langRaw.eq_ignore_ascii_case("plain text") {
                        ""
                    } else {
                        langRaw
                    };
                    let codeText = data
                        .get("rich_text")
                        .and_then(Value::as_array)
                        .map(|a| plainTextFromRichText(a))
                        .unwrap_or_default();
                    out.push(format!("```{lang}\n{codeText}\n```"));
                }
                "equation" => {
                    let expr = data
                        .get("expression")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !expr.is_empty() {
                        out.push(format!("$$\n{expr}\n$$"));
                    }
                }
                "divider" => {
                    out.push("---".to_owned());
                }
                "table" => {
                    if hasChildren && !bId.is_empty() {
                        let rowBlocks =
                            fetchBlockChildren(ctx.remote, ctx.apiBase, ctx.token, bId, cancel)
                                .await?;
                        let mut tableRows: Vec<Vec<String>> = Vec::new();
                        for rb in rowBlocks {
                            if rb.get("type").and_then(Value::as_str) != Some("table_row") {
                                continue;
                            }
                            if let Some(cells) = rb
                                .get("table_row")
                                .and_then(|r| r.get("cells"))
                                .and_then(Value::as_array)
                            {
                                let row = cells
                                    .iter()
                                    .map(|cell| {
                                        cell.as_array()
                                            .map(|a| {
                                                escapeTableCell(&renderRichTextMd(
                                                    a,
                                                    ctx.pageLinkMap,
                                                    ctx.dbContainerToDataSource,
                                                ))
                                            })
                                            .unwrap_or_default()
                                    })
                                    .collect::<Vec<_>>();
                                tableRows.push(row);
                            }
                        }
                        if !tableRows.is_empty() {
                            let colCount = tableRows.iter().map(Vec::len).max().unwrap_or(1);
                            let mut mdLines = Vec::with_capacity(tableRows.len() + 1);
                            let padRow = |r: &[String]| {
                                (0..colCount)
                                    .map(|i| r.get(i).map(String::as_str).unwrap_or(""))
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            };
                            mdLines.push(format!("| {} |", padRow(&tableRows[0])));
                            mdLines.push(format!(
                                "| {} |",
                                vec!["---"; colCount].join(" | ")
                            ));
                            for r in tableRows.iter().skip(1) {
                                mdLines.push(format!("| {} |", padRow(r)));
                            }
                            out.push(mdLines.join("\n"));
                        }
                    }
                }
                "image" | "file" | "pdf" | "video" | "audio" => {
                    let (maybeUrl, fileNameHint) = extractFileBlockUrl(data);
                    let caption = richText(data, "caption", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                    let label = if !caption.is_empty() {
                        caption
                    } else {
                        fileNameHint.clone()
                    };
                    let isNotionHosted = data.get("type").and_then(Value::as_str) == Some("file");

                    if let Some(ref url) = maybeUrl {
                        let remainingPageBudget =
                            maxPageAttachmentTotalBytes.saturating_sub(ctx.downloadedAttachmentBytes);
                        let shouldTryDownload = ctx.importAttachments
                            && ctx.canUploadAttachments
                            && matches!(bType, "image" | "file" | "pdf")
                            && remainingPageBudget > 0;
                        if shouldTryDownload {
                            let fetchLimit = maxNotionAttachmentBytes.min(remainingPageBudget);
                            match ctx
                                .remote
                                .downloadPublicResource(
                                    url,
                                    apiRequestTimeout,
                                    fetchLimit,
                                    cancel,
                                )
                                .await
                            {
                                Ok((status, bytes, ct)) if (200..300).contains(&status) => {
                                    if let Some((safeName, safeMime)) =
                                        classifySafeAttachment(&fileNameHint, ct.as_deref(), &bytes)
                                    {
                                        ctx.downloadedAttachmentBytes = ctx
                                            .downloadedAttachmentBytes
                                            .saturating_add(bytes.len());
                                        let placeholder = format!(
                                            "__CODA_NOTION_ATT_{}__",
                                            ctx.pendingUploads.len()
                                        );
                                        let isImg = bType == "image" && isImageMime(safeMime);
                                        ctx.pendingUploads.push(PendingRemoteAttachment {
                                            placeholder: placeholder.clone(),
                                            alt: label.clone(),
                                            isImage: isImg,
                                            fileName: safeName,
                                            mime: safeMime,
                                            bytes,
                                        });
                                        if isImg {
                                            out.push(format!("![{label}]({placeholder})"));
                                        } else {
                                            out.push(format!("[{label}]({placeholder})"));
                                        }
                                        continue;
                                    } else {
                                        ctx.warnings.push(format!(
                                            "跳过不受支持或超限的 Notion 附件「{label}」"
                                        ));
                                    }
                                }
                                Ok((status, _, _)) => {
                                    ctx.warnings.push(format!(
                                        "下载 Notion 附件「{label}」失败（HTTP {status}），已保留链接降级"
                                    ));
                                }
                                Err(err) => {
                                    if err.isCancelled() || cancel.is_cancelled() {
                                        return Err(WorkError::cancelled());
                                    }
                                    ctx.warnings.push(format!(
                                        "下载 Notion 附件「{label}」失败（{}），已保留链接降级",
                                        err.message
                                    ));
                                }
                            }
                        } else if ctx.importAttachments
                            && ctx.canUploadAttachments
                            && matches!(bType, "image" | "file" | "pdf")
                            && remainingPageBudget == 0
                        {
                            ctx.warnings.push(format!(
                                "单页附件总体积超过 64 MiB 上限，已跳过转存「{label}」"
                            ));
                        } else if isNotionHosted && !ctx.canUploadAttachments {
                            ctx.warnings.push(format!(
                                "当前在线空间未启用 R2，无法转存 Notion 托管附件「{label}」（Notion 原始链接将在 1 小时后过期）"
                            ));
                        }

                        // 降级：保留外链或明确提示
                        if isNotionHosted {
                            out.push(format!("> [Notion 附件未转存：{label}]"));
                        } else if bType == "image" {
                            out.push(format!("![{label}]({url})"));
                        } else {
                            out.push(format!("[{label}]({url})"));
                        }
                    }
                }
                "bookmark" | "embed" | "link_preview" => {
                    if let Some(url) = data.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        let caption = richText(data, "caption", ctx.pageLinkMap, ctx.dbContainerToDataSource);
                        let label = if caption.is_empty() { url } else { &caption };
                        out.push(format!("[{label}]({url})"));
                    }
                }
                "child_page" => {
                    let title = data
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("子页面");
                    let nid = normalizeNotionId(bId);
                    if let Some((_, url)) = ctx.pageLinkMap.get(&nid) {
                        out.push(format!("- [{title}]({url})"));
                    }
                }
                "child_database" => {
                    let title = data
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("子数据库");
                    let nid = normalizeNotionId(bId);
                    let resolvedNid = ctx
                        .dbContainerToDataSource
                        .get(&nid)
                        .map(|s| normalizeNotionId(s))
                        .unwrap_or(nid);
                    if let Some((_, url)) = ctx.pageLinkMap.get(&resolvedNid) {
                        out.push(format!("- [{title}]({url})"));
                    }
                }
                "link_to_page" => {
                    let targetNid = data
                        .get("page_id")
                        .and_then(Value::as_str)
                        .map(normalizeNotionId)
                        .or_else(|| {
                            data.get("database_id")
                                .and_then(Value::as_str)
                                .map(normalizeNotionId)
                                .map(|nid| {
                                    ctx.dbContainerToDataSource
                                        .get(&nid)
                                        .map(|s| normalizeNotionId(s))
                                        .unwrap_or(nid)
                                })
                        });
                    if let Some(nid) = targetNid
                        && let Some((title, url)) = ctx.pageLinkMap.get(&nid)
                    {
                        out.push(format!("[{title}]({url})"));
                    }
                }
                "column_list" | "column" => {
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            out.push(sub);
                        }
                    }
                }
                "synced_block" => {
                    let sourceId = data
                        .get("synced_from")
                        .and_then(|s| s.get("block_id"))
                        .and_then(Value::as_str)
                        .unwrap_or(bId);
                    if !sourceId.is_empty() {
                        match renderBlocksToMarkdown(ctx, sourceId, depth + 1, cancel).await {
                            Ok(sub) if !sub.is_empty() => out.push(sub),
                            Ok(_) => {}
                            Err(err) if err.isCancelled() || cancel.is_cancelled() => {
                                return Err(WorkError::cancelled());
                            }
                            Err(_) => {}
                        }
                    }
                }
                "table_of_contents" | "breadcrumb" | "unsupported" => {}
                _ => {
                    if hasChildren && !bId.is_empty() {
                        let sub = renderBlocksToMarkdown(ctx, bId, depth + 1, cancel).await?;
                        if !sub.is_empty() {
                            out.push(sub);
                        }
                    }
                }
            }
        }

        Ok(out.join("\n\n"))
    })
}
