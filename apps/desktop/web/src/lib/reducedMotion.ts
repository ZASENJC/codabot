// 系统开启“减弱动态效果”时，界面动效直接跳到结束状态。
export function reducedMotion() {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}
