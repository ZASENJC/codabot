# `@coda/agent-kernel`（C3 v2）

`src/index.d.ts` 僅提供型別，沒有預設實作。桌面宿主經 `codacli/` 適配 Rust 內核；`kernelCommands`、`kernelEventSchema` 及 `sessionFile.ts` 放在 `@coda/contracts`，不 import pi、Node 或插件。C4 的 UI 事件不是內核事件，宿主繼續負責映射、工作台、提問及轉送。

- `createSession` 分配記憶體或持久會話，`resumeSession` 只允許已核對工作區內的 Coda 檔與有效 leaf（未指定為最後一筆 entry）。`workspace` 是受信宿主的定位符，不是插件授權。記憶體會話沒有檔。
- `run` 接受由呼叫端分配的唯一 runId、model、文字/圖片、system prompt 及當輪工具。依序傳 `start`、增量/工具/usage 等事件及唯一的 `done`；失敗送 `error` 後 `done:failed`，顯式停止以 `done:aborted` 結束。重複 runId 或同時對同一會話開新的 run 拒絕，不接續錯誤的回合。消費者斷線或停止讀取**不等於**主人中止；宿主獨立持續消費、落盤及向頁面分發。
- 工具保留 `name`、`description`、`parameters`（JSON Schema）、`execute(args, signal, context)`。context 只提供 callId、進度回報。`execute` 不經線路序列化；適配層用 descriptor + `callId` 派發、關聯更新/結果，呼叫之前必須經宿主審查。`abort(sessionId,runId)` 只停止所屬回合，完成時即已釋放工具/會話鎖；重複 abort 不得影響下一輪。
- `compact` 成功才返回追加的 compaction entryId，進行中會話不能被第二位寫入者壓縮。沒有在線失敗後按同名離線模型重送的分支。

### 桌面宿主接线

`HostAgentSession`、`HostHistory`、`HostToolDefinition` 和 `HostModelBinding` 描述桌面进程内现有产品需要的能力。主对话、团队与临时对话把模型传输、上下文、按权限过滤的工具传给同一个适配器。Coda 在工具实际调用时执行宿主审查。Coda 与 Work 的状态更新仍按原 HTTP 协议发给页面。Tauri 桌面统一由 codacli 处理回合，N5-B/N5-C 起桌面与 Android 均在 `crates/codaRuntime` 原生装配回合，不再经过本接口；本接口仅保留类型声明。`beforeModel` 在每次模型请求前执行，`review` 与 `execute` 回调按会话、回合、调用 ID 逐项关联。持久会话使用 Coda v2。开发者选项显示内核状态，可批量转换旧会话；不能无损转换的历史仅供读取。无 Rust 宿主的设备提示连接电脑使用。

### C3 v2 的寫入邊界

`AgentKernel.version` 必須等於 `kernelVersion`（2）；宿主在首次呼叫前核對，不接受未知版本。命令與事件沿用原形狀，不為每個 delta 加版號。存檔由第一行的 `format`、`version` 選擇讀取器；`getSessionFileVersion` 只辨識 Coda v1/v2，不代表通過全檔驗證。

