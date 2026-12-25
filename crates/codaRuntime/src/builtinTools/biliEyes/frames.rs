//! 封面与关键帧。下载的临时视频由本次调用清理，封面只作明确标记的回退。
use super::video::VideoPage;
use super::*;

fn detectImageExt(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.len() >= 3 && bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        Some("gif")
    } else {
        None
    }
}

async fn writeWorkspaceBytes(
    access: &WorkspaceAccess,
    relPath: &str,
    bytes: &[u8],
    cancel: &CancellationToken,
) -> Result<(), HostFailure> {
    let files = access.files.clone();
    let policyFn = access.policy.clone();
    let path = relPath.to_owned();
    let data = bytes.to_vec();
    let token = cancel.clone();
    tokio::task::spawn_blocking(move || {
        let current = policyFn().map_err(|e| fail(403, "FORBIDDEN", e.to_string()))?;
        if current.mode != WorkspaceMode::ReadWrite {
            return Err(fail(403, "FORBIDDEN", "当前工作区文件工具为只读模式"));
        }
        let policy = current.asPolicy();
        files
            .createExclusive(&path, &data, &policy, &token)
            .map(|_| ())
            .map_err(|e| fail(500, "STORAGE_UNAVAILABLE", e))
    })
    .await
    .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "工作区写入任务中断"))?
}

async fn removeWorkspaceFile(access: &WorkspaceAccess, relPath: &str) {
    let files = access.files.clone();
    let policyFn = access.policy.clone();
    let path = relPath.to_owned();
    let _ = tokio::task::spawn_blocking(move || {
        let Ok(current) = policyFn() else {
            return;
        };
        let policy = current.asPolicy();
        let cancel = CancellationToken::new();
        let _ = files.executeWorkspaceFiles(
            &json!({ "action": "remove", "path": path, "recursive": false }),
            &policy,
            &cancel,
        );
    })
    .await;
}

async fn statWorkspaceFileNonEmpty(access: &WorkspaceAccess, relPath: &str) -> bool {
    let files = access.files.clone();
    let path = relPath.to_owned();
    tokio::task::spawn_blocking(move || {
        files
            .readWorkspaceFile(&path, 20 * 1024 * 1024)
            .is_ok_and(|b| !b.is_empty())
    })
    .await
    .unwrap_or(false)
}

fn frameTimes(args: &Args, duration: f64) -> Result<Vec<f64>, HostFailure> {
    let frameCount =
        optionalNumber(args, "frameCount", 1, 8, "frameCount 必须是 1 到 8 的整数")?.unwrap_or(4);
    let timestampsSec: Vec<f64> = if let Some(rawTs) = args.get("timestampsSec") {
        let arr = rawTs
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 8)
            .ok_or_else(|| fail(400, "INVALID_INPUT", "timestampsSec 必须是 1 到 8 个数字"))?;
        let mut out = Vec::with_capacity(arr.len());
        for v in arr {
            let sec = v
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.0 && *n <= 7200.0)
                .ok_or_else(|| {
                    fail(
                        400,
                        "INVALID_INPUT",
                        "timestampsSec 必须是 1 到 8 个 0–7200 之间的秒数",
                    )
                })?;
            if duration > 0.0 && sec >= duration {
                return Err(fail(
                    400,
                    "INVALID_INPUT",
                    format!("截帧时间必须在 0 秒至 {duration} 秒之间（不含结束时间）"),
                ));
            }
            out.push(sec);
        }
        out
    } else if duration > 0.0 {
        let cap = duration.min(45.0);
        (0..frameCount)
            .map(|i| ((i + 1) as f64 / (frameCount + 1) as f64) * cap)
            .collect()
    } else {
        (0..frameCount).map(|i| ((i + 1) * 5) as f64).collect()
    };
    Ok(timestampsSec)
}

fn scopedPath(path: &str) -> Result<ScopedPath, HostFailure> {
    let relative = ScopedPathRelative::try_from(path)
        .map_err(|e| fail(400, "INVALID_INPUT", e.to_string()))?;
    Ok(ScopedPath {
        root: FileRoot::Workspace,
        relative,
    })
}

fn frameInput(streamRel: &str, outRel: &str, sec: f64) -> Result<HostFfmpegInput, HostFailure> {
    let mut optsMap = Map::new();
    optsMap.insert(
        "steps".into(),
        json!([
            { "method": "input", "args": [streamRel] },
            { "method": "seekInput", "args": [sec] },
            { "method": "frames", "args": [1] },
            { "method": "output", "args": [outRel] },
        ]),
    );
    optsMap.insert("operation".into(), json!({ "method": "run", "args": [] }));
    Ok(HostFfmpegInput {
        operation: HostFfmpegInputOperation::Run,
        inputs: vec![scopedPath(streamRel)?],
        outputs: vec![scopedPath(outRel)?],
        options: optsMap
            .into_iter()
            .map(|(k, v)| (k, JsonValue(v)))
            .collect(),
    })
}

