import { prefersReducedMotion, readDurationToken } from "./glowBreath";

// 设计规范 §9.4 G3 绽放：一次性时刻（任务完成、模块首次启用）从触发点放射一团淡蓝光，
// scale(0.2 → 2.4) 并淡出，--uiGlowBloom 900ms，只播一次、不循环。
// 光放在宿主内容之下、宿主底色之上；宿主是静态定位时临时改为 relative，播完还原。

const activeBlooms = new WeakMap<HTMLElement, { count: number; position: string; isolation: string }>();

export function playGlowBloom(host: HTMLElement | null | undefined, origin?: Element | null, size = 120) {
  if (!host || !host.isConnected || prefersReducedMotion() || typeof host.animate !== "function") return;
  const duration = readDurationToken(host, "--uiGlowBloom", 900);
  if (duration <= 0) return;

  const hostStyle = getComputedStyle(host);
  let state = activeBlooms.get(host);
  if (!state) {
    state = { count: 0, position: host.style.position, isolation: host.style.isolation };
    activeBlooms.set(host, state);
    if (hostStyle.position === "static") host.style.position = "relative";
    host.style.isolation = "isolate";
  }
  state.count += 1;

  const hostRect = host.getBoundingClientRect();
  const originRect = origin?.getBoundingClientRect();
  const centerX = originRect ? originRect.left + originRect.width / 2 - hostRect.left - host.clientLeft : host.clientWidth / 2;
  const centerY = originRect ? originRect.top + originRect.height / 2 - hostRect.top - host.clientTop : host.clientHeight / 2;

  const bloom = document.createElement("span");
  bloom.setAttribute("aria-hidden", "true");
  Object.assign(bloom.style, {
    position: "absolute",
    left: `${centerX - size / 2}px`,
    top: `${centerY - size / 2}px`,
    zIndex: "-1",
    width: `${size}px`,
    height: `${size}px`,
    borderRadius: "50%",
    background: "radial-gradient(closest-side, var(--uiGlowCometCore), var(--uiGlowMid) 45%, var(--uiGlowSoft) 70%, transparent)",
    pointerEvents: "none",
  });
  host.appendChild(bloom);

  const easing = hostStyle.getPropertyValue("--uiEaseStandard").trim() || "cubic-bezier(0.2, 0, 0, 1)";
  const animation = bloom.animate(
    [
      { transform: "scale(0.2)", opacity: 1 },
      { transform: "scale(2.4)", opacity: 0 },
    ],
    { duration, easing, fill: "forwards" },
  );

  const finish = () => {
    bloom.remove();
    const current = activeBlooms.get(host);
    if (!current) return;
    current.count -= 1;
    if (current.count > 0) return;
    activeBlooms.delete(host);
    host.style.position = current.position;
    host.style.isolation = current.isolation;
  };
  animation.onfinish = finish;
  animation.oncancel = finish;
}
