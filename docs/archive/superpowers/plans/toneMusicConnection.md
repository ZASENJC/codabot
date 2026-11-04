# 音乐来源与伙伴授权接通 Implementation Plan

> **For agentic workers:** 使用已获用户授权的并行实施；按分配文件所有权实现，依赖契约由协调者集成，独立 Astra 评审后验收。

**Goal:** 接通现有上游的伙伴授权、来源上传、本人作品、B站来源和原请求恢复，使来源操作不再被宿主固定关闭。

**Architecture:** 现有宿主登录继续是唯一应用身份。可信 cloud 服务端使用上游已有 OAuth 授权码与 PKCE 取得同一 issuer/subject 的伙伴会话；桌面仅通过现有设备令牌访问 cloud，S2S secret 和 pts_ 均不下发。伙伴音乐请求沿用持久任务，来源沿用宿主私有素材与独立上传记录。

**Tech Stack:** 已有 Bun、Express、Zod、SQLite、Vue、Web Crypto/node:crypto、@coda/file；不增加框架。

**Spec:** docs/archive/superpowers/specs/toneMusicIntegrationDesign.md；用户已明确要求将此前未接通的认证和接口适配实现到实际可用。

## Global Constraints

- 只修改 tone-agent-tone-music 工作树；tone-music 与 treeapi 只读，不修改正式环境、不合入主工作区未提交安装器变更、不提交 Git。
- 原设计排除的独立账号系统仍排除；这里增加的是绑定当前宿主用户的上游授权，不建立第二套宿主登录/用户。
- 各站点伙伴配置来自服务端 CODA_SITE_A/B_MUSIC_CLIENT_ID、MUSIC_CLIENT_SECRET、MUSIC_REDIRECT_URI；缺失时明确未配置，不能硬编码生产密钥或拿普通relay冒充伙伴会话。
- 配置和身份以 issuer/subject 核验；state/PKCE/授权码绑定原宿主会话，凭据密封保存，错误不打印密钥。
- 不新增测试模块/mock/自检入口，不自动执行付费生成。隔离真实实例验证身份、上传、恢复拒绝及用户交互；真实付费验收仍需明确授权。
- 不自动重发音乐POST；未知上传只查询原requestId/uploadId；删除作品视图不能调用上游会擦除任务的DELETE works。

## Review Focus

- OAuth页登录了另一个用户：必须拒绝绑定并撤销刚换得的伙伴会话。
- callback迟到、重放、宿主已退出：不能产生可供新会话使用的伙伴凭据。
- 创建/内容上传响应丢失：保留原收据，只查询，不能自动新建或重复PUT。
- 目录已变化或来源过期/跨用户：在付费提交前拒绝，不能只靠UI。
- 首次工程绑定/切换账号：保存目录快照，迟到选择与上传响应不得覆盖另一工程草稿。

## Task 1：伙伴会话桥

Files: apps/desktop/server/src/utils/music/partner.ts；routes/cloud/music/connection/{status,start,callback,disconnect}.ts。

- [ ] 实现 createMusicPartner(database, identity, sites)，提供 configured(issuer)、status(session)、start(session)、callback(state,code,error?)、disconnect(session)、request(session,path,options)。
- [ ] status输出 {configured,connected,expiresAt?}；start输出 {authorizationUrl}；request返回原始Response且仅允许固定伙伴与/music/v1/tasks路径。options={method?,body?:unknown|Uint8Array,contentType?,requestId?,signal?}。
- [ ] 源码核对 router/partner-router.go、controller/partner_oauth.go、service/partner/s2s.go；绑定user.id===session.profile.subject。回调地址为受信配置，默认可由cloud origin派生，但必须与站点注册一致。
- [ ] 使用独立SQLite表保存密封flow和binding，追加式CREATE TABLE，不清旧库；每个会话串行刷新，refresh未知时不使用失效旧pts_；callback保留幂等兑换ID。
- [ ] 现有身份退出时清理对应binding并撤销本次伙伴session；不撤销其他设备全部grant。

## Task 2：伙伴媒体协议与真实目录

