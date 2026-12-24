# Coda 项目地图

从一次用户操作出发，先辨认执行设备，再找负责状态的模块。本文解释跨层关系。按任务选规范看[文档地图](./docMap.md)，查具体业务看[功能索引](./featureMap.md)。安装工作区依赖后在仓库根目录运行以下命令，每次只取需要的结果。

| 手头线索 | 查询示例 | 能确定什么 |
| --- | --- | --- |
| 用户操作、符号或文件 | `bun run map 文档保存`、`bun run map AcpHub` | 排查顺序、源码入口、验证场景 |
| 先筛领域 | `bun run map \| rg -i harness` | 先列匹配标题，再以两三个词缩小范围 |
| Runtime 影响范围 | `bun run map --section docs/codaRuntimeDependencies.md context` | 显式引用该模块的上游、它依赖的下游及源码位置 |
| 前端请求 | `bun run map --routes /api/docs/save` | 登记的方法、路径模板和 Rust 来源文件 |
| 原生工具组 | `bun run map --tools documents` | 插件注册位置和条件编译标记 |
| Rust 模块 | `bun run map --crates coda-docs` | 包与本地依赖声明，可同时看到引用它的包 |
| 前端包 | `bun run map --packages workbench` | 包清单和可识别的默认入口 |

目录查询反映当前检出版本的声明。实际可用能力还取决于产品构建选项、模块安装状态和调用来源。缺少 Bun 或工作区依赖时，直接查[功能索引](./featureMap.md)、[前端路由清单](../packages/contracts/frontendApi.json)或[原生工具注册表](../crates/codaRuntime/src/builtinTools/mod.rs)。

