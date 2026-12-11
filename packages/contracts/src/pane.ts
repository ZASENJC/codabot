// 模块分区上下文（docs/moduleSplitDesign.md MS-D7）：宿主经各模块的宿主接口（`pane` 字段）提供。
// 单屏时「分区」就是整个视口；分屏时是模块所在分区；独立窗口里是该窗口的视口。
// 三个都是普通函数，内部读取宿主的响应式状态，在 computed / watch / 模板里调用即可随之更新。
export type PaneContext = {
  /** 本模块是否为活动分区（单屏时 = 本模块在前台）。window / document 级快捷键只在活动时响应。 */
  isActive(): boolean;
  /**
   * 本模块是否显示在屏上（单屏时 = 在前台；分屏时在任一可见分区里，不论是否活动）。轮询、已读标记、动画等「看得见才做」的事按它判断；
   * 快捷键仍按 isActive()。
   */
  isVisible(): boolean;
  /** 本模块可用区域的尺寸（CSS 像素），取代 window.innerWidth / innerHeight。 */
  size(): { width: number; height: number };
  /**
   * 分区左上角在窗口里的位置（CSS 像素；单屏为 0,0）。分区建立了包含块，分区内（未传送到 body 的）position: fixed 元素
   * 相对分区定位：用 clientX / getBoundingClientRect 等视口坐标给这类元素定位时先减去它。
   */
  origin(): { left: number; top: number };
  /** 可用区域是否窄（宽度 ≤ 640，与 narrowScreen 同一断点），取代 matchMedia("(max-width: 640px)")。 */
  narrow(): boolean;
};

// 分区窄断点：与 lib/viewport.ts 的 narrowScreen 一致。
export const paneNarrowWidth = 640;