#[derive(Default)]
struct Frames {
    paths: Vec<String>,
    times: Vec<f64>,
    errors: Vec<String>,
}

async fn extractFrames(
    ctx: &BuiltinCallContext<'_>,
    access: &WorkspaceAccess,
    prefix: &str,
    streamRel: &str,
    timestampsSec: &[f64],
) -> Result<Frames, HostFailure> {
    let ffmpegCtx = FfmpegContext {
        instanceId: match ctx.trusted.accountScope.as_deref() {
            Some(acc) => format!("biliEyes@{acc}"),
            None => "biliEyes".to_owned(),
        },
        pluginId: "biliEyes".to_owned(),
        callId: ctx.toolCallId.to_owned(),
        workspaceId: ctx.trusted.workspaceId.clone(),
        leaseClient: ctx.trusted.leaseClient.clone(),
        isOwner: ctx.trusted.isOwner,
        restricted: ctx.trusted.restricted,
    };
    let mut frames = Frames::default();
    for (idx, sec) in timestampsSec.iter().copied().enumerate() {
        if ctx.cancel.is_cancelled() {
            return Err(fail(409, "CANCELLED", "工具调用已取消"));
        }
        let outRel = format!("{prefix}_frame_{}.jpg", idx + 1);
        let ffInput = frameInput(streamRel, &outRel, sec)?;
        match ctx.services.ffmpeg.call(&ffmpegCtx, ffInput).await {
            Ok(_) if statWorkspaceFileNonEmpty(access, &outRel).await => {
                frames.paths.push(outRel);
                frames.times.push(sec);
            }
            Ok(_) => {
                removeWorkspaceFile(access, &outRel).await;
                frames.errors.push(format!("{sec} 秒：截帧文件为空"));
            }
            Err(err) => {
                removeWorkspaceFile(access, &outRel).await;
                if err.code.as_str() == "CANCELLED" {
                    return Err(err);
                }
                frames.errors.push(format!("{sec} 秒：{}", err.message));
            }
        }
    }
    if frames.paths.is_empty() {
        return Err(fail(
            502,
            "FFMPEG_ERROR",
            format!("截帧失败：{}", frames.errors.join("；")),
        ));
    }
    Ok(frames)
}

