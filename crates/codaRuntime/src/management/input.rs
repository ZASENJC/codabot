use super::{TurnError, Value, WorkAction};

pub(super) struct Input {
    pub directory: String,
    pub file: Option<String>,
    pub leaf: Option<String>,
    pub name: Option<String>,
    pub archived: Option<bool>,
    pub entryId: Option<String>,
    pub ids: Option<Vec<String>>,
    pub reply: Option<String>,
    pub goalId: Option<String>,
    pub revision: Option<u64>,
    pub goalAction: Option<String>,
    pub id: Option<String>,
}
fn invalid() -> TurnError {
    TurnError::bad("参数错误")
}
fn text(v: &Value, max: usize) -> Result<&str, TurnError> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= max)
        .ok_or_else(invalid)
}
impl Input {
    pub(super) fn parse(action: WorkAction, v: &Value) -> Result<Self, TurnError> {
        let directory = text(&v["directory"], 4096)?.into();
        let file = if matches!(
            action,
            WorkAction::Get
                | WorkAction::GoalGet
                | WorkAction::GoalCancel
                | WorkAction::Rename
                | WorkAction::Archive
                | WorkAction::Message
                | WorkAction::Rewind
                | WorkAction::Fork
                | WorkAction::Services
                | WorkAction::ServiceOutput
                | WorkAction::ServiceStop
        ) {
            let s = v["sessionFile"]
                .as_str()
                .filter(|s| {
                    s.strip_suffix(".jsonl").is_some_and(|stem| {
                        !stem.is_empty()
                            && stem
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    })
                })
                .ok_or_else(invalid)?;
            Some(s.into())
        } else {
            None
        };
        let mut request = Self {
            directory,
            file,
            leaf: None,
            name: None,
            archived: None,
            entryId: None,
            ids: None,
            reply: None,
            goalId: None,
            revision: None,
            goalAction: None,
            id: None,
        };
        match action {
            WorkAction::Get | WorkAction::GoalGet => {
                request.leaf = v
                    .get("leafId")
                    .map(|s| text(s, 1024).map(str::to_owned))
                    .transpose()?
            }
            WorkAction::GoalCancel => {
                let obj = v.as_object().ok_or_else(invalid)?;
                for (key, value) in obj {
                    if !matches!(
                        key.as_str(),
                        "directory" | "sessionFile" | "goalId" | "revision" | "action"
                    ) || value.is_null()
                    {
                        return Err(invalid());
                    }
                }
                let goalAction = obj
                    .get("action")
                    .and_then(Value::as_str)
                    .filter(|s| *s == "cancel")
                    .ok_or_else(invalid)?;
                let rawGoalId = obj
                    .get("goalId")
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?;
                let goalId = rawGoalId.trim_matches(|c: char| {
                    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
                });
                if goalId.is_empty() || rawGoalId.encode_utf16().count() > 64 {
                    return Err(invalid());
                }
                let revision = obj
                    .get("revision")
                    .and_then(Value::as_u64)
                    .filter(|&n| n >= 1)
                    .ok_or_else(invalid)?;
                request.goalId = Some(goalId.to_owned());
                request.revision = Some(revision);
                request.goalAction = Some(goalAction.to_owned());
            }
            WorkAction::Rename => {
                let name = v["name"]
                    .as_str()
                    .ok_or_else(invalid)?
                    .trim_matches(|c: char| {
                        c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
                    });
                if name.is_empty() || name.encode_utf16().count() > 80 {
                    return Err(invalid());
                }
                request.name = Some(name.into());
            }
            WorkAction::Archive => {
                let archived = v.get("archived").and_then(Value::as_bool).ok_or_else(invalid)?;
                request.archived = Some(archived);
            }
            WorkAction::Message => {
                request.ids = v
                    .get("entryIds")
                    .map(|list| {
                        list.as_array()
                            .filter(|ids| (1..=1000).contains(&ids.len()))
                            .ok_or_else(invalid)?
                            .iter()
                            .map(|s| text(s, 128).map(str::to_owned))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?;
                request.reply = v
                    .get("replyTo")
                    .map(|s| text(s, 128).map(str::to_owned))
                    .transpose()?;
                if request.ids.is_some() == request.reply.is_some() {
                    return Err(TurnError::bad("请选择要删除的消息"));
                }
            }
            WorkAction::Rewind => {
                request.entryId = Some(text(&v["entryId"], 128)?.into());
            }
            WorkAction::Fork => {
                request.entryId = v
                    .get("entryId")
                    .map(|s| text(s, 128).map(str::to_owned))
                    .transpose()?;
                request.reply = v
                    .get("replyTo")
                    .map(|s| text(s, 128).map(str::to_owned))
                    .transpose()?;
                if request.entryId.is_some() == request.reply.is_some() {
                    return Err(TurnError::bad("请选择要创建分支的回复"));
                }
            }
            WorkAction::ServiceOutput | WorkAction::ServiceStop => {
                let id = text(&v["id"], 32)?;
                if !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
                    return Err(invalid());
                }
                request.id = Some(id.into());
            }
            _ => {}
        }
        Ok(request)
    }
}
