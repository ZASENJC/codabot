import { createWriteStream, open, type WriteStream } from "@coda/file";
import { randomBytes } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { finished } from "node:stream/promises";
import { formatSize, maxBytes, maxLines, truncate, utf8Tail } from "./fileOutput";

export class ShellOutput {
  private decoder = new TextDecoder();
  private tail = "";
  private tailBytes = 0;
  private boundary = true;
  private raw: Buffer[] = [];
  private rawBytes = 0;
  private decodedBytes = 0;
  private newlineCount = 0;
  private lastLineBytes = 0;
  private stream?: WriteStream;
  private closed?: Promise<void>;
  private failure?: Error;
  private path?: string;

  constructor(private readonly onError: (error: Error) => void) {}

  private decode(text: string) {
    this.tail += text;
    const bytes = Buffer.byteLength(text);
    this.tailBytes += bytes;
    this.decodedBytes += bytes;
    const last = text.lastIndexOf("\n");
    this.lastLineBytes = last < 0 ? this.lastLineBytes + bytes : Buffer.byteLength(text.slice(last + 1));
    for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) this.newlineCount++;
    if (this.tailBytes > 4 * maxBytes) {
      const buffer = Buffer.from(this.tail);
      const keep = utf8Tail(buffer, buffer.length - 2 * maxBytes);
      this.boundary = buffer[buffer.length - keep.length - 1] === 10;
      this.tail = keep.toString(); this.tailBytes = keep.length;
    }
  }

  private get lines() { return this.newlineCount + (this.lastLineBytes ? 1 : 0); }
  private get clipped() { return this.decodedBytes > maxBytes || this.lines > maxLines; }
  private spill() {
    if (this.stream || (this.rawBytes <= maxBytes && !this.clipped)) return;
    this.path = join(tmpdir(), `pi-bash-${randomBytes(8).toString("hex")}.log`);
    this.stream = createWriteStream(this.path, { mode: 0o600, flags: "wx" });
    this.closed = finished(this.stream).catch((error: Error) => { this.failure = error; this.onError(error); });
    for (const chunk of this.raw) this.stream.write(chunk);
    this.raw = [];
  }

  append(data: Buffer) {
    this.rawBytes += data.length;
    this.decode(this.decoder.decode(data, { stream: true }));
    this.spill();
    if (this.stream) this.stream.write(data); else this.raw.push(data);
  }
  async finish() {
    this.decode(this.decoder.decode());
    this.spill();
    this.stream?.end();
    await this.closed;
    if (this.failure) throw this.failure;
  }

  snapshot() {
    const start = this.boundary ? 0 : this.tail.indexOf("\n") + 1;
    const tail = truncate(this.tail.slice(start), "tail");
    const truncation = { ...tail, totalBytes: this.decodedBytes, totalLines: this.lines, truncated: this.clipped,
      truncatedBy: this.clipped ? tail.truncatedBy ?? (this.decodedBytes > maxBytes ? "bytes" : "lines") : null };
    return { text: tail.content, truncation, details: {
      ...(this.clipped ? { truncation } : {}), ...(this.path ? { fullOutputPath: this.path } : {}),
    } };
  }

  result(empty: string) {
    const { text, truncation, details } = this.snapshot();
    if (!truncation.truncated) return { text: text || empty, details: undefined };
    const last = this.lines, first = last - truncation.outputLines + 1;
    const suffix = truncation.truncatedBy === "bytes" ? ` (${formatSize(maxBytes)} limit)` : "";
    const lines = truncation.lastLinePartial ? `last ${formatSize(truncation.outputBytes)} of line ${last} (line is ${formatSize(this.lastLineBytes)})`
      : `lines ${first}-${last} of ${last}${suffix}`;
    return { text: `${text || empty}\n\n[Showing ${lines}. Full output: ${this.path}]`, details };
  }

  async structuredOutput(): Promise<Record<string, string | boolean>> {
    if (!this.path) return { output: new TextDecoder().decode(Buffer.concat(this.raw)), truncated: false };
    const file = await open(this.path, "r");
    try {
      const half = 512 * 1024;
      if (this.rawBytes <= 2 * half) return { output: new TextDecoder().decode(await file.readFile()), truncated: false };
      const first = Buffer.alloc(half), last = Buffer.alloc(half);
      await file.read(first, 0, half, 0);
      await file.read(last, 0, half, this.rawBytes - half);
      const omission = `\n\n[... ${this.rawBytes - 2 * half} bytes omitted ...]\n\n`;
      const output = new TextDecoder().decode(first, { stream: true }) + omission + new TextDecoder().decode(utf8Tail(last, 0));
      return { output, truncated: true, full_output_path: this.path };
    } finally { await file.close(); }
  }
}