- **嚴格讀取**：線路接收、已有 JSONL、pi 遷移、恢復/回放都不修字串。所有值和鍵必須由 Unicode 純量組成；有效代理對、真正的 U+FFFD 與字面 `\ud800` 文字均保留，不做 Unicode 正規化。識別／路徑／引用、模型或工具名、自由 JSON 的物件鍵有孤立碼元時回報 `C3_INVALID_IDENTIFIER`；正文或自由字串值則為 `C3_INVALID_CONTENT`。非 JSON 值或循環不接受。對外使用 `parseKernelInput(schema, value)`（`@coda/contracts/kernelEvent`）：只拋固定代碼，不包含原鍵／ID；孤立協定標籤、時間或影像編碼也歸識別診斷，正確純量但格式不符仍回 `invalid_format`。宿主僅補行號與欄位種類，不公開或記錄原始 ZodError。
- **只在產生新正文時修復**：將原生 JS／FFI 的工具結果或模型內容轉成 C3 命令、事件或新條目時，**可信生產端**在首次嚴格驗證、發布／序列化或追加之前，對最終正文呼叫 `prepareKernelWriteText`（`@coda/contracts/kernelEvent`）。每個孤立 UTF-16 高／低代理碼換成一個 U+FFFD，合法配對原樣保留。Rust 收到原生 UTF-16 正文時用 `String::from_utf16_lossy`；已是 `&str` 不需修復。不在解碼 JSON 跳脫或舊檔時做 lossy conversion。模型解碼器若分片，先在**同一文字區塊**接合跨片高低碼元；真正截斷或區塊結束時才替換，不能跨欄位拼接。產生一次正規正文，事件、模型上下文和落盤用同一份。
- **依欄位角色，不依拼字猜測**：`text`/`thinking` 內容與 delta、錯誤訊息、提示詞、指示、描述、摘要、顯示用的 label／sessionInfo.name 是正文。`id`、`leafId`、`parentId`、`fromId`、`firstKeptEntryId`、`targetId`、呼叫／模型／工具識別、路徑、協定標籤與非文字編碼欄位一律不替換。`args`、`parameters`、`metadata`、`usage`、自訂 data／details 不是正文容器：不更名任何鍵、不遞迴改寫值。生產端明確擁有的正文應在構造它時就修復；不認識的結構資料嚴格拒絕，不替插件改寫引數、識別或審計資料。
- **工具結果捷徑**：`prepareKernelToolResult({ content, details, isError? })`（同一匯入路徑）只修新的 `content[]` 文字塊，再以 `kernelToolResultSchema` 嚴格驗證整份結果。不透明值輸出獨立的純 JSON 快照，不保留來源物件、getter 或 `toJSON` 方法。`kernelToolResultSchema.parse`、`kernelEventSchema.parse`、`kernelCommands.*.parse`、`sessionHeaderSchema.parse`、`sessionEntrySchema.parse` 和 `kernelJsonSchema.parse` 本身都不替換。
- **歷史轉換**：pi 及 Coda v1 的遷移先在同一會話鎖下預檢完整來源，包括將來只進 `metadata` 或不在目前 leaf 的資料。任一結構或內容無法無損表示，**整檔不轉**，不產生半份目的檔、不覆寫舊檔、不補 U+FFFD。驗證全部引用、投影、欄位存在性與資料後才能原子提交。不能只改 header 版號或拿即時寫入 helper 跑歷史。
- **深度不是格式版本**：不設 128 層上限。C 預檢用 `kernelJsonSchema` 迭代檢查所有自由 JSON 鍵值，不用遞迴的 `z.json()`。E 的 codec 迭代驗 JSON、字串與結構欄位，可保留已驗不透明原列；不應將任意深的行整列解成預設 `serde_json::Value`。資源不足必須清楚報錯、保留原狀，不得截斷。生成 Rust 型別可供一般有界訊息使用，不能取代深層存檔 codec。

### JSONL v2

UTF-8，一行一個 JSON 物件，以換行結束。第一行只能是 `SessionHeader`（`format:"codaSession", version:2`）；其他行只能是 `SessionEntry`。`id` 在同檔唯一，`parentId` 必填，值為 null 或同檔已存在的 id；`targetId` 指向先前被編輯／標記的條目。`firstKeptEntryId` 指向保留的祖先，壓縮時沒有保留條目則等於該 compaction 自己的 id。`branchSummary.fromId` 指向剛離開的來源分支 leaf（不一定在新分支上），無舊 leaf 時保留 pi 的 `"root"` 哨兵，不當成缺失引用。保留插入順序與所有分支，不只保存畫面選取的投影。`metadata` 允許保存無標準欄位的原始審計資料，不能據此選模型或授權。自訂 `data`／`details` 存在時包成 `{value: ...}`，以保留原始 JSON null 與省略欄位的區別。

| 舊 pi v3（`SessionManager`） | Coda v2 |
|---|---|
| header `id/timestamp/cwd/parentSession` | header id、時間、workspace、parentSession；原會話檔名與跨會話引用不改 |
| `message` | 使用者、助理、system 文字/圖像/思考/toolCall → `message`；工具結果 → `toolResult`；完整 usage、簽章、時間等非通用欄位存 metadata |
| `model_change`、`thinking_level_change`、`usage` | `model`、`thinkingLevel`、`usage`；保留歷史審計，但執行只看 `modelId` + 可選 `customProviderId`。舊 `custom:<id>:<model>` 只經 `parseCustomModelKey` 拆分，`newApi` 不是路由鍵 |
| `compaction`、`branch_summary`、`context_edit` | 各對應 `compaction`、`branchSummary`、`contextEdit`；保留摘要、引用、replacement/null、details/systemMessage/usage 等，不重新計算 |
| `label`、`session_info`、`custom`、`custom_message` | `label`、`sessionInfo`、`custom`、`customMessage`。保留 customType、資料、display 與內容，特別是 `codaReasoning`、群聊、轉告、報告、刪除與暫存條目；最後兩種不可混淆是否投入模型上下文 |

採取一次性轉換時，先在同一會話鎖下嚴格讀取**全部** JSON 行與引用，再完整暫存、複核投影與附加資料、保留舊檔備份後原子切換。舊版 pi 要先依支援版本完成升格；未知版本、無法無損表示的角色/內容、損壞尾行與斷鏈直接拒絕，不吞掉條目、不覆寫原檔。M3 的產品轉換在會話鎖內逐檔執行，先排他保存 `<原檔名>.piOriginal`，核對來源修訂後才原子發布 v2。再次轉換已有 v2 的檔案只列為 `current`。不相容、忙碌或儲存失敗的檔案分別列出，保留來源。
