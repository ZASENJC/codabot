// 让设置弹窗切到某个分类或子栏（各页面各有一个设置实例，同一时刻至多一个可见）。
declare global {
  interface WindowEventMap {
    "coda:settings-reveal": CustomEvent<string>;
  }
}

/** 有设置弹窗开着并已切到 id 时返回 true；返回 false 时由调用方自行打开设置。 */
export function revealInOpenSettings(id: string) {
  return !window.dispatchEvent(new CustomEvent("coda:settings-reveal", { detail: id, cancelable: true }));
}

// 接下来打开的设置弹窗要切到哪一栏：调用方随即经 settings 命令让前台页面打开自己的设置；
// 几秒内没有弹窗打开（如前台页面此刻不响应）就作废，免得之后手动打开设置时莫名跳栏。
let pending: { id: string; until: number } | undefined;
export function requestSettingsReveal(id: string) {
  pending = { id, until: Date.now() + 3000 };
}

/** 设置弹窗打开时取走待切换的分类；没有或已过期返回 undefined。 */
export function takeSettingsReveal() {
  const request = pending;
  pending = undefined;
  return request && request.until > Date.now() ? request.id : undefined;
}
