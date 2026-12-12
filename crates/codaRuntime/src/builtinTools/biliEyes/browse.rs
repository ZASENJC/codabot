//! 推荐、热门、分区榜与关键词查询。所有列表只转换要返回的视频卡片。
use super::*;

fn stripHtmlTags(raw: &str) -> String {
    static tagRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"<[^>]+>").expect("static tag regex"));
    tagRe
        .replace_all(raw, "")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_owned()
}

fn normalizeVideoCard(raw: &Value) -> Value {
    let bvid = raw["bvid"].as_str().unwrap_or("");
    let aid = raw["aid"]
        .as_i64()
        .or_else(|| raw["id"].as_i64())
        .unwrap_or(0);
    let title = raw["title"].as_str().map(stripHtmlTags).unwrap_or_default();
    let author = raw["owner"]["name"]
        .as_str()
        .or_else(|| raw["author"].as_str())
        .unwrap_or("");
    let mid = raw["owner"]["mid"]
        .as_i64()
        .or_else(|| raw["mid"].as_i64())
        .unwrap_or(0);
    let duration = if raw["duration"].is_number() || raw["duration"].is_string() {
        raw["duration"].clone()
    } else if raw["length"].is_string() || raw["length"].is_number() {
        raw["length"].clone()
    } else {
        json!(0)
    };
    let view = raw["stat"]["view"]
        .as_i64()
        .or_else(|| raw["play"].as_i64())
        .unwrap_or(0);
    let danmaku = raw["stat"]["danmaku"]
        .as_i64()
        .or_else(|| raw["video_review"].as_i64())
        .or_else(|| raw["dm"].as_i64())
        .unwrap_or(0);
    let like = raw["stat"]["like"]
        .as_i64()
        .or_else(|| raw["like"].as_i64());
    let pubdate = raw["pubdate"]
        .as_i64()
        .or_else(|| raw["created"].as_i64())
        .unwrap_or(0);
    let pic = normalizeHttpsUrl(raw["pic"].as_str().unwrap_or(""));
    let mut obj = json!({
        "bvid": bvid,
        "aid": aid,
        "title": title,
        "author": author,
        "mid": mid,
        "duration": duration,
        "view": view,
        "danmaku": danmaku,
        "like": like,
        "pubdate": pubdate,
        "pic": pic,
    });
    if let Some(desc) = raw["desc"].as_str().or_else(|| raw["description"].as_str())
        && !desc.is_empty()
    {
        obj["desc"] = json!(desc);
    }
    if let Some(reason) = raw["rcmd_reason"]["content"].as_str()
        && !reason.is_empty()
    {
        obj["rcmdReason"] = json!(reason);
    }
    obj
}

fn cards(list: &Value, count: i64) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .take(count as usize)
        .map(normalizeVideoCard)
        .collect()
}

