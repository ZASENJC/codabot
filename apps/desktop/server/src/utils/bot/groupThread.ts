import { createHash } from "node:crypto";
import { dirname, join } from "node:path";
import { mkdir, readdir, rm, stat } from "@coda/file";
import { SessionManager } from "@earendil-works/pi-coding-agent";
import { getActiveAgentSession } from "@/agent/runtime/sessions";
import { lockWorkspaceFiles, writeWorkspaceFile } from "@/utils/workspace/files";

// 群聊不串台（docs/memoryAndContext.md）：成员在群里的回合跑在“（成员，群）”专属的线程会话里，
// 不带它和主人的单聊；线程放在 sessions/groups/<群>/ 下，listBots 只读顶层会话，卡牌栏里看不到。
// 通过 QQ 连接的后台会话放在 sessions/qq/<bot>/ 下，聊天正文不进入 Coda 主会话上下文，触发对话时仅在主会话记一条提示条。
const threadDirectory = "groups";
const qqThreadDirectory = "qq";
const reportRetryMs = 2000;
const reportLimits = { request: 300, reply: 600 };

function sessionsDirectory(home: string) {
  return join(home, ".agent", "sessions");
}

function groupDirectory(home: string, group: string) {
  return join(sessionsDirectory(home), threadDirectory, group.replace(/\.jsonl$/, ""));
}

function qqBotDirectory(home: string, botFile: string) {
  return join(sessionsDirectory(home), qqThreadDirectory, botFile.replace(/\.jsonl$/, ""));
}

// 返回 QQ 外部连接后台会话相对 sessions 目录的路径：隔离在 sessions/qq/<bot>/ 下，聊天正文不进 Coda 主会话上下文。
export async function ensureQqThread(
  home: string,
  botFile: string,
  pluginName: "qqOfficial" | "qqOnebot",
  chatType: string,
  targetId: string,
) {
  const hash = createHash("sha256").update(`${pluginName}:${chatType}:${targetId}`).digest("hex").slice(0, 16);
  const fileName = `${pluginName}-${hash}.jsonl`;
  const path = join(qqBotDirectory(home, botFile), fileName);
  const exists = await stat(path).then(() => true, (error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return false;
    throw error;
  });
  if (!exists) {
    await mkdir(dirname(path), { recursive: true });
    const history = SessionManager.open(path, dirname(path), home);
    history.appendCustomEntry("codaQqThread", { bot: botFile, pluginName, chatType, targetId });
    history.appendSessionInfo(`QQ(${pluginName}:${chatType}:${targetId.slice(0, 24)})`);
    await writeWorkspaceFile(
      path,
      [history.getHeader(), ...history.getEntries()].map(entry => JSON.stringify(entry)).join("\n") + "\n",
      true,
    ).catch((error: NodeJS.ErrnoException) => {
      if (error.code !== "EEXIST") throw error;
    });
  }
  return `${qqThreadDirectory}/${botFile.replace(/\.jsonl$/, "")}/${fileName}`;
}

// 返回线程会话相对 sessions 目录的路径，没有时先建好会话头（与 createAgentConversation 一样先落盘，run 才能打开）。
export async function ensureGroupThread(home: string, group: { file: string; name: string }, member: string) {
  const path = join(groupDirectory(home, group.file), member);
  const exists = await stat(path).then(() => true, (error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return false; throw error; });
  if (!exists) {
    await mkdir(dirname(path), { recursive: true });
    const history = SessionManager.open(path, dirname(path), home);
    history.appendCustomEntry("codaGroupThread", { group: group.file, member });
    history.appendSessionInfo(`群聊「${group.name}」`);
    await writeWorkspaceFile(path, [history.getHeader(), ...history.getEntries()].map(entry => JSON.stringify(entry)).join("\n") + "\n", true)
      .catch((error: NodeJS.ErrnoException) => { if (error.code !== "EEXIST") throw error; });
  }
  return `${threadDirectory}/${group.file.replace(/\.jsonl$/, "")}/${member}`;
}

