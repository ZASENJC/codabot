// 角色卡解析与宏替换（纯函数，无磁盘 I/O，前后端共用）：
// 支持 PNG 角色卡（tEXt / zTXt / iTXt 中的 ccv3 与 chara 块）、JSON 角色卡（Tavern V1 / V2 / V3 及常见导出变体）与 Markdown / 纯文本人设卡。

export const maxCharacterCardBytes = 20 * 1024 * 1024;
export const maxPersonaLength = 20_000;
const maxDecompressedBytes = 2 * 1024 * 1024;
const maxLoreEntries = 20;
const maxLoreChars = 4000;
const pngSignature = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a] as const;

export type CharacterCardFormat =
  | "pngV3"
  | "pngV2"
  | "jsonV3"
  | "jsonV2"
  | "jsonV1"
  | "jsonCustom"
  | "text";

export type ParsedCharacterCard = {
  name?: string;
  persona: string;
  greeting?: string;
  alternateGreetings?: string[];
  format: CharacterCardFormat;
};

type JsonRecord = Record<string, unknown>;

function isPngBytes(bytes: Uint8Array): boolean {
  if (bytes.byteLength < pngSignature.length) return false;
  return pngSignature.every((byte, index) => bytes[index] === byte);
}

function cleanString(value: unknown): string {
  return typeof value === "string" ? value.replace(/^﻿/, "").replace(/\r\n?/g, "\n").trim() : "";
}

function cleanName(value: unknown): string | undefined {
  const raw = cleanString(value).replace(/\s+/g, " ");
  return raw ? raw.slice(0, 40) : undefined;
}

function stringList(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.map(cleanString).filter(Boolean);
}

function recordOf(value: unknown): JsonRecord | undefined {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as JsonRecord) : undefined;
}

function decodeLatin1(bytes: Uint8Array): string {
  let out = "";
  const chunk = 0x8000;
  for (let offset = 0; offset < bytes.byteLength; offset += chunk) {
    out += String.fromCharCode(...bytes.subarray(offset, offset + chunk));
  }
  return out;
}

async function decompressBytes(compressed: Uint8Array, format: "deflate" | "deflate-raw"): Promise<Uint8Array> {
  const stream = new Blob([new Uint8Array(compressed)]).stream().pipeThrough(new DecompressionStream(format));
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value) continue;
      total += value.byteLength;
      if (total > maxDecompressedBytes) {
        await reader.cancel().catch(() => {});
        throw new Error("角色卡压缩数据超出安全上限（2MB）");
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const merged = new Uint8Array(total);
  let offset = 0;
  for (const part of chunks) {
    merged.set(part, offset);
    offset += part.byteLength;
  }
  return merged;
}

// 浏览器与 Bun 使用 Web Streams；内置策略的 QuickJS 宿主注入同样有 2 MiB 上限的内存解码器。
type Inflate = (compressed: Uint8Array, format: "deflate" | "deflate-raw") => Uint8Array | Promise<Uint8Array>;

async function inflateZlib(compressed: Uint8Array, inflate: Inflate): Promise<Uint8Array> {
  try {
    return await inflate(compressed, "deflate");
  } catch (error) {
    if (error instanceof Error && error.message.includes("超出安全上限")) throw error;
    return inflate(compressed, "deflate-raw");
  }
}

function decodeCardPayloadText(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.startsWith("{") && trimmed.endsWith("}")) return trimmed;
  const compact = trimmed.replace(/\s+/g, "").replace(/-/g, "+").replace(/_/g, "/");
  const padded = compact.padEnd(Math.ceil(compact.length / 4) * 4, "=");
  let binary: string;
  try {
    binary = atob(padded);
  } catch {
    throw new Error("角色卡 Base64 数据损坏，无法解码");
  }
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i) & 0xff;
  return new TextDecoder("utf-8", { fatal: false }).decode(bytes).replace(/^﻿/, "").trim();
}

