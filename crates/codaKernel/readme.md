# coda-kernel：C3 會話 JSONL

`SessionFile::read(BufRead)` 完整讀取並驗證 `codaSession` v2，每列須為有效 UTF-8、末尾須有 LF（可讀 CRLF）。`version()` 保留來源版號；可無損表示的 v1 僅供唯讀檢視，`new`、`append`、`write` 不允許寫入舊版。不自動升版、不修補截斷的尾行，也不修改來源。`new(header)` 與 `append(row)` 接收不含 LF 的 JSON 字串。失敗追加不會改變會話。

`header()` 和 `entries()` 返回原始列；`branch(Some(id))` 沿父鏈由舊至新返回所選分支，`None` 選最後插入的一筆。要從歷史節點分岔，只須在新列明確指定其 `parentId`。`write(Write)` 依檔內原序輸出所有分支，包括不在當前投影的資料，寫入失敗原樣返回。不用只有投影的資料覆寫整檔。

行型別由已凍結的 `packages/contracts/clientSchema.json` 驗證。逐筆迭代核對原列的 JSON 語法、所有鍵與值的 Unicode 純量、有限數字；不把自由 JSON 的巢狀深度當作格式上限。原列保留時區、數字字面值、明示 null 與自訂欄位。報錯帶行號，不回顯資料；孤立代理碼依欄位角色回報 `C3_INVALID_IDENTIFIER` 或 `C3_INVALID_CONTENT`。完整檔案含不合法的歷史列即拒絕，不會寫出半份或以 U+FFFD 代替。TS 對外入口使用 `@coda/contracts/kernelEvent` 的 `parseKernelInput`。只有未來的受信生產端在形成新正文時才使用 `prepareKernelWriteText`／`prepareKernelToolResult`（原生 UTF-16 正文用 `String::from_utf16_lossy`）；讀檔及已在 C3 線路上的資料不走這條路。

此階段不是 `AgentKernel` 執行時，不開路由、不呼叫模型或工具、不操作使用者檔案，也不切換 pi。`workspace` 欄位只是資料，不是檔案授權。接入持久化時由 `codaCore` 提供已授權根、排他建立、原子更新與同一份 lease；舊 pi 檔轉換歸 TS 適配器。
