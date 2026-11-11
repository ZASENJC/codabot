import type { D1Database } from "./bindings";
import { beijingDay } from "./report";

// 全局上限：即使有人绕过单 IP 限流批量提交，也只会占满当天的额度，不会把 issue 列表刷满。超出的反馈当天不再入库或只入库不同步。
export const dailyLimits = {
  reports: 500,
  issues: 20,
  comments: 100,
  // 过期数据清理每天只做一次，由北京时间当天第一次定时运行触发。
  cleanup: 1,
};
// 同一错误最多追加这么多条评论，之后只在 D1 里累计次数。
export const commentsPerProblem = 10;

type Counter = keyof typeof dailyLimits;

// 占用一个当天名额；已满时不占用，返回 false。
export async function reserveDaily(db: D1Database, name: Counter, now: number): Promise<boolean> {
  const row = await db.prepare(
    `INSERT INTO dailyCounters (day, name, count) VALUES (?1, ?2, 1)
     ON CONFLICT (day, name) DO UPDATE SET count = count + 1 WHERE count < ?3
     RETURNING count`,
  ).bind(beijingDay(now), name, dailyLimits[name]).first<{ count: number }>();
  return row !== null;
}

// 操作没有完成（GitHub 请求失败等）时退回名额；now 与占用时相同，保证退回到同一天。
export async function releaseDaily(db: D1Database, name: Counter, now: number): Promise<void> {
  await db.prepare("UPDATE dailyCounters SET count = count - 1 WHERE day = ?1 AND name = ?2 AND count > 0").bind(beijingDay(now), name).run();
}
