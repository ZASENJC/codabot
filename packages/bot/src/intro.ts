// 新建 Coda 的开场白：模型按行输出，第一行是招呼，之后每行一条以“-”开头的推荐。
// 按行而不是 JSON，是为了边生成边显示：页面每收到一段就重新解析，最后一行没写完时也照样返回。
export const botIntroFormat = "第一行写招呼；之后每行一条推荐，以“- ”开头。不加标题、编号、引号或代码块，不输出其他内容。";

const bullet = /^[-*•·]\s*/;

export function parseBotIntro(text: string): { greeting?: string; suggestions: string[] } {
  const lines = text.split("\n").map(line => line.trim()).filter(line => line && !line.startsWith("```"));
  const greeting = lines.find(line => !bullet.test(line));
  // 最多取 4 条，与登记里开场推荐的上限一致。
  const suggestions = lines.filter(line => bullet.test(line)).map(line => line.replace(bullet, "").trim()).filter(Boolean).slice(0, 4);
  return { greeting, suggestions };
}
