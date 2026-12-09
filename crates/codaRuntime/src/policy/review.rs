use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    Auto,
    Ask,
    Full,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BuiltinKind {
    Tool,
    Node,
    Ext,
    Skill,
    Agent,
}

/// 宿主逐调用从当前设置、工作区与受信登记表装配；未取得任何一项都须中止审查。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedReviewContext {
    pub mode: PermissionMode,
    pub workspace: Option<String>,
    pub home: String,
    pub protectedPluginPaths: Vec<String>,
    pub isBuiltinTeamContext: bool,
    pub readonlyOperations: BTreeSet<String>,
    pub builtinNames: BTreeMap<BuiltinKind, BTreeSet<String>>,
    /// 本回合已读过远端终端或命令输出；由审批层按回合状态填入，宿主装配时恒为 false。
    #[serde(default)]
    pub tainted: bool,
    /// 本回合由远端发起（远程联调来信）：完全访问模式也不免污点确认。由审批层按回合状态填入，宿主装配时恒为 false。
    #[serde(default)]
    pub remoteOrigin: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewInput {
    pub name: String,
    pub params: Map<String, Value>,
    // JSON 只能描述待审调用。权限、内置项和保护路径须由 Rust 另行传入。
    #[serde(skip)]
    pub context: Option<TrustedReviewContext>,
}

#[derive(Debug, Serialize)]
pub(super) struct ReviewRequest<'a> {
    pub name: &'a str,
    pub params: &'a Map<String, Value>,
    #[serde(flatten)]
    pub context: &'a TrustedReviewContext,
}

const maxReviewCodes: usize = 32;

/// 风险编码只含字母、数字与 `._:-`，最长 120 字符（与 `packages/bot` 的 `riskCode()` 一致）。
pub fn validReviewCode(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 120
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "Value", into = "Value")]
pub enum ReviewDecision {
    Allow,
    /// codes 是稳定的风险编码（docs/imConnectorDesign.md §5.3），供权限连接器匹配长期授权。
    Ask { reason: String, codes: Vec<String> },
    RequireConfirmation { reason: String },
    Blocked { reason: String },
}

impl TryFrom<Value> for ReviewDecision {
    type Error = &'static str;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        let Value::Object(mut fields) = value else {
            return Err("审查结果必须是对象");
        };
        match fields.remove("allow") {
            Some(Value::Bool(true)) if fields.is_empty() => Ok(Self::Allow),
            Some(Value::Bool(false)) => {
                let Some(Value::String(reason)) = fields.remove("reason") else {
                    return Err("需授权或拦截时必须说明原因");
                };
                if reason.trim().is_empty() {
                    return Err("审查原因不能为空");
                }
                let blocked = fields.remove("blocked");
                let confirm = fields.remove("requireConfirmation");
                let codes = match fields.remove("codes") {
                    None => None,
                    Some(Value::Array(items)) if items.len() <= maxReviewCodes => Some(
                        items
                            .into_iter()
                            .map(|item| match item {
                                Value::String(code) if validReviewCode(&code) => Ok(code),
                                _ => Err("审查结果的风险编码无效"),
                            })
                            .collect::<Result<Vec<_>, _>>()?,
                    ),
                    Some(_) => return Err("审查结果的风险编码无效"),
                };
                if !fields.is_empty() {
                    return Err("审查结果含未知字段");
                }
                if codes.is_some() && (blocked.is_some() || confirm.is_some()) {
                    return Err("只有需要授权的审查结果带风险编码");
                }
                match (blocked, confirm) {
                    (None, None) => Ok(Self::Ask {
                        reason,
                        codes: codes.unwrap_or_default(),
                    }),
                    (Some(Value::Bool(true)), None) => Ok(Self::Blocked { reason }),
                    (None, Some(Value::Bool(true))) => Ok(Self::RequireConfirmation { reason }),
                    _ => Err("审查结果的拦截与授权标志无效"),
                }
            }
            _ => Err("审查结果的放行变体无效"),
        }
    }
}

impl From<ReviewDecision> for Value {
    fn from(value: ReviewDecision) -> Self {
        match value {
            ReviewDecision::Allow => json!({"allow": true}),
            ReviewDecision::Ask { reason, codes } if codes.is_empty() => {
                json!({"allow": false, "reason": reason})
            }
            ReviewDecision::Ask { reason, codes } => {
                json!({"allow": false, "reason": reason, "codes": codes})
            }
            ReviewDecision::RequireConfirmation { reason } => {
                json!({"allow": false, "reason": reason, "requireConfirmation": true})
            }
            ReviewDecision::Blocked { reason } => {
                json!({"allow": false, "reason": reason, "blocked": true})
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{BotPolicy, PolicyInput, PolicyOutput};
    use coda_plugin_host::Cancellation;

    fn context(mode: PermissionMode, tainted: bool, remoteOrigin: bool) -> TrustedReviewContext {
        TrustedReviewContext {
            mode,
            workspace: Some("/srv/codaTaintTest/project".into()),
            home: "/srv/codaTaintTest".into(),
            protectedPluginPaths: Vec::new(),
            isBuiltinTeamContext: false,
            readonlyOperations: BTreeSet::new(),
            builtinNames: BTreeMap::new(),
            tainted,
            remoteOrigin,
        }
    }

    fn review(
        policy: &BotPolicy,
        name: &str,
        params: Value,
        context: TrustedReviewContext,
    ) -> ReviewDecision {
        let Value::Object(params) = params else {
            panic!("工具参数必须是对象");
        };
        let input = ReviewInput {
            name: name.into(),
            params,
            context: Some(context),
        };
        match policy
            .callBot(PolicyInput::Review(input), Cancellation::new())
            .expect("审查调用失败")
        {
            PolicyOutput::Review(decision) => decision,
            _ => panic!("审查返回了别的结果"),
        }
    }

    /// 完全访问只对主人发起的回合免去污点确认；联调来信回合、其他模式与硬性禁止照旧。
    #[test]
    fn fullAccessSkipsTaintCardOnlyForOwnerTurns() {
        use PermissionMode::{Ask, Auto, Full};
        let policy = BotPolicy::start().expect("内置策略启动失败");
        let decide = |name: &str, params: Value, mode, remoteOrigin| {
            review(&policy, name, params, context(mode, true, remoteOrigin))
        };
        let build = || json!({"command": "cargo test"});
        let write = || json!({"path": "/etc/hosts", "content": "x"});
        let confirm = |decision| matches!(decision, ReviewDecision::RequireConfirmation { .. });

        assert_eq!(decide("bash", build(), Full, false), ReviewDecision::Allow);
        assert_eq!(decide("write", write(), Full, false), ReviewDecision::Allow);
        assert!(confirm(decide("bash", build(), Auto, false)));
        assert!(confirm(decide("bash", build(), Ask, false)));
        assert!(confirm(decide("bash", build(), Full, true)));
        assert!(confirm(decide("write", write(), Full, true)));
        let wipe = json!({"command": "rm -rf /"});
        assert!(matches!(
            decide("bash", wipe, Full, false),
            ReviewDecision::Blocked { .. }
        ));
        let unknown = json!({"command": "rm -rf \"$TARGET\""});
        assert!(confirm(decide("bash", unknown, Full, false)));
    }
}
