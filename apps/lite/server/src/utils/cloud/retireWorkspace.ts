import type { CloudDatabase } from "@/utils/cloud/database";
import type { createCloudObjects } from "@/utils/cloud/objectStorage";

type WorkspaceObject = { objectId: string; userId: string; projectId: string };

// 线上 Web 的工程改为浏览器本地文件夹后，R2 工作区下线：启动时删除遗留的工作区对象，再删表并把库版本升到 11。
// 对象删除失败时抛出并阻止启动，表保留，下次启动继续清理，不会留下无记录可查的对象。
export async function retireCloudWorkspace({ db }: CloudDatabase, objects: ReturnType<typeof createCloudObjects>) {
  if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version !== 10) return;
  const rows = db.query<WorkspaceObject, []>(
    "SELECT objectId,userId,projectId FROM workspaceFiles WHERE objectId IS NOT NULL UNION SELECT objectId,userId,projectId FROM workspaceObjects",
  ).all();
  for (const row of rows) {
    await objects.remove(objects.objectKey({ userId: row.userId, projectId: row.projectId, id: row.objectId }));
  }
  db.transaction(() => db.exec("DROP TABLE workspaceFiles; DROP TABLE workspaceObjects; PRAGMA user_version = 11;"))();
  if (rows.length) console.info(`已删除 ${rows.length} 个线上工作区遗留对象`);
}

// 曾短暂上线的“云端副本接力”（版本 12 的 sync* 表）已撤回：接力改为经中继操作在线桌面，工程文件不再上云。
// 版本 11 直接升到 13；版本 12 先删除遗留对象再删表，对象删除失败时阻止启动、下次继续。
export async function retireCloudSync({ db }: CloudDatabase, objects: ReturnType<typeof createCloudObjects>) {
  const version = db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version;
  if (version === 11) return void db.exec("PRAGMA user_version = 13;");
  if (version !== 12) return;
  const rows = db.query<WorkspaceObject, []>(
    "SELECT f.objectId,p.userId,f.projectId FROM syncFiles f JOIN syncProjects p ON p.projectId=f.projectId UNION SELECT objectId,userId,projectId FROM syncGarbage",
  ).all();
  for (const row of rows) {
    await objects.remove(objects.objectKey({ userId: row.userId, projectId: row.projectId, id: row.objectId }));
  }
  db.transaction(() => db.exec("DROP TABLE syncFiles; DROP TABLE syncGarbage; DROP TABLE syncMemory; DROP TABLE syncProjects; PRAGMA user_version = 13;"))();
  console.info(`已撤回云端副本接力，删除 ${rows.length} 个遗留对象`);
}
