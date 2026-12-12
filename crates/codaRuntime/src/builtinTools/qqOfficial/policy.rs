//! 回复策略写入与主动发言评估。主动发言沿用上次发送时间、跳过次数与一小时内的发送记录。
use super::{
    BuiltinCallContext, BuiltinToolOutput, Fields, HostFailure, background, fail, invalid,
    normalizeChatType, nowMs, output, probability, response, stored, validTargetId,
};
use chrono::{Local, Timelike};
use coda_contracts::{HostId, HostServiceInput, HostServiceInputService};
use coda_host::{KvStore, ServiceContext};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

async fn validateModelInCatalog(
    ctx: &BuiltinCallContext<'_>,
    modelId: &str,
) -> Result<(), HostFailure> {
    if modelId.is_empty() {
        return Ok(());
    }
    let serviceCtx = ServiceContext {
        instanceId: ctx.pluginId.to_owned(),
        pluginId: ctx.pluginId.to_owned(),
        callId: ctx.toolCallId.to_owned(),
        workspaceId: ctx.trusted.workspaceId.clone(),
        codaId: ctx.trusted.codaId.clone(),
        isOwner: ctx.trusted.isOwner,
        restricted: ctx.trusted.restricted,
        accountScope: ctx.trusted.accountScope.clone(),
    };
    let res = ctx
        .services
        .service
        .call(
            &serviceCtx,
            HostServiceInput {
                service: HostServiceInputService::ModelCatalog,
                action: HostId::try_from("list").expect("static id"),
                args: HashMap::new(),
            },
        )
        .await?;
    let exists = res.as_array().is_some_and(|items| {
        items.iter().any(|item| {
            item.get("modelId").and_then(Value::as_str) == Some(modelId)
                || item.get("id").and_then(Value::as_str) == Some(modelId)
        })
    });
    if !exists {
        return Err(fail(
            400,
            "INVALID_INPUT",
            format!("模型 {modelId} 不在当前可用模型目录中"),
        ));
    }
    Ok(())
}

fn whitelist(value: &Value) -> Result<Value, HostFailure> {
    let error = || {
        invalid("proactiveGroupWhitelist 必须是最多 200 项且每项不超过 128 字符的非空字符串数组")
    };
    let ids = value
        .as_array()
        .filter(|items| items.len() <= 200)
        .ok_or_else(error)?;
    let mut seen = HashSet::new();
    let mut list = Vec::new();
    for item in ids {
        let id = item.as_str().ok_or_else(error)?.trim();
        if id.is_empty() || id.chars().count() > 128 || id.chars().any(char::is_whitespace) {
            return Err(error());
        }
        if seen.insert(id) {
            list.push(Value::String(id.to_owned()));
        }
    }
    Ok(Value::Array(list))
}

async fn policyChanges(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
    modelOnly: bool,
) -> Result<Fields, HostFailure> {
    let mut patch = Fields::new();
    if modelOnly || args.contains_key("modelId") {
        let modelId = args
            .get("modelId")
            .and_then(Value::as_str)
            .filter(|s| s.chars().count() <= 256)
            .ok_or_else(|| invalid("modelId 必须是字符串"))?
            .trim();
        validateModelInCatalog(ctx, modelId).await?;
        patch.insert("modelId".into(), json!(modelId));
    }
    if !modelOnly {
        for field in ["autoReplyProbability", "proactiveReplyProbability"] {
            if let Some(p) = probability(args, field).map_err(invalid)? {
                patch.insert(field.into(), json!(p));
            }
        }
        if let Some(value) = args.get("proactiveGroupWhitelist") {
            patch.insert("proactiveGroupWhitelist".into(), whitelist(value)?);
        }
    }
    Ok(patch)
}

