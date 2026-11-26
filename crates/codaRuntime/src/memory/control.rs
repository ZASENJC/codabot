//! 仅供已认证的桌面 sidecar。作用域由 Bun 的工具宿主按发送方推导。
use super::*;
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(crate) struct Write {
    content: String,
    writer: String,
    speaker: Option<String>,
    source: Option<String>,
    scope: Option<String>,
    pinned: Option<bool>,
}
impl Write {
    fn bound(&self) -> MemoryWrite<'_> {
        MemoryWrite {
            content: &self.content,
            writer: &self.writer,
            speaker: self.speaker.as_deref(),
            source: self.source.as_deref(),
        }
    }
}
#[derive(Deserialize)]
pub(crate) struct Embedding {
    id: String,
    vector: Vec<f32>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Command {
    Configure {
        enabled: bool,
        model: Option<String>,
    },
    Generation,
    Add {
        write: Write,
        generation: Option<String>,
    },
    Update {
        id: String,
        scopes: Vec<String>,
        write: Write,
        generation: Option<String>,
    },
    Invalidate {
        id: String,
        scopes: Vec<String>,
        reason: String,
        generation: Option<String>,
    },
    Search {
        scopes: Vec<String>,
        query: String,
    },
    Hybrid {
        scopes: Vec<String>,
        query: String,
        model: String,
        vector: Vec<f32>,
    },
    Pending {
        model: String,
    },
    Embeddings {
        model: String,
        generation: String,
        items: Vec<Embedding>,
    },
    Stats {
        model: String,
    },
    Pinned {
        scope: String,
    },
    Count,
    Clear,
    Remove {
        scopes: Vec<String>,
    },
    ReadDocument {
        admin: bool,
    },
    Nickname {
        nickname: String,
    },
    SaveDocument {
        content: String,
        revision: String,
        admin: bool,
    },
}
impl MemoryStore {
    fn stamp(&self, generation: u64) -> String {
        format!("{}/{generation}", self.identity)
    }
    fn requireCurrent(&self, settings: &Settings, generation: Option<String>) -> MemoryResult<()> {
        settings.requireEnabled()?;
        if generation.is_some_and(|g| g != self.stamp(settings.generation)) {
            return Err(MemoryError::new(409, "记忆库已变更"));
        }
        Ok(())
    }
    pub(crate) fn control(&self, command: Command) -> MemoryResult<Value> {
        use Command::*;
        Ok(match command {
            Configure { enabled, model } => {
                self.configure(enabled, model.as_deref())?;
                Value::Null
            }
            Generation => {
                let state = self.lock()?;
                state.db()?;
                json!(self.stamp(state.settings.generation))
            }
            Add { write, generation } => json!(self.transaction(|db, s| {
                self.requireCurrent(s, generation)?;
                store::add(
                    db,
                    write
                        .scope
                        .as_deref()
                        .ok_or_else(|| MemoryError::new(400, "缺少作用域"))?,
                    write.pinned.unwrap_or(false),
                    write.bound(),
                    None,
                )
            })?),
            Update {
                id,
                scopes,
                write,
                generation,
            } => json!(self.transaction(|db, s| {
                self.requireCurrent(s, generation)?;
                store::update(db, &id, &scopes, write.bound())
            })?),
            Invalidate {
                id,
                scopes,
                reason,
                generation,
            } => {
                self.transaction(|db, s| {
                    self.requireCurrent(s, generation)?;
                    store::invalidate(db, &id, &scopes, &reason)
                })?;
                Value::Null
            }
            Search { scopes, query } => json!(self.searchMemories(&scopes, &query)?),
            Hybrid {
                scopes,
                query,
                model,
                vector,
            } => json!(self.hybridSearch(&scopes, &query, &model, &vector)?),
            Pending { model } => {
                let (generation, rows) = self.pending(&model)?;
                json!({"generation":self.stamp(generation),"rows":rows.into_iter().map(|(id,content)|json!({"id":id,"content":content})).collect::<Vec<_>>()})
            }
            Embeddings {
                model,
                generation,
                items,
            } => {
                self.transaction(|db,s|{
                if s.enabled && s.model.as_ref()==Some(&model) && self.stamp(s.generation)==generation {
                    let mut update=db.prepare("update memories set embedding = ?, embeddingModel = ? where id = ? and invalidAt is null")?;
                    for item in items { let bytes:Vec<_>=item.vector.iter().flat_map(|v|v.to_ne_bytes()).collect(); update.execute(params![bytes,model,item.id])?; }
                } Ok(())
            })?;
                Value::Null
            }
            Stats { model } => json!(self.embeddingStats(&model)?),
            Pinned { scope } => json!(self.pinnedMemories(&scope)?),
            Count => json!(self.countMemories()?),
            Clear => json!(self.clearMemories()?),
            Remove { scopes } => json!(self.removeMemoryScopes(&scopes)?),
            ReadDocument { admin } => self.readDocument(admin)?,
            Nickname { nickname } => self.saveNickname(&nickname)?,
            SaveDocument {
                content,
                revision,
                admin,
            } => self.saveDocument(&content, &revision, !admin, admin)?,
        })
    }
}
