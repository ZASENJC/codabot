//! `media` 服务的业务边界。17 个动作都依赖只存在于 TS 的能力登记（视频渠道适配器、音乐档案）
//! 或持久化的媒体任务，不能在这里自包含地实现，也不能经 HTTP 回 Bun 执行：
//! - `listModels` 需要把网关模型表与视频渠道、音乐档案登记合成目录；
//! - 提交、查询、恢复、取消与伙伴音乐来源上传都要读写持久化任务。
//!
//! ACT: 全部归属 N4-E（媒体任务）。N4-E 实现 `MediaTasks` 后用 `NativeServices::withMedia` 注入，
//! 同一组方法同时给 `/api/ai/media/*` 路由与本服务使用。本模块先按旧 `serviceRouter.ts`
//! 校验简单的参数形状（任务编号、站点、来源路径），图片、视频、音频与音乐的完整参数表
//! （`packages/media/src/validation.ts`、`@coda/music`）随实现一起移植。
use super::{
    common::{badRequest, unavailable},
    schema::{Shape, int, optional, parse, required, text},
};
use coda_contracts::HostFailure;
use coda_host::{BoxFuture, ServiceContext};
use serde_json::{Map, Value};
use uuid::Uuid;

pub trait MediaTasks: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        action: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

/// 缺省：媒体任务尚未原生接入。
pub(super) struct Pending;

impl MediaTasks for Pending {
    fn call<'a>(
        &'a self,
        _: &'a ServiceContext,
        _: &'a str,
        _: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async { Err(unavailable("媒体任务尚未原生接入（归属 N4-E）")) })
    }
}

const sites: &[&str] = &["coda", "siteA", "siteB"];

fn requestId() -> Shape {
    text(36, 36)
}

pub(super) fn validate(
    action: &str,
    args: Map<String, Value>,
) -> Result<Map<String, Value>, HostFailure> {
    let fields = match action {
        "listModels" | "musicWorks" => vec![],
        "getStatus" | "getMusicStatus" | "recoverMusic" | "stopMusic" | "musicUploadContent"
        | "musicUploadStatus" | "musicUploadRemove" => vec![required("requestId", requestId())],
        "musicConnectionStatus" => vec![optional("siteId", Shape::Choice(sites))],
        "musicUploadCreate" => vec![
            required("requestId", requestId()),
            required("path", text(1, 4096)),
            optional("siteId", Shape::Choice(sites)),
        ],
        "musicBilibiliResolve" => vec![required("input", text(1, 4096))],
        "musicBilibiliExtract" => vec![
            required("requestId", requestId()),
            required("id", text(1, 256)),
            required("page", int(1, i64::MAX)),
        ],
        // 生成类参数表随 N4-E 一起移植；这里只核对任务编号形状。
        _ => return checkRequestId(args),
    };
    let parsed = parse(fields, args).map_err(badRequest)?;
    let Value::Object(map) = parsed else {
        return Err(badRequest("服务参数无效"));
    };
    if map
        .get("requestId")
        .and_then(Value::as_str)
        .is_some_and(|id| Uuid::parse_str(id).is_err())
    {
        return Err(badRequest("服务参数无效：requestId"));
    }
    Ok(map)
}

fn checkRequestId(args: Map<String, Value>) -> Result<Map<String, Value>, HostFailure> {
    match args.get("requestId") {
        None => Ok(args),
        Some(Value::String(id)) if Uuid::parse_str(id).is_ok() => Ok(args),
        Some(_) => Err(badRequest("服务参数无效：requestId")),
    }
}