impl Api<'_> {
    async fn saveCover(
        &self,
        access: &WorkspaceAccess,
        prefix: &str,
        pic: &str,
    ) -> Result<(Option<String>, String), HostFailure> {
        let viewPic = normalizeHttpsUrl(pic);
        if viewPic.is_empty() {
            return Ok((None, "视频未提供封面地址".to_owned()));
        }
        let problem = match fetchBiliBytes(
            &viewPic,
            self.ua,
            None,
            None,
            &[],
            maxCoverBytes,
            self.cancel,
        )
        .await
        {
            Ok((status, bytes)) if (200..300).contains(&status) && !bytes.is_empty() => {
                let Some(ext) = detectImageExt(&bytes) else {
                    return Ok((None, "封面接口未返回有效图片".into()));
                };
                let path = format!("{prefix}Cover.{ext}");
                match writeWorkspaceBytes(access, &path, &bytes, self.cancel).await {
                    Ok(()) => return Ok((Some(path), String::new())),
                    Err(e) => e.message,
                }
            }
            Ok((status, _)) => format!("封面下载 HTTP {status}"),
            Err(e) if e.code.as_str() == "CANCELLED" => return Err(e),
            Err(e) => e.message,
        };
        Ok((None, problem))
    }

    async fn downloadStream(
        &self,
        access: &WorkspaceAccess,
        playUrl: &str,
        streamRel: &str,
    ) -> Result<usize, HostFailure> {
        let playRes = self.json(playUrl).await?;
        let streamUrl = playRes["data"]["durl"][0]["url"]
            .as_str()
            .or_else(|| playRes["data"]["dash"]["video"][0]["baseUrl"].as_str())
            .or_else(|| playRes["data"]["dash"]["video"][0]["base_url"].as_str())
            .map(normalizeHttpsUrl)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                fail(
                    502,
                    "UPSTREAM_ERROR",
                    "未能获取到有效的公开 HTTPS 视频流地址",
                )
            })?;
        let rangeHeader = format!("bytes=0-{}", maxStreamBytes - 1);
        let (st, videoBytes) = fetchBiliBytes(
            &streamUrl,
            self.ua,
            None,
            None,
            &[("range", &rangeHeader)],
            maxStreamBytes,
            self.cancel,
        )
        .await?;
        if !(200..300).contains(&st) || videoBytes.is_empty() {
            return Err(fail(
                502,
                "UPSTREAM_ERROR",
                format!("下载视频流失败（HTTP {st}）"),
            ));
        }
        let downloadedBytes = videoBytes.len();
        writeWorkspaceBytes(access, streamRel, &videoBytes, self.cancel).await?;
        Ok(downloadedBytes)
    }

    pub(super) async fn watchFrames(
        &self,
        ctx: &BuiltinCallContext<'_>,
        video: &VideoPage<'_>,
        args: &Args,
    ) -> Result<Value, HostFailure> {
        let Some(access) = ctx.workspaceAccess else {
            return Err(fail(
                403,
                "FORBIDDEN",
                "watchFrames 需要工作区目录权限才能保存封面与视频帧",
            ));
        };
        if video.bvid.is_empty() {
            return Err(fail(
                400,
                "INVALID_INPUT",
                "watchFrames 需要有效的视频 bvid",
            ));
        }
        let timestamps = frameTimes(args, video.duration)?;
        let prefix = format!(
            ".biliEyes/frames/{}/{}",
            video.bvid,
            Uuid::new_v4().simple()
        );
        let (coverWorkspacePath, coverError) = self.saveCover(access, &prefix, video.pic).await?;
        let playUrl = buildUrlWithParams(
            "https://api.bilibili.com/x/player/playurl",
            &[
                ("bvid", video.bvid.to_owned()),
                ("avid", video.aid.to_string()),
                ("cid", video.cid.to_string()),
                ("qn", "32".to_owned()),
                ("fnval", "1".to_owned()),
                ("fnver", "0".to_owned()),
                ("fourk", "0".to_owned()),
                ("platform", "html5".to_owned()),
                ("high_quality", "1".to_owned()),
            ],
        )?;
        let streamRel = format!("{prefix}Stream.mp4");
        let extraction = match self.downloadStream(access, &playUrl, &streamRel).await {
            Ok(bytes) => {
                let frames = extractFrames(ctx, access, &prefix, &streamRel, &timestamps).await;
                removeWorkspaceFile(access, &streamRel).await;
                frames.map(|f| (bytes, f))
            }
            Err(err) => Err(err),
        };
        frameResult(video, coverWorkspacePath, coverError, extraction)
    }
}

fn frameResult(
    video: &VideoPage<'_>,
    coverWorkspacePath: Option<String>,
    coverError: String,
    extraction: Result<(usize, Frames), HostFailure>,
) -> Result<Value, HostFailure> {
    match extraction {
        Ok((
            downloadedBytes,
            Frames {
                paths: framePaths,
                times: extractedTimestamps,
                errors: frameErrors,
            },
        )) => {
            let mut out = json!({
                "bvid": video.bvid,
                "aid": video.aid,
                "cid": video.cid,
                "title": video.title,
                "duration": video.duration,
                "coverWorkspacePath": coverWorkspacePath,
                "frameWorkspacePaths": framePaths,
                "timestampsSec": extractedTimestamps,
                "downloadedBytes": downloadedBytes,
                "streamSource": "mp4Frames",
            });
            if !frameErrors.is_empty() {
                out["note"] = json!(format!(
                    "以下时间点未能截帧：{}；未使用其他时间的画面替代。",
                    frameErrors.join("；")
                ));
            }
            Ok(out)
        }
        Err(err) => {
            if err.code.as_str() == "CANCELLED" {
                return Err(err);
            }
            if let Some(coverPath) = coverWorkspacePath {
                Ok(json!({
                    "bvid": video.bvid,
                    "aid": video.aid,
                    "cid": video.cid,
                    "title": video.title,
                    "duration": video.duration,
                    "coverWorkspacePath": coverPath,
                    "frameWorkspacePaths": [],
                    "timestampsSec": [],
                    "streamSource": "coverFallback",
                    "note": format!("未取得所需视频帧：{}。已保存封面图，封面不代表指定时间的画面。", err.message),
                }))
            } else {
                Err(fail(
                    err.status,
                    err.code.as_str(),
                    format!(
                        "视频画面获取失败：{}；封面也不可用：{coverError}",
                        err.message
                    ),
                ))
            }
        }
    }
}
