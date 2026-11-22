# coda-kernel：C3 v2 會話與原生執行

`SessionFile::read(BufRead)` 完整讀取並驗證 `codaSession` v2，每列須為有效 UTF-8、末尾須有 LF（可讀 CRLF）。`version()` 保留來源版號；可無損表示的 v1 僅供唯讀檢視，`new`、`append`、`write` 不允許寫入舊版。不自動升版、不修補截斷的尾行，也不修改來源。`new(header)` 與 `append(row)` 接收不含 LF 的 JSON 字串。失敗追加不會改變會話。

`header()` 和 `entries()` 返回原始列；`branch(Some(id))` 沿父鏈由舊至新返回所選分支，`None` 選最後插入的一筆。要從歷史節點分岔，只須在新列明確指定其 `parentId`。`write(Write)` 依檔內原序輸出所有分支，包括不在當前投影的資料，寫入失敗原樣返回。不用只有投影的資料覆寫整檔。

行型別由已凍結的 `packages/contracts/clientSchema.json` 驗證。逐筆迭代核對原列的 JSON 語法、所有鍵與值的 Unicode 純量、有限數字；不把自由 JSON 的巢狀深度當作格式上限。原列保留時區、數字字面值、明示 null 與自訂欄位。報錯帶行號，不回顯資料；孤立代理碼依欄位角色回報 `C3_INVALID_IDENTIFIER` 或 `C3_INVALID_CONTENT`。完整檔案含不合法的歷史列即拒絕，不會寫出半份或以 U+FFFD 代替。TS 對外入口使用 `@coda/contracts/kernelEvent` 的 `parseKernelInput`。只有未來的受信生產端在形成新正文時才使用 `prepareKernelWriteText`／`prepareKernelToolResult`（原生 UTF-16 正文用 `String::from_utf16_lossy`）；讀檔及已在 C3 線路上的資料不走這條路。

## 原生宿主

`Kernel::version` 為 2。可信宿主按工作區、客戶端共用一個 `Kernel::new(workspace, files)`。`files` 必須是 B2 `Leases::open(...).scope(...)` 從該工作區授權的**會話子目錄**。`workspace` 字串只作定位符比對，不是目錄或憑證。取得／續租／釋放租約由宿主負責；不要與 Bun 同時寫同一工程。

- `createSession`、`resumeSession` 是阻塞方法，放在宿主的 blocking worker。記憶體會話不配檔；新檔以 UUID 命名並排他建立。恢復只接根內的 `.jsonl` 檔名，先驗證全檔與 header.workspace，再選指定 leaf 或最後一筆。複本中的同名會話 ID 不能取代另一檔或活動回合。保存用原始檔 SHA-256 做 B2 Atomic CAS；衝突不覆蓋、不重試，也不推進記憶體 leaf。記憶體與磁碟會話各以 128 MiB 為本階段上限。
- `run(sessionId, options, modelContext, toolHost, maxRequests)` 在 Tokio 內啟動獨立回合，傳回有序事件接收端。宿主分配唯一 runId，傳入已驗證的 B4 路由與當輪權限過濾後的工具。`start` 開始，成功 `done:completed`、失敗 `error` 再 `done:failed`、主人停止 `done:aborted`；每輪只有一個 `done`。宿主不應把頁面訂閱當作內核生命週期；接收端停止消費或被丟棄不會取消落盤。
- 只將所選祖先鏈交給 B4。首個完整請求在首次 CAS／記憶體 leaf 推進前經 `ModelGateway::preflight` 做本機 route、grant、payload 與大小驗證，通過後同一請求才交給 `send`；不支援的新輸入不污染後續歷史。同輪每次模型請求都受 `maxRequests` 限制，明示 `contextWindow` 時必須用 `ToolHost::promptTokens` 提供該模型完整請求的可信本機 token 上界。無上界或窗口已滿直接失敗，剩餘空間限制 `max_tokens`。不猜 token、不自動壓縮。模型與思考設定只讀本輪輸入，不從歷史 metadata 恢復權限或改路由。
- 先持久化一批完整的工具意圖，再依原順序逐個 `review`、`execute`、保存結果。`toolCall` 表示模型提出呼叫，不代表宿主同意。宿主以 `(sessionId, runId, callId)` 關聯授權、更新及結果；未提供授權通道必須拒絕。拒絕、`isError:true` 或執行失敗後，不再執行後續工具。工具回圖也會保存真實結果，但 B4 無法投影，故同批後續工具不再執行。歷史回放以 `[tool error]` 前綴明確區分 `isError:true`，正文不變，原始結果仍以 JSONL 為準。已無下一次模型請求預算也不執行副作用。中斷或衝突留下沒有結果的工具意圖時，恢復該 leaf 會拒絕再次派發。
- `abort(sessionId, runId)` 只停止相符回合，等候模型／工具工作與會話占用結束。宿主的 `review`、`execute` 均須響應取消，完成清理後才返回，不能遺留授權訂閱或脫離受控工作。重複或過期的 abort 是 no-op。

### 階段限制

產品仍使用 pi。本 crate 不開 HTTP／socket、沒有 TS/native 接線，不替 bot 實作完整權限策略。B4 只回放 assistant 文字／工具宣告與純文字工具結果，不回送私有思考。帶壓縮、branchSummary、contextEdit、工具圖像或無法安全投影的歷史直接拒絕。工具參數最多 64 層、重複鍵拒絕；不影響 E1 歷史列無深度上限的無損儲存。每輪事件總量限 64 MiB（含每事件固定開銷），與接收速度無關。只有完整模型回覆才當成正常回答；`finish_reason:length` 會保存不完整助理正文與已解析的可信用量，仍回報 `MODEL_LENGTH`。取消中的未完成 delta 不當成完整回答寫入。

E2 依使用者決定先合入，記為未驗：真實模型的工具呼叫→內核執行→續輪端到端未驗；唯一一次正式 SSO 隔離登入已用，帳號清單可核實的最低價訂閱工具模型為 0（`MINIMUM_NOT_VERIFIED`），線上生成 0/2；模型／工具行為已驗僅本機 HY 文字／取消與 20 組合成協定。隔離登入已登出，資料與憑證已清除，未讀改既有桌面登入。

pi 等價 `compact`、完整 host 接線與產品切換不可由編譯或合成協定驗證推定。舊 pi 檔轉換歸 TS 適配器。
