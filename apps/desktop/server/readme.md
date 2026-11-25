# Coda Bot Server (`@coda/server`)

`@coda/server` 是 Coda Bot 的本机 Express 后端服务，提供 `/api` 业务接口、`/mcp` 与 `/a2a` 路由、内置 Agent 与 Bot 宿主胶水、工作区与插件管理及设备互联能力。

## 目录结构

`src/` 下的一级目录与入口文件：

| 路径 | 职责 |
| --- | --- |
| `src/agent/` | 内置 Agent 运行时（`runtime/`）、工具（`tools/`）、技能（`skills/`）、团队（`teams/`）、A2A 路由（`a2a/`）及画布与提问桥接（`bridge/`） |
| `src/lib/` | 运行平台判定（`platform.ts`）、桌面请求头校验（`desktop.ts`）、多语言（`i18n.ts`）、入参校验中间件（`middleware.ts`）与响应格式化（`responseFormat.ts`） |
| `src/routes/` | 按文件相对路径映射的 `/api` 路由文件，覆盖 `agent`、`agents`、`ai`、`assets`、`bot`、`browser`、`desktop`、`ext`、`ffmpeg`、`mcp`、`mobileLink`、`modules`、`nodes`、`plugins`、`settings`、`singleAgent`、`skills`、`tools`、`workspaces` |
| `src/utils/` | 各业务域工具与宿主胶水（`ai`、`assets`、`bot`、`browser`、`conf`、`desktop`、`ffmpeg`、`mcp`、`media`、`mobileLink`、`modelCatalog`、`modules`、`music`、`plugins`、`singleAgent`、`skills`、`teams`、`workspace` 等） |
| `src/app.ts` | `createApp()` 装配入口，初始化数据目录、内置插件、中间件与路由并返回 Express 实例 |
| `src/index.ts` | 独立单进程监听入口，调用 `createApp()` 后启动 HTTP 监听及 Bot 调度、MCP 与设备互联附加服务 |
| `src/core.ts` | 调用 `@coda/server-kit/routes` 扫描 `src/routes/` 并生成 `src/router.ts` |
| `src/router.ts` | 自动生成的路由注册表 |
| `src/remoteConnection.ts` | 远程设备互联客户端网关与请求转发 |
| `src/utils.ts` | 汇总导出 `src/utils/` 与桥接模块，供路由与内部模块统一通过 `import u from "@/utils"` 访问 |

其他目录：`scripts/` 包含 `build.ts`（服务端构建）、`buildStandalone.ts`（连同插件、前端与 MCP 的独立完整构建）与 `copyDocumentPackages.ts`（复制文档解析运行时依赖）。

圖片縮放供附件、Coda 頭像與 QQ 群圖共用。`copyImageRuntime.ts` 將 `imageWorker.cjs` 放在打包的服務入口旁，並複製 Photon 原包與 WASM；不能只攜帶主 JS 或依賴啟動目錄尋找 worker。舊附件的原圖、雜湊、快取格式與座標說明不變。

## 舊 pi 會話副本轉為 C3 v2

從倉庫根執行 `bun apps/desktop/server/scripts/migratePiCopy.ts <隔離根的絕對路徑> <原檔名.jsonl>`。先建立隔離根內的 `piSource/` 與 `codaOutput/`，前者放入已停止寫入的 **pi v3 普通檔副本**，不使用符號／硬連結。只轉指定的一檔，輸出仍用相同檔名。不要對產品目錄執行，不會載入設定、掃描舊會話或改變目前使用的 pi。

轉換在既有 TS 工作區鎖內檢查完整 UTF-8 JSONL、所有分支／引用、審計與 Unicode 純量，從最終位元組逐列反投影比對後，才排他地原子新建目的檔。成功列出來源及輸出 SHA-256，來源保留供回退；失敗不覆寫任何一方。這把鎖只管同一服務程序，不能取代操作者停止外部寫入。此工具不處理 pi v1/v2、Coda v1 或不支援的角色，不修復損壞資料；歷史 provider、工具宣告與 metadata 不能用於授權或決定執行路由。

## pi 記憶體適配器（C3 v2 子集，非產品切換）

受信宿主可從 `src/agent/kernel/pi/memory.ts` 建立 `createPiMemoryAdapter(workspace, cwd, host)`。先核對 `version`，再呼叫 `createSession({workspace,storage:"memory"})`、`run`、`abort(sessionId,runId)` 或 `compact`。每輪僅使用本輪模型、提示詞與工具；依照 C3 的文字／圖片順序送入真正的 pi agent loop，每次工具派發由宿主的 `review(call,signal)` 決定，無審查通道就拒絕。消費者離開不會中止；顯式取消會等待在途工具結束。工具一律串行，包括原產品 Work、Coda、委派及臨時會話。模型由既有桌面路由解析，無自動切換供應商。

此適配器**沒有註冊為完整 kernel**，沒有 UI、HTTP 或設定開關；產品繼續使用原先 pi runtime 與 live 檔。檔案 create 和 resume 明確回 `persistent_session_unavailable`；離線轉檔不能代替 live 恢復。持久化須待受信單一寫入方交付 Coda v2 檔及有效 leaf，再驗證重新開啟、分支、壓縮及續寫。

## 模块边界

- AI 傳輸共用 `@coda/contracts/ai` 自有型別與 `@coda/server-kit/ai` 的 `createAiStreams(drivers)`；serverKit 不依賴 pi。桌面 `src/agent/kernel/pi/http.ts` 與 lite 自有 `cloud/piAi.ts` 各提供薄 pi driver，保留 Anthropic、OpenAI 兩協定、附件、payload、fallback 與取消。lite 不匯入桌面源码。產品仍使用 pi，沒有新增內核切換、會話雙寫或新服務。

