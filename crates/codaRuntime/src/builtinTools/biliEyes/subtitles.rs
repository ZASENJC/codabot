//! 字幕来源优先级、语言选择和转录格式。
use super::video::VideoPage;
use super::*;

fn tracksOf(response: &Value) -> &[Value] {
    if response["code"].as_i64() != Some(0) {
        return &[];
    }
    response["data"]["subtitle"]["subtitles"]
        .as_array()
        .map_or(&[], Vec::as_slice)
}

fn subtitleTracks(raw: &[Value]) -> Vec<Value> {
    raw.iter()
        .filter_map(|t| {
            let rawUrl = t["subtitle_url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| t["subtitle_url_v2"].as_str().filter(|s| !s.is_empty()))?;
            let subUrl = normalizeHttpsUrl(rawUrl);
            Some(json!({
                "lan": t["lan"].as_str().unwrap_or(""),
                "lanDoc": t["lan_doc"].as_str().unwrap_or(""),
                "aiStatus": t["ai_status"].as_i64().unwrap_or(0),
                "aiType": t["ai_type"].as_i64().unwrap_or(0),
                "subtitleUrl": subUrl,
            }))
        })
        .collect()
}

fn chooseTrack<'a>(tracks: &'a [Value], preferred: &str) -> Option<&'a Value> {
    tracks
        .iter()
        .find(|t| {
            t["lan"].as_str().is_some_and(|lang| {
                if preferred.is_empty() {
                    lang.contains("zh")
                } else {
                    lang.eq_ignore_ascii_case(preferred)
                }
            })
        })
        .or_else(|| tracks.first())
}

fn transcript(subtitles: &Value) -> (Vec<Value>, String) {
    let body = subtitles["body"].as_array().into_iter().flatten();
    let mut cues = Vec::new();
    let mut lines = Vec::new();
    for item in body.take(2000) {
        let from = item["from"].as_f64().unwrap_or(0.0);
        let to = item["to"].as_f64().unwrap_or(from);
        let content = item["content"].as_str().unwrap_or("").trim();
        if content.is_empty() || !from.is_finite() || !to.is_finite() {
            continue;
        }
        let fromFmt = formatSeconds(from);
        lines.push(format!("[{fromFmt}] {content}"));
        cues.push(json!({
            "from": from,
            "to": to,
            "fromFormatted": fromFmt,
            "toFormatted": formatSeconds(to),
            "content": content,
        }));
    }
    let formattedTranscript = lines.join("\n").chars().take(40_000).collect::<String>();
    (cues, formattedTranscript)
}

impl Api<'_> {
    async fn readTracks(&self, page: &VideoPage<'_>) -> Result<Vec<Value>, HostFailure> {
        let params = [
            ("bvid", page.bvid.to_owned()),
            ("aid", page.aid.to_string()),
            ("cid", page.cid.to_string()),
        ];
        if let Ok(query) = self.signed(&params).await {
            let url = format!("https://api.bilibili.com/x/player/wbi/v2?{query}");
            if let Ok(result) = self.json(&url).await {
                let raw = tracksOf(&result);
                if !raw.is_empty() {
                    return Ok(subtitleTracks(raw));
                }
            }
        }
        let url = buildUrlWithParams("https://api.bilibili.com/x/player/v2", &params)?;
        let result = self.json(&url).await?;
        Ok(subtitleTracks(tracksOf(&result)))
    }

    pub(super) async fn subtitle(
        &self,
        page: &VideoPage<'_>,
        args: &Args,
    ) -> Result<Value, HostFailure> {
        let preferred = match args.get("preferredLan") {
            None => "",
            Some(Value::String(s)) if s.encode_utf16().count() <= 32 => s.trim(),
            Some(_) => return Err(fail(400, "INVALID_INPUT", "preferredLan 必须是字符串")),
        };
        let tracks = self.readTracks(page).await?;
        let chosen = chooseTrack(&tracks, preferred);
        let (cues, formattedTranscript) = if let Some(track) = chosen {
            let url = track["subtitleUrl"].as_str().unwrap_or("");
            let subtitles = self.publicJson(url).await?;
            transcript(&subtitles)
        } else {
            (Vec::new(), String::new())
        };
        let mut output = json!({
            "bvid":page.bvid,
            "aid":page.aid,
            "cid":page.cid,
            "title":page.title,
            "availableTracks":tracks,
            "selectedTrack":chosen,
            "totalCues":cues.len(),
            "cues":cues,
            "formattedTranscript":formattedTranscript,
        });
        if chosen.is_none() {
            let note = if self.handle.is_some() {
                "该视频未提供 CC 字幕或 AI 字幕。"
            } else {
                "未获取到字幕轨道（B 站 AI 字幕通常需要配置登录 Cookie SESSDATA 后才返回）。"
            };
            output["note"] = json!(note);
        }
        Ok(output)
    }
}
