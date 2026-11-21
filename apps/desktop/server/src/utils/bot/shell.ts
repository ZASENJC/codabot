import { createBashToolDefinition, getShellConfig, type ToolDefinition } from "@earendil-works/pi-coding-agent";
import { hostTools } from "@coda/bot";

// 未指定截止时间时，以真实终端输出判断是否仍有活动；单次执行始终有总时限。
const idleTimeout = 120;
const maxTimeout = 600;

// ACT: 输出只保留末尾 16000 字（pi 自带上限是 50KB）。工具输出会留在会话历史里，之后每轮都要带上；需要别的部分时让模型缩小范围重跑。
const maxOutputLength = 16000;

function clip(text: string) {
  if (text.length <= maxOutputLength) return text;
  return `[输出过长，只保留最后 ${maxOutputLength} 字；需要其他部分请用 grep、head、tail 等缩小范围后重跑]\n${text.slice(-maxOutputLength)}`;
}

// bot 的 bash：默认在当前 Coda 的工作区（已绑定的文件夹工作区，或专属文件夹 ~/.coda/cd-<uuid>）运行，执行前经 reviewToolCall 按权限模式审查。
// Windows 需要 Git Bash，找不到时由运行时报错。
export function createShellTool(home: string | (() => string)): ToolDefinition {
  const getHome = () => typeof home === "function" ? home() : home;
  const shellPath = process.platform === "win32" || process.env.CODA_TAURI_SHELL_GROUPS ? process.env.CODA_SHELL_JOB : undefined;
  const buildBash = (directory: string) => createBashToolDefinition(directory, {
    exposeSessionEnvironment: false, shellPath,
    spawnHook: shellPath ? context => {
      const bash = getShellConfig();
      return { ...context, env: { ...context.env, CODA_JOB_BASH: bash.shell, CODA_JOB_STDIN: bash.commandTransport === "stdin" ? "1" : "0" } };
    } : undefined,
  });
  const cache = new Map<string, ReturnType<typeof buildBash>>();
  const resolveTool = (directory: string) => {
    let cached = cache.get(directory);
    if (!cached) {
      cached = buildBash(directory);
      cache.set(directory, cached);
    }
    return cached;
  };
  const initialTool = resolveTool(getHome());
  return {
    ...initialTool,
    name: hostTools.bash,
    label: "终端命令",
    description: `Execute a bash command in the current Coda's working directory (its ~/.coda/cd-<uuid> folder, with ../shared as the shared folder, or the folder the owner bound as its workspace) and return stdout and stderr. timeout is the limit for the whole command in seconds, at most ${maxTimeout}; when omitted, a command that keeps printing may continue, and it stops after ${idleTimeout} seconds without output or at ${maxTimeout} seconds. Long output is truncated. Check the exit code in every result and investigate failures before moving on.`,
    promptSnippet: "Run bash commands in this Coda's workspace (inspect, search and count files, or run scripts and programs once allowed).",
    promptGuidelines: [
      "Every command is reviewed under the owner's permission mode. In auto mode only deletion, privilege elevation, sending data out, installing software, touching credentials, writing outside the workspace, and inline code (python -c, node -e, PowerShell commands and similar) ask first; to run code, write it to a script file with write and run the file. In ask mode only read-only commands on workspace paths run directly. Known destructive commands (formatting disks, deleting the root or home folder) are blocked in every mode, and a deletion whose target contains variables or cannot be resolved statically needs confirmation every time, even with full access. This is command review, not an operating-system sandbox: if a command is rejected or blocked, report it and do not retry another way.",
      "Before any delete or move, verify that the resolved absolute target path is the intended one; never run it against a computed path you have not checked. An unset variable expands to an empty string, so guard variables in such paths with ${VAR:?}.",
      "Prefer read, write, edit, glob and grep for files; use bash for counting, batch processing and running programs. Never run interactive commands or long-lived processes.",
      "For exploratory questions, first spend a few seconds on targeted checks of the candidates most likely to answer directly, each with its own short timeout; skip slow probes. Do not inventory everything and then recheck layer by layer; widen the scope only when the user asks for complete results or the evidence is insufficient. Answer from measured data and mark estimates or unchecked parts.",
      "Make long jobs produce usable output in steps, and set timeout explicitly when a step may stay silent for long. Use the reported run time to decide whether to continue, and reuse finished results.",
      "To reach a server, use the name the owner gave as a local SSH alias (Host in ~/.ssh/config): ssh -o BatchMode=yes -o ConnectTimeout=10 <name> '<command>'; only if that fails, check ~/.ssh/config or ask the owner. Never ask the owner for passwords or private keys.",
    ],
    async execute(id, params, signal, onUpdate, ctx) {
      const activeDirectory = getHome();
      const tool = resolveTool(activeDirectory);
      const { timeout, command } = params as { command: string; timeout?: number };
      const started = performance.now();
      const idle = new AbortController();
      const idleTimer = timeout === undefined ? setTimeout(() => idle.abort(), idleTimeout * 1000) : undefined;
      const runSignal = idleTimer && signal ? AbortSignal.any([signal, idle.signal]) : idleTimer ? idle.signal : signal;
      const nextCtx = ctx && typeof ctx === "object" ? { ...ctx, cwd: activeDirectory } : ctx;
      // 非零退出、超时与中止时，pi 把输出放在错误信息里抛出，同样截短。
      try {
        const result = await tool.execute(id, { command, timeout: Math.min(Math.max(timeout ?? maxTimeout, 1), maxTimeout) }, runSignal, idleTimer ? update => {
          if (update.content.some(part => part.type === "text" && part.text.length)) idleTimer.refresh();
          onUpdate?.(update);
        } : onUpdate, nextCtx);
        const content = result.content.map(part => part.type === "text" ? { ...part, text: clip(part.text) } : part);
        const seconds = Math.floor((performance.now() - started) / 1000);
        if (seconds >= 10) content.push({ type: "text", text: `终端执行用时 ${seconds} 秒。` });
        return { ...result, content };
      } catch (err) {
        if (err instanceof Error && !signal?.aborted && (idle.signal.aborted || /Command timed out after [\d.]+ seconds\s*$/.test(err.message))) {
          const message = idle.signal.aborted ? err.message.replace(/Command aborted\s*$/, `连续 ${idleTimeout} 秒没有终端输出，已停止命令。`) : err.message;
          throw new Error(`${clip(message)}\n先核对已完成的输出和可能产生的副作用，再决定如何继续剩余工作。`, { cause: err });
        }
        if (err instanceof Error && err.message.length > maxOutputLength) throw new Error(clip(err.message), { cause: err });
        throw err;
      } finally {
        clearTimeout(idleTimer);
      }
    },
  } as ToolDefinition;
}