type GroupReport = { group: string; groupFile: string; request: string; reply: string };

function clip(text: string, length: number) {
  const value = text.replace(/\s+/g, " ").trim();
  return value.length > length ? `${value.slice(0, length)}…` : value;
}

function appendReport(home: string, member: string, report: GroupReport) {
  const path = join(sessionsDirectory(home), member);
  const release = lockWorkspaceFiles([path]);
  try {
    const shown = `请求：${clip(report.request, reportLimits.request)}\n我的回复：${clip(report.reply, reportLimits.reply) || "（没有回复正文）"}`;
    // 交给模型的正文多一句怎么查原文；页面只显示请求与回复（details.content）。
    const content = `【我在群聊 ${JSON.stringify(report.group)} 里被叫到】\n${shown}\n需要群里的完整内容时，用 readBotChat 读取这个群（file: ${report.groupFile}）。`;
    SessionManager.open(path, dirname(path), home).appendCustomMessageEntry("codaGroupReport", content, true, {
      group: report.group, groupFile: report.groupFile, content: shown,
    });
  } finally { release(); }
}

// 回合结束后在成员的单聊里插一条报告。单聊正忙（正在回复）时不能在回复中间插入，排队每 2 秒重试，空闲后写入。
// ACT: 队列只在内存里，进程退出时还没写入的报告丢失（群聊会话里仍有原文）；需要可靠投递时改为写进登记。
export function reportGroupTurn(home: string, member: string, report: GroupReport) {
  const attempt = () => {
    try { appendReport(home, member, report); } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code === "EBUSY") { setTimeout(attempt, reportRetryMs); return; }
      if (code === "ENOENT") return;
      console.error("写入群聊报告失败", error);
    }
  };
  attempt();
}

type QqTurnNotice = { label: string; suffix?: string };

function appendQqNotice(home: string, botFile: string, notice: QqTurnNotice) {
  const label = clip(notice.label, 60);
  if (!label) return true;
  const suffix = notice.suffix ? clip(notice.suffix, 80) : "";
  const path = join(sessionsDirectory(home), botFile);
  if (getActiveAgentSession(path)) return false;
  const release = lockWorkspaceFiles([path]);
  try {
    SessionManager.open(path, dirname(path), home).appendCustomEntry("codaNotice", {
      label,
      ...(suffix ? { suffix } : {}),
    });
    return true;
  } finally { release(); }
}

// 绑定的 QQ 触发对话时，在对应 Coda 主会话追加一条仅界面展示的提示条（普通 custom 条目，不进模型上下文）。
// 主会话正在回复时排队等空闲再写入，避免插在同轮多步消息中间拆散工具调用合并。
export function reportQqTurn(home: string, botFile: string, notice: QqTurnNotice) {
  const attempt = () => {
    try {
      if (!appendQqNotice(home, botFile, notice)) setTimeout(attempt, reportRetryMs);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code === "EBUSY") { setTimeout(attempt, reportRetryMs); return; }
      if (code === "ENOENT") return;
      console.error("写入 QQ 触发提示失败", error);
    }
  };
  attempt();
}

// 删除群聊时删掉它的所有线程；删除单个 Coda 时删掉它在各个群里的线程以及隐藏的 QQ 线程。正在运行的线程持有文件锁，删除返回 409。
export async function removeGroupThreads(home: string, file: string) {
  const root = join(sessionsDirectory(home), threadDirectory);
  const groups = await readdir(root).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return [] as string[]; throw error; });
  const targets = [
    ...groups.filter(group => `${group}.jsonl` === file).map(group => join(root, group)),
    ...groups.map(group => join(root, group, file)),
    qqBotDirectory(home, file),
  ];
  const release = lockWorkspaceFiles(targets);
  try {
    await Promise.all(targets.map(path => rm(path, { recursive: true, force: true })));
  } finally { release(); }
}
