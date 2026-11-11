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
  const shellPath = process.platform === "win32" ? process.env.CODA_SHELL_JOB : undefined;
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
    description: `在当前 Coda 的默认工作区目录运行 Bash 命令（未绑定外部文件夹时为 ~/.coda/cd-<uuid>，同级 ../shared 为共享目录；已绑定文件夹工作区时默认在该工作区内运行），返回标准输出和标准错误。timeout 是整条命令的时限（秒），最长 ${maxTimeout} 秒；省略时允许持续输出的任务继续运行，连续 ${idleTimeout} 秒无输出或达到 ${maxTimeout} 秒时停止。`,
    promptSnippet: "在当前 Coda 的工作区运行 bash 命令（查看、搜索、统计文件，或主人允许后运行脚本与程序）。",
    promptGuidelines: [
      "是否弹授权卡由主人选的权限模式决定：自动模式下删除、提权、对外发送、安装软件、接触凭据、写到工作区以外，以及运行内联代码（python -c、node -e、PowerShell 命令等）才问；要跑一段代码时先用 write 写成脚本文件再运行。每次询问模式下只有只读且只涉及工作区路径的命令直接执行。会尽力拦截格式化磁盘、删除根目录和主目录等破坏性命令；删除目标含变量或无法静态确定时，即使完全访问也要逐次确认。这是命令审查，不是操作系统沙箱。",
      "读写文件优先用 read、write、edit；bash 用来搜索、统计、批量处理和运行程序。不运行交互式命令或常驻进程。",
      "探索性问题先用几秒钟的定向查询检查最可能直接回答问题的候选。为各项探测设置独立的短时限，慢项可以跳过。不要先做全量盘点再逐层重复检查。只有用户要求完整结果，或现有证据不足时，才扩大范围。按实际测得的数据回答，标明估算或未查的部分。",
      "耗时任务分步输出可用结果。预计长时间无输出时显式指定 timeout。结合工具返回的实际耗时决定是否继续，复用已经完成的结果。",
      "连服务器直接用主人给的名字当本机 SSH 别名（~/.ssh/config 里的 Host）：ssh -o BatchMode=yes -o ConnectTimeout=10 <名字> '<命令>'，连不上再看 ~/.ssh/config 或问主人。不要让主人发密码或私钥。",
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
