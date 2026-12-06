# coda-core

桌面與行動端共用的底層 Rust 核心權威庫，按 Cargo feature 組織 15 個公開模組：`path`（跨平台路徑規範化、Windows UNC / WSL 9P 綴飾剝離與軟連結安全回退解析）、`storage`（資料目錄 `DataRoots::resolve`、`ScopedFiles`、`WriteQueue`）、`lease`（跨進程工程占用 `Leases`）、`credentials`（OS 鑰匙串分片 `Vault`）、`origin`（來源與回環邊界校驗）、`desktopAccount`（桌面帳號 OIDC 憑證與 `RelayAgent` 出站接力，含 `notifyResumeOrNetworkChange` 睡眠喚醒／網路變化即時觸發 `loopWake`、3 秒快速探活與零退避重連，Windows 掛接原生電源與網卡變更通知，macOS／Linux 輔以掛鐘跳變與網卡快照對比，不繞過 401/403 認證阻斷）、`offlineProviders` / `modelProxy`（離線自訂供應商鑰匙串與代理轉發）、`lanTls`（區域網路自簽 HTTPS 與釘扎 TLS）、`model`（模型路由與上下文）、`oidc`（行動端 OIDC PKCE）、`gateway`（長駐回環入口 `Gateway`）、`supervisor`（`GatewayHost` 與跨平台進程群 `processGroup`）、`systemOcr`（系統 OCR 原語）與 `update` / `download` / `updateLayout`（Ed25519 更新驗簽與布局校驗）。

`update` 沿用桌面與模組的單一 Ed25519 信任根驗簽協定，透過 `AppTarget` 依產品（`bot`、`work`、`harness`、`science`）綁定 `identifier`、頂層程式目錄（`topDir`、`inspectArchiveForApp`、`inspectArchiveAnyApp`）與更新前綴（`bot` 沿用 `local.coda.desktop` 與 `{channel}-{platform}-{arch}-tauri-`，獨立 App 使用 `local.coda.<product>` 與 `{channel}-{product}-{platform}-{arch}-tauri-`；提供 `verifyReleaseForApp` 與 `Feed::checkForApp`），並以 `ModuleSpec`／`verifyModule` 提供通用前端模組簽名包驗簽（`kind` 僅限 `"workbench" | "harness" | "science"`，具體模組的 `expectedHostVersion` 由各業務 crate 的 `ModuleSpec` 單一宣告）。`systemOcr` 提供跨產品共用的系統級 OCR 語言規範化、輔助程序路徑解析與受監管探測原語（`SystemOcrStatus`、`normalizeOcrLanguage`、`resolveSystemOcrBinary`、`probeSystemOcr`）。可選的 Cargo feature `gateway` 提供本機 HTTP 入口；沒有啟用它時，更新器不需要 axum 或 Tokio。

## 桌面外殼接線

自 N5-B 起桌面只運行單個 Rust 宿主，不再啟動 Bun sidecar。

1. 外殼 `apps/desktop/shell/src/native.rs` 經 `supervisor::runtime::GatewayHost::ensureStartedWith(handle, |g| g.withNativeRoutes(..).withStaticPage(..))` 以 `Gateway::bindDetached()` 長駐一個入口，作為 WebView 唯一公開入口，頁面一直導向這個 `http://127.0.0.1:<公開埠>`。原生路由（`coda_runtime` 的 `ControlRoutes`）與靜態頁（包內 `web/`）只在開始服務前注入一次；入口已在服務時呼叫會報錯，不沿用舊路由。
2. 每個請求依宿主注入的 `ExecutionDevice`（`withNativeRoutes` 的設備選擇函式，由連接管理器提供）決定在本機執行或轉給所連電腦；公開請求頭不能改變執行設備或聲明接力身分。
3. 安裝版沒有上游：原生路由與靜態頁之外的請求回 503。開發建置（`debug_assertions`）在設定 `CODA_DEV_VITE_PORT` 時以 `attachUpstream(vitePort)` 把原生路由以外的請求轉給 Vite。宿主退出或更新交接由外殼 `apps/desktop/shell/src/child.rs` 依序排空並 `Leases::releaseAll()`。

