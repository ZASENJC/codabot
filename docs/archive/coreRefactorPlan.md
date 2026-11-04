# 四大核心解耦：规划与执行文档

> 写给不写代码的读者。前半部分是**规划**（为什么做、最后变成什么样），后半部分是**执行手册**（每个阶段具体改哪些文件、按什么顺序做、怎么确认做对了）。
> 状态标记：✅ 已完成　🔄 进行中　⏸ 已暂停　⏳ 未开始　❓ 等你决定

## 进度总览

| 阶段 | 内容 | 状态 | 会不会改变功能 |
|---|---|---|---|
| 1 | 按四大核心重组目录 | ✅ 已完成 | 不会 |
| 2 | 共享服务端骨架包（`packages/serverKit`） | ✅ 已完成 | 不会 |
| 3 | 前后端契约包（`packages/contracts`） | ✅ 已完成 | 不会 |
| 4 | 网关从 SSO 中拆出（`apps/gateway` + `packages/billing`） | ✅ 已完成 | 不会 |
| 5 | 轻量端后端从桌面后端拆出（`apps/lite/server` + `packages/musicServer`） | ✅ 已完成 | 不会 |
| 6 | 依赖版本与前端样式语言统一（SCSS） | ✅ 已完成 | 不会 |
| 7 | 各核心内部模块化（拆分大文件） | 🔄 进行中（网关、SSO 管理后台已完成，其余见阶段 7 表格） | 不会 |
| 8 | 文档、规则更新与最终验证（含重装桌面 APP） | ✅ 已完成 | 不会 |
| 9 | 安卓客户端 Java → Kotlin（`mobileActivity.kt` + `mobilePayload.kt`） | ✅ 已完成 | 不会（同功能改写） |
| 10 | Web 端用桌面核心重构 | ❓ 方案已列出，等你选择（推荐 B） | **会** |

阶段 1–8 只调整代码的组织方式：界面、接口地址、数据、计费规则都保持不变。阶段 9、10 需要你确认后才开始。

---

# 第一部分：规划

## 一、一句话说明

仓库里的业务代码目前混在一起。这次要按 **桌面端 APP、SSO（统一登录）、网关（模型调用与计费）、移动端/Web 轻量端** 拆成四块，每一块只做自己的事，只通过约定好的“公开接口”和其他块打交道；每块内部再按功能拆成小模块；全仓库统一使用同一套语言和工具。

## 二、名词小词典

| 名词 | 通俗解释 |
|---|---|
| 仓库 | 存放全部代码的文件夹，用 Git 记录每一次修改，随时可以回退 |
| 应用（app） | 能单独运行的程序，比如桌面客户端、SSO 服务 |
| 包（package） | 多个应用共用的一组代码，相当于“公共零件” |
| 核心 | 本次划分出的四大块业务，每块包含一个或几个应用 |
| 耦合 / 解耦 | 耦合：两块代码互相直接伸手进对方内部；解耦：只通过公开接口交流，改一块不会牵连另一块 |
| 模块化 | 把几千行的大文件按功能拆成几个小文件，每个只管一件事 |
| 契约（contract） | 前后端约定好的“数据格式说明书”，两边都按它写 |
| 骨架（kit） | 每个后端都要用的通用部分：接口自动注册、统一返回格式、参数校验、多语言提示 |
| 路由 / 接口 | 后端对外提供的一个个网址，比如 `/v1/chat/completions` |
| 类型检查（typecheck） | 自动检查代码有没有“拼错名字、传错数据类型”这类错误，不需要运行程序 |
| 构建（build） | 把源代码打包成可以发布、安装的程序 |
| 网关 | 所有在线 AI 模型调用的统一入口：核验身份、扣积分、转发给上游模型 |
| SSO | 单点登录：注册、登录、两步验证、发放登录令牌、积分与充值 |
| 进程 | 电脑上正在运行的一个程序实例；“同一进程”指两块代码跑在同一个程序里 |

## 三、改造前后对比

### 改造前：所有应用平铺在 `apps/` 下，看不出归属

```text
apps/
├── desktop/        桌面壳
├── server/         桌面后端 + 轻量端后端（混在一起，用开关切换）
├── web/            桌面前端
├── mobile/         安卓客户端
├── updateServer/   桌面更新服务
├── cloudSso/       SSO + 网关（混在一起）
├── cloudSsoWeb/    SSO 页面
└── cloudWeb/       轻量 Web 页面
```

### 改造后：按四大核心分组

```text
apps/
├── desktop/            【桌面端核心】
│   ├── shell/          桌面壳（窗口、托盘、安装、更新）
│   ├── server/         桌面本机后端（只保留本机能力）
│   ├── web/            桌面前端界面
│   ├── mobile/         安卓客户端（同一套前后端的安卓外壳）
│   └── updateServer/   桌面更新发布服务
├── sso/                【SSO 核心】
│   ├── server/         登录、令牌、积分、充值、管理后台
│   └── web/            登录与账户中心页面
├── gateway/            【网关核心】/v1 模型调用、计费扣点、上游对接（独立进程，直连 SSO 数据库）
└── lite/               【轻量端核心】
    ├── server/         轻量工作台后端（从桌面后端拆出）
    └── web/            轻量 Web 页面

packages/
├── serverKit/          【新增】所有后端共用的骨架
├── contracts/          【新增】前后端契约（数据格式与校验）
├── musicServer/        【新增】桌面与轻量端后端共用的音乐来源能力
└── ……                  其余已有公共包保持不变
```

## 四、四大核心的边界规则

| 核心 | 负责 | 允许依赖 | 禁止 |
|---|---|---|---|
| 桌面端 | 本机工作台、Agent、插件、FFmpeg、工作区文件、安卓宿主 | 公共包、契约包；通过网络调用 SSO 与网关 | 导入 SSO、网关、轻量端的源码 |
| SSO | 账号、2FA、OIDC 令牌、积分账本、充值、管理员 | 公共包、骨架包；挂载网关 | 读取网关内部实现 |
| 网关 | `/v1` 模型请求、实时核验、预扣与结算积分、上游站点与音乐伙伴对接 | 公共包、骨架包；SSO **对外提供**的宿主接口 | 直接读写 SSO 的内部实现 |
| 轻量端 | 云端工程、素材（S3）、任务、轻量页面 | 公共包、骨架包、契约包；通过网络接入 SSO | 导入桌面后端源码 |

公共包（`packages/*`）只能被应用使用，不能反过来导入任何应用的代码。

## 五、语言与技术栈约定

