import { join } from "node:path";
import { realpath, stat } from "@coda/file";
import { getActiveAgentSession } from "@/agent";
import { botHomeDirectory } from "@/utils/workspace";
import { translateError } from "@/lib/i18n";
import { botHome, forgetBot, nextRunAt, readBotRegistry, runBotTurn, updateBotRegistry, type BotTimer } from "@/utils/bot";

// 例行任务调度：由启动入口在数据目录就绪后调用，不在 createApp() 中启动。
// ACT: 30 秒检查一次、串行执行，同一时刻只跑一个例行任务；需要并发时再按 bot 分队列。
const checkInterval = 30000;
const busyRetry = 60000;
let handle: ReturnType<typeof setInterval> | undefined;
let checking = false;

export function startBotScheduler() {
  if (handle) return;
  handle = setInterval(() => void check(), checkInterval);
  void check();
}

export function stopBotScheduler() {
  clearInterval(handle);
  handle = undefined;
}

async function check() {
  if (checking) return;
  checking = true;
  try {
    const registry = await readBotRegistry(botHomeDirectory());
    const due = Object.entries(registry.bots).flatMap(([file, meta]) => meta.timers.filter(isDue).map(timer => ({ file, id: timer.id })));
    for (const { file, id } of due) await fire(file, id);
  } catch (error) {
    console.error("例行任务调度失败：", error);
  } finally {
    checking = false;
  }
}

const isDue = (timer: BotTimer) => timer.enabled && !!timer.nextRunAt && Date.parse(timer.nextRunAt) <= Date.now();
const retryAt = () => new Date(Date.now() + busyRetry).toISOString();

function patchTimer(home: string, file: string, id: string, patch: (timer: BotTimer) => Partial<BotTimer>) {
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file];
    if (meta) meta.timers = meta.timers.map(timer => timer.id === id ? { ...timer, ...patch(timer) } : timer);
  });
}

// 在登记队列里重新核对并领取：排队期间任务可能已被删除、暂停或改期，按领取时的最新配置执行。
// 会话正在回复时只推迟，不记为执行过；领取后先记下执行时间并排好下一次，进程中途退出也不会反复触发同一次。
function claimTimer(home: string, file: string, id: string, path: string) {
  return updateBotRegistry(home, registry => {
    const meta = registry.bots[file];
    const timer = meta?.timers.find(item => item.id === id);
    if (!meta || !timer || !isDue(timer)) return undefined;
    const busy = Boolean(getActiveAgentSession(path));
    const lastRunAt = new Date().toISOString();
    const next = busy ? { ...timer, nextRunAt: retryAt() } : { ...timer, lastRunAt, lastError: undefined, nextRunAt: nextRunAt({ ...timer, lastRunAt }) };
    meta.timers = meta.timers.map(item => item.id === id ? next : item);
    return busy ? undefined : { timer, lastRunAt };
  });
}

async function fire(file: string, id: string) {
  const home = await botHome();
  const path = join(home, ".agent", "sessions", file);
  const exists = await stat(path).then(info => info.isFile(), (error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return false;
    throw error;
  });
  if (!exists) {
    await updateBotRegistry(home, registry => forgetBot(registry, file));
    return;
  }
  const claim = await claimTimer(home, file, id, path);
  if (!claim) return;
  const { timer, lastRunAt } = claim;
  try {
    await runBotTurn(home, file, { kind: "timer", name: timer.title, content: timer.prompt, monitor: timer.schedule.kind === "interval" }, {
      modelId: timer.modelId, localClient: timer.localClient,
      // ACT: 后台没有请求上下文，只按真实路径解析；打开 Work 的目标仍须在最近项目中（见 harness）。
      resolveDirectory: directory => realpath(directory),
    });
  } catch (error) {
    // 只有这次领取之后没被主人改过时才回写；会话被占用（EBUSY）说明还没开始执行，恢复原执行记录并稍后重试，其他失败不自动重发。
    const busy = (error as { code?: string }).code === "EBUSY";
    const message = (error instanceof Error ? translateError(error) : String(error)).slice(0, 500);
    await patchTimer(home, file, id, current => current.lastRunAt !== lastRunAt ? {}
      : busy ? { lastRunAt: timer.lastRunAt, lastError: timer.lastError, nextRunAt: current.enabled ? retryAt() : undefined }
        : { lastError: message });
  }
}