入口只有一個固定的數字回環目標，不使用系統代理、不跟隨重新導向、不合成身分憑證。它核對 socket、Host 及非空 Origin；外來 Referer 保留為不可能同源的 `about:invalid`，不會因標頭被刪除而放行。此入口不接受 CONNECT 或 Upgrade，桌面的對外接力 WebSocket 由 Rust `RelayAgent` 持有，收到的請求交本機原生路由處理。

sidecar 時期的代理與控制通道介面已從本 crate 移除（`Gateway::bind`／`bindWithAuth`、`x-coda-internal-auth`、`bin/gateway.rs`、`GenerationResources`、`SidecarLeases`、`supervisor/policy.rs`、`storageProxy`、`offlineProviders/proxy.rs`、`lanTls/proxy.rs`）；`Gateway` 僅保留 `bindDetached()` 與開發態 Vite `attachUpstream(vitePort)`，`supervisor` 僅保留 `GatewayHost` 與 `processGroup`。

桌面開發統一走倉庫根的 `bun run dev`。

## B2：資料目錄、限定檔案與工作區租約

啟用 `coda-core` 的 `storage` feature。以下是同步 Rust API，非同步宿主應在 blocking worker 呼叫。**產品接線**：Tauri 桌面外殼以 `DataRoots::resolve` 統一解析資料目錄，`Leases` 在行程內擔任工作區占用單一權威，檔案寫入佇列由 Rust `storage::WriteQueue` 單一持有（`ScopedFiles` 與 v2 插件 `fs.*` 寫入共用），同一工程不會出現兩套寫入佇列。sidecar 時期經 `/_control/fs/queue/*` 讓 Bun 的 `@coda/file` 共用佇列的做法，桌面已不再使用。