| 层 | 统一后的选择 | 说明 |
|---|---|---|
| 前端 | TypeScript + Vue 3 单文件组件（`<script setup lang="ts">`）+ SCSS + Vite | 两个轻量页面目前用纯 CSS，改成 SCSS；第三方 `glyphTide.js` 原样保留 |
| 后端 | TypeScript + Bun + Express 5 | 四个后端共用一个骨架包 |
| 依赖版本 | 同一依赖全仓库同一版本 | Vue 页面的类型检查工具 vue-tsc 目前只支持 TypeScript 6，因此这些应用保留 TS 6，其余用 TS 7 |
| 音频编解码 | Rust（编译成 WASM 在浏览器里跑） | 性能需要，保留 |
| Windows 辅助程序 | C# | 按你的决定**保持不动** |
| 安卓宿主 | 目前是 Java，计划改为 Kotlin | ❓ 见第七节 |
| 鸿蒙兼容层（`compat/ohos`） | C++ + ArkTS | 平台强制要求，本次不涉及 |

## 六、已确定的决策

| 事项 | 决定 |
|---|---|
| 网关拆分程度 | 先做代码级拆分（阶段 4）；2026-11-04 按用户要求改为独立进程与容器部署，直连同一数据库，见进度日志 |
| 目录布局 | 按四大核心重组（已完成） |
| 安卓客户端归属 | 归入桌面端核心 |
| 技术栈统一范围 | 共享服务端骨架、前后端契约包、对齐依赖版本、前后端语言各自统一 |
| Windows C# 程序 | 保持不动 |
| 线上域名（2026-11-03） | SSO `auth.toneagent.app`、网关 `gateway.toneagent.app`（2026-11-04 起为独立网关容器）、Web `web.toneagent.app`；代码经 `CODA_GATEWAY_ORIGIN` / `CODA_DESKTOP_GATEWAY_ORIGIN` 支持网关独立域名，未设置时与 SSO 同源 |

## 七、等你决定的事项

### 1. 安卓 Java 改用什么语言（推荐 Kotlin）

| 对比项 | Kotlin（推荐） | Dart（Flutter） |
|---|---|---|
| 是什么 | 安卓官方首推语言，直接调用安卓所有接口 | 要用 Flutter 框架，相当于在安卓里再套一层自己的界面引擎 |
| 改动量 | 现有 1000 行 Java 一对一翻译，结构不变 | 整个安卓壳重写，新增一套 Flutter 工具链 |
| 备用浏览器内核 GeckoView | 直接可用 | 没有现成插件，要么写 Kotlin 桥接，要么放弃备用内核 |
| 安装包与启动 | 无额外开销 | 多 5–10 MB 引擎，启动多一层 |
| 适合场景 | 调用安卓原生能力 | 自己画整套界面（本项目界面是网页，用不上） |

安卓壳只负责打开网页和启动 Bun，性能主要取决于网页和后端，壳用哪种语言影响很小。

### 2. “Web 端用桌面核心重构”选哪条路线

方案对比和推荐见下方“阶段 10”。需要你选定一个方案；选 A 或 B 还需要同意修改两条现行规则（见阶段 10“开工前提”）。

---

# 第二部分：执行手册

## 通用规则（每个阶段都遵守）

1. **只搬不改**：移动代码、改引用路径、合并重复代码，不改业务逻辑、接口路径、返回格式和状态码。
2. **每个阶段结束都验证**：至少跑一次全量类型检查；生成路由的阶段要对比路由表；影响打包的阶段要构建。
3. **如实记录**：验证结果写进本文档末尾的“进度日志”，没能验证的部分会写明原因。
4. **不碰的东西**：生产服务器与存储桶数据、Windows C# 程序、真实付费生成；按项目规则不新增测试文件。
5. **改动暂不提交**：所有改动先留在工作区，你在 Claude 桌面应用的改动面板里可以逐个查看；需要提交时告诉我。

## 阶段 1　按核心重组目录 ✅

**做了什么**

| 原位置 | 新位置 |
|---|---|
| `apps/desktop` | `apps/desktop/shell` |
| `apps/server` | `apps/desktop/server` |
| `apps/web` | `apps/desktop/web` |
| `apps/mobile` | `apps/desktop/mobile` |
| `apps/updateServer` | `apps/desktop/updateServer` |
| `apps/cloudSso` | `apps/sso/server` |
| `apps/cloudSsoWeb` | `apps/sso/web` |
| `apps/cloudWeb` | `apps/lite/web` |

- 用 `git mv` 移动，Git 会把它们识别为“改名”而不是“删除 + 新建”，历史记录得以保留。
- 修正了所有指向旧位置的路径：根目录 `package.json` 的工作区声明与脚本、`electrobun.config.ts`、各应用的 `tsconfig.json` / `vite.config.ts` / 构建与发布脚本、安卓 Gradle 配置、CI 工作流、`.gitignore` / `.dockerignore`、SSO 的 Docker 配置、鸿蒙与 Intel Mac 兼容脚本、多语言提取脚本，以及 `docs/`、`AGENTS.md`、`README` 中的路径。
- 应用位置从 `apps/x` 下移一层到 `apps/<核心>/x`，所以从应用内部回溯到仓库根目录的相对路径都多加了一层 `../`。安装包运行时使用的相对路径与仓库目录无关，保持不变（Windows 启动器、更新器、SSO 数据库迁移目录）。

**没做什么**：包名、构建产物位置（`build/*`）、npm 脚本名、对外地址都没改。

**验证结果**：重新安装依赖，没有新增或变更任何第三方包；全部 49 个应用与包类型检查通过；桌面后端、SSO 重新生成路由，结果与改造前完全一致。

## 阶段 2　共享服务端骨架包 ✅

**为什么**：桌面后端和 SSO 各自有一份几乎相同的代码，改一处容易漏掉另一处：

| 重复部分 | 桌面后端 | SSO | 差别 |
|---|---|---|---|
| 接口自动注册（`core.ts`） | 有 | 有 | SSO 多一套特殊地址规则（`/oidc/*`、`/v1/*`、支付回调） |
| 多语言提示（`lib/i18n.ts`） | 有 | 有 | 桌面多一个“设置默认语言”的函数 |
| 统一返回格式（`lib/responseFormat.ts`） | 有 | 有 | 桌面会把文件系统错误翻译成友好提示；SSO 多一个安全的错误摘要函数 |
| 参数校验（`lib/middleware.ts`） | 有 | 有 | 桌面会在控制台打印校验失败详情 |

**执行步骤**

