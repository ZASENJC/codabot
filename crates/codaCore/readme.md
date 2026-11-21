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
