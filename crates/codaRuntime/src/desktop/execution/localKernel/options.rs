//! 只投影当前原生会话实际提供的模型和推理档位。切换时不探测 CLI，不传账号、配置值或权限预设。
use super::{
    native::{Session, external},
    *,
};

fn modelOption(options: &[AcpConfigOption]) -> Option<&AcpConfigOption> {
    options.iter().find(|o| {
        matches!(o.id.as_str(), "model" | "model_id")
            && o.category.as_deref().is_none_or(|s| s == "model")
    })
}

fn effortOption(options: &[AcpConfigOption]) -> Option<&AcpConfigOption> {
    options.iter().find(|o| {
        matches!(o.id.as_str(), "reasoning_effort" | "thought_level")
            && o.category.as_deref().is_none_or(|s| s == "thought_level")
    })
}

fn valid(choice: &AcpConfigChoice) -> bool {
    !choice.value.is_empty()
        && !choice.name.trim().is_empty()
        && choice.name.len() <= 192
        && !choice.name.chars().any(char::is_control)
}

fn choices<'a>(hub: &KernelHub, option: Option<&'a AcpConfigOption>) -> Vec<&'a AcpConfigChoice> {
    option
        .into_iter()
        .flat_map(|o| o.options.iter())
        .filter(|item| {
            valid(item)
                && match hub {
                    KernelHub::Acp(_) => true,
                    KernelHub::Codex(hub) => {
                        item.group.as_deref() == Some(mapper::codexOwnRouteId)
                            && hub.botInputCapabilities(&item.value).is_some()
                    }
                }
        })
        .take(80)
        .collect()
}

fn modalities(hub: &KernelHub, choice: &AcpConfigChoice) -> Option<(bool, bool)> {
    match hub {
        KernelHub::Codex(hub) => hub.botInputCapabilities(&choice.value),
        KernelHub::Acp(hub) => {
            let caps = hub.botInputCapabilities();
            Some((caps.image, caps.audio))
        }
    }
}

fn levelEntry(choice: &AcpConfigChoice) -> coda_contracts::ClientKernelChoice {
    coda_contracts::ClientKernelChoice {
        key: hashToken(&choice.value),
        name: choice.name.clone(),
        image: None,
        audio: None,
    }
}

fn modelEntry(hub: &KernelHub, choice: &AcpConfigChoice) -> coda_contracts::ClientKernelModel {
    let supported = modalities(hub, choice);
    let levels = match hub {
        KernelHub::Codex(hub) => hub
            .botEfforts(&choice.value)
            .iter()
            .filter(|item| valid(item))
            .take(12)
            .map(levelEntry)
            .collect(),
        // ACP 只声明当前模型的档位，不能套给其他模型。
        KernelHub::Acp(_) => Vec::new(),
    };
    coda_contracts::ClientKernelModel {
        key: hashToken(&choice.value),
        name: choice.name.clone(),
        levels,
        image: supported.map(|(image, _)| image),
        audio: supported.map(|(_, audio)| audio),
    }
}

fn catalog(
    hub: &KernelHub,
    kernel: &str,
    options: &[AcpConfigOption],
) -> coda_contracts::ClientKernelCatalog {
    let model = modelOption(options);
    let effort = effortOption(options);
    let models = choices(hub, model);
    let current = models
        .iter()
        .find(|item| model.is_some_and(|m| m.currentValue == item.value));
    let levels: Vec<_> = effort
        .into_iter()
        .flat_map(|o| &o.options)
        .filter(|item| valid(item))
        .take(12)
        .collect();
    let level = levels
        .iter()
        .find(|item| effort.is_some_and(|o| o.currentValue == item.value))
        .copied();
    coda_contracts::ClientKernelCatalog {
        kernel: kernel.to_owned(),
        models: models.iter().map(|item| modelEntry(hub, item)).collect(),
        efforts: levels.into_iter().map(levelEntry).collect(),
        model: current.map(|item| hashToken(&item.value)),
        effort: level.map(|item| hashToken(&item.value)),
    }
}

fn nativeMenu(session: &Session<'_>, kernel: &str, options: &[AcpConfigOption]) -> Value {
    let mut event = json!(catalog(session.hub, kernel, options));
    event["type"] = json!("kernelCatalog");
    event
}

pub(super) async fn preview(
    hub: &KernelHub,
    directory: String,
    query: &coda_contracts::ClientKernelQuery,
) -> Result<Value, TurnError> {
    let unavailable = || TurnError::bad("无法读取原生模型，请检查电脑上的 CLI 和登录状态");
    let detail = hub
        .createSession(AcpCreateSessionRequest { directory })
        .await
        .map_err(|_| unavailable())?;
    let mut options = detail.configOptions;
    if let KernelHub::Acp(_) = hub
        && let Some(key) = &query.kernel_model
        && let Some(model) = modelOption(&options)
        && let Some(item) = choices(hub, Some(model))
            .into_iter()
            .find(|c| hashToken(&c.value) == *key)
        && item.value != model.currentValue
    {
        // 只对临时空会话应用已在本次目录中核对的模型，读取它的实际推理档位。
        let request = AcpSetConfigRequest {
            configId: model.id.clone(),
            value: item.value.clone(),
        };
        options = hub
            .setConfigOption(&detail.sessionId, request)
            .await
            .map_err(|_| unavailable())?
            .configOptions;
    }
    let menu = catalog(hub, &query.local_kernel, &options);
    if menu.models.is_empty() {
        return Err(unavailable());
    }
    Ok(json!(menu))
}

