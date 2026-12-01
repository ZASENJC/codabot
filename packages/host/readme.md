# `@coda/host`（C1，線路版本 1）

這是插件後端唯一有副作用的入口。`src/index.d.ts` 只有宣告：一般 Bun/Node 解析不到可執行入口是刻意的。產品由 `crates/codaPluginHost` 以 rquickjs 提供 `call`、`events`（見下方「運行位置」）。下例只展示型別：

```ts
import { call } from "@coda/host";

const items = await call("fs.list", { path: { root: "workspace", relative: "" } }, signal);
```

`@coda/contracts/hostApi` 的 `hostOperations` 是名稱、輸入及成功結果的唯一登記。`HostCall`（`version:1, id, method, input`）與 `HostReply`（相同 id、`state: "ok" | "error"`）以 id 關聯；接收端對照原方法校驗 output。錯誤保留 `status/code/message`。`HostCancel` 由 `AbortSignal` 產生，只取消該插件該 id 的請求並釋放資源，不是能取消別人工作的插件工具。`events(signal)` 僅送該實例的事件；卸載或 signal 中止即關閉訂閱。FS、HTTP 本文和 WS 二進位幀以標準 base64 表示，WS 文字幀保留 UTF-8 文字；fetch 大回應用 `fetch.stream/read/close` 按需讀取。

### 運行位置

- **產品**：桌面由 `crates/codaPluginHost` 在 QuickJS 中提供 `@coda/host` 虛擬模組（`src/module.rs`），插件只能靜態匯入它。每次呼叫由 `crates/codaHost` 的 `coda_host::Invocation` 以「清單宣告 ∩ 受信宿主本次授權」取交集後執行；`granted` 由受信宿主按插件實例、主人、裝置及本次呼叫選出，不是插件傳入的 JSON。
- **構建**：`@coda/host/source` 的 `scanBackend` 供 `@coda/tools-scaffold/backend` 打包時做靜態匯入檢查，不能代替執行隔離。
- **已刪除**：N5-B 前 Bun sidecar 用的通道與橋接（`@coda/host/bun` 的 `connectHost`、`./control`、`./serviceBridge`、`./browser`、`./ffmpegBridge`、`./asrBridge`、`./services`，以及 `crates/codaHost` 的 `PendingSocket` 與 `control.rs`），以及開發用沙箱 `@coda/host/sandbox`。服務動作白名單只保留 Rust 一份（`crates/codaHost/src/service.rs` 的 `isAllowedServiceAction`）。

### D1a 階段的資料通道範圍（歷史記錄，現行規則見下方「宿主必須強制的邊界」）

| 本階段能力 | 範圍 |
|---|---|
| `fetch` | 僅對雙方精確列名的公網 HTTPS origin 發無憑證、無本文的 GET/HEAD。DNS 驗證所有結果並固定連線位址，按域名驗 TLS，再核對實際對端；無代理、無重新導向、無解壓。只允許傳 `Accept`／`Accept-Language`，回應 header 只交出 `Content-Type`。全程序 8 筆、每筆含 DNS 共 20 秒、本文上限 2 MiB。 |
| `log` | 僅記錄列舉的層級，不保留可能含機密的自由文字與額外欄位。 |
| `events.publish`／`events` | 只送到該次連線；每個訂閱最多緩衝 8 筆、每個適配器最多 8 個訂閱。 |

TUN Fake-IP（`198.18.0.0/15`）只是代理映射，不是上游公網位址。v2 仍拒絕該段字面位址。域名若同時解析到 Fake-IP 與公網，只將真實公網候選交給連線；全部都是 Fake-IP，或任一結果是私網／其他保留位址，則整筆拒絕。不為了相容 TUN 而讓代理代為決定插件可接觸的目的地；v1 行為不變。

其他方法、憑證、`requestOrigin` 一律不放行，這版沒有主人授權卡、v2 loader 或 dev supervisor，也未遷移 `webFetch` 或更動 Coda/MCP。不能把這條通道本身當作 JS 沙箱。以下是完整契約的要求，不代表 D1a 已實作其他能力。

### 宿主必須強制的邊界（不是設定建議）