- `path`：提供 `normalizeDirectoryInput`（去空白/引號/檔案 URI 與統一路徑分隔符，以 UTF-8 安全切片比對 ASCII 協定前綴）、`isWindowsPosixPath`、`parseWslUncPath`（解析 `\\wsl.localhost\<Distro>\...` / `\\wsl$\<Distro>\...`）、`isSymlinkMeta`（含 Windows 重解析點）、`canonicalizePath`（`std::fs::canonicalize` 在 UNC / WSL 9P 回報不支援 `GetFinalPathNameByHandleW` 時改採 `resolveUncFallback` 逐段校驗目錄並解析最多 32 跳符號連結，拒絕符號連結或非目錄共享根、無法讀取的重解析點、帶根跨系統連結與越過共享根的 `..`，最後經 `simplifyPath` 安全剝離 verbatim 前綴），以及 `stripLogicalPrefix` / `isSameOrWithinPath`（授權比對與寫鎖鍵分離：預設精確比對目錄段，僅當作業系統真實目錄身分確認大小寫別名指向同一非符號連結目錄時放行大小寫差異，嚴格隔離區分大小寫的 WSL、APFS 與 NTFS 目錄）。
- `storage::DataRoots::resolve(TrustedLayout { install, home, dataOverride, botOverride, xdgDataHome, tauriDev })?` 回傳 `data` 與 `bots`。傳外殼的絕對安裝根、使用者 home，以及可信環境的 `CODA_DATA_DIR`、`CODA_BOT_HOME`、`XDG_DATA_HOME`；不從 cwd 或頁面推導，不建目錄。正式用安裝根下的 `data`（macOS 同目錄共存獨立 App 依產品使用 `data-work`、`data-harness`、`data-science`，與 Coda Bot 的 `data` 隔離）；唯讀安裝在 Linux 走 XDG `<XDG_DATA_HOME 或 ~/.local/share>/coda-<product>/data`、在 macOS 回退 `~/Library/Application Support/coda-<product>/data`，Windows Bot 用 `data/coda`，其他正式桌面用 `~/.coda`。Tauri 開發版為 `install/.tauriDev/{data,bots}`，個別覆蓋優先。
- `lease::Leases::open(&workspace, trustedClient)?`／`openWithLabel(&workspace, trustedClient, label)?` 綁定已授權的**整個工程**與可信客戶端識別（及選填顯示標籤，上限 128 位元組且不含控制字元）。當 `workspace` 下已存在一般檔案 `.coda.json`（不跟隨符號連結）時，透過 `.coda/lease.lock` 排他鎖（支援檔案鎖時使用 `flock` / `LockFileEx`；Windows WSL 9P 回報不支援 `LockFileEx` 時改持進程內 `WriteQueue` 加依 `(distro, linuxPath)` 派生的本機命名核心互斥體 `Global\CodaWslLock_*`——涵蓋 `\\wsl$\` 與 `\\wsl.localhost\` 及發行版名稱大小寫別名，Linux 內經不同 bind mount 指向同一目錄的情形尚未單獨合併；不支援檔案鎖的非 WSL 遠端共享或取不到鎖時直接拒絕授予）與 `.coda/lease.json` 原子同步跨進程／跨 App 租約（以 `(instance, client)` 區分持有者，他端空標籤時回退顯示記錄的 `appName`，在系統無法取得唯一 `(dev, ino)` 的網路/9P 共享下以正規化 `WorkspaceId::Logical(PathKey)` 區分工程，並支援依本機 PID 存活加速接手崩潰殘留）；不含 `.coda.json` 的普通目錄僅走進程內記憶體表，**絕不寫入 `.coda/`**。該工程內的根都從它 `scope(relativeDirectory)?` 取得，`""` 表示工程本身；不要將 `assets/` 等子目錄當獨立工程。非工程的 Bot／插件私有儲存由宿主選其受信根。D 必須先比對 C1 宣告與授權、操作種類及具名根。不把建構權交給不受信程式。
- `leases.claim()?`、`takeOver()?`、`renew()?` 與原子回傳持有者標籤的 `claimDetailed(confirmed)`、`renewDetailed()` 維護 90 秒租約，`release()` 與 `releaseAll()` 只釋放本進程／本客戶端持有的租約（不擦除同機其他 App 的活躍租約），`Leases::assertWrite(&workspace, clientId)` 提供公開只讀寫入核對（無 `clientId` 且無他端活躍租約時放行；他端持有活躍租約或本端已被撤銷時回 409 `leaseLost`）。只有可信宿主經主人明確同意才可 `takeOver()?`／`claimDetailed(true)`（並將原 `(instance, client)` 寫入 `revoked` 保留 2 小時），**不映射到 C1**。接管不等待檔案操作；在鎖內校驗過的在途寫入可以完成，但新主人保存後，排隊舊快照不會覆蓋它。被接管者直到重新 claim 都不可寫。
- `files.read(relative, maxBytes)? -> Vec<u8>`；`files.write(relative, bytes, mode, expected)? -> ()`。`expected: Option<&[u8;32]>` 是舊位元組的 SHA-256；不比對則傳 `None`。E 以 `WriteMode::Exclusive` 新建會話、`Append` 一次提交一筆含 LF 的完整記錄、`Atomic` 覆蓋完整快照；讀改寫時帶舊雜湊。B 不解析 JSONL，部分尾行的復原屬 E。用 `StorageError::code()` 與 `status()` 對接。

只接受相對檔案，拒絕 `..`、特殊裝置名、反斜線、符號連結與 Windows reparse 點；不以未受限的 pathname 重新開檔，不建父目錄。`ScopedFiles` 在 Windows 上（含 WSL 9P 與 UNC）一律透過已驗證目錄控制代碼的 NT 核心相對呼叫（`NtCreateFile`、`NtSetInformationFile`、`NtQueryDirectoryFile`）執行列舉、建目錄、刪除與重新命名，不回退至字串路徑，讀取／追加仍拒絕多硬連結檔案（`nlink > 1`）。Unix 新檔權限上限 `0600`；Windows 繼承目錄 ACL。以實際父目錄身分公平排隊、等待最多 30 秒（`EBUSY`），涵蓋重疊的授權根、大小寫、WSL 共享別名與檔名別名；比 TS 每檔排隊保守，同一目錄的不同檔案及讀者也串行，不同父目錄可並行。

`Atomic` 與 `Exclusive` 在同目錄完成暫存才重新命名發布；排他模式不覆蓋既有檔，也沒有發布後再解開硬連結的窗口。不保證斷電持久化，也不協調繞過原語的外部進程。強制終止可能留下未發布的 `.codaTxn…`。`Append` 不重寫舊檔：正常回傳時整筆已寫入；寫入錯誤嘗試截回原長度並保留原錯誤，崩潰或截斷失敗仍可能有部分尾行。它不是多檔交易。

## B3：插件帳號 Vault

啟用 `credentials` feature。在可信 Rust 以 `credentials::Vault::plugin(profile, principal, instance, account)?` 重建相同命名空間。四個 `&str` 分別是宿主資料設定檔、經核驗的主人身分（含 issuer／租戶）、已核准的插件實例與它的帳號。不能僅憑線上輸入的帳號字串選擇別人的範圍。D 先核對 C1 清單∩授權：`secretStore`、精確 origin 與 `pluginAccount` 憑證許可；不得以本 API 發送 SSO 憑證。

- `vault.bind(grantedOrigin, secret)?.toWire()` 建立系統鑰匙串項目，只把 43 字元的隨機 handle 回給插件。`CredentialHandle::fromWire(wire)?` 解析 handle；`vault.authorize(&handle, grantedOrigin)?` 可核對，不回傳明文；`vault.remove(&handle)?` 撤銷。這三個鑰匙串操作是 blocking，非同步宿主用 blocking worker。不同 profile、主人、實例、帳號，或同網域不同埠，都不通用。非空秘密上限 2500 UTF-8 位元組；平台拒絕時不寫明文檔或改用記憶體憑證。 `bind`／`authorize` 也支援非 Bearer 的秘密；`fetch` 只接受不含空白的可見 ASCII，其他格式回 400 `INVALID_INPUT`。
- `vault.fetch(&handle, grantedOrigin, approvedUrl, ReadMethod::Get /* 或 Head */).await?` 只在 Rust 內加 Bearer。`approvedUrl` 必須經受信宿主核准，本 API **不是授權決策者**，不能批准回顯、任意轉送或由不受信者控制的端點。目的服務必然會收到憑證，故須信任它對該用途的處理。禁止重導向、代理、私網及僅 Fake-IP 的解析結果；混合公網與 Fake-IP 只固定真公網，若混入其他保留地址則整筆拒絕。沒有自訂標頭、body、明文讀取或任意傳輸 callback。
- `FetchResult { status: u16, body: Vec<u8> }` 不含上游標頭；非 2xx 和 HEAD 不返回內容，2xx 限 2 MiB，正文若含原始秘密則拒絕。不能據此推論不受信的上游無法自行另傳或重新編碼它收到的資料。授權時不快取令牌，每次實際送出前重新取用；移除不會收回已傳出的請求。對外只交 `VaultError::{status(),code()}`，不記錄 C1 入參、憑證、Authorization 或原始上游錯誤。

macOS 用 Keychain、Windows 用 Credential Manager、Linux 用 Secret Service；不支援的平台／無法使用的儲存回報錯誤。桌面產品已由 `coda-runtime`（`PluginServices`）接入本 Vault 管理插件外部帳號憑證。

## B4：受信模型串流

`coda-core` 的 `model` feature 提供 OpenAI 相容的 `POST …/v1/chat/completions` 受信串流原語，桌面由 `coda-runtime::model::ModelAuthority` 與 `coda-kernel` 接入。C3 的 `KernelModel`、`KernelContent`、`ToolDescriptor`、`RunOptionsThinkingLevel` 皆取自 `coda-contracts`。

- **帳號：**可信的登入適配器從已核驗的當次身分建立 `model::ModelRoute::online(OnlineIdentity { profile, issuer, tenant, subject, session }, configuredGatewayOrigin)?`，只綁定該會話的 `aud=codaGateway`、含 `coda.gateway` 的 access token。issuer 為精確 HTTPS `…/oidc`；網關為單一設定的公網 HTTPS 根，兩者都不是頁面、插件、模型或模型清單提供的值。由正式網關核驗令牌、即時權益及計費；本 feature 不實作登入、刷新或代驗 JWT。
- **離線：**可信的本機宿主從主人設定取明確 provider 的 `profile, principal, providerId, base`，呼叫 `ModelRoute::custom(DeviceAccess::LocalOwner, profile, principal, providerId, base)?`。`DeviceAccess::Remote` 一律拒絕。Base 不含帳密、query 或 fragment，保留 OpenAI 相容的基底路徑。公網限 HTTPS 並固定核准 IP；明確的本機供應商另支援 HTTP(S) 的 `127.0.0.1`、`[::1]`、`localhost`（固定回環，不查 DNS）。不支援 LAN、系統代理、轉址、重試、清文公網或其他協定。修改 base 要重新綁 key。
- **保管：**上述兩類 route 各有自己的 OS 鑰匙串命名空間，與插件 `Vault` 不通用。受信 Rust 適配器在 blocking worker 呼叫 `route.bindCredential(secret)?`，只保存 opaque handle；`route.removeCredential(&handle)?` 撤銷。綁定及發送皆不回傳秘密，無明文 fallback。使用者設定為無 key 的本機供應商可用 `None`；不得以 keyring 錯誤當作無 key。宿主在當代身份與授權有效時建立 `route.context(handle.as_ref(), &grantedModelIds)?`，只將 `TrustedModelContext` 交給 E，不把 route 建構權映射成 IPC。撤銷、換帳號或換設備時，撤回 context、取消該代在途請求並移除舊 handle。

```rust
ModelGateway::preflight(&context, &model, &request)?; // 第一次 CAS 前先預檢。
let cancel = Cancellation::new(); // 每個 (sessionId, runId) 各一個；保留 clone 給 abort。
let mut response = ModelGateway::send(&context, &model, request, cancel.clone()).await?;
while let Some(chunk) = response.next().await? {
    // E 按 choice/index 合併 text、reasoning、tool 片段與 usage；這裡不派工。
}
```

`ModelGateway::preflight(&context, &model, &request) -> Result<(), ModelError>` 與 `send` 共用同一段 route、模型授權、payload 與 16 MiB 驗證，完全在本機執行，不開網路連線、不讀取憑證或鑰匙串。E 必須在第一次 CAS／memory leaf 前呼叫，讓 SVG 等不支援的 C3 輸入先回 `Invalid`；通過後仍以上述同一個 `request` 呼叫 `send`，後者會重做相同預檢，行為不變。

`ModelRequest { messages, tools, maxOutputTokens, thinkingLevel }` 不接受 URL、標頭或任意 JSON 根。`Message::{System(String),User(Vec<KernelContent>),Assistant{text,calls},Tool{callId,text}}` 可送系統提示、文字／內嵌 PNG/JPEG/GIF/WebP、工具呼叫歷史與**已核准**的結果。`model.custom_provider_id` 與 context 必須精確相等，`model_id` 必須在核准清單；無同名回退。`send` 不自動重送。`cancel.cancel()` 同時中斷等待回應與無人在讀的串流；丟棄 response 也會關閉讀取，不代表遠端已取消產生或退費。

`response.status` 只含數字；`next()` 回 `Result<Option<ModelChunk>, ModelError>`。只交文字、思考、工具索引/ID/函式名/參數片段、結束原因與整數用量（`input/output` 是原始 prompt/completion；`cacheRead()/cacheWrite()` 為 cache 子項）。須同時有結束原因與 `[DONE]` 才正常結束，提早 EOF、含 `error` 的資料幀或無效格式不是成功。工具片段僅為不可信資料：E 聚合、驗 C3、核對已宣告的工具與權限，再由 D/E 做既有審查，**不要依 `finish` 或單一 delta 直接執行**。錯誤只用 `ModelError::status()/code()`，不含原始上游標頭、正文或令牌。相同文字／思考／個別工具欄位的原樣秘密回顯會拒絕，即使分成多幀；不能把上游服務對已收取秘密的任何重編碼或故意拆入不同欄位視為安全。

共用 8 個出站槽位。序列化請求與整段 SSE 各最多 16 MiB；單行和單事件合併的 `data` 各限 1 MiB，註解與其他欄位計入整段總量。回應頭及空閒讀取各 120 秒，串流 600 秒。不做 Responses、Anthropic、Gemini、媒體代理、SSO 遷移或收費驗證。

## B3 後半：公開原生 OIDC 客戶端

啟用 `coda-core` 的 `oidc` feature（自動帶入 `credentials`），供行動端 `coda-mobile` 原生 OIDC 登入與接力憑證注入使用（桌面登入與 SSO 權杖輪換由 `desktopAccount::DesktopAccountAuthority` 承擔）。完整客戶端 Rust 規範見 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

- **建立客戶端：**正式環境由受信宿主呼叫 `oidc::OidcClient::new(OidcConfig { profile, issuer, clientId })?`，僅接受精確公網 HTTPS 的 `…/oidc`（禁止 HTTP、回環、私網、重導向與系統代理），端點固定由 `issuer` 推導為 `/authorize`、`/token`、`/jwks`、`/revoke`。僅非 release 建置額外提供 `OidcClient::localDev(config)?`，只允許 `http://127.0.0.1:{>=1024}/oidc` 供本機驗證。
- **授權碼 + PKCE `S256` 與單次回呼：**`client.beginLogin(AuthRequest { audience, scopes, tenantHint, prompt, timeout }) .await?` 會在本機 `127.0.0.1:0`（埠 `>= 1024`）綁定一次性 HTTP/1.1 回呼監聽，產生 256-bit 隨機 `state`、PKCE `S256` 驗證碼；含 `openid` 時強制產生 `nonce`。`pending.authorizeUrl()` 交由宿主開啟瀏覽器；`pending.complete(cancel).await?` 嚴格比對 `GET`、單一 `Host`、精確 `/oidc/callback`、無重複 query 鍵與 `#`、可選 `iss` 與常數時間 `state`，收到首筆有效回呼（或失敗／超時／取消／拒絕上限 32 次）後立即關閉監聽並釋放埠。`validateLoopbackRedirectUri(uri)?` 僅放行逐字相符的 `http://127.0.0.1:{>=1024}/oidc/callback`。
- **ES256 驗簽與隔離：**JWKS 僅保留 `kty=EC`、`crv=P-256`、`alg=ES256`、`use=sig`、不含 `d` 且 `kid` 唯一的公鑰（接受 `application/jwk-set+json` 與 `application/json`，快取 30 秒，未知 `kid` 最多 5 秒冷卻強刷一次；冷卻期間回 `Busy` 不破壞既有會話）。JWT 標頭鎖定 `alg=ES256`、已知 `kid` 與精確 `typ`（ID Token 為 `JWT`，Access Token 為 `at+jwt`），拒絕 `crit`/`jwk`/`jku`/`x5u`/`x5c`（含 `null`）；逐項核對 `iss`、`aud`、`azp`、`sub`、`sid`、`tenant`（`coda`/`siteA`/`siteB`）、`scope`、`jti`、`iat`/`nbf`/`exp`（時鐘偏移上限 30 秒）與 `nonce`。本模組所有時間戳（`PendingLogin::expiresAt()`、`AccessGrant.expiresAt`、`StoredAccessRecord.expiresAt`、`VerifiedIdentity.authTime`）一律為 Unix 秒。
- **Vault 保管、刷新輪換與退出：**令牌一律存入 B3 OS Vault（依 `profile`/`issuer`/`tenant`/`clientId`/`subject`/`sessionId` 及 `oidcRefresh`／`oidcAccess`+`audience` 隔離），不落地明文、不進日誌，**不提供對外 `getToken`**。iOS 目標透過 `apple-native-keyring-store/protected` 寫入本機 Data Protection Keychain，停用 iCloud 同步（`cloud_synchronize = false`）並鎖定 `WhenUnlockedThisDeviceOnly`（僅裝置解鎖期間可讀、不隨備份跨機）；Keychain 不可用或鎖屏時回傳 `VaultError::Unavailable`（503），無明文回退。`OidcSession` 僅暴露非機密 `VerifiedIdentity`、`AccessGrant`、`requireTenant(tenant)` 與只含 opaque handle 的 `record()`；`client.verifyStored(&session)` 與 `client.restore(record)` 僅確認鑰匙串項目存在於對應範圍內。`client.saveSession(&session)`、`client.loadSession(tenant, subject)`、`client.deleteSession(tenant, subject)` 提供按 `(profile, issuer, tenant, clientId, subject)` 隔離的 `SessionRecord` Keychain 持久化原語。`client.refresh(&mut session, audience, scope).await?` 透過獨佔借用防並發並要求刷新令牌輪換：只要上游回傳新的刷新令牌即先落入 Vault 並刪舊 handle，即使後續 JWKS／Vault 暫時失敗而回 `Err`，`session.refresh` 仍可能已更新；持久化 `SessionRecord` 的宿主在每次 `refresh` 後若 `!session.isRevoked()` 必須重存 `session.record()`（或重呼 `saveSession`），若 `session.isRevoked()` 則清除持久化紀錄。遇到重用或 `invalid_grant` 立即清本機 Vault 並撤銷；`client.logout(&mut session).await?` 清除全部本機 Vault 項目並呼叫 `/revoke`（刪除失敗的 handle 會保留在已撤銷的 `session` 上供重試 `logout`）。錯誤對外僅提供 `OidcError::{status(), code()}`。
- **受信 Rust 專用 Workbench 憑證注入（供行動端 Relay adapter 與後續桌面接力共用）：**`AuthRequest::workbench(tenantHint)` 僅申請 `aud=codaWorkbench` 與 `coda.workbench`（不申請 `coda.gateway`）。`client.workbenchTarget(targetOrigin)?` 鎖定 `clientId == "codaDesktop"` 與精確公網 HTTPS 目標（如 SSO origin 或經 SSO 核驗的 Relay `workerOrigin`；非 release 建置搭配 `OidcClient::localDev` 額外允許 `http://127.0.0.1:{>=1024}`）。`target.send(&session, WorkbenchRequest { method, pathAndQuery, headers, body }, cancel).await?` 僅從 `session` 的未過期 `aud=codaWorkbench`（`scope` 含 `coda.workbench`、`azp=codaDesktop`）slot 在 Rust 內部注入 Bearer（拒絕以 `codaGateway` 替代）；寫方法自動注入精確 `Origin: {targetOrigin}`；禁止覆蓋安全／逐跳標頭；固定公網 IP、驗 `remote_addr`、禁重導向、禁代理、禁自動重試。`WorkbenchResponse::{status(), headers(), header(name), nextChunk().await}` 剝離 `Set-Cookie` 與逐跳標頭，支援串流讀取、即時取消與跨 chunk 原始令牌回顯攔截；活躍期間會佔用公網連線名額（讀至 EOF、取消、出錯或 drop 時立即釋放），呼叫端不再讀取時應儘速釋放。

