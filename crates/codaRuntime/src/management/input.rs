use super::{TurnError, Value, WorkAction};

pub(super) struct Input {
    pub directory: String,
    pub file: Option<String>,
    pub leaf: Option<String>,
    pub name: Option<String>,
    pub archived: Option<bool>,
    pub ids: Option<Vec<String>>,
    pub reply: Option<String>,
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
                | WorkAction::Rename
                | WorkAction::Archive
                | WorkAction::Message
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
            ids: None,
            reply: None,
            id: None,
        };
        match action {
            WorkAction::Get => {
                request.leaf = v
                    .get("leafId")
                    .map(|s| text(s, 1024).map(str::to_owned))
                    .transpose()?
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
