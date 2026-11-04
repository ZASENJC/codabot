import { z } from "zod";
import type { CloudDatabase } from "@/utils/cloud/database";
import type { CloudProject, ProjectAccess, ProjectChannel, ProjectOrigin } from "@/utils/cloud/types";

export const cloudIdSchema = z.uuid();
export const projectNameSchema = z.string().trim().min(1).max(100).refine(value => !/[\u0000-\u001f]/.test(value), "项目名称不能包含控制字符");
export const projectOriginSchema = z.enum(["cloud", "desktop"]);

// 来源决定能力：desktop 工程在网页只读、设备可生产但不能改名/删除；cloud 工程沿用个人工程规则。
function allowed(origin: ProjectOrigin, access: ProjectAccess) {
  if (origin === "cloud") return true;
  if (access.action === "manage") return false;
  if (access.action === "read") return true;
  return access.channel === "device";
}

export function createCloudProjects({ db }: CloudDatabase) {
  function deny() { return Object.assign(new Error("桌面来源工程不支持此操作"), { status: 403 }); }

  function get(userId: string, projectId: string, access?: ProjectAccess) {
    const project = db.query<CloudProject, [string, string]>("SELECT id,userId,name,origin,createdAt,updatedAt FROM projects WHERE id=? AND userId=? AND deleted=0").get(projectId, userId);
    if (!project) throw Object.assign(new Error("项目不存在"), { status: 404 });
    if (access && !allowed(project.origin, access)) throw deny();
    return project;
  }

  function list(userId: string, limit: number, offset: number) {
    return db.query<Omit<CloudProject, "userId">, [string, number, number]>("SELECT id,name,origin,createdAt,updatedAt FROM projects WHERE userId=? AND deleted=0 ORDER BY updatedAt DESC,id LIMIT ? OFFSET ?").all(userId, limit, offset);
  }

  function create(userId: string, name: string, input: { id?: string; origin: ProjectOrigin; channel: ProjectChannel }) {
    // 网页只能建线上工程、设备只能建桌面工程；客户端 UUID 只用于幂等，不能提升来源。
    if (input.origin !== (input.channel === "web" ? "cloud" : "desktop")) {
      throw Object.assign(new Error("客户端不能创建此来源的工程"), { status: 403 });
    }
    return db.transaction(() => {
      if (input.id) {
        // 已占用的标识可能属于其他用户或已移除工程；一律按冲突处理，不返回对方内容。
        const previous = db.query<CloudProject & { deleted: number }, [string]>("SELECT id,userId,name,origin,deleted,createdAt,updatedAt FROM projects WHERE id=?").get(input.id);
        if (previous) {
          if (previous.userId !== userId || previous.deleted !== 0 || previous.name !== name || previous.origin !== input.origin) {
            throw Object.assign(new Error("工程标识已用于其他工程"), { status: 409 });
          }
          // 重放返回与新建相同的形状，不把内部 deleted 标记暴露给客户端。
          return { id: previous.id, userId: previous.userId, name: previous.name, origin: previous.origin, createdAt: previous.createdAt, updatedAt: previous.updatedAt };
        }
      }
      const count = db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM projects WHERE userId=? AND deleted=0").get(userId)!.count;
      // ACT: 单用户最多 1000 个项目；超过此规模再引入归档和独立的项目配额管理。
      if (count >= 1000) throw Object.assign(new Error("项目数量已达到上限"), { status: 409 });
      const project = { id: input.id ?? crypto.randomUUID(), userId, name, origin: input.origin, createdAt: Date.now(), updatedAt: Date.now() };
      db.query("INSERT INTO projects(id,userId,name,origin,createdAt,updatedAt) VALUES(?,?,?,?,?,?)").run(project.id, userId, name, project.origin, project.createdAt, project.updatedAt);
      return project;
    })();
  }

  function rename(userId: string, projectId: string, name: string, access?: ProjectAccess) {
    get(userId, projectId, access);
    db.query("UPDATE projects SET name=?,updatedAt=? WHERE id=? AND userId=?").run(name, Date.now(), projectId, userId);
    const project = get(userId, projectId);
    return { id: project.id, name: project.name, origin: project.origin, createdAt: project.createdAt, updatedAt: project.updatedAt };
  }

  function remove(userId: string, projectId: string, access?: ProjectAccess) {
    db.transaction(() => {
      get(userId, projectId, access);
      const assets = db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM assets WHERE projectId=?").get(projectId)!.count;
      const tasks = db.query<{ count: number }, [string]>("SELECT count(*) AS count FROM tasks WHERE projectId=? AND state IN ('queued','running','unknown')").get(projectId)!.count;
      const chats = db.query("SELECT id FROM chatTurns WHERE projectId=? AND state IN ('running','unknown') LIMIT 1").get(projectId);
      const aiRequests = db.query("SELECT id FROM aiRequests WHERE projectId=? AND state IN ('running','unknown') LIMIT 1").get(projectId);
      if (assets || tasks || chats || aiRequests) throw Object.assign(new Error("请先清理项目中的素材和任务记录"), { status: 409 });
      // 保留任务的原请求标识和结果，不因移除项目允许相同请求重新计费。
      db.query("UPDATE projects SET deleted=1,updatedAt=? WHERE id=? AND userId=?").run(Date.now(), projectId, userId);
    })();
  }

  return { get, list, create, rename, remove };
}
