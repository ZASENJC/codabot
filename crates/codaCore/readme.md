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
