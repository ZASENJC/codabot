# 模型能力登记规范（全部模型类型）

SSO 从定价来源（AITREEZ）同步价格时，只能拿到模型 ID、价格和分组，拿不到能力。能力包括：文本的上下文长度和思考档位，图片的尺寸和参考图数量，视频的时长、分辨率和请求格式，音乐的可用操作。

Coda 账号权益目录里每个模型的 `modelSpec` 由三部分合成（`packages/ssoData/src/identity.ts`）：

1. **代码登记**：视频渠道适配器，以及 `@coda/music` 的音乐档案。
2. **SSO 后台模型编辑里的「能力规格（JSON）」**，存在 `modelPrices.specs`，优先级高于代码登记。
3. **兼容层通用声明**：前两者都没有时，按模型名称猜一份通用默认值。

本规范要求：**每个模型都要有显式登记，或者经过核对确认通用声明可用**。成功同步价格的新模型都会由 SSO 后台提醒；价格没能同步的模型在模型列表里标为「不支持计价」（`unsupported`），不在提醒范围内，需另行处理。

## 1. 各类型的登记点

| 类型 | 必须登记还是核对 | 登记点 | 不登记的后果 |
| --- | --- | --- | --- |
| 视频 | 必须登记 | `packages/providers/src/compat/videoChannels/`，按精确模型 ID 登记渠道适配器。步骤与检查清单见 [`videoChannelRegistration.md`](./videoChannelRegistration.md) | 按通用视频参数提交（5/10 秒，768p/1080p/2K），可能扣错价格档或被上游拒绝 |
| 音乐 | 必须登记 | `packages/music/src/catalog.ts` 的 `musicProfiles`（按精确 ID，现有循环已覆盖 Suno V6 系列与 `-aitreez` 后缀），或后台「能力规格（JSON）」里的 `music` | 权益目录不带音乐能力，客户端没有可用的音乐操作 |
| 图片 | 核对 | 后台「能力规格（JSON）」：`imageSizes`、`imageRatios`、`qualities`、`outputFormats`、`maxReferences`、`supportsMask`、`modes` | 使用通用尺寸 1024x1024、1536x1024、1024x1536。名称识别不出是图片时什么都不声明 |
| 语音 | 核对 | 后台「能力规格（JSON）」：`voices`、`formats`、`sampleRates`；代码里已声明音色或采样率的（如 Seed Audio）视为已登记 | 不声明音色、格式与采样率 |
| 文本 | 核对 | 后台「能力规格（JSON）」：`contextWindow`、`reasoningLevels`、`streaming`、`toolCalls`。支持的协议由同步自动带上，首选协议单独选择，都不算登记 | 默认流式、工具调用，最大输出取模型默认最大 Token，不声明上下文长度与思考档位，客户端用通用思考档位 |

所有登记都**按精确模型 ID**，不按名称前缀或同步结果自动匹配。旧 ID 只增不删。

## 2. 后台提醒

SSO 后台通过只读接口 `GET /api/sso/admin/pendingModels`（校验管理员，`apps/sso/server/src/utils/sso/adminModelRegistration.ts`）读取清单。Coda 渠道的范围是定价同步已收录（`pricingSyncStatus` 为 `synced` 或 `stale`）的全部模型；站点租户（AITREEZ、🍑Code）只列必须登记的视频与音乐，来源是 `siteGroupModels` 观察目录里未声明的候选，以及后台已声明、已启用但仍缺代码适配器或音乐能力的模型（判定与「模型与能力」站点页签相同，文本、图片、语音的核对留在站点页签）。每条带租户，确认记录的键为 Coda 渠道模型 ID 或 `<租户>:<模型 ID>`。按上表判定为下列三种之一：

- `videoAdapter`：视频模型未登记适配器，必须登记。
- `musicCapability`：音乐模型没有音乐档案，后台也没填音乐能力，必须登记。
- `genericSpecs`：文本、图片、语音模型的后台「能力规格（JSON）」里没有上表列出的能力键，正在用通用声明，需要核对。只填 `vendor`、`endpointStyle` 这类路由字段不算登记。

后台的提醒方式：

| 时机或操作 | 行为 |
| --- | --- |
| 打开后台、点「刷新」、手动同步定价、保存定价来源、刷新渠道目录 | 重新读取清单，有未确认过的模型时弹窗 |
| 后台每 30 分钟自动同步发现新模型 | 下次打开后台时弹窗 |
| 弹窗「稍后提醒」或关闭 | 本次打开后台期间不再弹出 |
| 弹窗「知道了」 | 列出的模型记在本浏览器（`localStorage` 的 `codaSsoAdminModelAck`），不再自动弹窗。使用通用声明的模型从清单里移出；必须登记的模型仍然列出，直到登记完成。出现新模型会再次弹窗 |
| 模型价格页「全局定价来源」卡片 | 显示「需登记」数量（必须登记、尚未完成）与「待核对」数量（使用通用声明、尚未确认） |

