import { timingSafeEqual } from "node:crypto";
import { Router } from "express";
import { z } from "zod";
import { errorFromCause } from "@/lib/responseFormat";
import conf from "@/utils/conf";
import { reloadMcpRuntime } from "@/utils/mcp/runtime";
import { invalidateWorkbenchCache } from "@/utils/workbench";
import { getCloudRelayStatus, updateCloudRelayConfig } from "./cloudRelay";
import { saveKnownProjects } from "@/utils/workspace/projects";
import { createWorkspaceFfmpeg } from "@/utils/ffmpeg";

// 与 routes/desktop/relay/config.ts 同一输入结构。
const configSchema = z.strictObject({
  autoStart: z.boolean().optional(),
  primaryWorkspace: z.boolean().optional(),
  primaryDirectory: z.string().max(4096).optional(),
});

// 与 routes/workspaces/projects/save.ts 同一输入结构。
const projectsSchema = z.strictObject({
  projects: z.array(z.strictObject({
    directory: z.string().min(1).max(4096),
    name: z.string().trim().min(1).max(200),
    projectId: z.uuid().optional(),
    lastOpenedAt: z.number().int().nonnegative(),
  })).max(500),
});

const updateAttemptSchema = z.discriminatedUnion("action", [
  z.strictObject({
    action: z.literal("set"),
    attempt: z.strictObject({
      attemptId: z.string().min(1).max(512),
      runtimeId: z.string().min(1).max(512),
      channel: z.string().min(1).max(512),
      targetVersion: z.string().min(1).max(512),
      targetHash: z.string().min(1).max(512),
      failure: z.string().max(4096).optional(),
    }),
  }),
  z.strictObject({
    action: z.literal("delete"),
    attemptId: z.string().min(1).max(512).optional(),
  }),
]);

// ACT: 原生工作区路由另经这里落盘最近项目（settings.json 的唯一写者仍是 conf）并触发缺少 FFmpeg 的安装提示；
// 原生更新与工作台路由经这里落盘 desktopUpdateAttempt 与通知刷新 MCP（N4-D 接管 settings.json 写者、N3-C/N5 接管 MCP 后删除）。
// ACT: 桌面外壳的原生路由已接管 /api/desktop/relay/*，接力状态与 cloudRelay 配置的唯一写者仍是本进程。
// 这里只给外壳进程内的受信适配器读写；N4-I 把接力收进 Rust 后整体删除。
// 配对设备与接力请求同样从回环进入本进程，来源地址不能区分身份，只认外壳本代经启动握手交付的专用令牌。
export default function nativeRelayControl(token: string) {
  const expected = Buffer.from(token);
  return Router().post("/:op", async (req, res) => {
    const provided = Buffer.from(req.get("x-coda-relay-control") ?? "");
    if (expected.length < 32 || provided.length !== expected.length || !timingSafeEqual(provided, expected)) {
      return void res.sendStatus(403);
    }
    try {
      let value: unknown;
      if (req.params.op === "status") value = getCloudRelayStatus();
      else if (req.params.op === "config") value = await updateCloudRelayConfig(configSchema.parse(req.body));
      else if (req.params.op === "projects") value = await saveKnownProjects(projectsSchema.parse(req.body).projects);
      // 缺少程序时抛出前会通知订阅页面；调用方已自行返回 424，这里的结果不使用。
      else if (req.params.op === "ffmpegRequired") value = await createWorkspaceFfmpeg(process.cwd()).then(() => null, () => null);
      else if (req.params.op === "updateAttempt") {
        const parsed = updateAttemptSchema.parse(req.body);
        if (parsed.action === "set") conf.set("desktopUpdateAttempt", parsed.attempt);
        else if (!parsed.attemptId || conf.get("desktopUpdateAttempt")?.attemptId === parsed.attemptId) conf.delete("desktopUpdateAttempt");
        value = null;
      } else if (req.params.op === "workbenchChanged") {
        invalidateWorkbenchCache();
        await reloadMcpRuntime();
        value = null;
      }
      if (value === undefined) return void res.sendStatus(404);
      res.json({ ok: true, value });
    } catch (cause) {
      const body = errorFromCause(cause);
      res.json({ ok: false, status: body.code, message: body.message, code: (body.data as { code?: string } | null)?.code });
    }
  });
}
