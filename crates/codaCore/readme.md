# coda-core

`update` 沿用桌面與工作台的既有驗簽協定。可選的 Cargo feature `gateway` 提供本機 HTTP 入口；沒有啟用它時，更新器不需要 axum 或 Tokio。

## 桌面外殼接線

1. 從受信父子通道取得**本次** Bun connection gateway 的 `127.0.0.1` 埠，傳入 `gateway::Gateway::bind(bunPort: NonZeroU16).await`。不從頁面、HTTP 標頭、URL 或啟動日誌取得目標。
2. 用 `port()` 取得作業系統分派的新埠，將頁面導向 `http://127.0.0.1:<新埠>`。在 Tokio 執行 `serve(shutdown).await`；`shutdown` 是由外殼控制的 `Future<Output = ()>`，不是頁面可呼叫的指令。
3. 連線模式切換、退出或 Bun 失效時觸發 `shutdown`，等待 `serve` 返回。它會關閉該世代的監聽、現有 HTTP 連線及長串流；新世代另建入口，不把舊頁面接到新的 Bun。Bun 的啟停、身分和埠生命週期由外殼負責。此功能尚未接入預設外殼。

入口只有一個固定的數字回環目標，不使用系統代理、不跟隨重新導向、不合成身分憑證。它核對 socket、Host 及非空 Origin，只替同源的 Origin／Referer 映射兩個埠；缺少的標頭仍缺少。外來 Referer 保留為不可能同源的 `about:invalid`，不能拿內部埠冒充同源，也不會因標頭被刪除而放行。桌面閘道拒絕此外來來源，Android 照舊由 Cookie 與各路由判定。請求與回應直接串流，不解壓、不解析 JSON、不重試。C4 的狀態、錯誤與 SSE／NDJSON 分隔符仍出自 Bun。Bun 的同源絕對 `Location` 會映回公開入口，不跳轉到內部埠。沒有 C4 入站 WebSocket；此入口不接受 CONNECT 或 Upgrade，既有對外接力 WS 仍在 Bun。

B1 不是 Bun 的隔離邊界。Bun 仍在原回環埠提供既有服務，A2A 等 JSON 內公告的服務地址也照舊，不掃描或重寫業務資料。正式將敏感路由移到 Rust 前，須先讓 Bun 不再能從舊入口直接處理那些操作。

## 不使用 Tauri 的開發方式

先啟動自己的回環 Bun 後端，使用暫存資料目錄與 `CODA_BOT_HOME`，不要指向使用者的實際資料。若現有開發後端的埠是 `3000`，在另一個終端機從倉庫根執行：

```sh
cargo run --locked -p coda-core --features gateway --bin codaGateway -- 3000
```

只接受一個 `1` 至 `65535` 的本機 Bun 埠。終端機輸出的是新入口的 URL，`Ctrl+C` 只停止本入口，不會停止 Bun。獨立 Server 沒有桌面原生操作或 Android 包裝層；要驗證那些路由，須接相應的 Bun 入口。這不是線上 SSO 模型網關，也沒有提供 `/v1` 令牌注入。

## B2：資料目錄、限定檔案與工作區租約

啟用 `coda-core` 的 `storage` feature。以下是同步 Rust API，非同步宿主應在 blocking worker 呼叫。**沒有產品接線。** 每個工程只有一個檔案與 lease 權威；先停用該工程所有 Bun 寫入者，才可交給 Rust，不能只切一條路由或一個插件。

- `storage::DataRoots::resolve(TrustedLayout { install, home, dataOverride, botOverride, xdgDataHome, tauriDev })?` 回傳 `data` 與 `bots`。傳外殼的絕對安裝根、使用者 home，以及可信環境的 `CODA_DATA_DIR`、`CODA_BOT_HOME`、`XDG_DATA_HOME`；不從 cwd 或頁面推導，不建目錄。正式用安裝根下的 `data`；唯讀 Linux 走 XDG，Windows Bot 用 `data/coda`，其他正式桌面用 `~/.coda`。Tauri 開發版為 `install/.tauriDev/{data,bots}`，個別覆蓋優先。
- `lease::Leases::open(&workspace, trustedClient)?` 綁定已授權的**整個工程**與可信客戶端識別。該工程內的根都從它 `scope(relativeDirectory)?` 取得，`""` 表示工程本身；不要將 `assets/` 等子目錄當獨立工程。非工程的 Bot／插件私有儲存由宿主選其受信根。D 必須先比對 C1 宣告與授權、操作種類及具名根。不把建構權交給不受信程式。
- `leases.claim()?` 與 `renew()?` 回傳 Unix 毫秒 `expiresAt`，`release()` 只釋放自己持有的 90 秒租約。只有可信宿主經主人明確同意才可 `takeOver()?`，**不映射到 C1**。接管不等待檔案操作；在鎖內校驗過的在途寫入可以完成，但新主人保存後，排隊舊快照不會覆蓋它。被接管者直到重新 claim 都不可寫。
- `files.read(relative, maxBytes)? -> Vec<u8>`；`files.write(relative, bytes, mode, expected)? -> ()`。`expected: Option<&[u8;32]>` 是舊位元組的 SHA-256；不比對則傳 `None`。E 以 `WriteMode::Exclusive` 新建會話、`Append` 一次提交一筆含 LF 的完整記錄、`Atomic` 覆蓋完整快照；讀改寫時帶舊雜湊。B 不解析 JSONL，部分尾行的復原屬 E。用 `StorageError::code()` 與 `status()` 對接。

