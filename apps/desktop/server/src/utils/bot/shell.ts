import { createBashToolDefinition, getShellConfig, type ToolDefinition } from "@earendil-works/pi-coding-agent";
import { hostTools } from "@coda/bot";

// 与 Claude Code 相同：不传超时时 2 分钟，最长 10 分钟。
const defaultTimeout = 120;
const maxTimeout = 600;

// ACT: 输出只保留末尾 16000 字（pi 自带上限是 50KB）。工具输出会留在会话历史里，之后每轮都要带上；需要别的部分时让模型缩小范围重跑。
const maxOutputLength = 16000;

function clip(text: string) {
  if (text.length <= maxOutputLength) return text;
  return `[输出过长，只保留最后 ${maxOutputLength} 字；需要其他部分请用 grep、head、tail 等缩小范围后重跑]\n${text.slice(-maxOutputLength)}`;
}

// bot 的 bash：工作目录固定为 Coda 工作区，执行前经 reviewToolCall 按权限模式审查。
// Windows 需要 Git Bash，找不到时由运行时报错。
export function createShellTool(home: string): ToolDefinition {
  const shellPath = process.platform === "win32" ? process.env.CODA_SHELL_JOB : undefined;
  const tool = createBashToolDefinition(home, {
    exposeSessionEnvironment: false, shellPath,
    spawnHook: shellPath ? context => {
      const bash = getShellConfig();
      return { ...context, env: { ...context.env, CODA_JOB_BASH: bash.shell, CODA_JOB_STDIN: bash.commandTransport === "stdin" ? "1" : "0" } };
    } : undefined,
  });
  return {
    ...tool,
    name: hostTools.bash,
    label: "终端命令",
    description: `${tool.description} 工作目录是 Coda 工作区；不传 timeout 时 ${defaultTimeout} 秒超时，最长 ${maxTimeout} 秒。`,
    promptSnippet: "在 Coda 工作区运行 bash 命令（查看、搜索、统计文件，或主人允许后运行脚本与程序）。",
    promptGuidelines: [
      "是否弹授权卡由主人选的权限模式决定：自动模式下删除、提权、对外发送、安装软件、接触凭据和写到工作区以外才问；每次询问模式下只有只读且只涉及工作区相对路径的命令直接执行。格式化磁盘、删根目录这类命令在任何模式下都不会执行。",
      "读写文件优先用 read、write、edit；bash 用来搜索、统计、批量处理和运行程序。不运行交互式命令或常驻进程。",
      "查看磁盘或目录是否杂乱，用一次非递归命令取得顶层名称、条目数和空间。例如 Git Bash 查看 E 盘：ls -A1 /e | awk '{print} END {print \"entries=\" NR}'; df -h /e。按实际目标替换路径，直接使用工具给出的计数，没有计数就不报总数。仅凭名称可建议分组，不能断言内容重复或可以删除。",
      "只有主人要求统计目录容量时才按指定范围统计，不为概览用 du、递归 Get-ChildItem 或逐目录循环扫描整盘。超时后用已有结果说明范围，不延长超时重扫同一批内容。",
      "连服务器直接用主人给的名字当本机 SSH 别名（~/.ssh/config 里的 Host）：ssh -o BatchMode=yes -o ConnectTimeout=10 <名字> '<命令>'，连不上再看 ~/.ssh/config 或问主人。不要让主人发密码或私钥。",
    ],
    async execute(id, params, signal, onUpdate, ctx) {
      const { timeout = defaultTimeout, ...rest } = params as { command: string; timeout?: number };
      // 非零退出、超时与中止时，pi 把输出放在错误信息里抛出，同样截短。
      try {
        const result = await tool.execute(id, { ...rest, timeout: Math.min(Math.max(timeout, 1), maxTimeout) }, signal, onUpdate, ctx);
        return { ...result, content: result.content.map(part => part.type === "text" ? { ...part, text: clip(part.text) } : part) };
      } catch (err) {
        if (err instanceof Error && /Command timed out after [\d.]+ seconds\s*$/.test(err.message)) {
          throw new Error(`${clip(err.message)}\n命令已超时。先使用已有输出回答；还缺少必要信息时缩小范围，不要只增加超时重复扫描。`, { cause: err });
        }
        if (err instanceof Error && err.message.length > maxOutputLength) throw new Error(clip(err.message), { cause: err });
        throw err;
      }
    },
  } as ToolDefinition;
}
