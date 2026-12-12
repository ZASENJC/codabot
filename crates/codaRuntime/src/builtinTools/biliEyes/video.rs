//! 视频定位、分 P 校验、详情与评论。只有单独提供 cid 的弹幕查询可以跳过视频详情。
use super::*;

fn mapRawReply(reply: &Value) -> Value {
    let subReplies: Vec<Value> = reply["replies"]
        .as_array()
        .into_iter()
        .flatten()
        .take(3)
        .map(|sub| {
            json!({
                "user": sub["member"]["uname"].as_str().unwrap_or("未知用户"),
                "like": sub["like"].as_i64().unwrap_or(0),
                "content": sub["content"]["message"].as_str().unwrap_or(""),
            })
        })
        .collect();
    let rpid = reply["rpid_str"]
        .as_str()
        .map(|s| json!(s))
        .unwrap_or_else(|| json!(reply["rpid"].as_i64().unwrap_or(0)));
    let mut out = json!({
        "rpid": rpid,
        "user": reply["member"]["uname"].as_str().unwrap_or("未知用户"),
        "mid": reply["member"]["mid"].as_i64().unwrap_or(0),
        "like": reply["like"].as_i64().unwrap_or(0),
        "rcount": reply["rcount"].as_i64().unwrap_or(0),
        "ctime": reply["ctime"].as_i64().unwrap_or(0),
        "content": reply["content"]["message"].as_str().unwrap_or(""),
    });
    if !subReplies.is_empty() {
        out["subReplies"] = Value::Array(subReplies);
    }
    out
}

fn extractVideoTarget(
    bvidOrUrl: Option<&str>,
    aid: Option<i64>,
) -> Result<(Option<String>, Option<i64>), HostFailure> {
    static bvRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)BV[0-9A-Za-z]{10}").expect("static bvid regex"));
    static avRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)av(\d+)").expect("static avid regex"));
    if let Some(raw) = bvidOrUrl {
        let trimmed = raw.trim();
        if let Some(m) = bvRe.find(trimmed) {
            let norm = format!("BV{}", &m.as_str()[2..]);
            return Ok((Some(norm), aid));
        }
        if let Some(caps) = avRe.captures(trimmed)
            && let Ok(parsedAid) = caps[1].parse::<i64>()
            && parsedAid > 0
        {
            return Ok((None, Some(parsedAid)));
        }
        if let Ok(parsedAid) = trimmed.parse::<i64>()
            && parsedAid > 0
        {
            return Ok((None, Some(parsedAid)));
        }
        return Err(fail(400, "INVALID_INPUT", "无效的 B 站视频 BV 号或链接"));
    }
    Ok((None, aid))
}

fn selectVideoPage(
    view: &Value,
    cidArg: Option<i64>,
    pageNumberArg: Option<i64>,
) -> Result<(i64, i64, f64), HostFailure> {
    let pages = view["pages"].as_array().map_or(&[][..], Vec::as_slice);
    let defaultCid = view["cid"].as_i64().unwrap_or(0);
    let defaultDur = view["duration"].as_f64().unwrap_or(0.0);
    if pages.is_empty() {
        let cid = cidArg.unwrap_or(defaultCid);
        if cid <= 0 {
            return Err(fail(404, "NOT_FOUND", "无法解析视频 cid"));
        }
        return Ok((cid, 1, defaultDur));
    }
    let matched = if let Some(targetCid) = cidArg {
        pages
            .iter()
            .find(|p| p["cid"].as_i64() == Some(targetCid))
            .ok_or_else(|| {
                fail(
                    400,
                    "INVALID_INPUT",
                    "指定的分 P 或 cid 不属于该视频，或二者不匹配",
                )
            })?
    } else {
        let targetPage = pageNumberArg.unwrap_or(1);
        pages
            .iter()
            .find(|p| p["page"].as_i64() == Some(targetPage))
            .ok_or_else(|| {
                fail(
                    400,
                    "INVALID_INPUT",
                    "指定的分 P 或 cid 不属于该视频，或二者不匹配",
                )
            })?
    };
    let pageNum = matched["page"].as_i64().unwrap_or(1);
    if let Some(expectedPage) = pageNumberArg
        && pageNum != expectedPage
    {
        return Err(fail(
            400,
            "INVALID_INPUT",
            "指定的分 P 或 cid 不属于该视频，或二者不匹配",
        ));
    }
    let cid = matched["cid"].as_i64().unwrap_or(defaultCid);
    let duration = matched["duration"].as_f64().unwrap_or(defaultDur);
    if cid <= 0 {
        return Err(fail(404, "NOT_FOUND", "无法解析视频 cid"));
    }
    Ok((cid, pageNum, duration))
}

struct Target {
    bvid: Option<String>,
    aid: Option<i64>,
    cid: Option<i64>,
    pageNumber: Option<i64>,
}