弹窗按「视频：需登记」「音乐：需登记」「使用通用声明：需核对」分组，每个模型列出以下信息：

- **类型**；
- **状态**：「当前可调用」表示已启用且有可用计费分组，用户现在就能按当前声明调用；
- **缺口说明**，或者通用声明的具体内容；
- **上游价格**。

弹窗写明视频与音乐登记规范 [`manualModelRegistration.md`](./manualModelRegistration.md) 的仓库路径。「复制登记清单」按分组复制全部列出的模型；「复制给 Agent」只复制必须登记的视频与音乐，开头带规范路径和执行要求，可直接发给 Agent 按该规范处理。

### 上游能力变化

同一接口还返回 `drifts`：上游声明的视频分辨率（`billing_usage_schema.resolution.enum`）与 Coda 当前生效声明不一致的模型（实现见 `apps/sso/server/src/utils/sso/adminCapabilityDrift.ts`）。

- **来源**：Coda 渠道取各模型定价来源渠道的目录（目录刷新时带出，旧目录要等下次刷新）；站点取站点公开 `/api/pricing`（进程内缓存 30 秒，读取失败时跳过该站点）。站点只比对当前会向用户列出的模型。
- **弹窗**：待登记提醒关闭后弹出「上游能力有变化」，可直接同步所选模型，或「手动同步」复制 Agent 任务。直接同步经 `POST /api/sso/admin/save`（`section="models"`，`action="syncCapabilityDrift"`）提交，请求携带管理员看到的当前和目标分辨率集合。服务端重新读取站点公开定价，在事务内按数据库重新比对；两端与确认内容一致、且可无歧义替换时才写入并记审计。发生变化的条目跳过，管理员刷新后重新确认。
- **确认**：「手动同步」后按 `<租户>:<模型 ID>|<上游分辨率>` 记在本浏览器（`localStorage` 的 `codaSsoAdminDriftAck`），上游再变会重新弹窗；「稍后提醒」只在本次打开后台期间生效。模型价格页同时显示「能力变化」数量。
- 不会自动改声明，必须由管理员确认。手动同步的执行规范见 [`manualModelRegistration.md`](./manualModelRegistration.md) 第 8 节。

## 3. 处理流程

1. **核对上游**：在 `/api/pricing` 中找到该模型，必要时到 NewAPI 后台查看渠道绑定的插件。本机 DNS 可能被代理劫持，可以改用 `ssh Linux 构建机 'curl -s https://aitreez.com/api/pricing'`。能力以上游说明或实测为准，不猜测。
2. **视频**：按 [`videoChannelRegistration.md`](./videoChannelRegistration.md) 第 3 节登记适配器。登记并部署前，谨慎起见可以先在模型列表里停用。
3. **音乐**：
   - 属于已有音乐插件（如 Suno V6 系列）的新 ID：在 `musicProfiles` 的对应循环或映射里补上 ID。
   - 新的音乐家族：先确认插件支持的操作和参数，再新增档案。
   - 只是个别模型：可以在后台「能力规格（JSON）」里填写 `music`（结构同 `@coda/music` 的 `MusicModelCapabilities`），不改代码。
4. **文本、图片、语音**：
   - 通用声明不对：在「模型价格」里编辑该模型，在「能力规格（JSON）」填写上表列出的能力键并保存，保存后它自动移出清单。保存空对象或只填路由字段都不算登记。
   - 核对后通用声明可用：在弹窗里选「知道了」。
5. **发布**：
   - 代码登记（视频、音乐）要重建 SSO 与网关，以及 Web 工作台（`codaweb`）；桌面端随下次发版。视频的具体范围见视频规范第 3 节第 6 步。
   - 后台「能力规格（JSON）」保存后立即生效，不用发版。
6. **记录**：代码登记按 `docs/versionCheckpoints.md` 提交并打 checkpoint 标签。只在后台填写「能力规格（JSON）」时，不用提交代码。

## 4. 限制

- 「知道了」的确认记录保存在当前浏览器，换浏览器或清除站点数据后会再提醒一次。服务端只按「是否显式登记」判定，不记录谁核对过。
- 自动同步发现的新模型要等下次打开后台才弹窗，后台不会主动推送通知。
- 判定只看能力声明是否显式，不核对声明内容是否正确。内容要按本规范第 3 节核对。