[全景](#全景) · [执行设备](#从页面到执行设备) · [对话回合](#rust-宿主与对话回合) · [状态归属](#产品和状态归属) · [构建](#插件契约与构建) · [版本与验收](./integration029.md)

## 全景

图中按请求或调用方向连线，双向线代表已建立的连接。桌面和 Android 复用页面与部分 Rust 能力，线上 Web、接力和远控有各自的执行路径。

```mermaid
flowchart TB
  subgraph client["用户设备"]
    ui["Vue 页面与产品包"]
    desktop["桌面 Tauri 与回环网关"]
    phone["Android 移动网关"]
    ios["iOS / iPadOS UIKit 与 Rust 宿主"]
    routes["ControlRoutes 与 NativeDispatch"]
    turn["回合与驱动"]
    domains["产品服务"]
    kernel["codaKernel 与 codacli"]
    docs["文档会话与子进程"]
    media["远控管理器与媒体进程"]
  end
  subgraph cloud["线上服务"]
    lite["Lite Web 后端"]
    relay["接力中继"]
    model["在线模型网关"]
    sync["协作空间 / News"]
  end
  ui -->|桌面| desktop
  ui -->|Android 本机| phone
  ui -->|线上 Web| lite
  ui -->|跨端接力| relay
  relay <-->|桌面发起的连接| desktop
  desktop --> routes
  phone -->|本机允许的端点| routes
  ios -->|本机 Bot| localBot["手机内置内核"]
  localBot -->|在线请求| model
  ios -->|设备接力| relay
  ios -.->|签名请求与历史同步| relay
  routes --> turn
  routes --> domains
  turn -->|内置回合| kernel
  turn -->|电脑单聊| external["Codex / agy"]
  external -->|授权后查询与操作| broker["宿主回合工具与审查"]
  broker --> domains
  turn -->|文档工具| docs
  domains --> docs
  domains --> media
  domains -->|按产品同步| sync
  kernel -->|在线请求| model
  lite --> model
```

## 从页面到执行设备

先看 [web/src/main.ts](../apps/desktop/web/src/main.ts) 与 [webSession.ts](../apps/desktop/web/src/lib/webSession.ts)。看到同一条相对 API 路径时，结合运行环境和用户选择的设备判断下一跳。

| 入口 | 请求落点 | 接着查 |
| --- | --- | --- |
| 桌面本机 | WebView 经回环网关访问进程内路由，开发时页面可由 Vite 提供 | [网关](../crates/codaCore/src/gateway.rs)、[宿主装配](../apps/desktop/shell/src/native.rs) |
| 桌面连接另一台电脑 | 本机网关按执行设备转发，远端持有工程与会话 | [连接路由](../crates/codaRuntime/src/routes/connection)、[跨设备交接](./crossDeviceHandoff.md) |
| Android 本机 | 手机网关托管页面和手机专用接口，部分请求进入共享路由 | [移动网关](../crates/codaRuntime/src/mobile/gateway.rs)、[平台桥](../crates/codaMobile/readme.md) |
| iOS / iPadOS 本机 | UIKit 通过静态库调用手机 Rust 宿主，本机 Bot 使用内置内核 | [传输](../apps/ios/app/transport.swift) → [静态库](../apps/ios/src/lib.rs) → [原生请求](../crates/codaRuntime/src/mobile/native.rs) |
| iOS 电脑执行 | 切到电脑 Bot 后由电脑运行回合。四个模块也在电脑执行 | [设备与页面选择](../apps/ios/app/application.swift) · [签名](../crates/codaRuntime/src/mobile/signing.rs) · [可信设备](./crossDeviceHandoff.md#原生-ios-与可信设备) |
| 局域网互联 / 跨端接力 | 局域网直连桌面，接力经中继交给桌面。两者来源与权限不同 | [接力服务](../apps/relay/readme.md)、[来源判断](../crates/codaRuntime/src/routes/guard.rs) |
| 线上 Web | Lite 提供页面和云端接口，云端请求没有桌面本机工程目录 | [Lite](../apps/lite/readme.md)、[云端说明](./cloudRuntime.md) |

桌面程序从 [main.rs](../apps/desktop/shell/src/main.rs) 进入。编译插件、文档处理、MCP stdio、远控媒体等工作模式可在这里分流。看到进程却找不到窗口时，先确认它运行的是哪种模式。

正常桌面启动沿 [desktop.rs](../apps/desktop/shell/src/desktop.rs) → [child.rs](../apps/desktop/shell/src/child.rs) → [native.rs](../apps/desktop/shell/src/native.rs) 查找。外壳管理窗口和生命周期，`Native::start` 装配服务、路由与静态页面。退出、更新交接和后台资源释放从 `child.rs` 追踪。

### 执行位置与对话同步

手机可以在本机继续聊天，同时与绑定的电脑同步历史。看到同一段消息时，先确认这一轮由哪台设备运行，再追查同步结果。

```mermaid
flowchart LR
  list["会话一览 sessions.rs"] -->|按执行端打开| page["UIKit 对话页"]
  page -->|本机会话| local["手机 Bot"]
  page -->|远端会话透传| host["电脑 Bot"]
  local --> phoneHistory["手机历史"]
  host --> hostHistory["电脑历史"]
  phoneHistory <--> merge["签名同步与增量合并"]
  merge <--> hostHistory
```

- [BotContinuity](../apps/ios/app/botContinuity.swift) 协调同步与切换。[手机宿主](../crates/codaRuntime/src/mobile/companion.rs)处理签名通道。消息、删除记录和附件按[合并原则](./botContinuity.md#合并原则)处理，草稿、模型偏好和记忆仍归执行设备。
- [四个接力模块](./iosNativeDesign.md#6-四个接力模块)通过原生页面访问电脑。Work 只开放协作空间。Harness 设备授权和 Bot 主工作机绑定分别管理。

## Rust 宿主与对话回合

[ControlRoutes](../crates/codaRuntime/src/routes/mod.rs) 先按方法和路径匹配产品与管理接口，未接管的请求交给 [NativeDispatch](../crates/codaRuntime/src/dispatch.rs) 处理对话等端点。前者依赖 `Control` 持有的业务服务，后者通过回合接口使用 [DesktopHost](../crates/codaRuntime/src/desktop/mod.rs) 提供的桌面能力。遇到路由缺失先核对实际构建的 [Cargo features](../crates/codaRuntime/Cargo.toml)。

桌面 Bot 单聊从 [botChat.vue](../apps/desktop/web/src/components/bot/botChat.vue) 挂载的 [conversation.vue](../apps/desktop/web/src/components/agent/conversation.vue) 发起。Bot 用 `POST /api/bot`，工作区内置 Agent 用 `POST /api/agent`。前端直接从该请求的响应体读取事件。

```mermaid
sequenceDiagram
  participant P as conversation.vue
  participant R as ControlRoutes
  participant D as NativeDispatch
  participant T as Turns 与 Driver
  participant CLI as 本机外部内核
  participant K as codaKernel
  participant A as 审查与交互
  participant X as 工具执行器
  participant W as 主工作机 Work 执行窗口
  P->>R: POST /api/bot
  R->>D: 交给回合分发
  D->>T: 建立回合，准备会话与历史
  alt 本机主人或已授权 iOS 主工作机单聊选择外部内核
    T->>T: 校验来源、准备增量和只读回忆授权
    T->>CLI: Codex 或 agy 原生会话
    opt 按需调用模块
      CLI->>T: 查询可用声明并提交工具和参数
      T->>A: 当前 Bot 绑定、来源与权限审查
      A->>X: 许可有效后执行
      opt 手机请求操作桌面画布
        X->>W: 发送请求编号
        W->>X: 领取并回传执行结果
      end
      X-->>CLI: 经宿主脱敏返回
    end
    CLI-->>T: 流式回复，保存到当前单聊
  else 内置内核
    T->>K: 运行模型循环
    K-->>T: 文本或工具调用
    opt 请求工具
      T->>A: 提交调用
      opt 需要用户确认
        A-->>P: 授权事件
        P->>A: 用户决定
      end
      A-->>T: 审查结果
      opt 已获许可
        T->>X: 执行
        opt 手机请求操作桌面画布
          X->>W: 发送请求编号
          W->>X: 领取并回传执行结果
        end
        X-->>T: 工具结果
      end
      T->>K: 继续回合
    end
  end
  T-->>P: readAgentEvents 读取 NDJSON 事件与结束状态
```

| 现象 | 首先定位 | 跨层追踪 |
| --- | --- | --- |
| 切换会话后旧回复覆盖页面 | [发送与取消](../apps/desktop/web/src/components/agent/conversation.vue) → [回复事件](../apps/desktop/web/src/components/agent/replyStream.ts) | [回合归属与停止](../crates/codaRuntime/src/turn/mod.rs) → [桌面执行](../crates/codaRuntime/src/desktop/execution.rs) |
| 常驻订阅未恢复 | [streamMux.ts](../apps/desktop/web/src/lib/streamMux.ts) 的 `isMuxCandidate` | 同源只读 GET 流的路径匹配与 [网关复用](../crates/codaCore/src/gateway/streamMux.rs)，与单聊 POST 分开排查 |
| 模型请求过长或摘要不完整 | [请求构造](../crates/codaRuntime/src/context/request.rs) | [压缩](../crates/codaRuntime/src/context/compact.rs) 与 [内核传输](../crates/codaKernel/src/transport.rs) 分别检查历史输入和模型预算 |
| 回合结束后重开内容不同 | [驱动历史](../crates/codaRuntime/src/driver/history.rs) | [会话历史](../crates/codaRuntime/src/history/mod.rs) 与 [内核存档](../crates/codaKernel/src/session.rs) 区分回合内状态与持久化 |
| Bot 查看 Harness 工程 | [模块工具](../crates/codaRuntime/src/registry/operations/harness.rs) | [工程过滤与分页](../crates/codaRuntime/src/routes/harnessGit/project.rs) → [原生 Git](../crates/codaRuntime/src/routes/harnessGit.rs) |
| 工具可见但无法调用 | [工具目录](../crates/codaRuntime/src/registry/tools.rs) | [审批](../crates/codaRuntime/src/approval/mod.rs) → [工具执行](../crates/codaRuntime/src/driver/tools.rs) |

[单聊与群聊同步](./botContinuity.md)只在两端保存历史。[索引与提交](../crates/codaRuntime/src/continuity/store.rs)、[版本合并](../crates/codaRuntime/src/continuity/merge.rs)、[分块与回执](../crates/codaRuntime/src/continuity/transfer.rs)由手机协调。单聊切换与回忆见[本地内核立项](./botLocalKernelsDesign.md)。继续深入可查[内核适配](../crates/codaKernel/readme.md)、[记忆与上下文](./memoryAndContext.md)和 [Runtime 依赖快照](./codaRuntimeDependencies.md)。跨层箭头表示排查顺序，精确函数签名与调用关系以当前源码为准。

### Runtime 引用关系

上图描述请求和事件。修改 Rust 接口时，从[依赖总览](./codaRuntimeDependencies.md#模块总览)反查调用方。[当前互引](./codaRuntimeDependencies.md#当前依赖边界)涉及对话同步、桌面与路由、工具与操作绑定。分层按强连通分量计算，同层模块也可能互相依赖。

## 产品和状态归属

跨产品共用的数据目录、工程租约、写队列、账号与更新能力由 [codaCore](../crates/codaCore/readme.md) 提供。排查保存失败时，可按以下三条路径区分业务层和公共存储层。

- 普通文本由 [documentSession.ts](../packages/workbench/src/workspace/panels/document/documentSession.ts) 的 `flushSave` 持有保存队列，经 [writeTextSnapshot](../apps/desktop/web/src/lib/workspaceFiles.ts) 提交编码与版本，再到 [文件写入路由](../crates/codaRuntime/src/routes/files/workspaceFiles.rs) 核对磁盘版本。画布文本节点交给节点租约。
- 原生文档经 [docs 路由](../crates/codaRuntime/src/routes/docs/mod.rs)或 [documents 工具](../crates/codaRuntime/src/builtinTools/documents.rs)进入[会话管理器](../crates/codaDocs/src/session/manager.rs)，写入前还要检查文件版本。
- 协作空间由 [workspaceCollab](../crates/codaRuntime/src/routes/workspaceCollab/docs.rs) 处理文档读写，按空间来源区分本地数据库或[自建服务](../apps/workspace/readme.md)。

桌面外壳按[产品配置](./productFamily.md)装载前端模块。独立窗口、分屏和安装模块涉及[模块布局](./moduleSplitDesign.md)与[加载器](../apps/desktop/web/src/lib/moduleBundleInstalled.ts)，再进入各产品自己的页面和服务。

| 场景 | 页面和服务 | 状态归属 |
| --- | --- | --- |
| Work 画布与协作 | [workbench](../packages/workbench/readme.md) · [codaWork](../crates/codaWork/readme.md) | 本地工程、协作空间及其在线副本各有读写路径。先区分文件操作与协作文档版本 |
| 原生 Office / PDF | [docEditors](../packages/docEditors/readme.md) · [codaDocs](../crates/codaDocs/readme.md) | 页面请求和模型工具可共享同一文档会话。排查写回时核对版本、预览引用和文件冲突 |
| Harness | [harness](../packages/harness/readme.md) · [codaHarness](../crates/codaHarness/readme.md) | 工程导航、外部内核会话与远端终端分别管理。内置和 ACP 未发送草稿只在本次运行内保留。根据会话类型选择 [ACP](./harnessAcpDesign.md)、[Codex](./harnessCodexDesign.md) 或 [SSH](./harnessRemoteDesign.md) |
| Science | [science](../packages/science/readme.md) · [codaScience](../crates/codaScience/readme.md) | 论文工程、文献索引、识别任务和圆桌记录由科研模块管理 |
| News | [news](../packages/news/readme.md) · [codaNews](../crates/codaNews/readme.md) | 客户端本地库与[云端采集](../apps/news/readme.md)通过同步衔接 |
| 远程桌面 | [会话管理](../crates/codaRuntime/src/remoteDesktop/readme.md) · [媒体进程](../crates/codaRemoteDesktop/readme.md) | 会话生命周期与屏幕采集、媒体传输分层排查，区别于桌面接力和远程终端 |
| 设备屏幕 | [宿主侧](../crates/codaRuntime/src/deviceScreen.rs) · [工作进程](../crates/codaDeviceScreen/readme.md) | 配合 UU 远程建立虚拟屏、铺满窗口与翻译手势 |

## 插件、契约与构建

- **扩展入口**按执行方式划分。原生工具由 Runtime 注册。自定义 v2 工具使用 [QuickJS 插件宿主](../crates/codaPluginHost/readme.md)和[宿主能力接口](../crates/codaHost/readme.md)。节点、文件扩展、团队、技能的目录与模板见[共享包](../packages/readme.md)。
- **跨语言变更**可能影响 Rust 产物。TS 契约经[导出脚本](../packages/contracts/scripts/exportContracts.ts)生成 [Rust 类型](../crates/codaContracts/src/generated.rs)。[Runtime 构建脚本](../crates/codaRuntime/build.rs)还会嵌入模型数据、Bot 配置和部分前端逻辑。改动前按[开发者白皮书](./developerWhitepaper.md)第 2.6、3、6 节核对影响。
- **查找代码与交付入口**可从[应用目录](../apps/readme.md)定位客户端、云服务、官网、反馈和遥测。[Rust 目录](../crates/readme.md)列出原生职责。[开发指南](./development.md)说明构建、安装和发布。依赖声明见 [Cargo 工作区](../Cargo.toml)和 [Bun 工作区](../package.json)。