impl Session<'_> {
    async fn select(
        &self,
        detail: &AcpSessionDetail,
        id: &str,
        value: String,
    ) -> Result<Vec<AcpConfigOption>> {
        self.hub
            .setConfigOption(
                &detail.sessionId,
                AcpSetConfigRequest {
                    configId: id.to_owned(),
                    value,
                },
            )
            .await
            .map(|reply| reply.configOptions)
            .map_err(external)
    }
}

impl LocalTurn<'_> {
    async fn nativeChoice<'a>(
        &self,
        session: &Session<'_>,
        option: Option<&'a AcpConfigOption>,
    ) -> Result<Option<&'a AcpConfigChoice>> {
        let list = choices(session.hub, option);
        let requested = self.request.input.kernelModel.as_deref();
        if list.is_empty() {
            ensure!(
                self.kernel == "agy" && requested.is_none(),
                "没有可用的原生模型，请检查本机登录状态"
            );
            return Ok(None);
        }
        let selected = match requested {
            Some("ask") => {
                let labels: Vec<_> = list
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let label = match modalities(session.hub, c) {
                            Some((true, true)) => " · 图片和音频",
                            Some((true, false)) => " · 图片",
                            Some((false, true)) => " · 音频",
                            _ => "",
                        };
                        format!("{}. {}{label}", i + 1, c.name)
                    })
                    .collect();
                let answer = self
                    .askNative(
                        session,
                        "选择本轮模型",
                        "选好模型后才会发送本轮内容。",
                        &labels,
                    )
                    .await?
                    .context("已取消模型选择，消息没有发送")?;
                labels
                    .iter()
                    .position(|s| s == &answer)
                    .and_then(|i| list.get(i))
            }
            Some(digest) => list.iter().find(|item| hashToken(&item.value) == digest),
            None => list
                .iter()
                .find(|item| option.is_some_and(|o| o.currentValue == item.value))
                .or_else(|| {
                    option
                        .filter(|o| o.currentValue.is_empty())
                        .and_then(|_| list.first())
                }),
        };
        Ok(Some(*selected.context("此原生模型已不可用，请重新选择")?))
    }

    pub(super) async fn configure(
        &mut self,
        session: &Session<'_>,
        detail: &AcpSessionDetail,
    ) -> Result<AcpPromptCapabilities> {
        let bridge = self.kernel == "codexCoda";
        let model = modelOption(&detail.configOptions);
        let mut options = detail.configOptions.clone();
        let value = if bridge {
            let id = self
                .request
                .input
                .modelId
                .as_deref()
                .context("请选择 Coda 模型")?;
            let route = if id.starts_with("custom:") {
                mapper::codaCustomRouteId
            } else {
                mapper::codaRouteId
            };
            let value = mapper::encodeModelValue(route, id);
            ensure!(
                matches!(session.hub,KernelHub::Codex(hub) if hub.botInputCapabilities(&value).is_some())
                    && model.is_some_and(|o| o.options.iter().any(|choice| choice.value == value)),
                "此模型不支持 Codex，请选择支持流式工具调用的 Coda 模型"
            );
            Some(value)
        } else {
            let choice = match self.nativeChoice(session, model).await {
                Ok(value) => value,
                Err(error) => {
                    self.tx
                        .send(nativeMenu(session, self.kernel, &options))
                        .await?;
                    return Err(error);
                }
            };
            self.nativeModel = choice.map(|item| item.name.clone());
            choice.map(|item| item.value.clone())
        };
        if let (Some(model), Some(value)) = (model, value.as_ref())
            && (self.kernel != "agy" || model.currentValue != *value)
        {
            options = session.select(detail, &model.id, value.clone()).await?;
            ensure!(
                modelOption(&options).is_some_and(|o| o.currentValue == *value),
                "内核未接受模型选择，请重新选择"
            );
        }
        let caps = match session.hub {
            KernelHub::Acp(hub) => hub.botInputCapabilities(),
            KernelHub::Codex(hub) => {
                let preset = if session.full {
                    mapper::fullAccessPreset
                } else {
                    mapper::defaultPreset
                };
                options = session.select(detail, "mode", preset.into()).await?;
                let (image, audio) = hub
                    .botInputCapabilities(value.as_deref().context("请先登录 Codex CLI")?)
                    .context("登录或模型目录已变化，请重新选择")?;
                AcpPromptCapabilities {
                    image,
                    audio,
                    embeddedContext: false,
                    ..Default::default()
                }
            }
        };
        let effort = effortOption(&options);
        let requested = self.request.input.kernelEffort.as_deref();
        let level = effort.and_then(|o| {
            o.options.iter().find(|choice| {
                valid(choice)
                    && if bridge {
                        self.request.input.thinkingLevel.as_deref() == Some(choice.value.as_str())
                    } else {
                        requested.is_some_and(|e| hashToken(&choice.value) == e)
                    }
            })
        });
        if let (Some(option), Some(level)) = (effort, level) {
            if level.value != option.currentValue {
                let requestedLevel = level.value.clone();
                options = session
                    .select(detail, &option.id, requestedLevel.clone())
                    .await?;
                ensure!(
                    effortOption(&options).is_some_and(|o| o.currentValue == requestedLevel),
                    "内核未接受推理档位，请重新选择"
                );
            }
        } else if requested.is_some() {
            self.tx
                .send(nativeMenu(session, self.kernel, &options))
                .await?;
            bail!("推理档位已变化，请重新选择");
        }
        if let Some(value) = &value {
            ensure!(
                modelOption(&options).is_some_and(|o| o.currentValue == *value),
                "内核模型发生变化，请重新选择"
            );
        }
        if !bridge {
            self.tx
                .send(nativeMenu(session, self.kernel, &options))
                .await?;
        }
        Ok(caps)
    }
}
