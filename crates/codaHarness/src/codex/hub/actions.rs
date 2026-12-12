//! 桌面 Codex 操作白名单。线程、连接、工作目录和权限只从宿主会话取用。
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CodexAction {
    Review {
        target: ReviewTarget,
    },
    Compact,
    Rename {
        name: String,
    },
    Threads {
        list: ThreadList,
        query: Option<String>,
        cursor: Option<String>,
    },
    Archive,
    Restore {
        threadId: String,
    },
    Turns,
    Revert {
        before: String,
        latest: String,
    },
    Goal,
    SetGoal {
        objective: String,
        budget: Option<u64>,
    },
    ChangeGoal {
        status: GoalStatus,
    },
    ClearGoal,
    Plugins,
    Mcp {
        cursor: Option<String>,
    },
    ReloadMcp,
    Hooks,
    Processes {
        cursor: Option<String>,
    },
    Terminate {
        process: String,
    },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ReviewTarget {
    UncommittedChanges,
    BaseBranch { branch: String },
    Commit { sha: String },
    Custom { instructions: String },
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ThreadList {
    History,
    Archived,
    Agents,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalStatus {
    Paused,
    Active,
    Complete,
}

pub(super) enum NativeTurn {
    Review(Value),
    Compact,
}

impl NativeTurn {
    pub(super) fn params(&self, id: &str) -> (&'static str, Value) {
        match self {
            Self::Review(target) => (
                "review/start",
                json!({"threadId":id,"delivery":"inline","target":target}),
            ),
            Self::Compact => ("thread/compact/start", json!({"threadId":id})),
        }
    }
}

fn invalid(message: &str) -> AcpError {
    AcpError::bad("ACP_SESSION_INVALID", message)
}
fn text(value: &str, limit: usize) -> Result<&str, AcpError> {
    let value = value.trim();
    if value.is_empty() || value.len() > limit || value.contains('\0') {
        return Err(invalid("请输入有效的 Codex 参数"));
    }
    Ok(value)
}

impl ReviewTarget {
    fn value(&self) -> Result<Value, AcpError> {
        Ok(match self {
            Self::UncommittedChanges => json!({"type":"uncommittedChanges"}),
            Self::BaseBranch { branch } => {
                let branch = text(branch, 512)?;
                if branch.starts_with('-') || branch.contains(char::is_whitespace) {
                    return Err(invalid("无效的基准分支"));
                }
                json!({"type":"baseBranch","branch":branch})
            }
            Self::Commit { sha } => {
                if !(7..=64).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(invalid("请输入提交的 SHA"));
                }
                json!({"type":"commit","sha":sha,"title":null})
            }
            Self::Custom { instructions } => {
                json!({"type":"custom","instructions":text(instructions,16000)?})
            }
        })
    }
}

pub(super) async fn request(
    conn: &AcpConnection,
    method: &str,
    params: Value,
) -> Result<Value, AcpError> {
    conn.request(method, params, Some(rpcTimeout))
        .await
        .map_err(|err| {
            if err.code == -32601 {
                AcpError::unsupported(format!("本机 Codex 不支持 {method}，请检查 CLI 版本"))
            } else {
                mapRpcError("CODEX_ACTION_FAILED", err)
            }
        })
}

fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn matchesDir(item: &Value, dir: &str) -> bool {
    item["cwd"].as_str().is_some_and(|s| pathsEqual(s, dir))
}

pub(super) fn turnSettings(
    id: &str,
    model: &str,
    preset: &str,
    effort: &str,
    mode: Option<&str>,
) -> Value {
    let (_, approval, sandbox) = presetToCodexPolicy(preset);
    let mut settings = json!({
        "threadId": id, "model": model,
        "approvalPolicy": approval, "sandboxPolicy": sandbox,
    });
    let effort = (!effort.is_empty()).then(|| normalizeEffortForCodex(effort));
    if let Some(mode) = mode {
        // 协作模式覆盖顶层模型和强度，null 让 CLI 选择内置模式指令。
        settings["collaborationMode"] = json!({
            "mode": mode,
            "settings": { "model": model, "reasoning_effort": effort, "developer_instructions": null },
        });
    } else if let Some(effort) = effort {
        settings["effort"] = json!(effort);
    }
    settings
}

fn workspaceThreads(list: &Value, dir: &str, parent: Option<&str>) -> Vec<Value> {
    let mut rows = Vec::new();
    for thread in items(&list["data"]) {
        if !matchesDir(thread, dir) || !thread["id"].is_string() {
            continue;
        }
        let belongs = match parent {
            Some(id) => thread["parentThreadId"] == id,
            None => !thread["parentThreadId"].is_string() && !thread["agentRole"].is_string(),
        };
        if !belongs {
            continue;
        }
        let label = ["name", "agentNickname", "preview", "id"]
            .iter()
            .find_map(|k| thread[*k].as_str().filter(|s| !s.trim().is_empty()))
            .unwrap_or_default();
        rows.push(json!({
            "id": thread["id"], "name": label.chars().take(180).collect::<String>(),
            "detail": thread["status"]["type"], "model": thread["model"],
            "active": thread["status"]["type"] == "active" || thread["canAcceptDirectInput"] == false,
        }));
    }
    rows
}

impl CodexHub {
    pub(super) fn updateGoal(&self, sid: &str, conn: &Arc<AcpConnection>, goal: &Value) {
        let mut sessions = self.sessions.lock();
        let Some(sess) = sessions.get_mut(sid) else {
            return;
        };
        if !sess
            .conn
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, conn))
        {
            return;
        }
        sess.goalActive = goal["status"] == "active";
        drop(sessions);
        self.broadcast(AcpStreamEvent::CodexGoal {
            sessionId: sid.to_owned(),
            goal: goal.clone(),
        });
    }

    pub(super) async fn pauseGoal(&self, sid: &str, origin: &str) -> Result<(), AcpError> {
        let binding = self
            .sessions
            .lock()
            .get(sid)
            .filter(|s| s.goalActive)
            .and_then(|s| Some((s.conn.clone()?, s.threadId.clone()?)));
        if let Some((conn, id)) = binding
            && !conn.isClosed()
        {
            let result = request(
                &conn,
                "thread/goal/set",
                json!({"threadId":id,"origin":origin,"status":"paused"}),
            )
            .await?;
            self.updateGoal(sid, &conn, &result["goal"]);
        }
        Ok(())
    }

    pub async fn action(
        self: &Arc<Self>,
        sid: &str,
        action: CodexAction,
    ) -> Result<Value, AcpError> {
        use CodexAction::*;
        let native = match &action {
            Review { target } => Some((NativeTurn::Review(target.value()?), "/review")),
            Compact => Some((NativeTurn::Compact, "/compact")),
            _ => None,
        };
        if let Some((turn, label)) = native {
            let req = AcpPromptRequest {
                text: label.to_owned(),
                promptId: None,
                attachments: Vec::new(),
            };
            self.startTurn(sid, req, Some(turn)).await?;
            return Ok(json!({}));
        }
        let lock = self.sessionLoadLocks.get(sid);
        let _guard = lock
            .try_lock()
            .map_err(|_| AcpError::conflict("ACP_TURN_RUNNING", "会话正在加载或关闭"))?;
        let (dir, tid, connection, preset, model, effort, mode) = {
            let sessions = self.sessions.lock();
            let sess = sessions.get(sid).ok_or_else(|| {
                AcpError::notFound("ACP_SESSION_NOT_FOUND", "请重新打开 Codex 会话")
            })?;
            if sess.goalActive && matches!(action, Revert { .. }) {
                return Err(AcpError::conflict(
                    "ACP_TURN_RUNNING",
                    "请先暂停当前目标再回退",
                ));
            }
            if (sess.running || sess.starting)
                && matches!(
                    action,
                    Archive
                        | Revert { .. }
                        | SetGoal { .. }
                        | ChangeGoal {
                            status: GoalStatus::Active
                        }
                        | Rename { .. }
                )
            {
                return Err(AcpError::conflict(
                    "ACP_TURN_RUNNING",
                    "请等待当前回合结束",
                ));
            }
            (
                sess.directory.clone(),
                sess.threadId.clone(),
                sess.conn.clone(),
                sess.preset.clone(),
                sess.modelValue.clone(),
                sess.effortValue.clone(),
                sess.collaborationMode,
            )
        };
        let id = tid.as_deref().unwrap_or_default();
        if matches!(
            action,
            Threads { .. } | Restore { .. } | Plugins | Hooks | Mcp { .. } | ReloadMcp
        ) {
            let conn = self.ensureConnection(Lane::Native, Some(&dir)).await?;
            return self.projectAction(&conn, &dir, id, action).await;
        }
        if id.is_empty() {
            return Err(invalid("请先发送一条消息建立 Codex 线程"));
        }
        let conn = connection.filter(|c| !c.isClosed()).ok_or_else(|| {
            AcpError::unavailable("ACP_DISCONNECTED", "Codex 已断开，请重新打开会话")
        })?;
        let params = json!({"threadId":id});
        match action {
            Rename { name } => {
                let name = text(&name, 512)?;
                request(&conn, "thread/name/set", json!({"threadId":id,"name":name})).await?;
                if let Some(s) = self.sessions.lock().get_mut(sid) {
                    s.title = name.to_owned();
                }
            }
            Archive => {
                self.pauseGoal(sid, "user").await?;
                request(&conn, "thread/archive", params).await?;
                self.threadToSession.lock().remove(id);
                let removed = self.sessions.lock().remove(sid);
                if let Some(s) = removed {
                    self.revokeGrant(s.toolkitGrant.as_deref());
                }
                self.cancelPendingForSession(sid);
            }
            Turns | Revert { .. } => {
                let snapshot = request(
                    &conn,
                    "thread/read",
                    json!({"threadId":id,"includeTurns":true}),
                )
                .await?;
                let thread = &snapshot["thread"];
                if !matchesDir(thread, &dir) || thread["id"] != id {
                    return Err(invalid("线程与工程不匹配"));
                }
                let turns = thread["turns"]
                    .as_array()
                    .ok_or_else(|| invalid("无法取得回合记录"))?;
                let latest = turns
                    .last()
                    .and_then(|t| t["id"].as_str())
                    .unwrap_or_default();
                let Revert {
                    before,
                    latest: expected,
                } = action
                else {
                    let data=turns.iter().enumerate().rev().map(|(i,t)|{
                        let title=items(&t["items"]).find(|item|item["type"]=="userMessage")
                            .and_then(|item| items(&item["content"]).find_map(|b|b["text"].as_str())).unwrap_or_default();
                        json!({"id":t["id"],"name":format!("第 {} 回合",i+1),"detail":title.chars().take(120).collect::<String>()})
                    }).collect::<Vec<_>>();
                    return Ok(
                        json!({"items":data,"latest":latest,"legacy":thread["historyMode"]=="legacy"}),
                    );
                };
                if latest != expected
                    || latest.is_empty()
                    || thread["status"]["type"] == "active"
                    || turns.iter().any(|t| t["status"] == "inProgress")
                {
                    return Err(AcpError::conflict(
                        "ACP_TURN_RUNNING",
                        "会话已变化，请刷新回合记录",
                    ));
                }
                let cut = turns
                    .iter()
                    .position(|t| t["id"] == before)
                    .ok_or_else(|| invalid("未找到该回合"))?;
                let result = conn
                    .request(
                        "thread/revert",
                        json!({"threadId":id,"beforeTurnId":before}),
                        Some(rpcTimeout),
                    )
                    .await;
                match result {
                    Err(e) if e.code == -32601 => {
                        request(
                            &conn,
                            "thread/rollback",
                            json!({"threadId":id,"numTurns":turns.len()-cut}),
                        )
                        .await?;
                    }
                    Err(e) => return Err(mapRpcError("CODEX_ACTION_FAILED", e)),
                    Ok(_) => {}
                }
                let messages = replayTurns(&turns[..cut]);
                if let Some(s) = self.sessions.lock().get_mut(sid) {
                    s.messages = messages;
                    s.plan.clear();
                    s.focus = None;
                    s.usage = None;
                    s.contextUsage = None;
                    s.updatedAt = unixSecToRfc3339(nowSecs());
                }
            }
            Goal => {
                let result = request(&conn, "thread/goal/get", params).await?;
                self.updateGoal(sid, &conn, &result["goal"]);
                return Ok(result);
            }
            ClearGoal => {
                let result = request(
                    &conn,
                    "thread/goal/clear",
                    json!({"threadId":id,"origin":"user"}),
                )
                .await?;
                self.updateGoal(sid, &conn, &Value::Null);
                return Ok(result);
            }
            SetGoal { .. } | ChangeGoal { .. } => {
                let mut change = json!({"threadId":id,"origin":"user"});
                match action {
                    SetGoal { objective, budget } => {
                        change["objective"] = json!(text(&objective, 16000)?);
                        if let Some(n) = budget {
                            if n == 0 || n > 9_007_199_254_740_991 {
                                return Err(invalid("目标预算须为正整数"));
                            }
                            change["tokenBudget"] = json!(n);
                        }
                        change["status"] = json!("active");
                    }
                    ChangeGoal { status } => {
                        change["status"] = json!(match status {
                            GoalStatus::Paused => "paused",
                            GoalStatus::Active => "active",
                            GoalStatus::Complete => "complete",
                        })
                    }
                    _ => unreachable!(),
                }
                if change["status"] == "active" {
                    if self.streams.lock().is_empty() {
                        return Err(AcpError::conflict(
                            "ACP_DISCONNECTED",
                            "请等到会话事件流连接后再启动目标",
                        ));
                    }
                    let (_, model) =
                        decodeModelValue(&model).ok_or_else(|| invalid("请先选择模型"))?;
                    let settings = turnSettings(id, &model, &preset, &effort, mode);
                    request(&conn, "thread/settings/update", settings).await?;
                }
                let result = request(&conn, "thread/goal/set", change).await?;
                self.updateGoal(sid, &conn, &result["goal"]);
                if result["goal"]["status"] == "active" && self.streams.lock().is_empty() {
                    self.pauseGoal(sid, "automatic").await?;
                    return Err(AcpError::conflict(
                        "ACP_DISCONNECTED",
                        "界面已断开，目标已暂停",
                    ));
                }
                return Ok(result);
            }
            Processes { cursor } => {
                let cursor = cursor.as_deref().map(|s| text(s, 2048)).transpose()?;
                let result = request(
                    &conn,
                    "thread/backgroundTerminals/list",
                    json!({"threadId":id,"cursor":cursor}),
                )
                .await?;
                let data = items(&result["data"])
                    .map(|p| json!({"id":p["processId"],"name":p["command"],"detail":p["cwd"]}))
                    .collect::<Vec<_>>();
                return Ok(json!({"items":data,"nextCursor":result["nextCursor"]}));
            }
            Terminate { process } => {
                request(
                    &conn,
                    "thread/backgroundTerminals/terminate",
                    json!({"threadId":id,"processId":text(&process,128)?}),
                )
                .await?;
            }
            _ => unreachable!(),
        }
        Ok(json!({}))
    }

    async fn projectAction(
        &self,
        conn: &AcpConnection,
        dir: &str,
        id: &str,
        action: CodexAction,
    ) -> Result<Value, AcpError> {
        use CodexAction::*;
        let data: Vec<Value> = match action {
            Threads {
                list,
                query,
                cursor,
            } => {
                let mut filter = json!({"cwd":dir,"archived":list==ThreadList::Archived,"modelProviders":[],"sortKey":"updated_at","limit":50});
                if let Some(cursor) = cursor {
                    filter["cursor"] = json!(text(&cursor, 2048)?);
                }
                if let Some(query) = query {
                    filter["searchTerm"] = json!(text(&query, 512)?);
                }
                let parent = if list == ThreadList::Agents {
                    if id.is_empty() {
                        return Err(invalid("请先建立原生线程"));
                    }
                    filter["sourceKinds"] = json!([
                        "subAgent",
                        "subAgentReview",
                        "subAgentCompact",
                        "subAgentThreadSpawn",
                        "subAgentOther"
                    ]);
                    filter["parentThreadId"] = json!(id);
                    Some(id)
                } else {
                    None
                };
                let result = request(conn, "thread/list", filter).await?;
                let mut rows = workspaceThreads(&result, dir, parent);
                if list != ThreadList::Archived {
                    let hidden = self.hiddenSessions.lock();
                    rows.retain(|row| row["id"].as_str().is_some_and(|id| !hidden.contains(id)));
                }
                let aliases = self.threadToSession.lock();
                for row in &mut rows {
                    if let Some(sid) = row["id"].as_str().and_then(|s| aliases.get(s)) {
                        row["sessionId"] = json!(sid);
                    }
                }
                return Ok(json!({"items":rows,"nextCursor":result["nextCursor"]}));
            }
            Restore { threadId } => {
                let archived=request(conn,"thread/list",json!({"cwd":dir,"archived":true,"modelProviders":[],"includedThreadIds":[threadId],"limit":100})).await?;
                if !workspaceThreads(&archived, dir, None)
                    .iter()
                    .any(|t| t["id"] == threadId)
                {
                    return Err(invalid("未找到当前工程内的已归档线程"));
                }
                request(conn, "thread/unarchive", json!({"threadId":threadId})).await?;
                if self.hiddenSessions.lock().contains(&threadId) {
                    let updated = {
                        let mut hidden = self.hiddenSessions.lock();
                        hidden.remove(&threadId);
                        hidden.clone()
                    };
                    saveHiddenSessions(&self.harnessDir, &updated)?;
                }
                return Ok(json!({}));
            }
            Plugins => {
                let result = request(conn, "plugin/list", json!({"cwds":[dir]})).await?;
                items(&result["marketplaces"]).flat_map(|m|items(&m["plugins"]).map(move |p|json!({
                    "id":p["id"], "name":p["name"],"detail":m["name"],"installed":p["installed"],"enabled":p["enabled"]
                }))).collect()
            }
            Mcp { cursor } => {
                let cursor = cursor.as_deref().map(|s| text(s, 2048)).transpose()?;
                let result =
                    request(conn, "mcpServerStatus/list", json!({"cursor":cursor})).await?;
                let data = items(&result["data"])
                    .map(|s| {
                        json!({
                            "name":s["name"], "detail":s["authStatus"],
                            "count":s["tools"].as_object().map(|t|t.len())
                        })
                    })
                    .collect::<Vec<_>>();
                return Ok(json!({"items":data,"nextCursor":result["nextCursor"]}));
            }
            ReloadMcp => {
                request(conn, "config/mcpServer/reload", json!({})).await?;
                return Ok(json!({}));
            }
            Hooks => {
                let result = request(conn, "hooks/list", json!({"cwds":[dir]})).await?;
                items(&result["data"])
                    .filter(|row| matchesDir(row, dir))
                    .flat_map(|row| {
                        items(&row["hooks"]).map(|h|json!({
                    "name":h["eventName"],"detail":h["handlerType"],"enabled":h["enabled"]
                }))
                    })
                    .collect()
            }
            _ => unreachable!(),
        };
        Ok(json!({"items":data}))
    }
}