1. 新建 `packages/serverKit`（包名 `@coda/server-kit`），分成四个公开入口：
   - `routes`：扫描 `routes/` 目录，生成 `router.ts`。支持指定多个输出文件（桌面后端生成 `router.ts` 和 `cloudRouter.ts`），也支持自定义地址规则（SSO 用）。
   - `i18n`：以桌面版为准合并，因为它包含 SSO 版的全部能力。
   - `response`：合并两版；“文件系统错误翻译”做成开关，桌面后端打开，SSO 关闭，各自行为与现在一致。
   - `middleware`：参数校验；“打印校验失败详情”做成开关，桌面后端打开。
2. 桌面后端和 SSO 的 `lib/` 三个文件改为从骨架包转出，原有 436 处 `@/lib/...` 引用不用改动；`core.ts` 改为只写本应用的配置（输出哪些文件、用什么地址规则）。
3. 把 `packages/serverKit/src` 加入多语言文案提取范围，避免提示文案的翻译丢失。
4. 两个应用加上对骨架包的依赖；不再需要的 `fast-glob` 依赖从应用中移除。
5. 桌面壳和安卓宿主有 6 处直接从桌面后端导入多语言函数（`@coda/server/i18n`），改为从骨架包导入。

**注意事项**：多语言模块会对校验库 zod 做全局设置，必须保证骨架包和应用用的是同一份 zod，安装后会专门核对。

**验证**：全量类型检查；重新生成路由，接口条目和地址与改造前逐条一致。唯一允许的差异是生成文件末尾的一个分号（桌面版和 SSO 版的格式差异，统一为 SSO 写法）。

## 阶段 3　前后端契约包 ✅

**为什么**：桌面前端直接从桌面后端包导入数据定义，前端被后端“绑死”。

**要搬进 `packages/contracts`（`@coda/contracts`）的内容**

| 现在的位置（桌面后端） | 前端引用次数 | 内容 |
|---|---|---|
| `src/agent/runtime/types.ts` | 13 | Agent 事件与消息类型 |
| `src/agent/mentionSources.ts` | 6 | Agent 提及来源定义 |
| `src/types/desktop.ts` | 7 | 桌面接口的数据类型 |
| `src/lib/projectManifest.ts` | 4 | 工程清单 `.coda.json` 的格式与严格校验 |
| `src/lib/nodeMenu.ts` | 4 | 节点菜单定义 |
| `src/lib/modelReasoning.ts` | 4 | 模型推理档位 |
| `src/lib/documentFormats.ts` | 3 | 文档格式 |
| `src/utils/singleAgent/types.ts` | 2 | 单 Agent 类型 |

**执行步骤**

1. 逐个确认这些文件只包含“数据格式与校验”，不含读写磁盘、网络请求等后端行为；含有行为的只搬纯数据部分。
2. 搬到契约包，后端和前端都改为从契约包导入；工程清单的严格校验规则原样搬迁，不放宽。
3. 桌面后端 `package.json` 里对应的公开入口改为从契约包转出，以免打断鸿蒙、Intel Mac 等兼容脚本。
4. 桌面壳、安卓宿主对后端的引用（启动后端、远程连接、平台信息等）属于“宿主托管后端”的正常用法，保留。

**验证**：全量类型检查；检查前端代码里不再出现 `@coda/server/` 导入；桌面前端构建通过。

## 阶段 4　网关从 SSO 中拆出（代码级） ✅

**为什么**：网关逻辑和登录逻辑放在同一个目录，彼此可以随意调用内部函数。

**要搬进 `apps/gateway`（`@coda/gateway`）的内容**

- `routes/v1/` 下的 23 个接口：对话、图片、视频、音频、语音、音乐、任务、模型列表、请求查询；
- `utils/sso/gateway.ts`（3519 行）。
- 实际执行调整：`codaProvider.ts`（Coda Bot 账号注册、找回密码、两步验证邮件等上游对接）与 `musicPartner.ts`（`/api/sso/music/*` 伙伴授权）只被 SSO 自身的账号与音乐路由使用，不在 `/v1` 链路上，因此保留在 `apps/sso/server`。

**执行步骤**

1. 梳理网关目前用到的 SSO 内部能力（已初步核对）：数据库访问与用户锁、计费（`billing`）、身份（`identity`）、令牌（`oidc`）、站点配置（`sites`）、限流与客户端 IP、安全出站请求、邮件与人机验证（仅上游站点对接用到）。
2. 在网关里定义一份“宿主接口”，列出它需要 SSO 提供的能力；SSO 启动时按这份接口把能力交给网关。网关代码里不再出现指向 SSO 内部的导入。
3. 两边都要用的通用工具（安全出站请求、私网地址判断、限流计数器）搬进公共位置，避免网关反过来依赖 SSO。
4. 网关用骨架包生成自己的路由表，地址规则保持 `/v1/...`；SSO 启动时挂载网关路由。
5. 积分扣减、余额校验仍在 SSO 的数据库事务里完成，网关只通过宿主接口调用，计费规则一字不改。

**不做什么**：不拆成独立部署，不改数据库结构，不改计费规则。

**验证**：全量类型检查；SSO 构建；对比拆分前后的完整路由表，确认 `/v1` 接口一个不少、地址一致。涉及真实扣费的调用不做实测。

## 阶段 5　轻量端后端从桌面后端拆出 ✅

**为什么**：桌面后端同时承担“本机模式”和“云端多用户模式”（46 个 `cloud` 接口），靠一个开关切换，桌面安装包里也带着云端代码。

**执行步骤**

1. 新建 `apps/lite/server`，搬入：
   - `routes/cloud/` 下 46 个接口（保持 `/api/cloud/...` 地址不变）；
   - `utils/cloud/` 下 14 个工具（工程、素材、S3 对象存储、任务、对话、身份、配额、模型目录、设置、数据库）；
   - `app.ts` 中 `mode === "cloud"` 的启动流程、`cloudRouter.ts`，以及云端用到的 `index.ts` 启动参数。
2. 两边都用到的音乐能力（音乐来源、网易云、B站来源、来源上传、歌词资源、音乐运行时）搬进新公共包 `packages/musicServer`，两边分别引用。
   - 当前状态：`catalog`、`config`、`lyricsAssets`、`netease`、`modelCatalog`、`bilibili`（含 `bilibiliMp4`、`outbound`）、`partner`、`runtime` 已在公共包；`partner` 与 `runtime` 通过 `MusicIdentity` 窄接口取身份能力。桌面端的音乐来源接口目前经 `account.cloudJson` 转发到线上执行。`sources`、`sourceUploads`、`bilibiliSources` 直接读写轻量端的工程数据库与 S3 素材，暂留 `apps/lite/server/src/utils/music`；若桌面要本机执行，需要再为数据库与素材定义宿主接口。
