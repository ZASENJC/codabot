import { Router } from "express";
import u from "@/utils";
import { error } from "@/lib/responseFormat";

// 定位条音乐律动的数值流：连接期间外壳抓取系统混音，断开即停止。只推频带强度与节拍，不含音频。
// /api/desktop 只对电脑本机页面开放（接力与配对设备一律拒绝）；原生 EventSource 无自定义请求头，这里用同源校验。
export default Router().get("/", (req, res) => {
  u.mcpControl.getAppOrigin(req);
  const pulse = u.desktop.getDesktopRuntime(req).musicPulse;
  if (!pulse) return res.status(409).json(error("当前系统不支持音乐律动", null, 409));
  res.set({ "Content-Type": "text/event-stream", "Cache-Control": "no-cache, no-transform", "X-Accel-Buffering": "no" });
  res.flushHeaders();
  res.write(": connected\n\n");
  const unsubscribe = pulse.subscribe(frame => {
    if (!res.destroyed) res.write(`data: ${JSON.stringify(frame)}\n\n`);
  });
  const heartbeat = setInterval(() => res.write(": keepalive\n\n"), 20000);
  const socket = req.socket;
  const close = () => {
    clearInterval(heartbeat);
    unsubscribe();
    res.off("close", close);
    socket.off("close", close);
  };
  res.once("close", close);
  socket.once("close", close);
});
