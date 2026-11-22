import { createHash } from "node:crypto";
import { dirname, join } from "node:path";
import { mkdir, readdir, rm, stat } from "@coda/file";
import { SessionManager } from "@earendil-works/pi-coding-agent";
import { getActiveAgentSession } from "@/agent/runtime/sessions";
import { withWorkspaceFileLock, writeWorkspaceFile } from "@/utils/workspace/files";

// 群聊不串台（docs/memoryAndContext.md）：成员在群里的回合跑在“（成员，群）”专属的线程会话里，
// 不带它和主人的单聊；线程放在 sessions/groups/<群>/ 下，listBots 只读顶层会话，卡牌栏里看不到。
// 通过 QQ 连接的后台会话放在 sessions/qq/<bot>/ 下，聊天正文不进入 Coda 主会话上下文，触发对话时仅在主会话记一条提示条。
// 受限设备（设备互联、Web 接力）的回合放在 sessions/devices/<botFile>，与主人会话完全隔离，也不进入顶层列表。
const threadDirectory = "groups";
const qqThreadDirectory = "qq";
const restrictedThreadDirectory = "devices";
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

// 受限设备的独立会话相对 sessions 目录的路径。只由服务端按请求来源选择，客户端不能指定。
export function restrictedThreadName(botFile: string) {
  return `${restrictedThreadDirectory}/${botFile}`;
}

// 没有设备线程时先建好会话头；返回相对 sessions 目录的路径，供 run/会话读取直接使用。
export async function ensureRestrictedThread(home: string, botFile: string) {
  const relative = restrictedThreadName(botFile);
  const path = join(sessionsDirectory(home), relative);
  const exists = await stat(path).then(() => true, (error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return false; throw error; });
  if (!exists) {
    await mkdir(dirname(path), { recursive: true });
    const history = SessionManager.open(path, dirname(path), home);
    history.appendCustomEntry("codaRestrictedThread", { bot: botFile });
    history.appendSessionInfo("受限设备对话");
    await writeWorkspaceFile(path, [history.getHeader(), ...history.getEntries()].map(entry => JSON.stringify(entry)).join("\n") + "\n", true)
      .catch((error: NodeJS.ErrnoException) => { if (error.code !== "EEXIST") throw error; });
  }
  return relative;
}

