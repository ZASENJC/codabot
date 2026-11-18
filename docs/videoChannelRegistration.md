# 视频模型渠道适配器登记规范

上游 NewAPI（AITREEZ）的视频模型由任务插件执行。Coda 侧为每个视频模型登记一份渠道适配器，负责三件事：

1. **能力声明**：可选时长、分辨率、首尾帧与参考素材数量、是否带音频。SSO 据此给客户端下发 `modelSpec`，视频节点按它显示选项。
2. **请求组装**：按插件要求的请求格式拼装请求体，如 Veo 插件要 `seconds` 和 `images`，Seedance 插件要按角色放进 `content`。
3. **预扣前校验**：网关先校验转发体，拦下插件必然拒绝或会静默丢参数的请求，返回 400，不预扣。

插件代码只在 NewAPI 内运行，Coda 不搬运插件代码。

## 1. 原则

- **按精确模型 ID 逐个登记**：登记位置是 `packages/providers/src/compat/videoChannels/`。不按模型名前缀或定价同步结果自动匹配，因为名字相似的模型可能挂在不同插件上。
- **唯一登记点**：`videoChannels/index.ts` 的 `registrations`。同一 ID 只能登记一次，重复登记会在首次解析时报错。
- **未登记的后果**：未登记的视频模型回落到通用视频声明和通用 `/v1/videos` 请求体，可能落入错误的价格档（表达式兜底档），也可能被上游插件拒绝。
- **只增不删**：旧 ID 和下架模型的登记保留，防止旧请求回落到通用路径。停用整个插件时，把对应 `registrations` 项的 `enabled` 改为 `false`；删除实现文件时也要保留 `id` 与 `modelIds`（见 `index.ts` 注释）。

## 2. 发现待登记模型

未登记适配器的视频模型由 SSO 后台的全模型待登记提醒列出，归在「视频：需登记渠道适配器」一组，一直列出、计入「需登记」数量，直到登记完成。接口、弹窗行为与确认规则见 [`modelRegistration.md`](./modelRegistration.md) 第 2 节。判定条件：`modelPrices.mediaType = 'video'`，定价同步已收录（`pricingSyncStatus` 为 `synced` 或 `stale`），且 `findVideoChannelAdapter(modelId)` 找不到适配器。

弹窗里的「当前可调用」表示该模型已启用且有可用计费分组，用户现在就能按通用参数提交。谨慎起见，登记并部署前可以先在模型列表里停用。

## 3. 登记步骤

1. **取上游信息**：在 `/api/pricing` 中找到该模型，记下 `billing_usage_schema` 的 `resolution.enum`、`seconds` 或 `requests` 字段，以及 `billing_expr`。本机 DNS 可能被代理劫持，可以改用 `ssh Linux 构建机 'curl -s https://aitreez.com/api/pricing'`。可选时长、素材数量与请求格式不在公开字段里，以插件说明或实测为准，不猜测。
2. **确定插件**：在 NewAPI 后台查看该模型所在渠道绑定的任务插件。
   - 请求格式与现有适配器一致：放进该适配器（`flow2api.ts`：Veo、Omni；`botcf.ts`：Seedance、MiniMax H3；`video03.ts`：插件 `video-03` 的 Seedance、MiniMax H3、Wan）。
   - 渠道绑定见生产库 `channels.setting` 的 `task_plugin_key`，插件源码见 `task_plugins` 中该 key 的启用版本（`source_hash` 与源码 SHA-256 一致）；只读查询，不取 `key` 列。
   - 请求格式不同：新建 `videoChannels/<插件标识>.ts`（小驼峰文件名），实现 `VideoChannelAdapter` 的 `assertRequest`、`buildPayload`、`assertUpstreamBody`。
3. **写能力声明**：在适配器的 `models` 表加一项 `VideoChannelModel`，包括 `label`、`vendor`、`modes`、`durationResolutionMap`、`audio`。
   - 分辨率与上游 `resolution.enum` 逐字一致，包括大小写，如 `768P`、`2K`。插件不接受分辨率时写 `resolution: []`。
   - 按秒计价（`u("seconds")`）的模型必须声明可选时长。
   - 同一适配器内各模型限制不同时（如固定分辨率、素材上限），在 `assertRequest` 与 `assertUpstreamBody` 中按模型 ID 区分。
   - 分辨率以模型声明为准：`assertCompatVideoRequest` 先按声明（后台能力规格优先于代码）校验分辨率，再以 `declaredResolution: true` 调用 `assertRequest`，适配器此时不再用代码里的分辨率清单复核，只核对时长、素材等其他限制。`assertUpstreamBody` 不单独校验分辨率。这样后台直接同步上游新增的分辨率即可生效（见 [`manualModelRegistration.md`](./manualModelRegistration.md) 第 8 节）。
4. **登记 ID**：在 `index.ts` 的 `registrations` 对应项的 `modelIds` 中追加新 ID。改名时新 ID 照常登记，旧 ID 原样保留。
5. **自查**：
   - 运行 `packages/providers`、`apps/gateway`、`apps/sso/server`、`apps/desktop/server`、`apps/lite/server` 的类型检查。
   - 用一次性 `bun -e` 核对 `findVideoChannelAdapter(id)` 能认领，`resolveUpstreamCompatModel(id).durationResolutionMap` 与上游枚举一致。不新增测试文件。
6. **发布**（三处都要更新，新模型才能完整可用）：
   - **SSO 与网关**：能力声明由 SSO 下发，网关做预扣前校验。重建后后台提醒消失。
   - **Web 工作台**（`codaweb`）：由工作台服务端按适配器组装请求。
   - **桌面端**：随下次发版更新。更新前，旧版桌面端对新登记模型仍按通用请求体提交，与适配器格式不符时由网关以 400 拒绝，不预扣。
7. **收尾**：
   - 确认后台提醒消失后，再启用模型或调整计费分组。
   - 在 `docs/cloudSso.md` 的视频渠道适配器段落补上新模型或新适配器。
   - 按 `docs/versionCheckpoints.md` 提交并打 checkpoint 标签。

## 4. 检查清单

| 项目 | 要求 |
| --- | --- |
| 上游依据 | 已核对 `/api/pricing` 的 `billing_usage_schema` 与 `billing_expr` |
| 插件归属 | 已在 NewAPI 后台确认渠道绑定的插件，不凭模型名推断 |
| 分辨率 | 与 `resolution.enum` 逐字一致；表达式按分辨率分档时每个档位都可选 |
| 时长 | 按秒计价的模型已声明可选时长，来源可追溯 |
| 素材与模式 | 首尾帧、参考图、参考视频、参考音频数量与插件一致 |
| 登记点 | `registrations` 中只出现一次；旧 ID 未删除 |
| 校验 | 不合规的请求在网关返回 400，且发生在预扣之前 |
| 发布 | SSO 与网关、Web 工作台已重建；桌面端已记入下次发版 |
| 记录 | `docs/cloudSso.md` 与 `docs/versionCheckpoints.md` 已更新 |
