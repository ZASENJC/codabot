import type { HostToolDefinition } from "@coda/agent-kernel";
import { bashDefinition } from "./fileDefinitions";
import { ShellOutput } from "./shellOutput";
import { runShell } from "./shellProcess";

export function createHostBashTool(cwd: string, shellPath?: string): HostToolDefinition {
  return {
    ...bashDefinition,
    async execute(_id, args, signal, onUpdate, ctx) {
      const { command, timeout } = args as { command: string; timeout?: number };
      const stop = new AbortController();
      const output = new ShellOutput(reason => stop.abort(reason));
      let timer: NodeJS.Timeout | undefined, dirty = false, last = 0;
      const emit = () => {
        timer = undefined;
        if (!onUpdate || !dirty) return;
        dirty = false; last = Date.now();
        const { text, details } = output.snapshot();
        onUpdate({ content: [{ type: "text", text }], details });
      };
      onUpdate?.({ content: [], details: undefined });
      const receive = (chunk: Buffer) => {
        output.append(chunk);
        if (!onUpdate) return;
        dirty = true;
        const delay = last + 100 - Date.now();
        if (delay <= 0) { clearTimeout(timer); emit(); }
        else timer ??= setTimeout(emit, delay);
      };
      const started = performance.now();
      let code: number;
      try {
        try { code = await runShell(command, ctx?.cwd || cwd, shellPath, timeout,
          signal ? AbortSignal.any([signal, stop.signal]) : stop.signal, receive); }
        finally { await output.finish(); clearTimeout(timer); emit(); }
      } catch (error) {
        if (!(error instanceof Error) || !/^Command (aborted$|timed out after )/.test(error.message)) throw error;
        const { text } = output.result("");
        throw new Error(text ? `${text}\n\n${error.message}` : error.message);
      } finally { clearTimeout(timer); }
      const { text, details } = output.result("(no output)");
      const seconds = Math.round((performance.now() - started) / 100) / 10;
      const structuredContent = { ...await output.structuredOutput(), exit_code: code, wall_time_seconds: seconds };
      return { content: [{ type: "text", text: code ? `${text}\n\nCommand exited with code ${code}` : text }],
        details, structuredContent, ...(code ? { isError: true } : {}) };
    },
  };
}
