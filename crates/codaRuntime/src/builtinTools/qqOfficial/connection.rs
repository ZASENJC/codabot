//! 连接管理与状态查询。实时状态、已保存设置和本次回合配置按字段回退。
use super::{BuiltinCallContext, Fields, HostFailure, background, fail, requireBackground, stored};
use coda_core::credentials::PluginHttpMethod;
use serde_json::{Value, json};

pub(super) async fn status(ctx: &BuiltinCallContext<'_>) -> Result<Value, HostFailure> {
    let kv = ctx.openKv()?;
    let state = stored(&kv, "qqOfficial.state").await;
    let unreadCount = stored(&kv, "qqOfficial.messages").await["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message.get("read") != Some(&Value::Bool(true)))
        .count();
    let activeChats = stored(&kv, "qqOfficial.contacts")
        .await
        .as_object()
        .map_or(0, Fields::len);
    let live = background::forDataRoot(ctx.dataRoot)
        .map(|bg| {
            bg.qqOfficial()
                .statusSnapshot(ctx.trusted.accountScope.as_deref())
        })
        .unwrap_or_default();
    let appId = live["appId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| state["appId"].as_str().filter(|s| !s.is_empty()))
        .or_else(|| ctx.config.get("appId").and_then(Value::as_str))
        .unwrap_or_default();
    let hasAccountHandle = state["accountHandle"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
        || live["boundCredentials"]["hasSecret"] == Value::Bool(true);

    let settings = crate::settings::readJson(ctx.dataRoot, "settings.json")
        .ok()
        .and_then(|mut root| root.pointer_mut("/toolConfigs/qqOfficial").map(Value::take))
        .unwrap_or_default();
    let policy = stored(&kv, "qqOfficial.policy").await;
    let policyField = |key: &str| {
        settings
            .get(key)
            .or_else(|| policy.get(key))
            .or_else(|| ctx.config.get(key))
    };
    let modelId = policyField("modelId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let sandbox = live["sandbox"]
        .as_bool()
        .or_else(|| settings["sandbox"].as_bool())
        .or_else(|| ctx.config.get("sandbox").and_then(Value::as_bool));
    let readOnly = settings["readOnly"]
        .as_bool()
        .or_else(|| ctx.config.get("readOnly").and_then(Value::as_bool));
    let authMode = settings["authMode"]
        .as_str()
        .or_else(|| ctx.config.get("authMode").and_then(Value::as_str));

    Ok(json!({
        "authMode": authMode.unwrap_or("qr"),
        "sandbox": sandbox.unwrap_or(false),
        "connected": live["connected"].as_bool().or_else(|| state["connected"].as_bool()).unwrap_or(false),
        "phase": live["phase"].as_str().or_else(|| state["phase"].as_str()).unwrap_or("idle"),
        "lastError": live["lastError"].as_str().or_else(|| live["message"].as_str()),
        "appId": appId,
        "selfId": live["account"]["id"].as_str().or_else(|| state["selfId"].as_str()),
        "selfNickname": live["account"]["nickname"].as_str().or_else(|| state["selfNickname"].as_str()),
        "readOnly": readOnly.unwrap_or(false),
        "hasAccountHandle": hasAccountHandle,
        "unreadCount": unreadCount,
        "activeChats": activeChats,
        "policy": {
            "modelId": (!modelId.is_empty()).then_some(modelId),
            "followingSession": modelId.is_empty(),
            "autoReplyProbability": policyField("autoReplyProbability").and_then(Value::as_u64).unwrap_or(100),
            "proactiveReplyProbability": policyField("proactiveReplyProbability").and_then(Value::as_u64).unwrap_or(0),
            "proactiveGroupWhitelist": policyField("proactiveGroupWhitelist").unwrap_or(&json!([])),
        }
    }))
}

pub(super) async fn startQr(ctx: &BuiltinCallContext<'_>) -> Result<Value, HostFailure> {
    if ctx.trusted.restricted || !ctx.trusted.isOwner {
        return Err(fail(403, "FORBIDDEN", "仅本机主人可执行 QQ 扫码授权绑定"));
    }
    let bg = requireBackground(ctx)?;
    let status = bg.startQrFromTool(ctx.trusted.accountScope.clone()).await?;
    Ok(json!({
        "action": "startQr",
        "phase": status["phase"],
        "qrDataUrl": status["qrDataUrl"],
        "authUrl": status["authUrl"],
        "singleSessionExclusive": true,
        "message": "已生成 QQ 官方机器人绑定二维码。请使用手机 QQ 扫描二维码选择机器人并确认授权，扫码完成后将自动连接并发送测试消息。"
    }))
}

pub(super) async fn connect(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
) -> Result<Value, HostFailure> {
    let hasCredMutation = args.contains_key("appId")
        || args.contains_key("appSecret")
        || args.contains_key("ownerOpenid")
        || args.contains_key("sandbox");
    if ctx.trusted.restricted || (hasCredMutation && !ctx.trusted.isOwner) {
        return Err(fail(403, "FORBIDDEN", "仅本机主人可变更 QQ 机器人连接凭据"));
    }
    let bg = requireBackground(ctx)?;
    let optStr = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .map(str::to_owned)
    };
    let res = bg
        .connectFromTool(
            ctx.trusted.accountScope.clone(),
            optStr("appId").filter(|s| !s.is_empty()),
            optStr("appSecret").filter(|s| !s.is_empty()),
            optStr("ownerOpenid"),
            args.get("sandbox").and_then(Value::as_bool),
        )
        .await?;
    Ok(json!({
        "connected": res["connected"],
        "phase": res["phase"],
        "lastError": res["lastError"],
        "message": res["message"],
        "appId": res["appId"],
        "sandbox": res["sandbox"],
        "selfId": res["selfId"],
        "selfNickname": res["selfNickname"],
    }))
}

pub(super) async fn listContacts(ctx: &BuiltinCallContext<'_>) -> Result<Value, HostFailure> {
    let kv = ctx.openKv()?;
    let contacts = match stored(&kv, "qqOfficial.contacts").await {
        value @ Value::Object(_) => value,
        _ => json!({}),
    };
    if let Some(bg) = background::forDataRoot(ctx.dataRoot)
        && let Ok((status, guildVal)) = bg
            .qqOfficial()
            .apiRequest(
                ctx.trusted.accountScope.as_deref(),
                PluginHttpMethod::Get,
                "/users/@me/guilds",
                None,
            )
            .await
        && (200..300).contains(&status)
        && guildVal.as_array().is_some_and(|items| !items.is_empty())
    {
        return Ok(json!({"contacts": contacts, "guilds": guildVal}));
    }
    Ok(contacts)
}