- `src/utils/skills/catalog.ts` 統一解析技能的 YAML 前言、探索已安裝技能，供管理介面、MCP 資源與插件匯出使用。根目錄接受獨立 Markdown，子目錄只認 `SKILL.md`；遵守 `.gitignore`、`.ignore`、`.fdignore`，保留循環以外的符號連結探索。列入目錄不等於允許讀寫：技能編輯與 MCP 讀取仍受原有路徑檢查。執行中 Agent 的資源載入器仍由 pi 管理。
- 外部 MCP 工具及應用管理工具以 `@coda/agent-kernel` 的 `KernelTool` 定義。`src/agent/kernel/hostTools.ts` 将 C3 工具接入宿主，`kernel/pi/fileTools.ts` 在会话注册时适配工具定义；宿主保留展示名與順序執行策略。MCP 呼叫舊插件時只給原有的受限 RPC 上下文。這不是完整的 C3 會話內核，沒有切換會話檔或設定。

- **调用方**：可由 `src/index.ts` 作为独立服务启动，也可通过 `package.json` 的 `exports`（`./app`、`./remoteConnection`、`./platform`、`./mcp`、`./modules`、`./mobileLink`、`./browser`、`./bot`）被 [apps/desktop/shell](../shell/readme.md) 与 [apps/desktop/mobile](../mobile/readme.md) 在进程内复用。
- **依赖的内部包**：`@coda/bot`、`@coda/contracts`、`@coda/ffmpeg`、`@coda/file`、`@coda/i18n`、`@coda/identity`、`@coda/mcp`、`@coda/media`、`@coda/music`、`@coda/music-server`、`@coda/providers`、`@coda/server-kit`、`@coda/teams-scaffold`、`@coda/tool-asset-operator`、`@coda/tool-browser`、`@coda/tool-canvas`、`@coda/tools-scaffold`。
- **明确不做**：不直接导入 `apps/sso/server`、`apps/gateway` 或 `apps/lite/server` 的源码，跨核心只经 HTTP 交互；`createApp()` 只装配应用，不启动端口监听、cluster 或后台 worker；不持有上游站点 Key 或直连上游站点，在线模型调用统一经 SSO `/v1` 网关（离线模式自定义供应商由 `src/utils/desktop/providers.ts` 密封管理）。

## 开发与构建命令

在 `apps/desktop/server` 下执行（或使用 `bun run --cwd apps/desktop/server <script>`）：

- `bun run routes`：扫描 `src/routes/` 重新生成 `src/router.ts`
- `bun run dev`：以 watch 模式运行 `src/index.ts`
- `bun run build`：执行 `scripts/build.ts` 构建服务端到 `build/server`
- `bun run start`：运行已构建的 `build/server/index.js`
- `bun run typecheck`：运行 `tsc` 类型检查

仓库根目录对应脚本：`bun run dev:server`、`bun run build:server`、`bun run start:server`、`bun run dev`、`bun run build`、`bun run typecheck`。

## 关键约定

- **一个接口一个文件**：`src/routes/**/*.ts` 每个文件只注册一个 HTTP 方法与 `"/"`，增删或移动路由文件后必须执行 `bun run routes`，禁止手改 `src/router.ts`（见 [AGENTS.md §Server（`apps/desktop/server`）](../../../AGENTS.md)）。
- **工具与分层**：业务逻辑放入 `src/utils/<模块>/` 并经 `src/utils.ts` 导出，调用方统一 `import u from "@/utils"`，不搭建 controller/service 分层（见 [AGENTS.md §Server（`apps/desktop/server`）](../../../AGENTS.md)）。
- **入参校验与响应格式**：外部输入使用 `validateFields` + Zod 校验，响应统一经 `success` / `error` 包装为 `{ code, data, message }`（见 [AGENTS.md §Server（`apps/desktop/server`）](../../../AGENTS.md)）。
- **配置与数据目录**：`conf` 只在 `src/utils/conf/index.ts` 初始化并经 `u.conf` 访问，必须在动态加载路由前确定 `CODA_DATA_DIR`，不依赖 `process.cwd()`（见 [AGENTS.md §Server（`apps/desktop/server`）](../../../AGENTS.md)）。
- **文件读写**：磁盘读写统一使用 `@coda/file`（及 `@coda/file/bun`），不直接调用 `node:fs`、`Bun.file` 或 `Bun.write`（见 [AGENTS.md §模块边界](../../../AGENTS.md)）。`/api/workspaces/files/open` 只向系统打开白名单中的普通文档/媒体文件，POSIX 上还拒绝带可执行位的文件；快捷方式、目录包、无后缀及未知类型只能在文件夹中显示。QQ 临时缓存清理前及遍历时检查目录的 `lstat` 与真实路径，跳过符号链接目录，只用 `unlink` 删除单项、`rmdir` 移除空目录。
- **Bot 审查与工作区边界**：`src/utils/bot` 作为 `@coda/bot` 的宿主胶水，工具调用须经 `reviewToolCall()` 与 `toolsForSender()` 审查，宿主不得放宽权限；工作区占用由 `src/utils/workspace/lease.ts` 维护（见 [AGENTS.md §Bot 本体](../../../AGENTS.md)、[AGENTS.md §工程清单与工程位置](../../../AGENTS.md)）。

## 相关文档

- [开发与构建指南](../../../docs/development.md)
- [模块边界说明](../../../docs/moduleBoundaries.md)
- [Bot 模式设计](../../../docs/botMode.md)
- [跨端接力与工程清单](../../../docs/crossDeviceHandoff.md)
- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [媒体兼容层](../../../docs/mediaCompatibilityLayer.md)