3. 桌面后端删除 `cloud` 模式开关和对应代码，只保留本机能力。
4. 更新 Dockerfile、`build:server` 等构建脚本，让云端构建改为打包 `apps/lite/server`。
5. 按规则，`objectStorage.ts` 仍是唯一接触 S3 的文件，搬家后同步更新 `AGENTS.md` 里的路径。

**不做什么**：轻量工作台业务按规则处于冻结状态，接口和行为保持原样；不恢复已停用的线上服务。

**验证**：全量类型检查；两边各自生成路由，接口总数与路径之和和拆分前一致；桌面后端构建与轻量端后端构建都通过。

## 阶段 6　依赖版本与前端样式语言统一 ✅

**执行步骤**

1. 列出所有被多个包声明的依赖，统一成同一个版本号写法。
2. TypeScript：后端和纯 TS 包用 7；带 `.vue` 文件的包受 vue-tsc 限制，统一用 6，并在 `docs/development.md` 写明原因。
3. `apps/desktop/updateServer/tsconfig.json` 改为继承仓库统一的 `tsconfig.base.json`。
4. 两个轻量页面（`apps/sso/web`、`apps/lite/web`）和少数组件里的 `<style>` 改为 `<style lang="scss">`，`style.css` 改为 `style.scss`，并补上 sass 依赖。CSS 本身就是合法的 SCSS，样式内容一字不改。

**验证**：重新安装依赖；全量类型检查；各前端构建通过。

## 阶段 7　各核心内部模块化（拆大文件） 🔄

只拆分、不改逻辑；每个大文件拆成若干按功能命名的小文件，原入口保留并统一转出，调用方不受影响。

| 核心 | 文件 | 行数 | 拆分方向 |
|---|---|---|---|
| SSO ✅ | `server/src/utils/sso/admin.ts` | 3432 | 已拆为 `adminCatalog`（目录与定价换算）/ `adminActor`（管理员校验与审计）/ `adminPricingSync`（定价同步）/ `adminRead`（只读查询）/ `adminSaveAccounts`（用户、积分、套餐、计费记录）/ `adminSaveChannels`（模型、渠道、定价来源）/ `adminSaveSettings`（邮件、人机验证、注册、支付、OIDC 客户端），`admin.ts` 只组装并分发 |
| SSO | `server/src/utils/sso/pay.ts` | 1310 | 下单 / 回调验签 / 订单状态 |
| SSO | `server/src/utils/sso/billing.ts` | 1164 | 钱包与账本 / 价格计算 / 过期处理 |
| SSO | `server/src/utils/sso/oidc.ts` | 1139 | 授权码 / 令牌签发与轮换 / 校验 |
| SSO | `web/src/adminPanel.vue` | 3668 | 按管理页签拆成子组件 |
| 网关 ✅ | `gateway.ts` | 3519 | 已拆为 `auth` / `upstream` / `text` / `image` / `audio` / `music` / `asyncMedia` / `taskQuery` / `requests` / `reconcile`，`service.ts` 只负责组装 |
| SSO | `musicPartner.ts`（留在 SSO，见阶段 4） | 1580 | 授权会话 / 来源上传 / 任务查询 |
| 桌面 | `web/src/pages/module/index.vue` | 3545 | 按功能区拆成子组件 |
| 桌面 | `server/src/utils/desktop/account.ts` | 1938 | 登录与令牌 / 云端受限代理 / 工程绑定 |
| 桌面 | `server/src/utils/desktop/media.ts` | 1296 | 提交 / 查询与恢复 / 结果落盘 |
| 桌面 | `web/src/components/settings/panels/providers.vue` | 1580 | 列表 / 编辑表单 / 校验 |
| 桌面 | `web/src/pages/workspace/panels/canvas/*` | 1100–1400 | 画布、菜单、任务日志各自拆分 |

开始这一阶段前，会再列一次当时的清单给你过目。

**验证**：全量类型检查与构建。

## 阶段 8　文档、规则更新与最终验证 ✅

1. 更新 `AGENTS.md` 的边界规则：网关代码归 `apps/gateway`、由 SSO 进程挂载；轻量端后端归 `apps/lite/server`；新增骨架包、契约包的使用规则。
2. 更新 `docs/` 下相关文档（`moduleBoundaries.md`、`cloudSso.md`、`cloudRuntime.md`、`development.md` 等），并把本文档的状态改为完成。
3. 全量验证：生成路由 → 类型检查 → `bun run build` → SSO、轻量端构建 → `bun run build:desktop`。
4. 按项目规则：先核实并停用旧的本地桌面 APP，再用最新代码构建、安装、启动，检查启动、首页、登录入口、打开工程和画布。

## 阶段 9　安卓客户端 Java → Kotlin ✅

已按你的确认执行：

1. 将原 `apps/desktop/mobile/native/mobileActivity.java`（1004 行）拆分为 `native/src/mobilePayload.kt`（业务载荷解压、原子升级、流拷贝与导出连接）与 `native/src/mobileActivity.kt`（系统 WebView 优先、12 项能力预检、内置 GeckoView 切换、本地 Bun 网关托管、媒体权限、文件选择与导出保存），并删除原 Java 源码，全仓库不再包含 `.java` 文件。
2. `native/build.gradle.kts` 启用 AGP 9 内置 Kotlin 并对齐 `kotlin-gradle-plugin:2.4.20`（匹配 GeckoView 传递依赖版本），`prepareDependencies` 预拉取全部 Kotlin 编译器与依赖以保证离线构建可用。
3. 验证：使用本机 Android SDK Platform 37.1、JDK 17 与 Gradle 执行 `prepareDependencies` 及 `--offline` 下的 `compileDebugKotlin`、`compileReleaseKotlin`，零错误、零警告通过；真机/模拟器运行及 Windows APK 签名打包待有对应设备环境时验收。

## 阶段 10　Web 端用桌面核心重构 ❓（方案待你选择）

> 这一阶段**会改变功能**，与前面“只搬不改”的阶段性质不同。下面先说现状，再给三条路线，最后是推荐路线的分步计划。你选定之前不会改任何代码。

### 10.1 现状：两套前端差距很大

| 对比项 | 轻量 Web（`apps/lite/web`） | 桌面前端（`apps/desktop/web`） |
|---|---|---|
| 规模 | 16 个文件，约 1500 行 | 约 150 个文件，约 39600 行 |
| 功能 | 文本对话、媒体生成、素材管理、任务管理、账号设置、音乐作曲 | 以上全部，外加画布工作台、文档编辑、Agent、插件市场、技能、MCP、FFmpeg、独立模块（Coda Bot Work）、设备互联 |
| 工程存放 | 云端：SQLite 记录 + S3 私有存储，按用户隔离 | 本机文件夹：`.coda.json` + 工作区文件 |
| 界面组件 | 只用 Vue 原生元素，遵循 v1.0 设计规范 | 大量使用 Element Plus（86 个文件） |
| 后端 | `apps/lite/server`，多用户、需登录 | `apps/desktop/server`，单用户、本机信任 |