pub(super) async fn update(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
    action: &str,
) -> Result<Value, HostFailure> {
    let modelOnly = action == "setModel";
    if ctx.trusted.restricted || !ctx.trusted.isOwner {
        let message = if modelOnly {
            "仅本机主人可修改 QQ 内使用的模型"
        } else {
            "仅本机主人可修改 QQ 回复策略"
        };
        return Err(fail(403, "FORBIDDEN", message));
    }
    let patch = policyChanges(ctx, args, modelOnly).await?;
    if let Some(bg) = background::forDataRoot(ctx.dataRoot) {
        bg.qqOfficial()
            .updateConfigFields(|config| config.extend(patch.clone()))?;
    }
    let kv = ctx.openKv()?;
    let mut policy = match stored(&kv, "qqOfficial.policy").await {
        Value::Object(fields) => fields,
        _ => Fields::new(),
    };
    policy.extend(patch);
    let modelId = policy
        .get("modelId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let result = if modelOnly {
        json!({"action":action,"modelId":modelId,"followingSession":modelId.is_none()})
    } else {
        let field = |key: &str| policy.get(key).or_else(|| ctx.config.get(key));
        json!({
            "action":action,
            "autoReplyProbability":field("autoReplyProbability").unwrap_or(&json!(100)),
            "proactiveReplyProbability":field("proactiveReplyProbability").unwrap_or(&json!(0)),
            "proactiveGroupWhitelist":field("proactiveGroupWhitelist").unwrap_or(&json!([])),
            "modelId":modelId,
        })
    };
    kv.setValue("qqOfficial.policy", Value::Object(policy))
        .await
        .map_err(|e| {
            let message = if modelOnly {
                "保存模型设置失败"
            } else {
                "保存回复策略失败"
            };
            fail(e.status, e.code.as_str(), message)
        })?;
    Ok(result)
}

fn allowsProactive(policy: &Value, config: &Fields, targetId: &str) -> bool {
    let probability = policy
        .get("proactiveReplyProbability")
        .and_then(Value::as_u64)
        .or_else(|| {
            config
                .get("proactiveReplyProbability")
                .and_then(Value::as_u64)
        })
        .unwrap_or(0);
    probability > 0
        && policy
            .get("proactiveGroupWhitelist")
            .or_else(|| config.get("proactiveGroupWhitelist"))
            .and_then(Value::as_array)
            .is_some_and(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .any(|s| s.trim() == targetId)
            })
}

struct Activity {
    lastSentAt: u64,
    consecutiveSkips: u64,
    sentTimestamps: Vec<u64>,
}