impl Target {
    fn parse(args: &Args, allowCid: bool) -> Result<Self, HostFailure> {
        let bvidArg = match args.get("bvid") {
            None => None,
            Some(Value::String(s)) if s.encode_utf16().count() <= 512 => Some(s.as_str()),
            Some(_) => return Err(fail(400, "INVALID_INPUT", "bvid 必须是字符串")),
        };
        let aidArg = optionalNumber(args, "aid", 1, i64::MAX, "aid 必须是正整数")?;
        let (bvid, aid) = extractVideoTarget(bvidArg, aidArg)?;
        let cid = optionalNumber(args, "cid", 1, i64::MAX, "cid 必须是正整数")?;
        let pageNumber = optionalNumber(
            args,
            "pageNumber",
            1,
            200,
            "pageNumber 必须是 1 到 200 的整数",
        )?;
        if bvid.is_none() && aid.is_none() && !(allowCid && cid.is_some()) {
            return Err(fail(
                400,
                "INVALID_INPUT",
                if allowCid {
                    "danmaku 必须提供 bvid、aid 或 cid"
                } else {
                    "必须提供 bvid 或 aid"
                },
            ));
        }
        Ok(Self {
            bvid,
            aid,
            cid,
            pageNumber,
        })
    }
}

pub(super) struct VideoPage<'a> {
    pub bvid: &'a str,
    pub aid: i64,
    pub cid: i64,
    pub title: &'a str,
    pub duration: f64,
    pub pic: &'a str,
}