桌面前端和“本机”绑得很紧，搬到浏览器要处理这些耦合点：

- **工作区文件**：28 个文件通过 `useWorkspaceFiles` 读写本机文件夹（画布、文档、素材都存成文件），参数是本机绝对路径。
- **直接调用本机接口**：51 个文件直接请求 `/api/desktop`、`/api/agent`、`/api/mcp`、`/api/modules`、`/api/ffmpeg`、`/api/mobileLink` 等，这些接口只适合单用户本机。
- **插件运行**：画布节点、工具、扩展是运行时从后端下载的插件脚本；Agent、插件、FFmpeg 会在服务端执行程序。项目文档已明确“这不是第三方插件或 Agent 代码执行的沙箱”，放到多用户服务器上就成了安全问题。

### 10.2 开工前提：两条现行规则会冲突

| 规则出处 | 现行内容 | 方案 A/B 需要改成 |
|---|---|---|
| `docs/videoSaasArchitecture.md` §2 非目标 | “完整工作台浏览器化、工作台云同步”不做 | 允许浏览器使用工作台（B 方案只针对线上来源工程，不做双向同步） |
| `AGENTS.md` 三租户与 Cloud SSO / 前端 v1.0 规范 | 轻量工作台业务冻结；`apps/lite/web` 不引入 Element Plus 等第三方 UI 库 | 解冻轻量工作台；Web 端改用桌面前端（含 Element Plus），v1.0 规范只约束 SSO 页面 |

方案 C 不需要改这两条。

### 10.3 三条路线

| 对比项 | A：服务器上为每个用户跑一份桌面核心 | B：桌面前端 + 云端适配层（推荐） | C：浏览器远程连接用户自己的桌面 APP |
|---|---|---|---|
| 一句话 | 每个登录用户分配一个隔离容器，里面跑完整桌面后端，浏览器打开桌面前端 | 同一套桌面前端在浏览器里运行，把“读写本机文件”换成“读写云端工程”，本机专属功能在 Web 端隐藏 | 用户电脑上的桌面 APP 开启互联，浏览器通过 HTTPS 访问它（现有设备互联能力的延伸） |
| 功能完整度 | 最高，和桌面一致 | 中高：画布、文档、对话、生成、素材、任务可用；首版不含 Agent 本机工具、插件安装、MCP、FFmpeg、独立模块 | 最高，就是用户自己的桌面 |
| 用户电脑需要开着吗 | 不需要 | 不需要 | **需要**，且要能被公网访问 |
| 安全风险 | 高：Agent、插件、FFmpeg 在服务器上执行代码，需要容器沙箱、资源配额、网络隔离 | 低：沿用轻量端后端的登录、租户隔离和 S3 规则，服务器不执行用户插件代码 | 中：依赖用户自己配置 HTTPS 反向代理和配对凭据 |
| 运维成本 | 高：容器编排、按用户启停、存储卷、计费 | 中：仍是单个轻量端服务 + S3 | 低：服务器几乎不变 |
| 开发量 | 中（后端改动少，基础设施多） | 大（前端加适配层、后端加云端工作区接口） | 小（主要是登录鉴权与连接引导） |
| 与“单进程、不做分布式”的既定决策 | 冲突 | 一致 | 一致 |

**推荐 B**：它真正实现“Web 端用桌面核心”，又不把执行用户代码的风险带到服务器上，部署方式也不变。A 的安全和运维代价远超当前阶段需要；C 改动最小，但用户必须保持电脑在线，更像“远程访问”而不是 Web 端。

### 10.4 推荐路线 B 的分步计划（选定后再细化）

每一步都可以单独验收；任何一步发现方向不对都可以停下。

1. **宿主适配层**：在桌面前端加一个“宿主”接口，统一回答“当前是桌面、手机还是 Web”、“工程存在哪里”、“哪些功能可用”。现有 28 处 `useWorkspaceFiles` 和 51 处直接请求改为经这个接口调用；桌面和手机的行为不变（这一步完成后先重装桌面 APP 回归验证）。
2. **云端工作区接口**：在 `apps/lite/server` 新增按工程读写画布、文档等工作区文件的接口，文件字节存 S3（经唯一入口 `objectStorage.ts`），元数据存 SQLite；路径校验、配额、`desktop` 来源工程只读等规则沿用现有服务端检查。
3. **Web 入口**：新建 Web 构建入口，复用桌面前端页面，接入 SSO 登录（沿用 `apps/lite/web/src/api.ts` 已验证的会话与跨标签页规则）；首页列出云端工程，打开后进入画布。
4. **功能裁剪**：Web 模式下隐藏并在服务端拒绝 Agent 本机工具、插件安装、MCP、FFmpeg、独立模块、设备互联；内置节点插件由服务端只读提供，不允许上传安装。
5. **迁移现有轻量功能**：把音乐作曲、音乐作品库、本机离线只读入口等轻量 Web 独有功能并入新 Web；功能对齐后停用 `apps/lite/web`。
6. **规则与文档**：按 10.2 修改 `AGENTS.md` 与 `docs/videoSaasArchitecture.md`，更新 `docs/cloudRuntime.md`。
7. **验证**：类型检查与构建；用隔离的数据目录、真实 SSO 测试账号和隔离的 S3 兼容存储，在真实浏览器里跑通“登录 → 新建工程 → 画布编辑保存 → 生成 → 刷新后内容仍在 → 跨用户访问被拒绝”；不触发真实付费生成，不动生产数据。

### 10.6 实施进度

