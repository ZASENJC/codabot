use super::{
    array, attachments, blocksText, copyField, isCustom, isMessage, jsTrim, text, utf16Length,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn strings(data: &Value, required: &[&str], optional: &[&str]) -> bool {
    required.iter().all(|k| data[k].is_string())
        && optional
            .iter()
            .all(|k| data.get(k).is_none_or(Value::is_string))
}
fn trimmed<'a>(data: &'a Value, key: &str, max: usize) -> Option<&'a str> {
    let value = jsTrim(data[key].as_str()?);
    (!value.is_empty() && utf16Length(value) <= max).then_some(value)
}
fn validStatus(data: &Value) -> bool {
    trimmed(data, "content", 1000).is_some()
        && strings(data, &[], &["replyTo", "sourceMessageId", "timestamp"])
        && [("speaker", 120), ("speakerFile", 128)]
            .iter()
            .all(|(k, n)| data.get(k).is_none() || trimmed(data, k, *n).is_some())
        && data.get("id").is_none_or(|v| {
            v.as_str()
                .is_some_and(|s| (1..=128).contains(&utf16Length(s)))
        })
}
fn resultText(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.into();
    }
    array(content)
        .iter()
        .map(|part| {
            if part["type"] == "text" {
                text(part, "text").to_owned()
            } else {
                format!("[{}]", text(part, "type"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Default)]
struct Relations<'a> {
    users: HashMap<&'a str, Value>,
    permissions: HashMap<&'a str, Value>,
    results: HashMap<&'a str, &'a Value>,
    resultTimes: HashMap<&'a str, i64>,
    relays: HashMap<&'a str, &'a Value>,
    directs: HashMap<&'a str, &'a Value>,
    links: HashMap<&'a str, &'a Value>,
    goalRounds: HashMap<String, Value>,
    extracted: HashSet<&'a str>,
}

fn parseTimestampMs(raw: &Value) -> Option<i64> {
    raw.as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp_millis())
}
impl<'a> Relations<'a> {
    fn new(branch: &[&'a Value]) -> Self {
        let mut links = Self::default();
        for &row in branch {
            let m = &row["message"];
            let d = &row["data"];
            if isMessage(row, "toolResult") {
                let callId = text(m, "toolCallId");
                links.results.insert(callId, m);
                if let Some(ts) = parseTimestampMs(&row["timestamp"]) {
                    links.resultTimes.insert(callId, ts);
                }
            }
            if row["type"] != "custom" {
                continue;
            }
            match text(row, "customType") {
                "codaAttachments" | "codaUserMessage" => {
                    if let Some(v) = attachments::userData(d) {
                        links.users.insert(text(d, "messageId"), v);
                    }
                }
                "codaPermissionAnswer"
                    if strings(d, &["toolCallId", "callId", "title", "question"], &[])
                        && d.get("permissionAnswer")
                            .is_some_and(|a| a.is_null() || a.is_string()) =>
                {
                    let mut question = json!({"permission":true,"answered":true});
                    for key in [
                        "toolCallId",
                        "callId",
                        "title",
                        "question",
                        "permissionAnswer",
                    ] {
                        copyField(&mut question, key, d, key);
                    }
                    links.permissions.insert(text(d, "toolCallId"), question);
                }
                "codaRelay"
                    if strings(d, &["messageId", "name", "content"], &["file"])
                        && matches!(text(d, "kind"), "bot" | "group" | "timer") =>
                {
                    links.relays.insert(text(d, "messageId"), d);
                }
                "codaDirectTalk" if strings(d, &["messageId", "name", "file"], &[]) => {
                    links.directs.insert(text(d, "messageId"), d);
                }
                // 远程联调来信（harnessRemoteLinkDesign §9.2）：界面显示原文与来源
                "codaLinkMessage"
                    if strings(d, &["messageId", "content", "source", "kind"], &["hostId", "bindingId", "linkMessageId"]) =>
                {
                    links.links.insert(text(d, "messageId"), d);
                }
                crate::goalState::goalRoundCustomType => {
                    if let Some(data) = crate::goalState::decodeGoalRoundRow(row) {
                        links.goalRounds.insert(
                            data.messageId,
                            json!({
                                "goalId": data.goalId,
                                "roundIndex": data.roundIndex,
                                "maxGoalRounds": data.maxGoalRounds,
                            }),
                        );
                    }
                }
                "codaStatusReplySource" | "codaStatusReply"
                    if (row["customType"] == "codaStatusReplySource" || validStatus(d))
                        && !text(d, "sourceMessageId").is_empty() =>
                {
                    links.extracted.insert(text(d, "sourceMessageId"));
                }
                _ => (),
            }
        }
        links
    }
    fn parts(&self, row: &Value) -> Vec<Value> {
        let id = text(row, "id");
        let msgTs = parseTimestampMs(&row["timestamp"]);
        let blocks = array(&row["message"]["content"]);
        let dropText =
            self.extracted.contains(id) && blocks.iter().any(|p| p["type"] == "toolCall");
        blocks.iter().enumerate().filter_map(|(i,b)| {
            let partId=format!("{id}:{i}");
            match text(b,"type") {
                "text" if !dropText=>Some(json!({"id":partId,"type":"text","content":b["text"]})),
                "thinking"=>Some(json!({"id":partId,"type":"thinking","content":b["thinking"],"collapsed":true})),
                "toolCall"=>{
                    let call=text(b,"id"); let result=self.results.get(call);
                    let status=match result {Some(m) if m["isError"]==true=>"error",Some(_)=>"success",None=>"interrupted"};
                    let toolName = text(b, "name");
                    let argsVal = b.get("arguments").unwrap_or(&Value::Null);
                    let lane = crate::events::toolTrajectoryLane(toolName, argsVal);
                    let mut tool=json!({"id":call,"name":b["name"],"status":status,"lane":lane});
                    copyField(&mut tool,"args",b,"arguments");
                    if let Some(q)=self.permissions.get(call) { tool["question"]=q.clone(); }
                    if let Some(m)=result {tool["result"]=json!(resultText(&m["content"]));}
                    let mut part = json!({"id":partId,"type":"tool","tool":tool});
                    if let (Some(start), Some(&end)) = (msgTs, self.resultTimes.get(call))
                        && end >= start
                        && (end - start) <= 86_400_000
                    {
                        let duration = end - start;
                        part["startedAt"] = json!(start);
                        part["durationMs"] = json!(duration);
                        part["tool"]["startedAt"] = json!(start);
                        part["tool"]["durationMs"] = json!(duration);
                    }
                    Some(part)
                }
                _=>None,
            }
        }).collect()
    }
    fn message(&self, row: &Value, replyTo: Option<&str>) -> Option<Value> {
        let role = row["message"]["role"].as_str()?;
        if !matches!(role, "user" | "assistant") {
            return None;
        }
        let id = text(row, "id");
        let message = &row["message"];
        let mut item = json!({"id":id,"entryId":id,"role":role,"content":"","parts":[],"cancelled":false,"at":row["timestamp"]});
        if role == "assistant" {
            if message["api"]=="botLocalKernel"
                && matches!(message["provider"].as_str(),Some("codex"|"codexCoda"|"agy")) {
                item["kernel"]=message["provider"].clone();
                // 原生模型只来自电脑本机回复；同步写入的行记为 "sync"，Coda 模型另由会话保存。
                if let Some(model)=message["model"].as_str().filter(|m| *m!=message["provider"]&&*m!="sync")
                    && message["provider"]!="codexCoda" {
                    item["kernelModel"]=json!(model);
                }
            }
            let cancelled = message["stopReason"] == "aborted";
            item["cancelled"] = json!(cancelled);
            if !cancelled {
                copyField(&mut item, "error", message, "errorMessage");
            }
            if let Some(reply) = replyTo {
                item["replyTo"] = json!(reply);
            }
            item["parts"] = Value::Array(self.parts(row));
            return Some(item);
        }
        let user = self.users.get(id);
        let relay = self.relays.get(id);
        let link = self.links.get(id);
        item["content"] = json!(
            link.or(relay)
                .map(|d| text(d, "content").to_owned())
                .or_else(|| user.map(|d| text(d, "content").to_owned()))
                .unwrap_or_else(|| blocksText(&message["content"], ""))
        );
        if let Some(u) = user {
            for k in ["attachments", "mentions"] {
                copyField(&mut item, k, u, k);
            }
        }
        if let Some(v) = relay {
            let mut info = json!({"kind":v["kind"],"name":v["name"]});
            copyField(&mut info, "file", v, "file");
            item["relay"] = info;
        }
        if let Some(v) = self.directs.get(id) {
            item["directTo"] = json!({"file":v["file"],"name":v["name"]});
        }
        if let Some(v) = link {
            let mut info = json!({"kind":v["kind"],"source":v["source"]});
            copyField(&mut info, "hostId", v, "hostId");
            item["link"] = info;
        }
        if let Some(meta) = self.goalRounds.get(id) {
            item["goalRound"] = meta.clone();
        }
        Some(item)
    }
}

fn customMessage(r: &Value) -> Option<Value> {
    let id = text(r, "id");
    let d = &r["data"];
    let mut item = json!({"id":id,"entryId":id,"role":"assistant","content":"","parts":[],"at":r["timestamp"]});
    match (text(r, "type"), text(r, "customType")) {
        ("custom", "codaSyncDisplay") if matches!(d["source"].as_str(), Some("report" | "relay" | "error")) => {
            let content = d["content"].as_str()?;
            item["role"]=json!(if d["user"]==true{"user"}else{"assistant"});
            item["syncSource"]=d["source"].clone();
            item["cancelled"]=json!(d["cancelled"]==true);
            item["content"]=json!(content);
            item["parts"]=json!([{"id":format!("{id}:0"),"type":"text","content":content}]);
            if let Some(data)=attachments::userData(&json!({"messageId":id,"content":content,"attachments":d["attachments"]})) {
                item["attachments"]=data["attachments"].clone();
            }
        }
        ("custom", "codaStatusReply") if validStatus(d) => {
            let content = jsTrim(text(d, "content"));
            item["statusReply"] = json!(true);
            item["content"] = json!(content);
            item["parts"] = json!([{"id":format!("{id}:0"),"type":"text","content":content}]);
            copyField(&mut item, "at", d, "timestamp");
            if let (Some(name), Some(file)) =
                (trimmed(d, "speaker", 120), trimmed(d, "speakerFile", 128))
            {
                item["memberSpeaker"] = json!({"name":name,"file":file});
            }
        }
        ("custom", "codaGroupDirect")
            if strings(d, &["content", "file", "name"], &["timestamp"])
                && !text(d, "content").is_empty() =>
        {
            item["role"] = json!("user");
            item["content"] = d["content"].clone();
            item["directTo"] = json!({"file":d["file"],"name":d["name"]});
            copyField(&mut item, "at", d, "timestamp");
        }
        ("custom", "codaNotice") => {
            let label = trimmed(d, "label", 120)?;
            let mut args = json!({"label":label});
            if let Some(v) = d.get("suffix") {
                let suffix = jsTrim(v.as_str()?);
                if utf16Length(suffix) > 120 {
                    return None;
                }
                if !suffix.is_empty() {
                    args["suffix"] = json!(suffix);
                }
            }
            item["parts"] = json!([{"id":format!("{id}:0"),"type":"tool","tool":{"id":id,"name":"codaNotice","args":args,"status":"success"}}]);
        }
        ("custom", "codaGrantRequest") => {
            // 权限连接器待批卡：卡片只带编号与摘要，详情与处理结果由前端按编号向权限连接器查询。
            let requestId = trimmed(d, "requestId", 64)?;
            let mut args = json!({"requestId":requestId,"source":trimmed(d, "source", 120)?,"label":trimmed(d, "label", 120)?});
            if let Some(reason) = trimmed(d, "reason", 300) {
                args["reason"] = json!(reason);
            }
            item["parts"] = json!([{"id":format!("{id}:0"),"type":"tool","tool":{"id":id,"name":"codaGrantRequest","args":args,"status":"success"}}]);
        }
        ("custom_message", kind @ ("subAgentReport" | "codaGroupReport")) => {
            let details = &r["details"];
            let group = kind == "codaGroupReport";
            let content = details["content"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| resultText(&r["content"]));
            let partId = if group {
                id
            } else {
                details["id"].as_str().unwrap_or(id)
            };
            item["id"] = json!(partId);
            item["content"] = json!(content);
            item["parts"] = json!([{"id":partId,"type":"text","content":content}]);
            if group {
                item["report"] = json!({"kind":"group","file":text(details,"groupFile"),"name":text(details,"group")});
            } else {
                item.as_object_mut()?.remove("at");
                let mut report = json!({});
                for key in ["file", "name"] {
                    copyField(&mut report, key, details, key);
                }
                item["report"] = report;
            }
        }
        _ => return None,
    }
    Some(item)
}

pub(super) fn project(branch: &[&Value]) -> Vec<Value> {
    let links = Relations::new(branch);
    let (roomUserMetas, roomLiveIds) = crate::history::roomMessage::collectRoomIndex(branch);
    let danglingAckRuns = crate::history::roomMessage::danglingAckRunIds(branch);
    let mut messages: Vec<Value> = Vec::new();
    let mut replyTo = None;
    // 分支按父链向前，user 锚点只会出现一次，同轮多段回复直接合并到首次出现的位置。
    let mut lastReply: Option<usize> = None;
    for &r in branch {
        if isMessage(r, "user") || isCustom(r, "codaDeletedUser") {
            replyTo = r["id"].as_str();
            lastReply = None;
        }
        // 新版群聊成员消息（codaGroupMsg）经统一 RoomMessage 适配层投影，不与单聊 lastReply 合并。
        if let Some((entryId, groupMsg)) = crate::history::roomMessage::parseGroupMsg(r) {
            let projected = crate::history::roomMessage::projectGroupMsgForUi(
                &entryId,
                &groupMsg,
                &roomLiveIds,
                &danglingAckRuns,
            );
            messages.push(projected);
            continue;
        }
        let msg = if r["type"] == "message" {
            links.message(r, replyTo).map(|mut m| {
                if m["role"] == "user"
                    && let Some(uid) = r["id"].as_str()
                    && let Some(meta) = roomUserMetas.get(uid)
                {
                    m["groupMessage"] = json!({
                        "seq": meta.seq,
                        "kind": "owner",
                        "clientRequestId": meta.clientRequestId,
                    });
                    if let Some(atts) = &meta.attachments {
                        m["attachments"] = json!(atts);
                    }
                    if let Some(ments) = &meta.mentions {
                        m["mentions"] = json!(ments);
                    }
                    if let Some(timer) = &meta.timer {
                        m["relay"] = json!({
                            "kind": "timer",
                            "name": timer.title,
                        });
                    }
                }
                m
            })
        } else {
            customMessage(r)
        };
        let Some(mut msg) = msg else { continue };
        if msg["statusReply"] == true || isCustom(r, "codaGroupDirect") {
            let beforeTail = messages.last().is_some_and(|m| {
                m["role"] == "assistant"
                    && m["replyTo"].is_string()
                    && m["statusReply"] != true
                    && !m["report"].is_object()
                    && !m["groupMessage"].is_object()
            });
            let pos = messages.len() - usize::from(beforeTail);
            messages.insert(pos, msg);
            if let Some(i) = &mut lastReply
                && *i >= pos
            {
                *i += 1;
            }
        } else if msg["role"] == "assistant" && msg["replyTo"].is_string() {
            if let Some(i) = lastReply {
                let mut previous = messages.remove(i);
                if let (Some(parts), Some(additions)) = (
                    previous["parts"].as_array_mut(),
                    msg["parts"].as_array_mut(),
                ) {
                    parts.append(additions);
                }
                if let Some(object) = previous.as_object_mut() {
                    object.remove("error");
                }
                copyField(&mut previous, "error", &msg, "error");
                previous["cancelled"] = msg["cancelled"].clone();
                msg = previous;
            }
            lastReply = Some(messages.len());
            messages.push(msg);
        } else {
            messages.push(msg);
        }
    }
    for m in &mut messages {
        if m["role"] == "assistant"
            && !m["report"].is_object()
            && m["statusReply"] != true
            && !m["groupMessage"].is_object()
        {
            m["content"] = json!(
                array(&m["parts"])
                    .iter()
                    .filter(|p| p["type"] == "text")
                    .map(|p| text(p, "content"))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            );
        }
    }
    messages.retain(|m| {
        !text(m, "content").is_empty()
            || !array(&m["parts"]).is_empty()
            || !text(m, "error").is_empty()
            || m["cancelled"] == true
            || !array(&m["attachments"]).is_empty()
            || !array(&m["mentions"]).is_empty()
    });
    messages
}
