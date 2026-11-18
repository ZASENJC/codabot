# 视频与音乐模型手动登记规范（Agent 执行版）

本规范给执行登记的 Agent 用。管理员在 SSO 后台的待登记弹窗里点「复制给 Agent」，把复制的文本原样发给 Agent。Agent 按本规范逐个处理清单里的模型，处理完按第 6 节汇报。

其他模型类型的登记规则和后台提醒的判定条件见 [`modelRegistration.md`](./modelRegistration.md)。视频适配器的实现细节见 [`videoChannelRegistration.md`](./videoChannelRegistration.md)。本规范只规定视频和音乐的执行顺序与边界。

## 1. 为什么必须手动登记

- 上游（AITREEZ、🍑Code，以及 Coda 渠道的定价来源）只给模型 ID、价格和分组，不给时长、分辨率、请求格式和音乐操作这类能力。
- 视频模型没登记适配器时，按通用参数（5/10 秒，768p/1080p/2K）和通用 `/v1/videos` 请求体提交，可能扣错价格档，也可能被上游插件拒绝。
- 音乐模型没登记音乐能力时，客户端拿不到可用的音乐操作。
- 规范要求按精确模型 ID 登记，不按名称前缀或同步结果自动匹配。所以这一步不能自动化，只能由人或 Agent 核对后登记。

## 2. 清单格式

复制的清单每行一个模型，字段用 `｜` 分隔：

```
- <模型 ID>｜<租户>｜<类型>｜<状态>｜<缺口说明>｜<价格>
```

- **租户**：`Coda 渠道`、`AITREEZ` 或 `🍑Code`。
- **类型**：视频或音乐。
- **状态**：「当前可调用」表示用户现在就能按通用参数调用。这类模型优先处理。

同一个模型 ID 在几个租户里同时出现时，代码登记只做一次。视频适配器和音乐档案都按模型 ID 查找，三租户共用。

## 3. 执行前检查

1. 先读 `AGENTS.md`、`docs/docMap.md`，再读本规范和上面两份关联规范。
2. 运行 `git status`。存在不是本次产生的未提交改动时，不要覆盖，在汇报里列出这些文件。
3. 需要上游信息时，读站点 `/api/pricing`。本机 DNS 可能被代理劫持，可以改用 `ssh Linux 构建机 'curl -s https://aitreez.com/api/pricing'`。插件归属、时长、素材数量这类公开字段里没有的信息，以 NewAPI 后台的插件说明或实测为准，不猜测。拿不到依据的模型不要登记，在汇报里写明缺什么。
4. 不发起付费的生成调用。实测需要花钱时，先问管理员。

## 4. 视频模型

1. 在 `/api/pricing` 里找到该模型，记下 `billing_usage_schema` 的 `resolution.enum`、`seconds` 或 `requests` 字段，以及 `billing_expr`。
2. 确认该模型所在渠道绑定的任务插件。
   - 渠道绑定见上游库 `channels.setting` 的 `task_plugin_key`。只读查询，不要取 `key` 列。
   - 不能凭模型名推断插件。
3. 看请求格式是否和现有适配器一致（`packages/providers/src/compat/videoChannels/` 下的 `flow2api.ts`、`botcf.ts`、`video03.ts`）。
   - 一致：在该适配器的 `models` 表里加一项 `VideoChannelModel`。
   - 不一致：新建 `videoChannels/<插件标识>.ts`（小驼峰文件名），实现 `assertRequest`、`buildPayload`、`assertUpstreamBody`。
4. 能力声明要求：
   - 分辨率与 `resolution.enum` 逐字一致，大小写也一样。
   - 按秒计价的模型必须声明可选时长。
   - 首尾帧、参考图、参考视频、参考音频的数量与插件一致。
5. 在 `videoChannels/index.ts` 的 `registrations` 对应项的 `modelIds` 里追加模型 ID。同一 ID 只能登记一次，旧 ID 只增不删。
6. 只在后台「模型与能力」填视频声明是不够的：请求组装和预扣前校验都依赖代码适配器。

## 5. 音乐模型

按下面顺序选第一个适用的登记点：

