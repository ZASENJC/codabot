use super::*;
use crate::{
    history::Selection,
    turn::{TurnExecution, TurnOutput},
};
use tokio::sync::mpsc;

fn now() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
struct DirectGuard<'a>(&'a Execution);
impl Drop for DirectGuard<'_> {
    fn drop(&mut self) {
        self.0.directHistory.lock().take();
    }
}
impl Execution {
    fn memberName(&self, member: &str, ctx: &RequestContext) -> Result<String, TurnError> {
        let registry = readJson(&self.workspace, "bots.json").map_err(turnError)?;
        if !registry["bots"][&self.file]["members"]
            .as_array()
            .is_some_and(|a| a.iter().any(|m| m == member))
            || registry["bots"][member]["members"].is_array()
        {
            return Err(TurnError::bad("只能单独传话给群里的成员"));
        }
        self.host.botName(member, ctx).map_err(turnError)
    }
    pub(super) async fn directAppend(
        &self,
        member: &str,
        text: &str,
        context: &RequestContext,
    ) -> Result<(), TurnError> {
        if text.trim().is_empty() || text.encode_utf16().count() > 8000 {
            return Err(TurnError::bad("单独传话需要 1–8000 个字"));
        }
        let name = self.memberName(member, context)?;
        let stem = self
            .file
            .strip_suffix(".jsonl")
            .ok_or_else(|| TurnError::bad("群标识无效"))?;
        let member = self
            .host
            .active(&self.workspace, &format!("groups/{stem}/{member}"))
            .filter(|e| e.sameSource(&context.source))
            .ok_or_else(crate::steering::relayBusy)?;
        if member.pendingQuestion() {
            return Err(TurnError::new(StatusCode::CONFLICT, "请先回答提问或授权"));
        }
        let generation = self
            .host
            .bridge
            .current()
            .ok_or_else(crate::steering::relayBusy)?;
        let target = member
            .file
            .rsplit('/')
            .next()
            .ok_or_else(crate::steering::relayBusy)?;
        let result = generation
            .team(
                json!({"action":"ownerPost","group":self.file,"member":target,"text":text}),
                &tokio_util::sync::CancellationToken::new(),
            )
            .await
            .map_err(turnError)?;
        if !result.as_array().is_some_and(|v| !v.is_empty()) {
            return Err(crate::steering::relayBusy());
        }
        let row = json!({"type":"custom","customType":"codaGroupDirect","data":{"content":text,"file":member.file.rsplit('/').next(),"name":name,"timestamp":now()}});
        if let Some(h) = self.directHistory.lock().as_ref() {
            h.lock().appendHost(row).map_err(turnError)?;
        } else {
            self.writer()
                .ok_or_else(TurnError::ended)?
                .append(row)
                .map_err(turnError)?;
        }
        Ok(())
    }
    pub(super) async fn direct(
        &self,
        req: &TurnRequest,
        signals: &TurnSignals,
        out: &mut TurnOutput,
    ) -> Result<(), TurnError> {
        if !req.context.localOwner {
            return Err(TurnError::forbidden("只有主人能在群中单独传话"));
        }
        let member = req
            .input
            .directTo
            .as_deref()
            .ok_or_else(|| TurnError::bad("缺少群成员"))?;
        let name = self.memberName(member, &req.context)?;
        let text = req.input.text();
        if text.is_empty() || text.encode_utf16().count() > 8000 {
            return Err(TurnError::bad("单独传话需要 1–8000 个字"));
        }
        let dir = self
            .host
            .history(&self.workspace, ".agent/sessions", &req.context)?;
        let history = Arc::new(Mutex::new(
            dir.take(&self.file, Selection::Last).map_err(turnError)?,
        ));
        let group = history
            .lock()
            .work()
            .map_err(turnError)?
            .summary(&self.file)["name"]
            .clone();
        *self.directHistory.lock() = Some(history.clone());
        let _guard = DirectGuard(self);
        let append = |row: Value| history.lock().appendHost(row).map_err(turnError);
        let id = append(
            json!({"type":"message","message":{"role":"user","content":text,"timestamp":chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).timestamp_millis()}}),
        )?;
        append(
            json!({"type":"custom","customType":"codaDirectTalk","data":{"messageId":id,"file":member,"name":name}}),
        )?;
        out.emit(json!({"type":"session","file":self.file})).await?;
        out.emit(json!({"type":"userMessage","id":id,"content":text}))
            .await?;
        let call = format!("direct_{}", Uuid::new_v4().simple());
        let args = json!({"bot":member,"message":text});
        let details = json!({"bot":name,"file":member,"group":true});
        let tool = |status: &str, result: String| json!({"type":"tool","blockId":call,"tool":{"id":call,"name":"messageBot","args":args,"status":status,"result":result}});
        append(
            json!({"type":"message","message":{"role":"assistant","content":[{"type":"toolCall","id":call,"name":"messageBot","arguments":args}],"api":"openai-completions","provider":"newApi","model":req.input.modelId,"usage":super::super::delegation::emptyUsage(),"stopReason":"toolUse","timestamp":chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).timestamp_millis()}}),
        )?;
        out.emit(tool("running", details.to_string())).await?;
        let mut request = json!({"action":"direct","group":self.file,"groupName":group,"member":member,"text":text,"modelId":req.input.modelId,"localClient":req.context.localOwner});
        let outcome=async {
            if let RequestSource::Relay(identity)=&req.context.source{let(tenant,user)=identity.split_once(':').context("接力身份无效")?;request["cloudRelay"]=json!({"tenant":tenant,"userId":user});}
            let bridge=self.host.bridge.current().context("桌面成员传输不可用")?;
            let (tx,mut rx)=mpsc::channel(256);let run=bridge.teamStream(request,&signals.cancelled,Some(tx));tokio::pin!(run);
            let mut lastTool=Value::Null;
            loop{tokio::select!{biased; Some(event)=rx.recv()=>{let progress=if event["type"]=="statusReply"{let data=json!({"replyTo":id,"content":event["content"],"speaker":name,"speakerFile":member,"timestamp":event["at"]});let entry=append(json!({"type":"custom","customType":"codaStatusReply","data":data})).map_err(|e|anyhow::anyhow!(e.message))?;json!({"type":"statusReply","id":entry,"content":event["content"],"speaker":name,"speakerFile":member,"at":event["at"]})}else if event["type"]=="tool"&&event["id"]!=lastTool{lastTool=event["id"].clone();let mut progress=details.clone();progress["status"]=event["name"].clone();tool("running",progress.to_string())}else{continue;};out.emit(progress).await.map_err(|e|anyhow::anyhow!(e.message))?;},res=&mut run=>break Ok::<_,anyhow::Error>(res?)}}
        }.await;
        let (failed, result) = match outcome {
            Ok(reply) => {
                let mut data = details;
                data["reply"] = reply["text"].clone();
                (false, data.to_string())
            }
            Err(e) => (true, e.to_string()),
        };
        append(
            json!({"type":"message","message":{"role":"toolResult","toolCallId":call,"toolName":"messageBot","content":[{"type":"text","text":result}],"isError":failed,"timestamp":chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).timestamp_millis()}}),
        )?;
        out.emit(tool(if failed { "error" } else { "success" }, result))
            .await
    }
}
