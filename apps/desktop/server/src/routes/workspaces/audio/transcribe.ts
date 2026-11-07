import { Router } from "express";
import { z } from "zod";
import { lstat } from "@coda/file";
import type { DesktopRuntime } from "@coda/contracts/desktop";
import { validateFields } from "@/lib/middleware";
import { success } from "@/lib/responseFormat";
import u from "@/utils";

const fields = {
  directory: z.string().min(1).max(4096),
  path: z.string().min(1).max(4096),
  lang: z.string().regex(/^[a-zA-Z]{2,3}(?:-[a-zA-Z0-9]{2,8})*$/).max(40).optional(),
};

export default Router().post("/", validateFields(fields), async (req, res) => {
  const runtime = req.app.locals.desktop as DesktopRuntime | undefined;
  const { path } = await u.workspaceFile.resolveWorkspaceFile(req, req.body.directory, req.body.path);
  const file = await lstat(path);
  if (!file.isFile()) throw Object.assign(new Error("请选择支持的音频文件"), { status: 400 });
  if (!file.size || file.size > 100 * 1024 * 1024) throw Object.assign(new Error("音频不能为空且不能超过 100 MB"), { status: 413 });
  const controller = new AbortController();
  const abort = () => { if (!res.writableEnded) controller.abort(); };
  res.once("close", abort);
  req.once("aborted", abort);
  try {
    const text = await u.audioTranscription.transcribe(path, req.body.lang, controller.signal, runtime);
    if (!controller.signal.aborted) res.json(success({ text }));
  } finally {
    res.off("close", abort);
    req.off("aborted", abort);
  }
});