impl Api<'_> {
    async fn popularItems(&self, page: i64, count: i64) -> Result<(Vec<Value>, bool), HostFailure> {
        let ps = count.min(30);
        let url = buildUrlWithParams(
            "https://api.bilibili.com/x/web-interface/popular",
            &[("pn", page.to_string()), ("ps", ps.to_string())],
        )?;
        let res = self.json(&url).await?;
        let items = cards(&res["data"]["list"], count);
        Ok((items, res["data"]["no_more"].as_bool().unwrap_or(false)))
    }

    pub(super) async fn popular(&self, page: i64, count: i64) -> Result<Value, HostFailure> {
        let (items, noMore) = self.popularItems(page, count).await?;
        Ok(json!({"source": "popular","page": page,"noMore":noMore,"items":items}))
    }

    pub(super) async fn feed(&self, count: i64) -> Result<Value, HostFailure> {
        if self.handle.is_some()
            && self.status().await?["phase"] == "ready"
            && let Some(items) = self.recommendations(count).await
        {
            return Ok(json!({"source":"personalizedFeed","authenticated":true,"items":items}));
        }
        let (items, _) = self.popularItems(1, count).await?;
        Ok(json!({"source":"popularFallback","authenticated":false,"items":items}))
    }

    async fn recommendations(&self, count: i64) -> Option<Vec<Value>> {
        let query = self
            .signed(&[
                ("ps", count.min(20).to_string()),
                ("fresh_type", "4".to_owned()),
                ("feed_version", "V8".to_owned()),
            ])
            .await
            .ok()?;
        let url =
            format!("https://api.bilibili.com/x/web-interface/wbi/index/top/feed/rcmd?{query}");
        let res = self.json(&url).await.ok()?;
        if res["code"].as_i64() != Some(0) {
            return None;
        }
        let items: Vec<_> = res["data"]["item"]
            .as_array()?
            .iter()
            .filter(|item| item["bvid"].as_str().is_some_and(|s| !s.is_empty()))
            .take(count as usize)
            .map(normalizeVideoCard)
            .collect();
        (!items.is_empty()).then_some(items)
    }

    pub(super) async fn ranking(&self, args: &Args, count: i64) -> Result<Value, HostFailure> {
        let rid = optionalNumber(args, "rid", 0, 1000, "rid 必须是 0 到 1000 的整数")?.unwrap_or(0);
        let url = buildUrlWithParams(
            "https://api.bilibili.com/x/web-interface/ranking/v2",
            &[("rid", rid.to_string()), ("type", "all".to_owned())],
        )?;
        let res = self.json(&url).await?;
        if res["code"].as_i64() != Some(0) {
            return Err(fail(
                502,
                "UPSTREAM_ERROR",
                format!("获取排行榜失败 ({})", res["code"]),
            ));
        }
        let items = cards(&res["data"]["list"], count);
        let mut out = json!({ "rid": rid, "items": items });
        if let Some(note) = res["data"]["note"].as_str().filter(|s| !s.is_empty()) {
            out["note"] = json!(note);
        }
        Ok(out)
    }

    pub(super) async fn search(
        &self,
        args: &Args,
        page: i64,
        count: i64,
    ) -> Result<Value, HostFailure> {
        let Some(keyword) = args
            .get("keyword")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
        else {
            return Err(fail(
                400,
                "INVALID_INPUT",
                "search 必须提供 1 到 200 字符的 keyword",
            ));
        };
        let order = match args.get("order") {
            None => "totalrank",
            Some(Value::String(s)) if searchOrders.contains(&s.as_str()) => s.as_str(),
            Some(_) => return Err(fail(400, "INVALID_INPUT", "无效的搜索排序 order")),
        };
        let ps = count.min(30);
        let signed = self
            .signed(&[
                ("search_type", "video".to_owned()),
                ("keyword", keyword.to_owned()),
                ("order", order.to_owned()),
                ("page", page.to_string()),
                ("page_size", ps.to_string()),
            ])
            .await?;
        let url = format!("https://api.bilibili.com/x/web-interface/wbi/search/type?{signed}");
        let mut res = self.json(&url).await?;
        if res["code"].as_i64() == Some(-412) && self.handle.is_some() {
            res = self.publicJson(&url).await?;
        }
        if res["code"].as_i64() != Some(0) {
            return Err(fail(
                502,
                "UPSTREAM_ERROR",
                format!("搜索视频失败 ({})", res["code"]),
            ));
        }
        let items: Vec<Value> = res["data"]["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["type"].as_str().is_none_or(|t| t == "video"))
            .take(count as usize)
            .map(normalizeVideoCard)
            .collect();
        Ok(json!({
            "keyword": keyword,
            "page": page,
            "order": order,
            "totalResults": res["data"]["numResults"].as_i64().unwrap_or(items.len() as i64),
            "items": items,
        }))
    }

    pub(super) async fn userVideos(
        &self,
        args: &Args,
        page: i64,
        count: i64,
    ) -> Result<Value, HostFailure> {
        let Some(mid) = args.get("mid").and_then(|v| readInt(v, 1, i64::MAX)) else {
            return Err(fail(
                400,
                "INVALID_INPUT",
                "userVideos 需要提供有效的 UP 主 mid",
            ));
        };
        let order = match args.get("order") {
            None => "pubdate",
            Some(Value::String(s)) if matches!(s.as_str(), "pubdate" | "click" | "stow") => {
                s.as_str()
            }
            Some(Value::String(s)) if searchOrders.contains(&s.as_str()) => "pubdate",
            Some(_) => return Err(fail(400, "INVALID_INPUT", "无效的投稿排序 order")),
        };
        let keyword = match args.get("keyword") {
            None => None,
            Some(Value::String(s)) if s.trim().encode_utf16().count() <= 200 => {
                Some(s.trim().to_owned()).filter(|k| !k.is_empty())
            }
            Some(_) => return Err(fail(400, "INVALID_INPUT", "keyword 无效")),
        };
        let ps = count.min(30);
        let mut params = vec![
            ("mid", mid.to_string()),
            ("pn", page.to_string()),
            ("ps", ps.to_string()),
            ("order", order.to_owned()),
            ("tid", "0".to_owned()),
        ];
        if let Some(kw) = keyword {
            params.push(("keyword", kw));
        }
        let signed = self.signed(&params).await?;
        let url = format!("https://api.bilibili.com/x/space/wbi/arc/search?{signed}");
        let res = self.json(&url).await?;
        if res["code"].as_i64() != Some(0) {
            return Err(fail(
                502,
                "UPSTREAM_ERROR",
                format!("获取 UP 主视频列表失败 ({})", res["code"]),
            ));
        }
        let items = cards(&res["data"]["list"]["vlist"], count);
        Ok(json!({
            "mid": mid,
            "page": page,
            "order": order,
            "totalCount": res["data"]["page"]["count"].as_i64().unwrap_or(items.len() as i64),
            "items": items,
        }))
    }
}
