import { repairStrings } from "./driverContext";

const messageEvents = new Set(["message_start", "content_block_start", "content_block_delta", "content_block_stop", "message_delta", "message_stop"]);

// Messages 在空行处分帧，最后一帧也可在 EOF 结束；UTF-8 字符和 CRLF 均可能跨网络分片。
async function* lines(body: ReadableStream<Uint8Array>, signal: AbortSignal): AsyncGenerator<string> {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let buffer = "", skipLf = false;
  try {
    while (true) {
      if (signal.aborted) throw new Error("Request was aborted");
      const { value, done } = await reader.read();
      const text = decoder.decode(value, { stream: !done });
      let start = skipLf && text.startsWith("\n") ? 1 : 0;
      if (text.length) skipLf = false;
      for (let i = start; i < text.length; i++) {
        if (text[i] !== "\r" && text[i] !== "\n") continue;
        yield buffer + text.slice(start, i);
        buffer = "";
        if (text[i] === "\r") {
          if (text[i + 1] === "\n") i++;
          else if (i + 1 === text.length) skipLf = true;
        }
        start = i + 1;
      }
      buffer += text.slice(start);
      if (done) break;
    }
    if (buffer.length) yield buffer;
    yield "";
  } finally {
    void reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

export async function* messagesFrames(response: Response, signal: AbortSignal): AsyncGenerator<Record<string, unknown>> {
  if (!response.body) throw new Error("Attempted to iterate over an Anthropic response with no body");
  let name = "", data: string[] = [], raw: string[] = [];
  for await (const line of lines(response.body, signal)) {
    if (line) {
      raw.push(line);
      const colon = line.indexOf(":"), field = colon < 0 ? line : line.slice(0, colon);
      const value = colon < 0 ? "" : line.slice(colon + 1).replace(/^ /, "");
      if (field === "event") name = value;
      if (field === "data") data.push(value);
      continue;
    }
    if (name === "error") throw new Error(data.join("\n"));
    if (messageEvents.has(name)) {
      const text = data.join("\n");
      try { yield JSON.parse(repairStrings(text)); }
      catch (error) { throw new Error(`Could not parse Anthropic SSE event ${name}: ${error instanceof Error ? error.message : String(error)}; data=${text}; raw=${raw.join("\\n")}`); }
    }
    name = ""; data = []; raw = [];
  }
}