1. **属于已有音乐家族的新 ID**（例如 Suno V6 系列、带 `-aitreez` 后缀的别名）：在 `packages/music/src/catalog.ts` 的 `musicProfiles` 对应循环或映射里补上 ID。
2. **新的音乐家族**：先确认插件支持的操作和参数，再在 `musicProfiles` 新增档案。依据不足时不要新增。
3. **只是个别模型，不想改代码**：在 SSO 后台填写 `music` 能力，结构同 `@coda/music` 的 `MusicModelCapabilities`。
   - Coda 渠道：「模型与能力」→ Coda 渠道 → 编辑该模型 →「能力规格（JSON）」。
   - AITREEZ、🍑Code：「模型与能力」→ 对应站点页签 → 登记或编辑该模型。
   - 后台写入属于生产数据，Agent 只给出要填写的 JSON，由管理员粘贴保存。管理员明确授权时才由 Agent 直接写入。

站点模型的音乐能力也可以只走代码档案；代码档案对三租户同时生效。

## 6. 验证、记录与汇报

1. 运行受影响范围的类型检查：`packages/providers`、`packages/music`、`apps/gateway`、`apps/sso/server`、`apps/desktop/server`、`apps/lite/server`。
2. 视频模型用一次性 `bun -e` 核对：`findVideoChannelAdapter(id)` 能认领，`resolveUpstreamCompatModel(id).durationResolutionMap` 与上游枚举一致。音乐模型核对 `getDirectMusicCapabilities(id)` 有返回值。不新增测试文件。
3. 在 `docs/cloudSso.md` 的视频渠道适配器段落补上新模型或新适配器。按 `docs/versionCheckpoints.md` 提交并打 checkpoint 标签。只在后台填写能力时不需要提交代码。
4. 不要自行发布。代码登记要重建 SSO 与网关、Web 工作台（`codaweb`），桌面端随下次发版。生产发布按 `docs/productionDeployment.md` 执行，须管理员同意。
5. 汇报写清楚：
   - 每个模型的处理结果：已登记（登记点和依据）、只给出后台 JSON、或未处理（缺什么依据）；
   - 类型检查结果和提交号；
   - 是否还需要发布，涉及哪些服务。

## 7. 管理员收尾

发布后打开 SSO 后台，确认这些模型已经从待登记弹窗消失，再启用模型或调整计费分组。

## 8. 上游能力变化（手动同步）

SSO 后台会比对上游定价里可机读的能力声明与 Coda 当前生效的声明。目前上游只在视频模型的 `billing_usage_schema.resolution.enum` 公开分辨率；时长、参考素材数量这类变化无法检测，需要人工留意。

发现差异时，后台弹出「上游能力有变化」，管理员二选一：

- **直接同步**：把上游的分辨率写入后台声明。Coda 渠道写入该模型「能力规格（JSON）」的 `durationResolutionMap`，站点写入「模型与能力」声明（原来没有声明的，以代码登记为底新建一条）。保存后立即生效，不用发版。网关与客户端先按后台声明校验分辨率，视频渠道适配器不再用代码里的分辨率清单复核，所以代码不改也能放行新分辨率。
- **手动同步**：复制任务给 Agent，按本节更新代码登记。

以下情况只能手动同步：当前声明没有时长与分辨率组合；渠道本身不接受分辨率参数（如 Flow 视频）；各生成方式的分辨率不同、无法统一替换。

Agent 收到「上游能力变化」清单后：

1. 按第 3 节做执行前检查，在上游 `/api/pricing` 核对该模型的 `billing_usage_schema` 与 `billing_expr`。分辨率按 `resolution.enum` 逐字更新，大小写也一样。
2. 更新代码登记：视频改对应适配器 `models` 表里的分辨率（`video03.ts` 的 `resolution`、`botcf.ts` 的 `durationResolutionMap`），并检查表达式是否按分辨率分档、每个档位都可选。适配器里按模型 ID 写死的其他限制同步核对。
3. 管理员此前已直接同步过的，后台声明会继续优先生效。注意直接同步写入的是整份 `durationResolutionMap`（时长、生成方式一起）：原来来自代码登记的模型同步一次后，以后代码里改时长或生成方式，这些模型不会再跟随代码，直到后台删掉该字段。代码更新并发布后，告诉管理员可以在后台把该模型的 `durationResolutionMap` 删掉，回到代码登记。
4. 按第 6 节验证、记录与汇报。
