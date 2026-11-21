import { parseMarkdownIntoBlocks } from "vue-stream-markdown";

// 只在已辨識的頂層區塊之間切開。保留最後兩個非空塊：尚未打完的列表項、表頭或圍欄可能要與前一塊重新合併。
export function createMarkdownBlocks() {
  let previous = "";
  let prefix = "";
  let settled: string[] = [];
  return (value: string, streaming: boolean) => {
    const full = !streaming || value.includes("[^") || value.includes("\r");
    // marked 會略過重複定義；尾段出現新定義時必須讓它看到先前的定義。
    if (full || !value.startsWith(previous) || (prefix.includes("]:") && value.slice(prefix.length).includes("]:"))) {
      prefix = "";
      settled = [];
    }
    previous = value;
    if (full) return parseMarkdownIntoBlocks(value);
    const tail = value.slice(prefix.length);
    const blocks = parseMarkdownIntoBlocks(tail);
    const result = [...settled, ...blocks];
    const last = blocks.findLastIndex(block => block.trim() !== "");
    let cut = last - 1;
    while (cut > 0 && !blocks[cut]!.trim()) cut--;
    // 僅快取可逐字還原原文、且下一塊明確從空行後開始的前綴；特殊語法仍交由原解析器。
    if (cut > 0 && blocks.join("") === tail) {
      const before = blocks.slice(0, cut).join("");
      if (before.endsWith("\n\n") && /^\S/.test(blocks[cut]!)) {
        prefix += before;
        settled = result.slice(0, settled.length + cut);
      }
    }
    return result;
  };
}
