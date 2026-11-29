//! `modelCatalog.list`：当前登录账号经网关可用的文本模型目录。
//! 只读账号权威的网关模型表，不碰离线自定义供应商（接力设备不能使用离线供应商，
//! 而服务调用的受信上下文还不携带设备信息）。
//! ACT: 等回合上下文带上设备访问级别后，再把本机的离线供应商模型并入。
use super::common::byStatus;
use coda_contracts::HostFailure;
use coda_core::desktopAccount::DesktopAccountAuthority;
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) async fn list(account: &DesktopAccountAuthority) -> Result<Value, HostFailure> {
    let result = match account.listGatewayModels(None, false).await {
        Ok(result) => result,
        // 未登录：目录为空，不报错。
        Err(error) if error.status() == 401 => return Ok(json!([])),
        Err(error) => {
            let status = i64::from(error.status());
            return Err(byStatus(
                if status == 403 { 403 } else { 503 },
                if status == 403 {
                    "没有权限读取站点模型"
                } else {
                    "服务暂时不可用，请稍后再试"
                },
            ));
        }
    };
    if result.snapshot.issuer != account.issuer()
        || result.user.id != result.snapshot.userId
        || result.user.tenant != result.snapshot.tenant
    {
        return Err(byStatus(403, "登录身份不匹配"));
    }
    let mut seen = HashSet::new();
    let items: Vec<Value> = result
        .modelIds
        .iter()
        .filter(|id| seen.insert((*id).clone()))
        .filter_map(|id| {
            let spec = &result.modelMetadata.get(id)?["modelSpec"];
            (spec["id"] == *id && spec["type"] == "text").then(|| {
                json!({
                    "id": id,
                    "modelId": id,
                    "label": spec["label"].as_str().unwrap_or(id),
                    "type": "text",
                })
            })
        })
        .collect();
    Ok(Value::Array(items))
}