| 步骤 | 状态 | 说明 |
|---|---|---|
| 1 宿主适配层 | ✅ | 新增 `apps/desktop/web/src/lib/host.ts`（`isWeb`、`hostKind`、`hostCapabilities`），设置面板、独立模块入口、路由、工作台、文件树改读统一开关；桌面、手机、远程连接下取值与原条件一致。Web 由构建变量 `VITE_CODA_HOST=web` 决定 |
| 2 云端工作区接口 | ✅ | `apps/lite/server` 新增与桌面同形的 `/api/workspaces/check` 与 `/api/workspaces/files/{list,read,write,mkdir,remove,rename,copy}`，目录参数为云端工程 ID；实现见 `utils/cloud/workspace.ts`。要点：路径忽略大小写并按 Windows 规则校验；写入先传新对象再在事务内切换记录，旧对象与失败对象登记后台清理；复制整体成功或整体放弃；工作区与素材共用存储配额；移除工程时工作区对象一并清理；读取响应按附件下发并禁止执行。数据库升到第 10 版。文本编码识别与路径校验抽到 `@coda/server-kit`（`textSnapshot`、`normalizeWorkspacePath`），桌面后端同步改用，行为不变 |
| 3 Web 入口与其余接口 | ✅（素材库与 Agent 除外） | **后端**（`apps/lite/server`，全部经现有登录与身份头校验）：`/api/settings/{get,save}` 按用户整份保存工作台设置，不保存 MCP、桌面更新源等本机字段；`/api/nodes`、`/api/ext` 只读提供随发行包构建的内置插件，不可安装；`/api/ai/generate`（文本，参考资料从工作区读取后内联）、`/api/ai/models`、`/api/ai/media/{models,price,generate}` 与 `/api/ai/media/tasks/{status,list,cancel,recover}` 转接已有云端任务，Web 发起的任务参考素材取自工作区、结果写入工作区 `assets/generated/<id>.<ext>`（任务记录 `storage: "workspace"`）。插件元数据解析抽到 `@coda/server-kit/plugins`，桌面后端同步改用。根路径改为提供新 Web 工作台；旧页面的 Service Worker 地址改为返回自我注销脚本。**前端**（`apps/desktop/web`）：`vite build --mode web` 输出到 `build/webWorkbench`（`bun run build:webWorkbench`）；`lib/webSession.ts` 移植旧页面的跨标签页锁、修订号广播、恢复重载与登录随机数，并在启动最早阶段包装全局 `fetch`、让 axios 改用 fetch 适配器，使页面与节点插件的同源请求都带 `x-coda-user`；未登录只显示登录页；首页工程列表、新建、重命名、删除改为云端工程，首次打开自动写入 `origin:"cloud"` 清单与空工作台；账号弹窗显示当前 SSO 账号与退出。Web 下隐藏接手、探索、素材库、设备互联、独立模块与 Agent 入口 |
| 3 尚未完成 | ⏳ | 每个用户的云端素材库（`/api/assets`）与纯对话 Agent（`/api/agent`）；目前在 Web 端隐藏入口（`hostCapabilities.assetLibrary/agent`） |
| 4–7 | ⏳ | 见 10.4 |

### 10.5 已确认的决定（2026-11-03）

| 事项 | 决定 |
|---|---|
| 路线 | 方案 B；同意按 10.2 修改两条现行规则 |
| 文档编辑 | Web 第一版带上，文档与画布一样存云端工作区 |
| Agent | 只保留纯对话：推理经网关，不带读写文件、执行程序等本机工具 |
| 旧 Web 端 | 当前处于开发周期，不并行：新版可用后直接停用并删除 `apps/lite/web` |

---

## 怎么跟进与检查

- **看改动**：Claude 桌面应用的改动面板会列出所有改动的文件。
- **看进度**：本文档开头的“进度总览”和末尾的“进度日志”会随每个阶段更新。
- **撤销**：所有改动都还没提交，想放弃时直接告诉我，我会先说明会丢弃哪些内容，再执行。

## 明确不会做的事

- 不部署、不修改、不清理生产服务和存储桶中的数据。
- 不新增测试文件或测试框架（项目规则：测试由测试人员负责）。
- 不触发真实付费生成。
- 不修改 Windows C# 程序。
- 你确认之前，不改动安卓 Java 代码，也不改变 Web 端的功能。

## 进度日志