export async function extractPngCardPayload(
  bytes: Uint8Array,
  inflate: Inflate = decompressBytes,
): Promise<{ keyword: "ccv3" | "chara"; jsonText: string }> {
  if (bytes.byteLength > maxCharacterCardBytes) {
    throw new Error("角色卡文件不能超过 20MB");
  }
  if (!isPngBytes(bytes)) {
    throw new Error("不是有效的 PNG 图片文件");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const decoder = new TextDecoder("utf-8", { fatal: false });
  type CandidateChunk =
    | { kind: "latin1"; body: Uint8Array }
    | { kind: "utf8"; body: Uint8Array; compressed: boolean };
  const candidates = new Map<"ccv3" | "chara", CandidateChunk>();
  let offset = 8;

  while (offset + 12 <= bytes.byteLength) {
    const length = view.getUint32(offset, false);
    const dataStart = offset + 8;
    const dataEnd = dataStart + length;
    if (length > bytes.byteLength - offset - 12 || dataEnd + 4 > bytes.byteLength) break;
    const type = decodeLatin1(bytes.subarray(offset + 4, dataStart));
    const data = bytes.subarray(dataStart, dataEnd);

    if (type === "tEXt") {
      const sep = data.indexOf(0);
      if (sep > 0) {
        const keyword = decodeLatin1(data.subarray(0, sep)).toLowerCase();
        if (keyword === "ccv3" || keyword === "chara") {
          candidates.set(keyword, { kind: "latin1", body: data.subarray(sep + 1) });
        }
      }
    } else if (type === "zTXt") {
      const sep = data.indexOf(0);
      if (sep > 0 && sep + 2 <= data.byteLength && data[sep + 1] === 0) {
        const keyword = decodeLatin1(data.subarray(0, sep)).toLowerCase();
        if (keyword === "ccv3" || keyword === "chara") {
          candidates.set(keyword, { kind: "utf8", body: data.subarray(sep + 2), compressed: true });
        }
      }
    } else if (type === "iTXt") {
      const sep = data.indexOf(0);
      if (sep > 0 && sep + 3 <= data.byteLength) {
        const keyword = decodeLatin1(data.subarray(0, sep)).toLowerCase();
        if (keyword === "ccv3" || keyword === "chara") {
          const compFlag = data[sep + 1];
          const compMethod = data[sep + 2];
          const langEnd = data.indexOf(0, sep + 3);
          const transEnd = langEnd >= 0 ? data.indexOf(0, langEnd + 1) : -1;
          if (transEnd >= 0 && transEnd + 1 <= data.byteLength && (compFlag === 0 || (compFlag === 1 && compMethod === 0))) {
            candidates.set(keyword, { kind: "utf8", body: data.subarray(transEnd + 1), compressed: compFlag === 1 });
          }
        }
      }
    } else if (type === "IEND") {
      break;
    }

    offset = dataEnd + 4;
  }

  const chosenKeyword = candidates.has("ccv3") ? "ccv3" : candidates.has("chara") ? "chara" : undefined;
  const chosen = chosenKeyword ? candidates.get(chosenKeyword) : undefined;
  if (!chosenKeyword || !chosen) {
    throw new Error("这张 PNG 图片不包含角色卡数据（缺少 chara / ccv3 元数据），请确认上传的是原图角色卡或直接发送角色设定文本");
  }
  const rawPayload = chosen.kind === "latin1"
    ? decodeLatin1(chosen.body)
    : decoder.decode(chosen.compressed ? await inflateZlib(chosen.body, inflate) : chosen.body);
  return { keyword: chosenKeyword, jsonText: decodeCardPayloadText(rawPayload) };
}

// ACT: 世界书首版只提取 enabled !== false 且 constant === true（常驻）的条目并入静态人设，按 insertion_order 排序最多取 20 条、合计 4000 字；按对话关键词动态扫描触发留待后续升级。
function extractConstantLore(bookValue: unknown): string {
  const book = recordOf(bookValue);
  if (!book) return "";
  const rawEntries = Array.isArray(book.entries)
    ? book.entries
    : recordOf(book.entries)
      ? Object.values(book.entries as JsonRecord)
      : [];
  const entries = rawEntries
    .map(recordOf)
    .filter((entry): entry is JsonRecord => Boolean(entry && entry.enabled !== false && entry.constant === true))
    .sort((left, right) => (Number(left.insertion_order) || 0) - (Number(right.insertion_order) || 0))
    .slice(0, maxLoreEntries);

  const lines: string[] = [];
  let used = 0;
  for (const entry of entries) {
    const content = cleanString(entry.content);
    if (!content) continue;
    const title = cleanString(entry.name || entry.comment);
    const formatted = title ? `- 【${title}】${content}` : `- ${content}`;
    if (lines.length && used + formatted.length > maxLoreChars) break;
    lines.push(formatted.slice(0, maxLoreChars - used));
    used += formatted.length + 1;
  }
  return lines.join("\n");
}

function stripOriginalMacro(text: string): string {
  return text.replace(/\{\{\s*original\s*\}\}/gi, "").trim();
}

function assembleSections(options: {
  name?: string;
  description?: string;
  personality?: string;
  scenario?: string;
  playInstructions?: string;
  lore?: string;
  greeting?: string;
  examples?: string;
}): string {
  const core: string[] = [];
  if (options.name) core.push(`角色名称：${options.name}`);
  if (options.description) core.push(`### 角色设定\n${options.description}`);
  if (options.personality) core.push(`### 性格特征\n${options.personality}`);
  if (options.scenario) core.push(`### 场景与背景\n${options.scenario}`);
  if (options.playInstructions) core.push(`### 扮演要求\n${options.playInstructions}`);
  if (options.greeting) core.push(`### 开场白参考\n${options.greeting}`);

  const extras: string[] = [];
  if (options.lore) extras.push(`### 世界观与常驻设定\n${options.lore}`);
  if (options.examples) extras.push(`### 对话示例\n${options.examples}`);

  const full = [...core, ...extras].join("\n\n").trim();
  if (full.length <= maxPersonaLength) return full;

  const coreOnly = core.join("\n\n").trim();
  if (coreOnly.length >= maxPersonaLength) return coreOnly.slice(0, maxPersonaLength).trim();

  let current = coreOnly;
  for (const extra of extras) {
    const remaining = maxPersonaLength - current.length - 2;
    if (remaining <= 40) break;
    current = `${current}\n\n${extra.slice(0, remaining).trim()}`;
  }
  return current.slice(0, maxPersonaLength).trim();
}

function parseJsonCardObject(root: JsonRecord, fromPngKeyword?: "ccv3" | "chara"): ParsedCharacterCard {
  const spec = cleanString(root.spec).toLowerCase();
  const data = recordOf(root.data) ?? recordOf(root.character) ?? root;
  const pick = (...keys: string[]): string => {
    for (const key of keys) {
      const fromData = cleanString(data[key]);
      if (fromData) return fromData;
      const fromRoot = cleanString(root[key]);
      if (fromRoot) return fromRoot;
    }
    return "";
  };

  const personaObj = recordOf(data.persona) ?? recordOf(root.persona);
  const agnaiPersona = personaObj
    ? [cleanString(personaObj.description), cleanString(personaObj.kind)].filter(Boolean).join("\n")
    : "";

  const name = cleanName(pick("nickname", "name", "char_name", "character_name", "title"));
  const description = pick("description", "char_persona", "persona", "bio", "background", "prompt") || agnaiPersona;
  const personality = pick("personality", "traits", "character");
  const scenario = pick("scenario", "world_scenario", "context", "setting");
  const greeting = pick("first_mes", "char_greeting", "greeting", "firstMessage") || undefined;
  const examples = pick("mes_example", "example_dialogue", "sampleChat", "definition", "examples");
  const systemPrompt = stripOriginalMacro(pick("system_prompt", "systemPrompt", "instructions"));
  const postHistory = stripOriginalMacro(pick("post_history_instructions", "postHistoryInstructions", "jailbreak"));
  const playInstructions = [systemPrompt, postHistory].filter(Boolean).join("\n\n");
  const lore = extractConstantLore(data.character_book ?? root.character_book ?? data.lorebook ?? root.lorebook);
  const alternateGreetings = stringList(data.alternate_greetings ?? root.alternate_greetings ?? data.alternateGreetings ?? root.alternateGreetings);

  const hasStandardFields = Boolean(
    spec === "chara_card_v3"
      || spec === "chara_card_v2"
      || pick("first_mes", "mes_example", "char_persona", "char_greeting", "system_prompt", "post_history_instructions")
      || (name && (description || personality || scenario || greeting)),
  );

  let persona = assembleSections({
    name,
    description,
    personality,
    scenario,
    playInstructions,
    lore,
    greeting,
    examples,
  });

  if (!persona) {
    throw new Error("角色卡 JSON 中未找到有效的角色设定字段（如 name、description、personality、first_mes）");
  }

  let format: CharacterCardFormat = "jsonCustom";
  if (fromPngKeyword === "ccv3") format = "pngV3";
  else if (fromPngKeyword === "chara") format = spec === "chara_card_v3" ? "pngV3" : "pngV2";
  else if (spec === "chara_card_v3") format = "jsonV3";
  else if (spec === "chara_card_v2") format = "jsonV2";
  else if (hasStandardFields) format = "jsonV1";

  return {
    ...(name ? { name } : {}),
    persona,
    ...(greeting ? { greeting } : {}),
    ...(alternateGreetings.length ? { alternateGreetings } : {}),
    format,
  };
}

function extractTextCardName(text: string): string | undefined {
  const lines = text.split("\n").map(line => line.trim()).filter(Boolean).slice(0, 10);
  for (const line of lines) {
    const kv = /^(?:[-*]\s*)?(?:\*\*)?(?:角色(?:名称|名)?|姓名|名字|人物(?:名称|名)?|人设(?:名称|名)?|名称|name|character(?:\s*name)?)(?:\*\*)?\s*[:：]\s*(.+)$/i.exec(line);
    if (kv?.[1]) {
      const candidate = cleanName(kv[1].replace(/^[*`"「『【]+|[*`"」』】]+$/g, ""));
      if (candidate) return candidate;
    }
  }
  const firstHeading = /^#{1,3}\s+(.+)$/.exec(lines[0] ?? "");
  if (firstHeading?.[1]) {
    const rawHeading = firstHeading[1].replace(/^[*`"「『【]+|[*`"」』】]+$/g, "").trim();
    if (!/^(?:角色(?:卡|设定|人设)|人物(?:卡|设定)|人设(?:卡|设定)?|character\s*card|persona)$/i.test(rawHeading)) {
      return cleanName(rawHeading);
    }
  }
  return undefined;
}

export function replaceCardMacros(
  text: string,
  options: { charName?: string; userName?: string } = {},
): string {
  const charName = options.charName?.trim() || "Coda";
  const userName = options.userName?.trim() || "主人";
  return text
    .replace(/\{\{\/\/[\s\S]*?\}\}/g, "")
    .replace(/<START>/gi, "---")
    .replace(/\{\{\s*char\s*\}\}|<BOT>/gi, () => charName)
    .replace(/\{\{\s*user\s*\}\}|<USER>/gi, () => userName)
    .replace(/\{\{\s*random\s*:\s*([^{}]+)\}\}/gi, (_match, choices: string) => {
      const first = choices.split(",")[0]?.trim();
      return first || "";
    });
}

export async function parseCharacterCard(
  input: string | Uint8Array,
  fileName?: string,
  inflate: Inflate = decompressBytes,
): Promise<ParsedCharacterCard> {
  const lowerName = fileName?.toLowerCase().trim() ?? "";
  if (input instanceof Uint8Array) {
    if (input.byteLength > maxCharacterCardBytes) {
      throw new Error("角色卡文件不能超过 20MB");
    }
    if (isPngBytes(input) || lowerName.endsWith(".png")) {
      const { keyword, jsonText } = await extractPngCardPayload(input, inflate);
      let parsedJson: unknown;
      try {
        parsedJson = JSON.parse(jsonText);
      } catch {
        throw new Error("PNG 角色卡内的 JSON 数据损坏，无法解析");
      }
      const root = recordOf(parsedJson);
      if (!root) throw new Error("PNG 角色卡内的 JSON 顶层必须是对象");
      return parseJsonCardObject(root, keyword);
    }
  }

  const text = typeof input === "string"
    ? cleanString(input)
    : cleanString(new TextDecoder("utf-8", { fatal: false }).decode(input));

  if (!text) {
    throw new Error("角色卡内容不能为空");
  }

  const isJsonFile = lowerName.endsWith(".json");
  if (isJsonFile || (text.startsWith("{") && text.endsWith("}"))) {
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(text);
    } catch (error) {
      if (isJsonFile) {
        throw new Error("JSON 角色卡格式无效，请检查文件内容", { cause: error });
      }
      parsedJson = undefined;
    }
    const root = recordOf(parsedJson);
    if (root) return parseJsonCardObject(root);
    if (isJsonFile) throw new Error("JSON 角色卡顶层必须是对象");
  }

  const name = extractTextCardName(text);
  return {
    ...(name ? { name } : {}),
    persona: text.slice(0, maxPersonaLength).trim(),
    format: "text",
  };
}