只接受相對檔案，拒絕 `..`、特殊裝置名、反斜線、符號連結與 Windows reparse 點；不以未受限的 pathname 重新開檔，不建父目錄。讀取／追加拒絕多硬連結檔案。Unix 新檔權限上限 `0600`；Windows 繼承目錄 ACL。以實際父目錄身分公平排隊、等待最多 30 秒（`EBUSY`），涵蓋重疊的授權根、大小寫與檔名別名；比 TS 每檔排隊保守，同一目錄的不同檔案及讀者也串行，不同父目錄可並行。

`Atomic` 與 `Exclusive` 在同目錄完成暫存才重新命名發布；排他模式不覆蓋既有檔，也沒有發布後再解開硬連結的窗口。不保證斷電持久化，也不協調繞過原語的外部進程。強制終止可能留下未發布的 `.codaTxn…`。`Append` 不重寫舊檔：正常回傳時整筆已寫入；寫入錯誤嘗試截回原長度並保留原錯誤，崩潰或截斷失敗仍可能有部分尾行。它不是多檔交易。

## B3：插件帳號 Vault

啟用 `credentials` feature。在可信 Rust 以 `credentials::Vault::plugin(profile, principal, instance, account)?` 重建相同命名空間。四個 `&str` 分別是宿主資料設定檔、經核驗的主人身分（含 issuer／租戶）、已核准的插件實例與它的帳號。不能僅憑線上輸入的帳號字串選擇別人的範圍。D 先核對 C1 清單∩授權：`secretStore`、精確 origin 與 `pluginAccount` 憑證許可；不得以本 API 發送 SSO 憑證。

- `vault.bind(grantedOrigin, secret)?.toWire()` 建立系統鑰匙串項目，只把 43 字元的隨機 handle 回給插件。`CredentialHandle::fromWire(wire)?` 解析 handle；`vault.authorize(&handle, grantedOrigin)?` 可核對，不回傳明文；`vault.remove(&handle)?` 撤銷。這三個鑰匙串操作是 blocking，非同步宿主用 blocking worker。不同 profile、主人、實例、帳號，或同網域不同埠，都不通用。非空秘密上限 2500 UTF-8 位元組；平台拒絕時不寫明文檔或改用記憶體憑證。 `bind`／`authorize` 也支援非 Bearer 的秘密；`fetch` 只接受不含空白的可見 ASCII，其他格式回 400 `INVALID_INPUT`。
- `vault.fetch(&handle, grantedOrigin, approvedUrl, ReadMethod::Get /* 或 Head */).await?` 只在 Rust 內加 Bearer。`approvedUrl` 必須經受信宿主核准，本 API **不是授權決策者**，不能批准回顯、任意轉送或由不受信者控制的端點。目的服務必然會收到憑證，故須信任它對該用途的處理。禁止重導向、代理、私網及僅 Fake-IP 的解析結果；混合公網與 Fake-IP 只固定真公網，若混入其他保留地址則整筆拒絕。沒有自訂標頭、body、明文讀取或任意傳輸 callback。
- `FetchResult { status: u16, body: Vec<u8> }` 不含上游標頭；非 2xx 和 HEAD 不返回內容，2xx 限 2 MiB，正文若含原始秘密則拒絕。不能據此推論不受信的上游無法自行另傳或重新編碼它收到的資料。授權時不快取令牌，每次實際送出前重新取用；移除不會收回已傳出的請求。對外只交 `VaultError::{status(),code()}`，不記錄 C1 入參、憑證、Authorization 或原始上游錯誤。

macOS 用 Keychain、Windows 用 Credential Manager、Linux 用 Secret Service；不支援的平台／無法使用的儲存回報錯誤。沒有舊項目枚舉或搬遷，未接產品登入、插件路由或模型。
