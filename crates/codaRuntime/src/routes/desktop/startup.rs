//! 自启设置以平台状态为准，应用设置写入失败时还原平台原值。
use super::super::{StoreError, settings, strictObject, unavailable};
use super::{Control, Fail, Out, TurnError, optionalBool};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};

fn startupShellError(status: StatusCode, fallback: &str, msg: String) -> Fail {
    let text = if msg.trim().is_empty() {
        fallback.to_owned()
    } else {
        msg
    };
    TurnError::new(status, text).into()
}

fn parseChange(input: &Map<String, Value>) -> Result<(Option<bool>, Option<bool>), Fail> {
    strictObject(input, &["autoStart", "startHidden"])?;
    let autoStart = optionalBool(input, "autoStart")?;
    let startHidden = optionalBool(input, "startHidden")?;
    if autoStart.is_none() && startHidden.is_none() {
        return Err(TurnError::bad("请提供 autoStart 或 startHidden 参数").into());
    }
    Ok((autoStart, startHidden))
}

async fn save(control: &Control, autoStart: bool, startHidden: bool) -> Result<(), Fail> {
    let store = control.settings.clone();
    tokio::task::spawn_blocking(move || {
        store.update(|root| {
            if !root.get("settings").is_some_and(Value::is_object) {
                root.insert("settings".into(), Value::Object(Map::new()));
            }
            if let Some(settings) = root.get_mut("settings").and_then(Value::as_object_mut) {
                settings.insert(
                    "deviceLink".into(),
                    json!({ "autoStart": autoStart, "startHidden": startHidden }),
                );
            }
            Ok(())
        })
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(settings::storeFail)
}

// 调用方在读取请求体之前持有 startupLock，直至可能的回滚结束。
pub(super) async fn handle(
    control: &Control,
    input: Option<Map<String, Value>>,
) -> Result<Out, Fail> {
    let change = input.as_ref().map(parseChange).transpose()?;
    let store = control.settings.clone();
    let savedHidden = tokio::task::spawn_blocking(move || {
        let root = store.read()?;
        let saved = root
            .get("settings")
            .and_then(|v| v.get("deviceLink"))
            .and_then(|v| v.get("startHidden"))
            .and_then(Value::as_bool);
        Ok::<_, StoreError>(saved)
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(settings::storeFail)?;
    let platform = control.shell.autoStartStatus().await.map_err(|msg| {
        startupShellError(StatusCode::SERVICE_UNAVAILABLE, "读取开机自启状态失败", msg)
    })?;
    let mut autoStart = platform.supported && platform.enabled;
    let mut startHidden = savedHidden.unwrap_or(platform.startHidden);
    if let Some((requestedAuto, requestedHidden)) = change {
        autoStart = requestedAuto.unwrap_or(autoStart);
        startHidden = requestedHidden.unwrap_or(startHidden);
        if platform.supported {
            autoStart = control
                .shell
                .setAutoStart(autoStart, startHidden)
                .await
                .map_err(|msg| {
                    startupShellError(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "更新开机自启设置失败",
                        msg,
                    )
                })?
                .enabled;
        } else if autoStart {
            return Err(
                TurnError::new(StatusCode::CONFLICT, "当前运行环境不支持开启开机自启").into(),
            );
        }
        if let Err(err) = save(control, autoStart, startHidden).await {
            if platform.supported {
                let _ = control
                    .shell
                    .setAutoStart(platform.enabled, platform.startHidden)
                    .await;
            }
            return Err(err);
        }
    }
    Ok(Out::Data(json!({
        "supported": platform.supported,
        "autoStart": autoStart,
        "startHidden": startHidden,
    })))
}