impl Activity {
    fn recent(stats: &Value, now: u64) -> Self {
        let sentTimestamps = stats["sentTimestamps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .filter(|ts| now.saturating_sub(*ts) < 3_600_000)
            .collect();
        Self {
            lastSentAt: stats["lastSentAt"].as_u64().unwrap_or(0),
            consecutiveSkips: stats["consecutiveSkips"].as_u64().unwrap_or(0),
            sentTimestamps,
        }
    }

    async fn record(&mut self, kv: &KvStore, statKey: &str, sent: bool, now: u64) {
        if sent {
            self.lastSentAt = now;
            self.consecutiveSkips = 0;
            self.sentTimestamps.push(now);
        } else {
            self.consecutiveSkips = self.consecutiveSkips.saturating_add(1);
        }
        let snapshot = json!({
            "lastSentAt":self.lastSentAt,
            "consecutiveSkips":self.consecutiveSkips,
            "sentTimestamps":self.sentTimestamps,
        });
        let _ = kv.setValue(statKey, snapshot).await;
    }

    fn recordResult(
        &self,
        chatKey: &str,
        targetId: &str,
        sent: bool,
    ) -> Result<BuiltinToolOutput, HostFailure> {
        // 记录结果的文本和结构化详情有意不同，保留既有回执格式。
        let mut details =
            json!({"chatKey":chatKey,"targetId":targetId,"shouldSpeak":false,"allow":false});
        let mut text = details.clone();
        if sent {
            text["reason"] = json!("已记录本次主动发言并进入冷却");
            text["sentLastHour"] = json!(self.sentTimestamps.len());
            details["sentLastHour"] = json!(self.sentTimestamps.len());
        } else {
            text["reason"] = json!(format!(
                "已记录跳过（连续跳过 {} 次）",
                self.consecutiveSkips
            ));
            details["consecutiveSkips"] = json!(self.consecutiveSkips);
        }
        response(text.to_string(), details)
    }

    fn decide(
        &self,
        args: &Fields,
        allowed: bool,
        now: u64,
        recentCount: usize,
    ) -> (bool, f64, f64, String) {
        let deny = |reason: String| (false, 0.0, 1.0, reason);
        if !allowed {
            return deny("policyDisabled".into());
        }
        if let (Some(start), Some(end)) = (
            args.get("quietStartHour").and_then(Value::as_u64),
            args.get("quietEndHour").and_then(Value::as_u64),
        ) {
            let hour = u64::from(Local::now().hour());
            let quiet = if start <= end {
                hour >= start && hour < end
            } else {
                hour >= start || hour < end
            };
            if quiet {
                return deny(format!("当前处于免打扰时段（{start}:00 - {end}:00）"));
            }
        }
        let minMessages = args.get("minMessages").and_then(Value::as_u64).unwrap_or(3) as usize;
        if recentCount < minMessages {
            return deny(format!("近期消息数不足（需至少 {minMessages} 条）"));
        }
        let nonnegative = |key: &str, default: f64| {
            args.get(key)
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(default)
        };
        let elapsed = now.saturating_sub(self.lastSentAt) as f64;
        if self.lastSentAt > 0 && elapsed < nonnegative("cooldownMinutes", 20.0) * 60_000.0 {
            return deny("cooldown".into());
        }
        let maxPerHour = args.get("maxPerHour").and_then(Value::as_u64).unwrap_or(2) as usize;
        if self.sentTimestamps.len() >= maxPerHour {
            return deny("hourlyLimit".into());
        }
        let ratePerHour = nonnegative("ratePerHour", 1.2);
        let lastSentAt = self.lastSentAt;
        let consecutiveSkips = self.consecutiveSkips;
        let elapsedHours = if lastSentAt > 0 {
            ((now.saturating_sub(lastSentAt) as f64) / 3_600_000.0).min(2.0)
        } else {
            0.5
        };
        let backoff = 0.75f64.powi(consecutiveSkips.min(6) as i32);
        let prob = ((1.0 - (-ratePerHour * elapsedHours).exp()) * backoff).min(0.85);
        let seed = now ^ (lastSentAt.rotate_left(13));
        let sample = ((seed % 1000) as f64) / 1000.0;
        let ok = sample < prob;
        (
            ok,
            (prob * 1000.0).round() / 1000.0,
            sample,
            if ok {
                "eligible".to_owned()
            } else {
                "泊松采样未命中，建议继续潜水".to_owned()
            },
        )
    }
}

pub(super) async fn proactiveCheck(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
) -> Result<BuiltinToolOutput, HostFailure> {
    let targetId = validTargetId(args.get("targetId"), "proactiveCheck")?;
    let chatType = args
        .get("chatType")
        .and_then(Value::as_str)
        .and_then(normalizeChatType)
        .unwrap_or("group");
    let chatKey = format!("{chatType}:{targetId}");
    let kv = ctx.openKv()?;
    let policy = stored(&kv, "qqOfficial.policy").await;
    let allowed = allowsProactive(&policy, ctx.config, targetId);
    let statKey = format!("qqOfficial.proactive.{targetId}");
    let stats = stored(&kv, &statKey).await;
    let now = nowMs();
    let mut activity = Activity::recent(&stats, now);
    if let Some(outcome @ ("sent" | "skipped")) = args.get("recordOutcome").and_then(Value::as_str)
    {
        let sent = outcome == "sent";
        activity.record(&kv, &statKey, sent, now).await;
        return activity.recordResult(&chatKey, targetId, sent);
    }

    let messages = stored(&kv, "qqOfficial.messages").await;
    let mut recentCount = 0usize;
    let mut unreadCount = 0usize;
    for item in messages["items"].as_array().into_iter().flatten() {
        if item["targetId"].as_str() == Some(targetId) {
            recentCount += 1;
            if item["read"] != true {
                unreadCount += 1;
            }
        }
    }
    let (allow, probability, roll, reason) = activity.decide(args, allowed, now, recentCount);
    output(json!({
        "chatKey": chatKey,
        "targetId": targetId,
        "allow": allow,
        "shouldSpeak": allow,
        "probability": probability,
        "roll": roll,
        "unreadCount": unreadCount,
        "recentMessageCount": recentCount,
        "reason": reason,
        "sentLastHour": activity.sentTimestamps.len(),
    }))
}
