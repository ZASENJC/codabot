import { createBashToolDefinition, type ToolDefinition } from "@earendil-works/pi-coding-agent";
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

// bot 的 bash：工作目录固定为当前 Coda 的专属文件夹（~/.coda/cd-<uuid>），执行前经 reviewToolCall 按权限模式审查。
// Windows 需要 Git Bash，找不到时由运行时报错。
export function createShellTool(home: string): ToolDefinition {
  const tool = createBashToolDefinition(home, { exposeSessionEnvironment: false });
  return {
    ...tool,
    name: hostTools.bash,
    label: "终端命令",
    description: `${tool.description} 工作目录是当前 Coda 的专属文件夹（~/.coda/cd-<uuid>），同级 ../shared 为共享目录；不传 timeout 时 ${defaultTimeout} 秒超时，最长 ${maxTimeout} 秒。`,
    promptSnippet: "在当前 Coda 的专属文件夹运行 bash 命令（查看、搜索、统计文件，或主人允许后运行脚本与程序）。",
    promptGuidelines: [
      "是否弹授权卡由主人选的权限模式决定：自动模式下删除、提权、对外发送、安装软件、接触凭据和写到工作区以外才问；每次询问模式下只有只读且只涉及工作区相对路径的命令直接执行。格式化磁盘、删根目录这类命令在任何模式下都不会执行。",
      "读写文件优先用 read、write、edit；bash 用来搜索、统计、批量处理和运行程序。不运行交互式命令或常驻进程。",
      "连服务器直接用主人给的名字当本机 SSH 别名（~/.ssh/config 里的 Host）：ssh -o BatchMode=yes -o ConnectTimeout=10 <名字> '<命令>'，连不上再看 ~/.ssh/config 或问主人。不要让主人发密码或私钥。",
    ],
    async execute(id, params, signal, onUpdate, ctx) {
      const { timeout = defaultTimeout, ...rest } = params as { command: string; timeout?: number };
      // 非零退出、超时与中止时，pi 把输出放在错误信息里抛出，同样截短。
      try {
        const result = await tool.execute(id, { ...rest, timeout: Math.min(Math.max(timeout, 1), maxTimeout) }, signal, onUpdate, ctx);
        return { ...result, content: result.content.map(part => part.type === "text" ? { ...part, text: clip(part.text) } : part) };
      } catch (err) {
        if (err instanceof Error && err.message.length > maxOutputLength) throw new Error(clip(err.message), { cause: err });
        throw err;
      }
    },
  } as ToolDefinition;
}
