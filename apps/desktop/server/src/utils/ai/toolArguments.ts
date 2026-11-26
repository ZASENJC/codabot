import type { AiJson, AiJsonObject } from "@coda/contracts/ai";

// 逐段生成工具参数预览。完整调用另以 finalArgs 严格解析；预览永不作为执行输入。
type Frame = { value: AiJsonObject | AiJson[]; phase: "key" | "colon" | "value" | "after"; key?: string; size: number };
const objectValue = (value: AiJson | undefined): value is AiJsonObject => value != null && typeof value === "object" && !Array.isArray(value);
const escapes: Record<string, string> = { '"': '"', "\\": "\\", "/": "/", b: "\b", f: "\f", n: "\n", r: "\r", t: "\t" };

export class ArgumentPreview {
  private frames: Frame[] = [];
  private root?: AiJson;
  private quoted?: { key: boolean; value: string; escape: string };
  private scalar = "";
  private snapshot: AiJsonObject = {};
  private credit = 0;

  private put(value: AiJson) {
    const frame = this.frames.at(-1);
    if (!frame) { this.root ??= value; return; }
    if (Array.isArray(frame.value)) { frame.value.push(value); frame.size++; }
    else if (frame.key !== undefined) {
      if (!Object.hasOwn(frame.value, frame.key)) frame.size++;
      Object.defineProperty(frame.value, frame.key, { value, writable: true, enumerable: true, configurable: true });
    } else return;
    frame.phase = "after";
  }

  private scalarValue(): AiJson | undefined {
    if (!this.scalar) return;
    if ("true".startsWith(this.scalar)) return true;
    if ("false".startsWith(this.scalar)) return false;
    if ("null".startsWith(this.scalar)) return null;
    const numeric = this.scalar.replace(/[eE][+-]?$/, "");
    if (/^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:e[+-]?\d+)?$/i.test(numeric)) return Number(numeric);
  }

  private stringChar(ch: string) {
    const token = this.quoted!;
    if (token.escape === "\\") {
      if (ch === "u") { token.escape += ch; return; }
      token.value += Object.hasOwn(escapes, ch) ? escapes[ch] : "\\" + ch;
      token.escape = ""; return;
    }
    if (token.escape) {
      if (/[\da-f]/i.test(ch)) {
        token.escape += ch;
        if (token.escape.length === 6) { token.value += String.fromCharCode(parseInt(token.escape.slice(2), 16)); token.escape = ""; }
        return;
      }
      token.value += token.escape; token.escape = "";
    }
    if (ch === "\\") { token.escape = ch; return; }
    if (ch !== '"') { token.value += ch; return; }
    if (token.key) { const frame = this.frames.at(-1)!; frame.key = token.value; frame.phase = "colon"; }
    else this.put(token.value);
    this.quoted = undefined;
  }

  append(delta: string): AiJsonObject {
    this.credit += 256 + delta.length * 8;
    for (const ch of delta) {
      if (this.quoted) { this.stringChar(ch); continue; }
      if (this.scalar) {
        if (!/[\s,:{}[\]"]/.test(ch)) { this.scalar += ch; continue; }
        const value = this.scalarValue(); this.scalar = "";
        if (value !== undefined) this.put(value);
      }
      const frame = this.frames.at(-1);
      if (!frame && this.root !== undefined) break;
      switch (ch) {
        case "{": case "[": {
          const value = ch === "{" ? {} : [];
          this.put(value); this.frames.push({ value, phase: ch === "{" ? "key" : "value", size: 0 }); break;
        }
        case "}": case "]": this.frames.pop(); break;
        case ":": if (frame?.phase === "colon") frame.phase = "value"; break;
        case ",": if (frame) frame.phase = Array.isArray(frame.value) ? "value" : "key"; break;
        case '"': this.quoted = { key: !!frame && !Array.isArray(frame.value) && ["key", "after"].includes(frame.phase), value: "", escape: "" }; break;
        default: if (ch.trim()) this.scalar = ch;
      }
    }
    return this.copyPreview();
  }

  private copyPreview(): AiJsonObject {
    // 已闭合的子树只读。复制未闭合路径的容器，使前一个事件的参数快照保持稳定。
    if (!this.frames.length) return objectValue(this.root) ? this.root : {};
    const cost = this.frames.reduce((sum, frame) => sum + frame.size + 1, 0);
    if (cost > this.credit) return this.snapshot;
    this.credit -= cost;
    let child: AiJson | undefined = this.quoted && !this.quoted.key ? this.quoted.value : this.scalarValue();
    for (let i = this.frames.length - 1; i >= 0; i--) {
      const frame = this.frames[i]!, nested = i < this.frames.length - 1;
      if (Array.isArray(frame.value)) {
        const copy: AiJson[] = [...frame.value];
        if (child !== undefined) copy[nested ? copy.length - 1 : copy.length] = child;
        child = copy;
      } else {
        child = child !== undefined && frame.key !== undefined ? { ...frame.value, [frame.key]: child } : { ...frame.value };
      }
    }
    this.snapshot = objectValue(child) ? child : {};
    return this.snapshot;
  }
}
