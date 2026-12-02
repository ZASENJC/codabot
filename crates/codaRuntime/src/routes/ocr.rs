//! 全局 OCR 能力探测与配置路由（`GET /api/ocr/capabilities`、`POST /api/ocr/config`）。
//! 读取与写入 `settings.json` 中的 `ocr` 字段，并实时探测本机 macOS 系统级实况文本（Vision）引擎。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{Caller, Control, Fail, guard, invalidField, unavailable};
use crate::routes::settings::SettingsStore;
use axum::http::Method;
use coda_science::systemOcr::{normalizeOcrLanguage, probeSystemOcr};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Capabilities,
    Config,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/ocr/capabilities" if get => Self::Capabilities,
            "/api/ocr/config" if post => Self::Config,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        matches!(self, Self::Capabilities)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrSeatSetting {
    pub seatId: String,
    pub role: String,
    pub modelId: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub customProviderId: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrSettingsConfig {
    pub engine: String,
    pub language: String,
    pub proofreadEnabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visionModelId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visionCustomProviderId: Option<String>,
    pub threePassEnabled: bool,
    pub consensusRule: String,
    pub threePassSeats: Vec<OcrSeatSetting>,
}

impl Default for OcrSettingsConfig {
    fn default() -> Self {
        Self {
            engine: if cfg!(target_os = "macos") {
                "system".to_owned()
            } else {
                "vision".to_owned()
            },
            language: "auto".to_owned(),
            proofreadEnabled: true,
            visionModelId: None,
            visionCustomProviderId: None,
            threePassEnabled: false,
            consensusRule: "majority".to_owned(),
            threePassSeats: defaultThreePassSeats(),
        }
    }
}

fn defaultThreePassSeats() -> Vec<OcrSeatSetting> {
    vec![
        OcrSeatSetting {
            seatId: "pass1".to_owned(),
            role: "一审·校勘忠实".to_owned(),
            modelId: String::new(),
            customProviderId: None,
        },
        OcrSeatSetting {
            seatId: "pass2".to_owned(),
            role: "二审·遣词逻辑".to_owned(),
            modelId: String::new(),
            customProviderId: None,
        },
        OcrSeatSetting {
            seatId: "pass3".to_owned(),
            role: "三审·终审统一".to_owned(),
            modelId: String::new(),
            customProviderId: None,
        },
    ]
}

pub(crate) fn readOcrConfig(store: &SettingsStore) -> Result<OcrSettingsConfig, Fail> {
    let map = store.read().map_err(|_| unavailable())?;
    let mut cfg = OcrSettingsConfig::default();
    let Some(raw) = map.get("ocr").and_then(Value::as_object) else {
        return Ok(cfg);
    };
    if let Some(engine) = raw.get("engine").and_then(Value::as_str)
        && matches!(engine, "system" | "vision")
    {
        cfg.engine = engine.to_owned();
    }
    if let Some(lang) = raw.get("language").and_then(Value::as_str) {
        cfg.language = normalizeOcrLanguage(Some(lang));
    }
    if let Some(v) = raw.get("proofreadEnabled").and_then(Value::as_bool) {
        cfg.proofreadEnabled = v;
    }
    cfg.visionModelId = raw
        .get("visionModelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    cfg.visionCustomProviderId = raw
        .get("visionCustomProviderId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(v) = raw.get("threePassEnabled").and_then(Value::as_bool) {
        cfg.threePassEnabled = v;
    }
    if let Some(rule) = raw.get("consensusRule").and_then(Value::as_str)
        && matches!(rule, "majority" | "unanimous")
    {
        cfg.consensusRule = rule.to_owned();
    }
    if let Some(arr) = raw.get("threePassSeats").and_then(Value::as_array)
        && arr.len() == 3
    {
        let defaults = defaultThreePassSeats();
        let mut seats = Vec::with_capacity(3);
        for (i, item) in arr.iter().enumerate() {
            let obj = item.as_object();
            seats.push(OcrSeatSetting {
                seatId: obj
                    .and_then(|o| o.get("seatId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| defaults[i].seatId.clone()),
                role: obj
                    .and_then(|o| o.get("role"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| defaults[i].role.clone()),
                modelId: obj
                    .and_then(|o| o.get("modelId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_owned(),
                customProviderId: obj
                    .and_then(|o| o.get("customProviderId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
        cfg.threePassSeats = seats;
    }
    Ok(cfg)
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    guard::appRequest(caller)?;
    match op {
        Op::Capabilities => {
            let systemOcr = probeSystemOcr(control.systemOcrBin()).await;
            let config = readOcrConfig(&control.settings)?;
            Ok(json!({
                "platform": systemOcr.platform,
                "systemOcr": systemOcr,
                "config": config,
                "canConfigure": caller.localOwner,
            }))
        }
        Op::Config => {
            if !caller.localOwner {
                return Err(crate::turn::TurnError::forbidden("OCR 配置只能在执行设备本机修改").into());
            }
            let mut next = readOcrConfig(&control.settings)?;
            if let Some(engine) = input.get("engine").and_then(Value::as_str) {
                if !matches!(engine, "system" | "vision") {
                    return Err(invalidField("engine"));
                }
                next.engine = engine.to_owned();
            }
            if let Some(lang) = input.get("language").and_then(Value::as_str) {
                next.language = normalizeOcrLanguage(Some(lang));
            }
            if let Some(v) = input.get("proofreadEnabled").and_then(Value::as_bool) {
                next.proofreadEnabled = v;
            }
            if input.contains_key("visionModelId") {
                next.visionModelId = input
                    .get("visionModelId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            if input.contains_key("visionCustomProviderId") {
                next.visionCustomProviderId = input
                    .get("visionCustomProviderId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            if let Some(v) = input.get("threePassEnabled").and_then(Value::as_bool) {
                next.threePassEnabled = v;
            }
            if let Some(rule) = input.get("consensusRule").and_then(Value::as_str) {
                if !matches!(rule, "majority" | "unanimous") {
                    return Err(invalidField("consensusRule"));
                }
                next.consensusRule = rule.to_owned();
            }
            if let Some(arr) = input.get("threePassSeats").and_then(Value::as_array) {
                if arr.len() != 3 {
                    return Err(invalidField("threePassSeats"));
                }
                let defaults = defaultThreePassSeats();
                let mut seats = Vec::with_capacity(3);
                for (i, item) in arr.iter().enumerate() {
                    let Some(obj) = item.as_object() else {
                        return Err(invalidField("threePassSeats"));
                    };
                    seats.push(OcrSeatSetting {
                        seatId: obj
                            .get("seatId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| defaults[i].seatId.clone()),
                        role: obj
                            .get("role")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| defaults[i].role.clone()),
                        modelId: obj
                            .get("modelId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_owned(),
                        customProviderId: obj
                            .get("customProviderId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned),
                    });
                }
                next.threePassSeats = seats;
            }
            let encoded = serde_json::to_value(&next).map_err(|_| unavailable())?;
            control
                .settings
                .update(|root| {
                    root.insert("ocr".to_owned(), encoded.clone());
                    Ok(())
                })
                .map_err(|_| unavailable())?;
            Ok(json!({ "config": next }))
        }
    }
}
