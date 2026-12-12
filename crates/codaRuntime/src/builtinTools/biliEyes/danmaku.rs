//! 弹幕下载、解压与统计。
use super::*;
fn decodeXmlEntities(raw: &str) -> String {
    static numEntityRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"&#(\d+);").expect("static xml entity regex"));
    let base = raw
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    numEntityRe
        .replace_all(&base, |caps: &regex::Captures<'_>| {
            caps[1]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map_or_else(String::new, |c| c.to_string())
        })
        .into_owned()
}

fn decodeDanmakuBytes(bytes: &[u8]) -> String {
    let preview = String::from_utf8_lossy(&bytes[..bytes.len().min(128)]);
    if preview.contains("<?xml") || preview.contains("<i>") {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let decoder = GzDecoder::new(bytes);
        let mut out = Vec::new();
        if decoder
            .take((maxXmlBytes + 1) as u64)
            .read_to_end(&mut out)
            .is_ok()
            && out.len() <= maxXmlBytes
        {
            return String::from_utf8_lossy(&out).into_owned();
        }
    }
    {
        let decoder = DeflateDecoder::new(bytes);
        let mut out = Vec::new();
        if decoder
            .take((maxXmlBytes + 1) as u64)
            .read_to_end(&mut out)
            .is_ok()
            && out.len() <= maxXmlBytes
            && !out.is_empty()
        {
            return String::from_utf8_lossy(&out).into_owned();
        }
    }
    {
        let decoder = ZlibDecoder::new(bytes);
        let mut out = Vec::new();
        if decoder
            .take((maxXmlBytes + 1) as u64)
            .read_to_end(&mut out)
            .is_ok()
            && out.len() <= maxXmlBytes
            && !out.is_empty()
        {
            return String::from_utf8_lossy(&out).into_owned();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn parseDanmakuXml(xml: &str, maxSample: usize) -> Value {
    static dmRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<d\s+p="([^"]+)">([\s\S]*?)</d>"#).expect("static dm regex")
    });
    struct DmItem {
        time: f64,
        timeFormatted: String,
        mode: i64,
        size: i64,
        color: i64,
        timestamp: i64,
        uidHash: String,
        dmid: String,
        text: String,
    }
    let mut entries = Vec::new();
    for caps in dmRe.captures_iter(xml) {
        let parts: Vec<&str> = caps[1].split(',').collect();
        let time = parts
            .first()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        let text = decodeXmlEntities(&caps[2]).trim().to_owned();
        if text.is_empty() || !time.is_finite() {
            continue;
        }
        let roundedTime = (time.max(0.0) * 100.0).round() / 100.0;
        entries.push(DmItem {
            time: roundedTime,
            timeFormatted: formatSeconds(roundedTime),
            mode: parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(1),
            size: parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(25),
            color: parts
                .get(3)
                .and_then(|s| s.parse().ok())
                .unwrap_or(16_777_215),
            timestamp: parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(0),
            uidHash: parts.get(6).copied().unwrap_or("").to_owned(),
            dmid: parts.get(7).copied().unwrap_or("").to_owned(),
            text: text.chars().take(200).collect(),
        });
        if entries.len() >= 10_000 {
            break;
        }
    }
    entries.sort_by(|a, b| a.time.total_cmp(&b.time));
    let totalCount = entries.len();

    let bucketSize = 15i64;
    let mut buckets: HashMap<i64, Vec<&DmItem>> = HashMap::new();
    let mut phrases: HashMap<String, (usize, f64)> = HashMap::new();
    for item in &entries {
        let start = (item.time.floor() as i64 / bucketSize) * bucketSize;
        buckets.entry(start).or_default().push(item);
        phrases
            .entry(item.text.clone())
            .and_modify(|(c, _)| *c += 1)
            .or_insert((1, item.time));
    }
    let mut hotspots: Vec<(i64, Vec<&DmItem>)> = buckets.into_iter().collect();
    hotspots.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
    hotspots.truncate(6);
    hotspots.sort_by_key(|(start, _)| *start);
    let hotspotsJson: Vec<Value> = hotspots
        .into_iter()
        .map(|(startTime, list)| {
            let mut seen = HashSet::new();
            let mut samples = Vec::new();
            for item in &list {
                if seen.insert(item.text.as_str()) {
                    samples.push(Value::String(item.text.clone()));
                    if samples.len() >= 6 {
                        break;
                    }
                }
            }
            let endTime = startTime + bucketSize;
            json!({
                "startTime": startTime,
                "endTime": endTime,
                "rangeFormatted": format!("{}-{}", formatSeconds(startTime as f64), formatSeconds(endTime as f64)),
                "count": list.len(),
                "sampleTexts": samples,
            })
        })
        .collect();

    let mut phraseList: Vec<(String, usize, f64)> = phrases
        .into_iter()
        .filter(|(_, (count, _))| *count >= 2)
        .map(|(text, (count, first))| (text, count, first))
        .collect();
    phraseList.sort_by_key(|a| std::cmp::Reverse(a.1));
    phraseList.truncate(12);
    let topPhrasesJson: Vec<Value> = phraseList
        .into_iter()
        .map(|(text, count, first)| {
            json!({
                "text": text,
                "count": count,
                "firstTimeFormatted": formatSeconds(first),
            })
        })
        .collect();

    let cap = maxSample.max(1);
    let sampled: Vec<Value> = if totalCount <= cap {
        entries
            .iter()
            .map(|e| {
                json!({
                    "time": e.time,
                    "timeFormatted": e.timeFormatted,
                    "mode": e.mode,
                    "size": e.size,
                    "color": e.color,
                    "timestamp": e.timestamp,
                    "uidHash": e.uidHash,
                    "dmid": e.dmid,
                    "text": e.text,
                })
            })
            .collect()
    } else {
        let step = totalCount as f64 / cap as f64;
        (0..cap)
            .map(|idx| {
                let picked = &entries[((idx as f64 * step).floor() as usize).min(totalCount - 1)];
                json!({
                    "time": picked.time,
                    "timeFormatted": picked.timeFormatted,
                    "mode": picked.mode,
                    "size": picked.size,
                    "color": picked.color,
                    "timestamp": picked.timestamp,
                    "uidHash": picked.uidHash,
                    "dmid": picked.dmid,
                    "text": picked.text,
                })
            })
            .collect()
    };

    json!({
        "totalCount": totalCount,
        "sampledCount": sampled.len(),
        "hotspots": hotspotsJson,
        "topPhrases": topPhrasesJson,
        "items": sampled,
    })
}

