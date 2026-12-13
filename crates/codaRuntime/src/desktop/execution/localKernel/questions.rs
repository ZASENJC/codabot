//! 原生内核的澄清问题走普通卡。它们不能创建授权、提取长期记忆或改变权限模式。
use super::{
    native::{Session, external},
    *,
};
use crate::approval::Asker;

struct Field {
    key: String,
    prompt: String,
    choices: Vec<(String, Value)>,
    other: Option<String>,
}

fn label(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && text.len() <= 1024).then(|| text.to_owned())
}

// 仅转换有限的普通文本、枚举和布尔值。嵌套表单、凭据字段和 URL 挑战交还 CLI。
fn fields(schema: &Value) -> Option<Vec<Field>> {
    if schema["type"] != "object" {
        return None;
    }
    let properties = schema.get("properties")?.as_object()?;
    if properties.is_empty() || properties.len() > 16 {
        return None;
    }
    let mut out = Vec::new();
    for (key, item) in properties {
        let title = label(item["title"].as_str().unwrap_or(key))?;
        let description = item["description"].as_str().unwrap_or("");
        if description.len() > 1024 {
            return None;
        }
        let prompt = match label(description) {
            Some(extra) if extra != title => format!("{title}\n{extra}"),
            _ => title,
        };
        let id = format!("{key} {prompt}").to_lowercase();
        if key.len() > 128
            || [
                "password",
                "passwd",
                "secret",
                "token",
                "api key",
                "apikey",
                "api_key",
                "密码",
                "密钥",
                "验证码",
                "口令",
            ]
            .iter()
            .any(|s| id.contains(s))
            || item.get("format").is_some()
            || item.get("$ref").is_some()
            || item["writeOnly"] == true
        {
            return None;
        }
        // 先检查所有字段，包括 Codex 生成的可选自由回答。通过后才与主问题合并。
        if key.strip_suffix("_other").is_some_and(|name| {
            properties
                .get(name)
                .is_some_and(|it| it["oneOf"].is_array())
        }) {
            if item["type"] != "string" || item.get("enum").is_some() || item.get("oneOf").is_some()
            {
                return None;
            }
            continue;
        }
        let mut choices = match item["type"].as_str()? {
            "boolean" => vec![("是".into(), json!(true)), ("否".into(), json!(false))],
            "string" => {
                if let Some(values) = item.get("oneOf") {
                    values
                        .as_array()?
                        .iter()
                        .map(|it| {
                            let value = it["const"].as_str()?;
                            Some((label(it["title"].as_str().unwrap_or(value))?, json!(value)))
                        })
                        .collect::<Option<Vec<_>>>()?
                } else if let Some(values) = item.get("enum") {
                    values
                        .as_array()?
                        .iter()
                        .map(|value| Some((label(value.as_str()?)?, value.clone())))
                        .collect::<Option<Vec<_>>>()?
                } else {
                    vec![]
                }
            }
            _ => return None,
        };
        if choices.len() > 24
            || choices
                .iter()
                .enumerate()
                .any(|(i, (s, _))| choices[..i].iter().any(|(k, _)| k == s))
        {
            return None;
        }
        let other = format!("{key}_other");
        let other = if item["oneOf"].is_array()
            && properties
                .get(&other)
                .is_some_and(|it| it["type"] == "string")
        {
            choices.push(("填写其他回答".into(), Value::Null));
            Some(other)
        } else {
            None
        };
        out.push(Field {
            key: key.clone(),
            prompt,
            choices,
            other,
        });
    }
    (!out.is_empty() && out.len() <= 8).then_some(out)
}

impl LocalTurn<'_> {
    pub(super) async fn askNative(
        &self,
        native: &Session<'_>,
        title: &str,
        prompt: &str,
        choices: &[String],
    ) -> Result<Option<String>> {
        let channel = native.question.context("此回合没有可用的提问通道")?;
        let id = Uuid::new_v4().to_string();
        let frame = |status: &str| json!({"type":"tool","blockId":id,"tool":{"id":id,"name":"localKernel","args":{"operation":title},"status":status}});
        self.tx.send(frame("running")).await?;
        let mut request = json!({"title":title,"question":prompt});
        if !choices.is_empty() {
            request["options"] = json!(choices);
        }
        let answer = channel.ask(&id, request, &self.signals.cancelled).await;
        self.tx
            .send(frame(if answer.is_ok() {
                "success"
            } else {
                "interrupted"
            }))
            .await?;
        let answer = answer.map_err(|e| anyhow!(e))?;
        if answer["skipped"] == true {
            return Ok(None);
        }
        Ok(answer["answer"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 16384)
            .map(str::to_owned))
    }

    async fn collectFields(
        &self,
        native: &Session<'_>,
        request: &AcpElicitRequest,
    ) -> Result<Option<Value>> {
        let Some(fields) = request.schema.as_ref().and_then(fields) else {
            return Ok(None);
        };
        let mut response = json!({});
        let count = fields.len();
        let source = if self.kernel == "agy" {
            "Antigravity"
        } else {
            "Codex"
        };
        for (i, field) in fields.into_iter().enumerate() {
            let title = format!("{source} 提问 · {} / {count}", i + 1);
            let names: Vec<_> = field.choices.iter().map(|(name, _)| name.clone()).collect();
            let prompt = format!("{}\n请勿输入密码、凭据或验证码。", field.prompt);
            let Some(answer) = self.askNative(native, &title, &prompt, &names).await? else {
                return Ok(None);
            };
            if names.is_empty() {
                response[field.key] = json!(answer);
            } else {
                match field.choices.into_iter().find(|(name, _)| name == &answer) {
                    Some((_, Value::Null)) if field.other.is_some() => {
                        let Some(value) = self.askNative(native, &title, &prompt, &[]).await?
                        else {
                            return Ok(None);
                        };
                        response[field.other.unwrap_or_default()] = json!(value)
                    }
                    Some((_, value)) => response[field.key] = value,
                    None => return Ok(None),
                }
            }
        }
        Ok(Some(response))
    }

    pub(super) async fn elicit(
        &self,
        native: &Session<'_>,
        request: AcpElicitRequest,
    ) -> Result<()> {
        let result = self.collectFields(native, &request).await;
        let content = result.as_ref().ok().cloned().flatten();
        let action = if content.is_some() {
            "accept"
        } else {
            "cancel"
        };
        native
            .hub
            .replyElicit(
                &request.sessionId,
                AcpElicitReplyRequest {
                    requestId: request.requestId,
                    action: action.to_owned(),
                    content,
                },
            )
            .map_err(external)?;
        result.map(|_| ())
    }
}
