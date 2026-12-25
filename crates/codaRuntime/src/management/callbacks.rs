use super::*;
use crate::{
    interactions::{PageKind, parseAnswerBody, validUuid},
    request::RequestSource,
};

pub(super) async fn handle(
    host: &dyn ManagementHost,
    action: WorkAction,
    context: &RequestContext,
    body: &Value,
) -> Result<Value, TurnError> {
    if action == WorkAction::Answer {
        if host.interactions().finishDevice(context, body)? {
            return Ok(serde_json::json!({}));
        }
        let (directory, id, input) = parseAnswerBody(body)?;
        let target = host
            .resolveHistory(context, &directory, action, None)
            .await?;
        return Ok(host
            .interactions()
            .answer(&target.workspace, &id, context, &input)?
            .unwrap_or(Value::Null));
    }
    let invalid = || TurnError::bad("参数错误");
    let id = body["callId"]
        .as_str()
        .filter(|s| validUuid(s))
        .ok_or_else(invalid)?;
    if action == WorkAction::WorkbenchClaim {
        if body.as_object().is_none_or(|value| value.len() != 1) {
            return Err(invalid());
        }
        return host.interactions().claimWorkbench(context, id).await;
    }
    if body.get("error").is_some_and(|e| {
        !e.as_str()
            .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 8000)
    }) {
        return Err(invalid());
    }
    let (kind, workspace) = if action == WorkAction::CanvasResult {
        let directory = body["directory"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        (
            PageKind::Canvas,
            Some(
                host.resolveHistory(context, directory, action, None)
                    .await?
                    .workspace,
            ),
        )
    } else {
        if matches!(context.source, RequestSource::Paired(_)) {
            return Err(TurnError::forbidden("共享连接不能访问本机管理接口"));
        }
        (PageKind::Workbench, None)
    };
    host.interactions().finishBoundPage(
        &host.pageChannels(context, kind),
        workspace.as_deref(),
        kind,
        id,
        context,
        body,
    )?;
    Ok(Value::Null)
}