Files: packages/providers/src/media/newApi.ts；apps/desktop/server/src/utils/music/catalog.ts；必要packages/music公开类型。

- [ ] Provider新增可选musicRequest(path,queryOnly,body?,requestId?)返回Response；仍先调用authorize以保留任务派发边界。仅音乐分支改走签名请求，旧图片/视频/语音不变。
- [ ] requestId恢复使用GET /api/partner/tone/v1/tasks?idempotency_key=...；pending继续查，task_id持久回报后查任务；404 no_charge是终态已作废，410保持未知，永不重新POST。
- [ ] catalog读取真实伙伴catalog/settings，与精确模型profile和现有站点权益取交集；不从字符串模糊猜家族。映射参数、版本真实model、source_kinds和操作限制，来源仅实际可用时开放。

## Task 3：来源状态机与运行时集成

Files: utils/music/{sourceUploads,sources,config}.ts；utils/cloud/{index,tasks,media,modelCatalog,identity}.ts；routes/cloud/music/{uploads,works,bilibili}/**；routes/cloud/media/models.ts。

- [ ] 创建createMusicSourceUploads(database,projects,assets,partner)，基于宿主assetId读取已授权私有字节，保留requestId、hash、uploadId、状态和过期。
- [ ] create({projectId,requestId,assetId})、content({projectId,requestId})、status({projectId,requestId})、remove({projectId,requestId})均传当前session与access。内容仅awaiting_content首次显式发送；processing/unknown只查。
- [ ] 提供GET music/works?projectId，仅当前工程已完成任务的可用音频来源；每次提交复核本地归属/过期以及伙伴上游真实可用性。
- [ ] B站识别/提取经现有网络模块，返回字节经assets.upload保存，再走同一sourceUpload状态机；限制/默认关闭继续由真实配置控制。
- [ ] runtime暴露musicPartner/musicUploads/musicCatalog，注册callback唯一公开GET；退出钩子清binding；音乐authorize使用同一身份/权益/dispatch但不创建普通relay，所有partner请求仅服务端签名。
- [ ] 将所有固定sourceUpload/workSources=false换为真实配置/会话/目录交集，用户未授权时显示连接入口。

## Task 4：桌面与cloudWeb入口

Files: utils/desktop/{account,media}.ts及music.ts；routes/ai/music/**；nodeScaffold/src/nodeAi.ts；audioGenerationNode；cloudWeb/{musicComposer,musicLibrary,api,app}.vue/ts；nodeShared新增musicSources.vue。

- [ ] 两端统一传输动作：connection/status,start；uploads/create,content,status,remove；works；bilibili/resolve,extract。桌面cloudRoutes仅固定动作，设备令牌不进入页面。
- [ ] 连接按钮打开真实authorizationUrl，完成后查询连接状态并刷新目录；不偷偷approve用户同意。
- [ ] 本地文件先经已有宿主上传，再显式创建并上传音乐来源；显示ready/unknown/失败/到期，支持原上传查询与删除选择。
- [ ] 来源选择写draft.sources，数量和同类型校验复用buildMusicInput；作品页可发出复用选择；司凤有效来源时仅同家族cover配对。
- [ ] Agent新增来源查询/上传/选择操作并复用相同服务端路径；所有异步操作绑定身份与目录代次。

## Task 5：真实隔离验证、评审与打包

- [ ] 新建隔离TreeAPI与私有S3实例（仅本任务实例、新目录/端口/测试凭据），不触碰已有服务；使用真实接口初始化、登录、伙伴授权、来源创建/上传/状态/删除。
- [ ] 无真实成功音乐任务时不能声称翻唱/分轨端到端成功；明确记录尚需授权的付费验收条件，不用mock成功结果代替。
- [ ] 运行 bun run --cwd apps/desktop/server routes，bun run typecheck，PATH="$HOME/.cargo/bin:$PATH" bun run build，bun run build:cloudWeb，PATH="$HOME/.cargo/bin:$PATH" bun run build:desktop，git diff --check。
- [ ] 独立Astra评审认证/收费边界与UI恢复；更新原文档和台账，停止本次实例。桌面CrossDevice独立阻塞仍记录，不擅自复制主工作区修复。