// 返回 QQ 外部连接后台会话相对 sessions 目录的路径：隔离在 sessions/qq/<bot>/ 下，聊天正文不进 Coda 主会话上下文。
// 主人和其他人的回合分开存：主人的线程里可能有工具读到的私有内容，其他人（guest）只用自己的线程；修复前已有的线程归主人。
export async function ensureQqThread(
  home: string,
  botFile: string,
  pluginName: "qqOfficial",
  chatType: string,
  targetId: string,
  guest = false,
) {
  const hash = createHash("sha256").update(`${pluginName}:${chatType}:${targetId}${guest ? ":guest" : ""}`).digest("hex").slice(0, 16);
  const fileName = `${pluginName}-${hash}.jsonl`;
  const path = join(qqBotDirectory(home, botFile), fileName);
  const exists = await stat(path).then(() => true, (error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return false;
    throw error;
  });
  if (!exists) {
    await mkdir(dirname(path), { recursive: true });
    const history = SessionManager.open(path, dirname(path), home);
    history.appendCustomEntry("codaQqThread", { bot: botFile, pluginName, chatType, targetId, ...(guest ? { guest: true } : {}) });
    history.appendSessionInfo(`QQ(${pluginName}:${chatType}:${targetId.slice(0, 24)}${guest ? ":guest" : ""})`);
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

// （成员，群）线程会话的绝对路径，用于找到成员正在运行的群聊回合。
export function groupThreadPath(home: string, group: string, member: string) {
  return join(groupDirectory(home, group), member);
}

// 返回线程会话相对 sessions 目录的路径，没有时先建好会话头（与 createAgentConversation 一样先落盘，run 才能打开）。
export async function ensureGroupThread(home: string, group: { file: string; name: string }, member: string) {
  const path = groupThreadPath(home, group.file, member);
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

async function appendReport(home: string, member: string, report: GroupReport) {
  const path = join(sessionsDirectory(home), member);
  await withWorkspaceFileLock([path], () => {
    const shown = `请求：${clip(report.request, reportLimits.request)}\n我的回复：${clip(report.reply, reportLimits.reply) || "（没有回复正文）"}`;
    // 交给模型的正文多一句怎么查原文；页面只显示请求与回复（details.content）。
    const content = `【我在群聊 ${JSON.stringify(report.group)} 里被叫到】\n${shown}\n需要群里的完整内容时，用 readBotChat 读取这个群（file: ${report.groupFile}）。`;
    SessionManager.open(path, dirname(path), home).appendCustomMessageEntry("codaGroupReport", content, true, {
      group: report.group, groupFile: report.groupFile, content: shown,
    });
  });
}

// 回合结束后在成员的单聊里插一条报告。单聊正忙（正在回复）时不能在回复中间插入，排队每 2 秒重试，空闲后写入。
// ACT: 队列只在内存里，进程退出时还没写入的报告丢失（群聊会话里仍有原文）；需要可靠投递时改为写进登记。
export function reportGroupTurn(home: string, member: string, report: GroupReport) {
  const attempt = async () => {
    try { await appendReport(home, member, report); } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code === "EBUSY") { setTimeout(() => void attempt(), reportRetryMs); return; }
      if (code === "ENOENT") return;
      console.error("写入群聊报告失败", error);
    }
  };
  void attempt();
}

type QqTurnNotice = { label: string; suffix?: string };

async function appendQqNotice(home: string, botFile: string, notice: QqTurnNotice) {
  const label = clip(notice.label, 60);
  if (!label) return true;
  const suffix = notice.suffix ? clip(notice.suffix, 80) : "";
  const path = join(sessionsDirectory(home), botFile);
  if (getActiveAgentSession(path)) return false;
  return await withWorkspaceFileLock([path], () => {
    SessionManager.open(path, dirname(path), home).appendCustomEntry("codaNotice", {
      label,
      ...(suffix ? { suffix } : {}),
    });
    return true;
  });
}

// 绑定的 QQ 触发对话时，在对应 Coda 主会话追加一条仅界面展示的提示条（普通 custom 条目，不进模型上下文）。
// 主会话正在回复时排队等空闲再写入，避免插在同轮多步消息中间拆散工具调用合并。
export function reportQqTurn(home: string, botFile: string, notice: QqTurnNotice) {
  const attempt = async () => {
    try {
      if (!(await appendQqNotice(home, botFile, notice))) setTimeout(() => void attempt(), reportRetryMs);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code === "EBUSY") { setTimeout(() => void attempt(), reportRetryMs); return; }
      if (code === "ENOENT") return;
      console.error("写入 QQ 触发提示失败", error);
    }
  };
  void attempt();
}

// 删除群聊时删掉它的所有线程；删除单个 Coda 时删掉它在各个群里的线程以及隐藏的 QQ 线程。正在运行的线程持有文件锁，删除返回 409。
export async function removeGroupThreads(home: string, file: string) {
  const root = join(sessionsDirectory(home), threadDirectory);
  const groups = await readdir(root).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return [] as string[]; throw error; });
  const targets = [
    ...groups.filter(group => `${group}.jsonl` === file).map(group => join(root, group)),
    ...groups.map(group => join(root, group, file)),
    qqBotDirectory(home, file),
    join(sessionsDirectory(home), restrictedThreadDirectory, file),
  ];
  await withWorkspaceFileLock(targets, async () => {
    await Promise.all(targets.map(path => rm(path, { recursive: true, force: true })));
  });
}