impl Api<'_> {
    async fn view(&self, target: &Target) -> Result<Value, HostFailure> {
        let url = if let Some(bv) = target.bvid.as_deref() {
            buildUrlWithParams(
                "https://api.bilibili.com/x/web-interface/view",
                &[("bvid", bv.to_owned())],
            )?
        } else if let Some(av) = target.aid {
            buildUrlWithParams(
                "https://api.bilibili.com/x/web-interface/view",
                &[("aid", av.to_string())],
            )?
        } else {
            return Err(fail(400, "INVALID_INPUT", "需要提供有效的 bvid 或 aid"));
        };
        let mut res = self.json(&url).await?;
        let code = res["code"].as_i64().unwrap_or(-1);
        if code != 0 || !res["data"].is_object() {
            let msg = res["message"]
                .as_str()
                .or_else(|| res["msg"].as_str())
                .unwrap_or("未找到指定 B 站视频");
            return Err(fail(
                404,
                "NOT_FOUND",
                format!("获取视频详情失败 ({code}): {msg}"),
            ));
        }
        Ok(res["data"].take())
    }

    pub(super) async fn video(
        &self,
        ctx: &BuiltinCallContext<'_>,
        action: &str,
        args: &Args,
        maxSample: usize,
    ) -> Result<Value, HostFailure> {
        let target = Target::parse(args, action == "danmaku")?;
        if target.bvid.is_none()
            && target.aid.is_none()
            && target.pageNumber.is_none()
            && let Some(cid) = target.cid
        {
            return self.danmaku(cid, maxSample).await;
        }
        let view = self.view(&target).await?;
        let (cid, number, duration) = selectVideoPage(&view, target.cid, target.pageNumber)?;
        let page = VideoPage {
            bvid: view["bvid"].as_str().unwrap_or(""),
            aid: view["aid"].as_i64().unwrap_or(0),
            cid,
            title: view["title"].as_str().unwrap_or(""),
            duration,
            pic: view["pic"].as_str().unwrap_or(""),
        };
        match action {
            "videoDetail" => self.detail(&view, &page, number).await,
            "danmaku" => self.danmaku(cid, maxSample).await,
            "subtitle" => self.subtitle(&page, args).await,
            "watchFrames" => self.watchFrames(ctx, &page, args).await,
            _ => Err(fail(400, "INVALID_INPUT", "无效的 B 站冲浪操作 action")),
        }
    }

    async fn detail(
        &self,
        view: &Value,
        page: &VideoPage<'_>,
        number: i64,
    ) -> Result<Value, HostFailure> {
        let tagsUrl = buildUrlWithParams(
            "https://api.bilibili.com/x/tag/archive/tags",
            &[
                ("bvid", page.bvid.to_owned()),
                ("aid", page.aid.to_string()),
            ],
        )?;
        let replyUrl = buildUrlWithParams(
            "https://api.bilibili.com/x/v2/reply/main",
            &[
                ("type", "1".to_owned()),
                ("oid", page.aid.to_string()),
                ("mode", "3".to_owned()),
                ("ps", "5".to_owned()),
            ],
        )?;
        let (tagsRes, repliesRes) = tokio::join!(self.json(&tagsUrl), self.json(&replyUrl));
        let tags: Vec<String> = tagsRes
            .as_ref()
            .ok()
            .and_then(|v| v["data"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|t| {
                t["tag_name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .collect();
        let mut topComments = Vec::new();
        if let Ok(r) = repliesRes
            && r["code"].as_i64() == Some(0)
        {
            for item in r["data"]["top_replies"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(r["data"]["replies"].as_array().into_iter().flatten())
                .take(6)
            {
                topComments.push(mapRawReply(item));
            }
        }
        let pages: Vec<Value> = view["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .take(50)
            .map(|p| {
                json!({
                    "page": p["page"].as_i64().unwrap_or(1),
                    "cid": p["cid"].as_i64().unwrap_or(0),
                    "part": p["part"].as_str().unwrap_or(""),
                    "duration": p["duration"].as_i64().unwrap_or(0),
                })
            })
            .collect();
        Ok(json!({
            "bvid": page.bvid,
            "aid": page.aid,
            "cid": page.cid,
            "pageNumber": number,
            "title": page.title,
            "desc": view["desc"].as_str().unwrap_or("").chars().take(2000).collect::<String>(),
            "pubdate": view["pubdate"].as_i64().unwrap_or(0),
            "duration": view["duration"].as_i64().unwrap_or(0),
            "pic": normalizeHttpsUrl(page.pic),
            "tname": view["tname"].as_str().unwrap_or(""),
            "copyright": view["copyright"].as_i64().unwrap_or(1),
            "owner": {
                "mid": view["owner"]["mid"].as_i64().unwrap_or(0),
                "name": view["owner"]["name"].as_str().unwrap_or(""),
                "face": normalizeHttpsUrl(view["owner"]["face"].as_str().unwrap_or("")),
            },
            "stat": {
                "view": view["stat"]["view"].as_i64().unwrap_or(0),
                "danmaku": view["stat"]["danmaku"].as_i64().unwrap_or(0),
                "reply": view["stat"]["reply"].as_i64().unwrap_or(0),
                "favorite": view["stat"]["favorite"].as_i64().unwrap_or(0),
                "coin": view["stat"]["coin"].as_i64().unwrap_or(0),
                "share": view["stat"]["share"].as_i64().unwrap_or(0),
                "like": view["stat"]["like"].as_i64().unwrap_or(0),
            },
            "pages": pages,
            "tags": tags,
            "topComments": topComments,
        }))
    }

    pub(super) async fn comments(
        &self,
        args: &Args,
        page: i64,
        count: i64,
    ) -> Result<Value, HostFailure> {
        let target = Target::parse(args, false)?;
        let sort = match args.get("sort") {
            None => "like",
            Some(Value::String(s)) if commentSorts.contains(&s.as_str()) => s.as_str(),
            Some(_) => return Err(fail(400, "INVALID_INPUT", "无效的评论排序 sort")),
        };
        let (aidNum, bvidOpt) = if let Some(aid) = target.aid {
            (aid, target.bvid)
        } else {
            let view = self.view(&target).await?;
            let av = view["aid"]
                .as_i64()
                .filter(|v| *v > 0)
                .ok_or_else(|| fail(502, "UPSTREAM_ERROR", "无法解析视频 aid"))?;
            let bv = view["bvid"].as_str().map(str::to_owned).or(target.bvid);
            (av, bv)
        };
        let sortNum = match sort {
            "time" => "0",
            "reply" => "2",
            _ => "1",
        };
        let ps = count.min(20);
        let url = buildUrlWithParams(
            "https://api.bilibili.com/x/v2/reply",
            &[
                ("type", "1".to_owned()),
                ("oid", aidNum.to_string()),
                ("sort", sortNum.to_owned()),
                ("pn", page.to_string()),
                ("ps", ps.to_string()),
            ],
        )?;
        let res = self.json(&url).await?;
        if res["code"].as_i64() != Some(0) {
            return Err(fail(
                502,
                "UPSTREAM_ERROR",
                format!("获取评论失败 ({})", res["code"]),
            ));
        }
        let mut topComments = Vec::new();
        if res["data"]["upper"]["top"].is_object() {
            topComments.push(mapRawReply(&res["data"]["upper"]["top"]));
        }
        for item in res["data"]["top_replies"].as_array().into_iter().flatten() {
            topComments.push(mapRawReply(item));
        }
        let comments: Vec<Value> = res["data"]["replies"]
            .as_array()
            .into_iter()
            .flatten()
            .take(ps as usize)
            .map(mapRawReply)
            .collect();
        let totalCount = res["data"]["page"]["count"]
            .as_i64()
            .unwrap_or(comments.len() as i64);
        let mut out = json!({
            "aid": aidNum,
            "page": page,
            "sort": sort,
            "totalCount": totalCount,
            "topComments": topComments,
            "comments": comments,
        });
        if let Some(bv) = bvidOpt {
            out["bvid"] = json!(bv);
        }
        Ok(out)
    }
}