- 請求身分、工作區、Coda、帳號、裝置、工具呼叫、當次授權取自可信綁定，不能信任插件所傳資料或僅憑持有字串 handle。每個請求重新核對「清單要求 ∩ 已授權 ∩ 本次呼叫上下文 ∩ 裝置限制」。缺欄位及 `false` 一律不授權。取消、關閉及回覆也核對資源所屬插件、帳號及會話。
- `fs.*`：選擇具名根與相對路徑，read/stat/list/glob 要 read；write/mkdir 要 write；remove 要 remove；copy/move 兩端分別授權，move 來源還要 remove，覆寫目標依既有審查。宿主封住符號連結、重解析點與競態，不讓 glob 跨根；完整快照原子替換、exclusive 僅可新建。bot 根不是整個 `~/.coda`；原有保護區與工作區鎖、lease 照舊。`lease.*` 只對綁定的真實 client/project 生效，不接受插件 force 接管（主人確認由受信入口處理）。
- `fetch`、`fetch.*`、`socket.*`：精確的規範化公網 HTTPS origin（WSS 對應相同 HTTPS origin），不接受萬用字元、憑證 URL 或重新導向。每次連線核驗所有 DNS 結果並綁定實際遠端公網位址，拒絕 loopback、私網、保留或內網代理繞行；檢查 port、回應大小、時間及並行上限。清單 `requestOrigin:true` 只允許提出請求：Rust 以獨立可信的授權卡向主人申請**當次呼叫、確切 origin**，不能預設永久、跨呼叫或沒有通道也通過。它不附帶任何帳號憑證能力。WS 還要 `network.websocket`。**內置插件隨呼叫只讀例外**（四條須同時滿足，缺一不綁定）：① 只限與發行隨包位元組完全一致的內置插件（改寫過的內置與所有第三方插件一律不適用）；② 只限這一次已通過宿主 `reviewToolCall` 審查的工具呼叫，來源取該次工具已聲明且傳入的公網 HTTPS `url` 參數（無帳密、埠非 0、過 `coda-core::origin` 校驗），且 `declared` 與 `granted` 均開啟 `requestOrigin`，單次僅綁定一個來源、不持久、不跨呼叫；③ 在 `Invocation` 上與授權卡 `extra` 隔離為獨立只讀來源，僅放行無憑證、無正文的 `GET`/`HEAD`（含 `fetch.stream`），丟棄/拒絕 `Authorization`、`Cookie` 等敏感頭，絕不放行 `POST`、憑證或 `socket.open`；④ 仍不跟隨重新導向，同源重導向可由插件自發，跨源重導向被拒。
- `credential` 只選擇 Rust 所持憑證：gateway 僅發給設定的網關與允許的 `/v1`、`/v1beta` 路由；pluginAccount 僅發給該插件的已綁 origin 與帳號。Rust 丟棄插件自填的 Authorization、Cookie、代理憑證、Host、內部身分等 header，禁止透出響應中的驗證 header、Cookie、令牌及密鑰。`secretStore.bind/remove` 只管插件自己的外部帳號憑證，不能讀取或替換 Coda 登入。OAuth 回調、refresh 及注入留在可信端。模型不能透過插件任意改接上游。
- `kv.*` 與 `sqlite.transaction` 只存取插件私有空間。參數化 SQL 在同一事務中執行，宿主拒絕其他 DB、ATTACH、擴充套件、檔案與網路函數等逃逸途徑；每一條 statement 對應一列結果陣列，失敗整批回滾。`kv.get` 用 `state` 區分不存在與存放 JSON null。
- `ffmpeg/asr/process/browser` 各需獨立授權。FFmpeg 輸入輸出取具名路徑，分別檢查讀寫與現行參數、協定白名單；ASR 僅讀授權檔。子程式使用宿主已知的程式代號和該程式的參數策略，不提供 shell、執行檔路徑、環境或使用者憑證。browser 只提供列出的操作及會話，不外露 CDP socket、任意協定方法或求值；主頁、子資源及新分頁同樣受目的地策略限制。
- `routes.*`：只能在自己註冊的命名空間接收已通過宿主檢查的請求，不能攔截或遮蔽 `/api`、`/v1`、`/oidc`、`/mcp`。`app` 為宿主私有前綴，`loopback` 為受保護本機視圖，`oauthCallback` 是一次性限時回環回調，`mcp` 是宿主已有的受驗證 MCP 橋，不另開未授權入口。註冊表限 method/path，處理器對 `routeRequest` 以 `routes.reply/chunk` 回應；取消或卸載即釋放 listener。收發 header 皆過濾。不得把 relay/配對裝置視為 loopback。
- `service` 只轉給已列名的業務模組，不是可呼叫任意工具、路由或內部函式的後門。受信端核對所選 service 的 action、輸入 schema、呼叫方與 `toolsForSender()`、`reviewToolCall()`；未登記的服務動作一律拒絕。`log` 強制脫敏，`events.publish` 限插件自己的 topic；`random` 是有限長度的作業系統安全亂數。

WebSocket 的 `frame.kind` 區分文字與二進位（只有二進位才用 base64）。要在連線後驗證時用 `socket.authenticate`：Rust 核對清單的 websocket 與 pluginAccount 能力、實際 socket 所有者、實際連線的 exact origin、該帳號綁定的 origin 及預先註冊的憑證策略；只有該策略可以組成固定的 identify/resume 文字幀，例如 QQ 的 op 2/6。`parameters` 僅接受該策略登記的非機密欄位（如 intents、session id、序號），禁止傳模板、header、token、注入路徑或另一目的地，不能把含令牌的幀回送給插件或日誌。通用 `socket.send` 不做憑證替換。

完整插件盤點、C2 打包限制及產生流程見 [P0 契約說明](../../docs/clientContracts.md)。上述均為實作準則，並非已經實作沙箱。
