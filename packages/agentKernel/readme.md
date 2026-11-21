# `@coda/agent-kernel`（C3 v1）

`src/index.d.ts` 僅提供型別，沒有預設實作。C 的 pi adapter 與 E 的 Rust kernel 實作同一 `AgentKernel`；`kernelCommands`、`kernelEventSchema` 及 `sessionFile.ts` 放在 `@coda/contracts`，不 import pi、Node 或插件。C4 的 UI 事件不是內核事件，宿主繼續負責映射、工作台、提問及轉送。

- `createSession` 分配記憶體或持久會話，`resumeSession` 只允許已核對工作區內的 Coda 檔與有效 leaf（未指定為最後一筆 entry）。`workspace` 是受信宿主的定位符，不是插件授權。記憶體會話沒有檔。
- `run` 接受由呼叫端分配的唯一 runId、model、文字/圖片、system prompt 及當輪工具。依序傳 `start`、增量/工具/usage 等事件及唯一的 `done`；失敗送 `error` 後 `done:failed`，顯式停止以 `done:aborted` 結束。重複 runId 或同時對同一會話開新的 run 拒絕，不接續錯誤的回合。消費者斷線或停止讀取**不等於**主人中止；宿主獨立持續消費、落盤及向頁面分發。
- 工具保留 `name`、`description`、`parameters`（JSON Schema）、`execute(args, signal, context)`。context 只提供 callId、進度回報。`execute` 不經線路序列化；適配層用 descriptor + `callId` 派發、關聯更新/結果，呼叫之前必須經宿主審查。`abort(sessionId,runId)` 只停止所屬回合，完成時即已釋放工具/會話鎖；重複 abort 不得影響下一輪。
- `compact` 成功才返回追加的 compaction entryId，進行中會話不能被第二位寫入者壓縮。沒有在線失敗後按同名離線模型重送的分支。

### JSONL v1

UTF-8，一行一個 JSON 物件，以換行結束。第一行只能是 `SessionHeader`（`format:"codaSession", version:1`）；其他行只能是 `SessionEntry`。`id` 在同檔唯一，`parentId` 必填，值為 null 或同檔已存在的 id；`targetId` 指向先前被編輯／標記的條目。`firstKeptEntryId` 指向保留的祖先，壓縮時沒有保留條目則等於該 compaction 自己的 id。`branchSummary.fromId` 指向剛離開的來源分支 leaf（不一定在新分支上），無舊 leaf 時保留 pi 的 `"root"` 哨兵，不當成缺失引用。保留插入順序與所有分支，不只保存畫面選取的投影。`metadata` 允許保存無標準欄位的原始審計資料，不能據此選模型或授權。自訂 `data`／`details` 存在時包成 `{value: ...}`，以保留原始 JSON null 與省略欄位的區別。

| 舊 pi v3（`SessionManager`） | Coda v1 |
|---|---|
| header `id/timestamp/cwd/parentSession` | header id、時間、workspace、parentSession；原會話檔名與跨會話引用不改 |
| `message` | 使用者、助理、system 文字/圖像/思考/toolCall → `message`；工具結果 → `toolResult`；完整 usage、簽章、時間等非通用欄位存 metadata |
| `model_change`、`thinking_level_change`、`usage` | `model`、`thinkingLevel`、`usage`；保留歷史審計，但執行只看 `modelId` + 可選 `customProviderId`。舊 `custom:<id>:<model>` 只經 `parseCustomModelKey` 拆分，`newApi` 不是路由鍵 |
| `compaction`、`branch_summary`、`context_edit` | 各對應 `compaction`、`branchSummary`、`contextEdit`；保留摘要、引用、replacement/null、details/systemMessage/usage 等，不重新計算 |
| `label`、`session_info`、`custom`、`custom_message` | `label`、`sessionInfo`、`custom`、`customMessage`。保留 customType、資料、display 與內容，特別是 `codaReasoning`、群聊、轉告、報告、刪除與暫存條目；最後兩種不可混淆是否投入模型上下文 |

採取一次性轉換時，先在同一會話鎖下嚴格讀取**全部** JSON 行與引用，再完整暫存、複核投影與附加資料、保留舊檔備份後原子切換。舊版 pi 要先依支援版本完成升格；未知版本、無法無損表示的角色/內容、損壞尾行與斷鏈直接拒絕，不吞掉條目、不覆寫原檔。P0 **不**轉換任何真實存檔，也不切換模型或內核。