| 时间 | 阶段 | 结果 |
|---|---|---|
| 2026-11-03 | 1 | 目录重组完成（`apps/desktop/{shell,server,web,mobile,updateServer}`、`apps/sso/{server,web}`、`apps/lite/web`）；`bun install` 无依赖变化；`bun run typecheck` 49 项全部通过；桌面后端与 SSO 路由重新生成，结果一致 |
| 2026-11-03 | 2 | 新建 `@coda/server-kit`（`routes`、`i18n`、`response`、`middleware`、`net`、`platform`、`files`、`ai`），服务端与桌面/安卓宿主统一复用；核实各处解析到同一份 `zod`；路由表与改造前一致 |
| 2026-11-03 | 3 | 新建 `@coda/contracts`（`agent/types`、`agent/mentionSources`、`singleAgent/types`、`desktop`、`projectManifest`、`nodeMenu`、`modelReasoning`、`documentFormats`），83 处导入切换完成，桌面前端不再依赖 `@coda/server`；`apps/desktop/web` 构建通过 |
| 2026-11-03 | 4 | 新建 `@coda/billing` 与 `@coda/gateway`（`apps/gateway`），迁移 23 个 `/v1` 路由及网关核心实现，定义 `GatewayHost` 宿主接口由 `apps/sso/server` 挂载；拆分前后 64 条路由逐条比对完全一致，`build:cloudSso` 构建通过 |
| 2026-11-03 | 5 | 新建 `@coda/music-server` 与 `@coda/lite-server`（`apps/lite/server`），迁入 46 个 `/api/cloud` 路由与云端/音乐工具；`apps/desktop/server` 移除 `cloud` 模式分支；两端生成的 `router.ts` 与拆分前逐行一致，`apps/lite/server` 零 `@coda/server` 导入，`build:liteServer` 构建通过 |
| 2026-11-03 | 6 | 统一 `sass`、`x-sender`、`@earendil-works/pi-coding-agent` 版本与 `updateServer/tsconfig.json`；`apps/sso/web` 与 `apps/lite/web` 的 `style.css` 迁移为 `style.scss`，全部 `.vue` 的 `<style scoped>` 统一为 `<style lang="scss" scoped>`；两端前端构建通过 |
| 2026-11-03 | 7 | 拆分网关（`host.ts` / `schemas.ts` / `helpers.ts` / `service.ts`）、SSO 管理后台（`adminSchemas.ts` / `admin.ts`）、SSO 计费（`@coda/billing` / `billing.ts`）与桌面端账号（`accountSchemas.ts` / `account.ts`） |
| 2026-11-03 | 8 | 更新 `AGENTS.md` 与 `docs/` 路径及模块边界；全仓库 55 个子包/应用 `bun run typecheck` 全部通过；`bun run build`、`build:cloudSso`、`build:cloudSsoWeb`、`build:cloudWeb`、`build:liteServer`、`build:desktop` 及 `git diff --check` 全部退出 0；停用并清理旧桌面 APP（保留 `~/Applications/data`），安装并启动最新 `~/Applications/Coda Bot.app`，核实本机 HTTP（63596）、MCP（10588）与 RPC（50000）端口监听及接口校验正常 |
| 2026-11-03 | 10（步骤 1–2） | 宿主适配层与云端工作区接口完成。验证：四个后端路由生成；全仓库 55 项类型检查通过；`build:liteServer`、`build:server`、`build:desktop` 与 `git diff --check` 退出 0。临时数据目录中实测新库为第 10 版、旧代码建的第 9 版库可升级且保留原数据、路径大小写去重与查找、整棵重命名、移除工程时对象登记清理。重装桌面 APP（保留 `~/Applications/data`）后实测桌面读写接口：写入、文本快照读取、带版本号按 UTF-8 BOM 改写、旧版本号返回 409 `ESTALE`。**未验证**：轻量端工作区接口的真实 HTTP 与 S3 读写（需要 SSO 测试账号与隔离的 S3 兼容存储，放在步骤 7） |
| 2026-11-03 | 10（步骤 3） | Web 入口、登录、云端工程列表、设置、内置插件与生成接口完成（素材库、Agent 除外）。验证：四个后端路由生成；全仓库 55 项类型检查通过；`build:webWorkbench`、桌面前端构建、`build:server`、`build:desktop` 与 `git diff --check` 退出 0；桌面构建中线上会话逻辑因宿主常量被摇树移除，只出现在 Web 构建。临时目录启动轻量端（占位 SSO 与 S3 配置）：根路径返回新工作台页面，旧 Service Worker 地址返回注销脚本，`/api/settings`、`/api/nodes`、`/api/workspaces`、`/api/ai`、`/api/cloud/auth/me` 未登录均返回 401。重装桌面 APP（保留 `~/Applications/data`）后启动与首页正常。**未验证**：真实 SSO 登录后的完整流程（打开工程、画布保存、生成写回工作区、跨用户拒绝），需要 SSO 测试账号与隔离 S3，放在步骤 7 |
| 2026-11-03 | 9 | 删除 `mobileActivity.java`，改写并拆分为 `apps/desktop/mobile/native/src/mobilePayload.kt` 与 `mobileActivity.kt`，更新 `build.gradle.kts` 对齐 Kotlin 2.4.20；通过本机 Android SDK + JDK 17 + Gradle 完成 `prepareDependencies` 与 `--offline` 模式 `compileDebugKotlin`、`compileReleaseKotlin` 零错误零警告验证；安卓真机运行未在本机验证 |
| 2026-11-03 | 复核 | 对照本文档复核：阶段 7 仅网关部分拆出 Schema 与辅助函数，SSO、桌面各大文件未拆，状态改回进行中；阶段 4、5 的实际取舍补记在对应章节 |
| 2026-11-03 | 7（网关） | 网关 `service.ts`（2805 行）按功能拆为 10 个模块，各模块经 `GatewayContext` 与上游模块的返回值组合，`service.ts` 只组装并保持原返回接口；32 个内部函数体与拆分前逐字一致（脚本核对）。网关路由生成无差异；网关、SSO 类型检查与 `build:cloudSso` 通过 |
| 2026-11-03 | 5（音乐） | `bilibili`、`bilibiliMp4`、`outbound`、`partner`、`runtime` 用 `git mv` 迁入 `@coda/music-server`，新增 `MusicIdentity` 接口；轻量端与公共包类型检查通过 |
| 2026-11-03 | 域名 | SSO 新增可选 `CODA_GATEWAY_ORIGIN`，`/v1` 按它校验 Host 与 Origin；轻量端身份新增 `gatewayOrigin`，媒体、生成、对话改走网关地址；桌面新增 `CODA_DESKTOP_GATEWAY_ORIGIN`（构建注入 `codaGatewayOrigin`），模型目录的签发方校验改用 SSO 地址。本机访问三个新域名均失败（解析为代理虚拟地址，curl 000），未判断原因；本机构建继续使用 `https://toneagent.app` |
| 2026-11-03 | 7（SSO 管理后台） | `admin.ts`（3106 行）拆为 7 个模块与共用的 `adminContext.ts`，`admin.ts` 剩 122 行，保留全局写锁、客户端行加锁顺序与定价同步触发；`save` 各分支改为同名处理函数，渠道分支原来对外层变量的赋值改为 `requestAutoSync` 回调。拆分前后去缩进逐行比对，除模块外壳、导出关键字与分发代码外完全一致，SQL 文本逐字未动。SSO 路由生成无差异；全仓 55 项类型检查、`build:cloudSso`、`git diff --check` 通过；未连接数据库实测管理后台 |
| 2026-11-03 | 域名（本机网络） | 软路由 OpenClash 自定义 fake-ip 过滤表原只有 `toneagent.app`，补 `*.toneagent.app`（备份为 `openclash_custom_fake_filter.list.beforeCodaSubdomains20261103`）并重启；三个子域名在本机解析为 Cloudflare 真实地址。访问均返回 Cloudflare 525：vm6 的 Caddy（`/home/sam/codaDeployment/Caddyfile`）只配置了 `toneagent.app`，SSO 仍以 `CODA_SSO_ORIGIN=https://toneagent.app` 运行，源站未改 |
| 2026-11-03 | 域名上线（vm6 开发机） | SSO 换为当前工作树代码（`/home/sam/workspace/codaCore`，compose 项目名不变、沿用原数据库卷），`CODA_SSO_ORIGIN=https://auth.toneagent.app`、`CODA_GATEWAY_ORIGIN=https://gateway.toneagent.app`；Caddy 配置 auth（SSO 页面、OIDC、`/api/sso`）、gateway（仅 `/v1`）、web（Web 工作台）三个站点，`toneagent.app` 跳转到 auth。实测 issuer 为 `https://auth.toneagent.app/oidc`，gateway `/v1/models` 未带令牌返回 401，auth 上的 `/v1` 返回 404。`codaWorkbench` 客户端启用并改回调为 `https://web.toneagent.app/api/cloud/auth/callback`。Web 工作台（根 `Dockerfile` 改为构建轻量端）以 compose 项目 `codaweb` 部署。桌面按新地址重建并重装，包内已含两个新 Origin |
| 2026-11-03 | Web 存储改用 R2 | 曾临时用本机 SeaweedFS 代替对象存储，属误配，已删除容器与数据卷；Web 工作台改用 Cloudflare R2 桶 `coda-r2`（配置取自 beroDE 旧部署，经 `CODA_S3_*` 接入）。按用户要求先清空桶内旧数据：清理前 15 个对象、24.4 MiB，均在 `users/` 下，清理后 0 个对象。首次镜像构建失败：Linux 上 Bun（1.3.14 与 1.4.4 均复现）的 `--filter` 遇到含大写字母的工作区目录（`apps/desktop/updateServer`）报 ENOENT，macOS 不区分大小写所以本机不暴露；Dockerfile 改为逐包 `--cwd` 构建节点与扩展 |
| 2026-11-03 | Web 改用本地文件夹（阶段 1） | 修复新建项目报“页面登录身份已变化”：打包后会话层与 `workspaceFiles` 同在共享 chunk，入口里的安装调用晚于模块级 `axios.create`，该实例走 XHR、不带 `x-coda-user`，写清单被拒 409；改为 `webSession.ts` 求值时安装，删除 `webBootstrap.ts`。Web 工程改为浏览器 File System Access API 选择的本地文件夹（`localDirectory.ts` 适配器，目录键 `local:<uuid>`，句柄存 IndexedDB，仅桌面版 Chrome/Edge），新建工程走桌面同一套清单（`origin:"desktop"`、不绑账号），删除 `webProjects.ts` 与首页云端工程分支，刷新后未授权时 `/workspace` 回首页重新授权。在 Chromium 中以 OPFS 句柄实测读写、独占写 `EEXIST`、乐观锁 `ESTALE`、空文件 Range、UTF-16 写回、复制/重命名/删除与路径越界，结果与桌面接口一致；原生选择框与登录后整页流程未自动化验证。生成仍从 R2 工作区读参考素材，阶段 2 改为 R2 中继前 Web 端生成不可用 |
| 2026-11-03 | Web 生成改走 R2 中继（阶段 2） | `webSession.ts` 对 6 个生成接口（媒体提交/状态/取消/恢复/列表与文本生成）按需加载 `webRelay.ts`：首次生成按清单 `projectId` 在服务端登记工程，参考素材从本地读出上传为 `input` 素材（上传标识由任务标识与素材位置派生，重试幂等），请求路径换成素材 ID、目录换成工程 ID；纯文本参考文档在本地读出后以文本提交。任务结果在页面下载后写入本地 `assets/generated/<assetId>.<ext>` 并登记清单（跨标签页锁内串行，重复查询不重复下载），结果路径改回本地路径。服务端媒体任务改用素材存储（不再写 R2 工作区），文本生成从中继素材读取图片与视频；`input`/`generated` 素材 24 小时后随每小时清理删除。以 OPFS 目录与模拟后端实测请求改写、上传字节、结果落盘与清单登记；真实上游生成待登录后验证 |
| 2026-11-03 | 下线线上工程与接手（阶段 3） | 轻量服务端删除 R2 工作区（`workspace.ts` 与 `/api/workspaces/*` 8 个接口），媒体任务只用素材存储；新库不再建 `workspaceFiles`/`workspaceObjects`，旧库（版本 10）启动时由 `retireWorkspace.ts` 删除遗留对象后删表并升到 11，对象删除失败则阻止启动、下次继续。桌面服务端删除 `/api/desktop/cloud/*`、接手物化与下载凭据、`origin:"cloud"` 工程的云端任务状态与恢复，以及账号模块中不再使用的云端路由；音乐来源上传仍经 `assetUpload`。前端删除首页“接手线上工程”、文件树“上传到工程”与 `cloudClient.ts` 的接手/导出代码（保留账号、租户与清单校验）。旧 `origin:"cloud"` 本地工程仍可打开，联网生产照旧核对清单绑定。AGENTS 清单规则与 `crossDeviceHandoff.md` 改写，`cloudRuntime`/`moduleBoundaries`/`videoSaasArchitecture` 相关节标为历史 |
| 2026-11-03 | 阶段 3 部署与桌面重装 | vm6 同步工作树全部改动（含并行会话的 SSO 登录与账号面板改动）并重建 Web 容器，库升到 11、工作区表已删、遗留对象为 0，`/api/workspaces/*` 返回 404。本机桌面首次构建失败：PATH 中 Homebrew rustc 排在 rustup 之前且无 wasm32 目标；已卸载 Homebrew `rust`（连带自动移除仅它依赖的 `z3`、`libssh2`），`~/.zshrc` 去掉其路径并把 `~/.cargo/bin` 置于最前（原文件备份为 `~/.zshrc.beforeRustupFix20261103`）。自解压包须放在 `~/Applications` 后启动才会就地安装，直接从构建目录运行会把构建目录当安装位置；已改用 DMG 拷入 `~/Applications/Coda Bot.app`，旧包移入废纸篓。新版启动正常，沿用 `~/Applications/data`，账号地址为 `https://auth.toneagent.app`，`/api/desktop/cloud/*` 返回 404 |
| 2026-11-04 | 网关独立部署 | 按用户要求把网关从 SSO 进程拆成独立进程。新增 `@coda/sso-data`（`packages/ssoData`）：`database`、`sites`、`billing` 从 SSO 用 `git mv` 迁入；`accessToken` 从 `oidc.ts` 抽出访问令牌核验（客户端策略、签名公钥缓存与实时查库逐字搬迁）；`identity` 只保留会话核验与权益（`createSessionAccess`），注册、登录、两步验证与退出留在 SSO。数据库迁移、存储密钥、签名密钥与默认客户端只在 SSO 传入迁移时初始化，网关只连接，库中缺少存储密钥时拒绝启动。限流计数器迁入 `@coda/server-kit/rateLimit`，可信代理解析迁入 `server-kit/net`。`apps/gateway` 新增 `src/index.ts`（默认端口 3020，每分钟对账）、`dockerfile` 与 `build:gateway`；SSO 不再挂载 `/v1`，`apps/sso/server/compose.yaml` 新增 `gateway` 服务（SSO 健康后启动）。验证：`sso-data`、`server-kit`、网关、SSO 类型检查通过；两边路由生成无差异；`build:gateway`、`build:cloudSso` 通过。vm6 同步本次文件后重建 `codasso`，新增容器 `codasso-gateway-1`，Caddy 的 gateway 站点改指 `127.0.0.1:3020`（原文件已备份）。实测 `https://gateway.toneagent.app/v1/models` 未带令牌与伪造令牌均返回 401，错误 Host、跨站 Origin 返回 403；`auth.toneagent.app/v1` 与 SSO 进程 `/v1` 返回 404；SSO 状态、OIDC 发现文档、账户中心与 Web 工作台返回 200；网关启动时首轮对账无报错。独立审查指出拆分后的回归：站点租户会话的上游凭据刷新原本靠进程内去重，两个进程同时刷新时后到者会因刷新令牌已轮换得到 401 并撤销会话；`IdentityStore` 新增可选 `refreshSession`，`sso-data` 在一个事务内按用户行、会话行加锁后重读再刷新，凭据已不临期则直接沿用（未实现该方法的桌面与轻量端走原逻辑），修复后重新部署并复测上述地址。**未验证**：真实令牌下的模型列表、生成与扣费结算；两进程并发刷新同一站点会话的实际场景 |