impl Api<'_> {
    pub(super) async fn danmaku(&self, cid: i64, maxSample: usize) -> Result<Value, HostFailure> {
        let urls = [
            format!("https://api.bilibili.com/x/v1/dm/list.so?oid={cid}"),
            format!("https://comment.bilibili.com/{cid}.xml"),
        ];
        let mut lastErr = String::new();
        for url in urls {
            match fetchBiliBytes(
                &url,
                self.ua,
                Some(self.vault),
                self.handle,
                &[],
                maxXmlBytes,
                self.cancel,
            )
            .await
            {
                Ok((status, bytes)) if (200..300).contains(&status) => {
                    let text = decodeDanmakuBytes(&bytes);
                    let trimmed = text.trim();
                    if trimmed.starts_with("<?xml") || trimmed.starts_with("<i") {
                        let mut payload = parseDanmakuXml(trimmed, maxSample);
                        payload["cid"] = json!(cid);
                        return Ok(payload);
                    }
                    lastErr = "弹幕接口未返回有效 XML".into();
                }
                Ok((status, _)) => lastErr = format!("HTTP {status}"),
                Err(err) if err.code.as_str() == "CANCELLED" => return Err(err),
                Err(err) => lastErr = err.message,
            }
        }
        Err(fail(
            502,
            "UPSTREAM_ERROR",
            format!("获取弹幕失败 (cid={cid}): {lastErr}"),
        ))
    }
}
