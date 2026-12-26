<template>
  <span
    ref="root"
    class="botAvatar"
    :class="{ group: faces.length > 1, follow, animate: animated, paused }"
    :data-mood="mood"
    :style="{ '--avatarSize': typeof size === 'number' ? `${size}px` : size, '--gazeX': gaze.x, '--gazeY': gaze.y }"
    aria-hidden="true">
    <span
      v-for="(face, index) in faces"
      :key="face.file"
      class="face"
      :class="{ portrait: face.portrait, custom: face.custom }"
      :data-shape="face.portrait ? undefined : face.shape"
      :style="face.portrait ? { '--cycle': `${6.4 + (index % 3) * 0.9}s` } : { background: `var(--uiNode${face.color}Mid)` }">
      <template v-if="face.portrait">
        <img :src="face.portrait" alt="" draggable="false" />
        <svg v-if="face.eyes" class="eyeLayer" viewBox="0 0 320 320">
          <g class="gaze">
            <g v-for="([x, y], side) in face.eyes" :key="side" :transform="`translate(${x} ${y}) rotate(8)`">
              <g class="eye">
                <rect class="open" x="-10" y="-27" width="20" height="54" rx="10" />
                <path class="arc" d="M-14 4 Q0 -14 14 4" />
                <path class="shut" d="M-14 -2 Q0 12 14 -2" />
              </g>
            </g>
          </g>
        </svg>
      </template>
      <span v-else class="eyes"><i /><i /></span>
    </span>
  </span>
</template>

<script lang="ts">
import { ref as moduleRef } from "vue";
import { isLinux } from "@/lib/platform";

// 全局共享页面可见性监听：Linux 下页面隐藏或常驻托盘时暂停所有头像的 SVG/CSS 循环动画，避免 WebKitGTK 空转重绘。
const pageHidden = moduleRef(isLinux && typeof document !== "undefined" && document.visibilityState !== "visible");
let visibilitySubscribers = 0;

function syncPageVisibility() {
  pageHidden.value = document.visibilityState !== "visible";
}

function retainPageVisibility() {
  if (!isLinux || typeof document === "undefined") return () => {};
  if (visibilitySubscribers === 0) {
    syncPageVisibility();
    document.addEventListener("visibilitychange", syncPageVisibility);
  }
  visibilitySubscribers += 1;
  let released = false;
  return () => {
    if (released) return;
    released = true;
    visibilitySubscribers = Math.max(0, visibilitySubscribers - 1);
    if (visibilitySubscribers === 0) {
      document.removeEventListener("visibilitychange", syncPageVisibility);
    }
  };
}
</script>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { isCustomBotAvatar } from "@coda/bot";
import defaultAvatar from "@/assets/codaAvatar.svg";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { avatarFaces } from "./avatarFaces";
import { botDirectory, botLook, findBot, type BotMood } from "./botState";

// 形象头像：文件名就是登记里的 avatar id（与 @coda/bot 的 botAvatarIds 一致）。SVG 只画头发和脸，眼睛按 avatarFaces 的位置另画，才能换表情。
const portraits = Object.fromEntries(
  Object.entries(import.meta.glob<string>("../../assets/avatars/*.svg", { eager: true, import: "default" }))
    .map(([path, url]) => [path.slice(path.lastIndexOf("/") + 1, -".svg".length), url]),
);
portraits.codaAvatar = defaultAvatar;

function isDirectImageUrl(value: string | undefined): value is string {
  return Boolean(value && (value.startsWith("data:image/") || value.startsWith("blob:")));
}

// 单个 Coda 优先取登记的 avatar（内置形象或自定义图片），未自定义时默认 Coda 用 codaAvatar；老的 Coda 或不认识的 id 仍是色块。
function portraitIdOf(file: string) {
  const bot = findBot(file);
  return bot?.avatar ?? (bot?.isDefault ? "codaAvatar" : undefined);
}

// 单个 bot 是一张有眼睛的色块、内置形象或自定义图片头像；群聊叠放前三位成员（各用各的头像）。neutral 为还没有具体 Coda 时的默认形象（与默认 Coda 同一张 Q 版头像）。
// mood 是表情：calm 平静、smile 微笑、think 沉思、sleep 睡觉。animate 时眼睛眨眼、张望（沉思时左右转动，睡觉时轻轻起伏），否则静止；follow 时色块的眼睛跟着指针。
// size 可以是像素数，也可以是 CSS 长度（例如随断点变化的变量）。
const { file = "", avatar, members, size = 40, neutral = false, follow = false, mood = "calm", animate } = defineProps<{
  file?: string; avatar?: string; members?: string[]; size?: number | string; neutral?: boolean; follow?: boolean; mood?: BotMood; animate?: boolean;
}>();
// 未指定 animate 时默认播放：卡牌栏外（首页、新建页、详情）的头像照常眨眼，卡牌自己决定何时播放。
const animated = computed(() => animate ?? true);
const resolvedCustomUrls = reactive<Record<string, string>>({});
const customLeases = new Map<string, { directory: string; release: () => void }>();
// ACT: 自定义头像读取失败（断网、接力暂不可用）后按 2、5、15、30 秒重试，用完即停；列表定时刷新不再触发重读，
// 换了头像或目录、重新进入页面时才重新读取，避免对缺失的文件无限轮询。
const retryDelays = [2_000, 5_000, 15_000, 30_000];
const retries = new Map<string, { directory: string; attempts: number; timer?: ReturnType<typeof setTimeout> }>();

function dropRetry(id: string) {
  clearTimeout(retries.get(id)?.timer);
  retries.delete(id);
}

function loadCustomAvatar(directory: string, id: string) {
  const handle = useWorkspaceFiles(() => directory).acquireUrl(id);
  const lease = { directory, release: handle.release };
  customLeases.set(id, lease);
  void handle.url.then(url => {
    if (customLeases.get(id) !== lease) return;
    retries.delete(id);
    resolvedCustomUrls[id] = url;
  }, () => {
    if (customLeases.get(id) !== lease) return;
    // 失败的租约立即释放（共享缓存同时丢弃失败结果），重试或下次刷新时重新读取。
    lease.release();
    customLeases.delete(id);
    delete resolvedCustomUrls[id];
    const retry = retries.get(id) ?? { directory, attempts: 0 };
    const delay = retryDelays[retry.attempts++];
    retry.timer = delay === undefined ? undefined : setTimeout(() => {
      retry.timer = undefined;
      if (retries.get(id) === retry && !customLeases.has(id)) loadCustomAvatar(directory, id);
    }, delay);
    retries.set(id, retry);
  });
}

const rawEntries = computed(() => (members?.length ? members.slice(0, 3) : [file]).map(item => ({
  file: item,
  id: avatar ?? (neutral ? "codaAvatar" : portraitIdOf(item)),
})));

const neededCustomIds = computed(() => [...new Set(rawEntries.value.map(item => item.id).filter(isCustomBotAvatar))]);

watch([() => botDirectory.value, neededCustomIds], ([dir, ids]) => {
  const needed = new Set(ids);
  for (const [id, lease] of customLeases) {
    if (!dir || lease.directory !== dir || !needed.has(id)) {
      lease.release();
      customLeases.delete(id);
      delete resolvedCustomUrls[id];
    }
  }
  // 换了目录或不再需要的头像，等待中的重试作废、失败次数清零。
  for (const [id, retry] of retries) {
    if (!dir || retry.directory !== dir || !needed.has(id)) dropRetry(id);
  }
  if (!dir) return;
  for (const id of needed) {
    if (!customLeases.has(id) && !retries.has(id)) loadCustomAvatar(dir, id);
  }
}, { immediate: true });

const faces = computed(() => rawEntries.value.map(({ file: item, id }) => {
  const builtin = id ? portraits[id] : undefined;
  const customUrl = isDirectImageUrl(id) ? id : (isCustomBotAvatar(id) ? resolvedCustomUrls[id] : undefined);
  return {
    file: item,
    portrait: builtin ?? customUrl,
    custom: !builtin && Boolean(customUrl),
    eyes: builtin && id ? avatarFaces[id]?.eyes : undefined,
    ...botLook(item),
  };
}));
const root = ref<HTMLElement>();
const inView = ref(true);
const paused = computed(() => isLinux && (pageHidden.value || !inView.value));
const gaze = reactive({ x: 0, y: 0 });
const releasePageVisibility = retainPageVisibility();
let viewObserver: IntersectionObserver | undefined;

let frame = 0;
function look(event: PointerEvent) {
  if (paused.value) return;
  cancelAnimationFrame(frame);
  frame = requestAnimationFrame(() => {
    const rect = root.value?.getBoundingClientRect();
    if (!rect?.width) return;
    const dx = event.clientX - (rect.left + rect.width / 2);
    const dy = event.clientY - (rect.top + rect.height / 2);
    // 离得越远越接近看向边缘，400px 外到达极限。
    const reach = Math.min(1, Math.hypot(dx, dy) / 400);
    const angle = Math.atan2(dy, dx);
    gaze.x = Number((Math.cos(angle) * reach).toFixed(3));
    gaze.y = Number((Math.sin(angle) * reach).toFixed(3));
  });
}
watch(() => follow, active => {
  if (active) window.addEventListener("pointermove", look, { passive: true });
  else {
    window.removeEventListener("pointermove", look);
    gaze.x = gaze.y = 0;
  }
}, { immediate: true });
onMounted(() => {
  if (isLinux && typeof IntersectionObserver !== "undefined" && root.value) {
    viewObserver = new IntersectionObserver(entries => {
      const entry = entries.at(-1);
      if (entry) inView.value = entry.isIntersecting;
    });
    viewObserver.observe(root.value);
  }
});
onBeforeUnmount(() => {
  releasePageVisibility();
  viewObserver?.disconnect();
  viewObserver = undefined;
  window.removeEventListener("pointermove", look);
  cancelAnimationFrame(frame);
  for (const lease of customLeases.values()) lease.release();
  customLeases.clear();
  for (const id of retries.keys()) dropRetry(id);
});
</script>

<style scoped lang="scss">
.botAvatar {
  position: relative;
  display: inline-flex;
  flex-shrink: 0;
  width: var(--avatarSize);
  height: var(--avatarSize);

  .face {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding-left: calc(var(--avatarSize) * 0.18);
    padding-bottom: calc(var(--avatarSize) * 0.1);
    transition: background-color var(--uiDurationSlow) var(--uiEaseStandard);

    .eyes {
      display: flex;
      gap: calc(var(--avatarSize) * 0.12);
      transform: translate(calc(var(--gazeX) * var(--avatarSize) * 0.08), calc(var(--gazeY) * var(--avatarSize) * 0.07));
      transition: transform 180ms var(--uiEaseStandard);
    }

    i {
      width: calc(var(--avatarSize) * 0.08);
      height: calc(var(--avatarSize) * 0.2);
      border-radius: var(--uiRadiusFull);
      background: var(--uiOnNodeSolid);
    }

    &[data-shape="0"] { border-radius: 50%; }
    &[data-shape="1"] { border-radius: 42% 58% 52% 48% / 46% 40% 60% 54%; transform: rotate(-6deg); }
    &[data-shape="2"] { border-radius: 30%; transform: rotate(-10deg) scale(0.92); }
    &[data-shape="3"] { border-radius: 58% 58% 44% 44% / 64% 64% 36% 36%; }
    &[data-shape="4"] { border-radius: 50% 50% 18% 50%; transform: rotate(8deg); }
  }

  // 形象图是透明底的角色，探出画面一角：放大并贴向左下，让脸和头发填满圆形；中性底色只在图缺角处露出，一圈细边让浅色头发在浅色卡面上也看得出轮廓。
  .face.portrait {
    padding: 0;
    overflow: hidden;
    border-radius: 50%;
    background: var(--uiFillDefault);
    outline: 1px solid var(--uiBorderDefault);
    outline-offset: -1px;

    img {
      width: 100%;
      height: 100%;
      object-fit: cover;
      transform: scale(1.4);
      transform-origin: 38% 100%;
      pointer-events: none;
    }

    &.custom img {
      transform: none;
    }

    // 眼睛层与形象图同样放大、贴左下，坐标沿用 320×320 原图。
    .eyeLayer {
      position: absolute;
      inset: 0;
      width: 100%;
      height: 100%;
      transform: scale(1.4);
      transform-origin: 38% 100%;
      overflow: visible;
      pointer-events: none;
    }

    .open {
      fill: var(--uiOnNodeSolid);
      transform-box: fill-box;
      transform-origin: center;
    }

    .arc, .shut {
      fill: none;
      stroke: var(--uiOnNodeSolid);
      stroke-width: 7;
      stroke-linecap: round;
    }

    .gaze, .eye { transform-box: view-box; }
  }

  // 表情：平静与沉思睁眼（沉思眼睛略收窄、偏向一侧），微笑弯成上弧，睡觉闭成下弧。
  // 默认隐藏三种眼形的规则放在这一层（不嵌进 .face.portrait），选择器权重低于下面按表情显示的规则。
  .eye > * {
    opacity: 0;
    transition: opacity var(--uiDurationBase) var(--uiEaseStandard);
  }

  &[data-mood="calm"] .open, &[data-mood="think"] .open { opacity: 1; }
  &[data-mood="think"] .open { transform: scaleY(0.82); }
  &[data-mood="think"] .gaze { transform: translate(5px, -3px); }
  &[data-mood="smile"] .arc { opacity: 1; }
  &[data-mood="sleep"] .shut { opacity: 1; }

  &.animate {
    .face.portrait .open { animation: portraitBlink var(--cycle) var(--uiEaseStandard) infinite; }
    &[data-mood="calm"] .gaze { animation: glance var(--cycle) ease-in-out infinite; }
    &[data-mood="think"] .gaze { animation: ponder 3.2s ease-in-out infinite; }
    &[data-mood="smile"] .eye { animation: bounce 1.6s ease-in-out infinite; }
    &[data-mood="sleep"] .eye { animation: doze 3.6s ease-in-out infinite; }
  }

  &.follow .face i { animation: blink 5.2s var(--uiEaseStandard) infinite; }

  html[data-linux="1"] & {
    &.animate.paused .face.portrait .open,
    &.animate.paused[data-mood] .gaze,
    &.animate.paused[data-mood] .eye,
    &.follow.paused .face i {
      animation-play-state: paused;
    }
  }

  &.group .face {
    inset: auto;
    width: 62%;
    height: 62%;
    box-shadow: 0 0 0 2px var(--uiBgSurface);

    .eyes { gap: calc(var(--avatarSize) * 0.06); }
    i { width: calc(var(--avatarSize) * 0.05); height: calc(var(--avatarSize) * 0.12); }

    &:nth-child(1) { top: 0; left: 0; }
    &:nth-child(2) { right: 0; top: 8%; }
    &:nth-child(3) { bottom: 0; left: 22%; }
  }
}

@keyframes portraitBlink {
  0%, 38%, 43%, 78%, 90%, 100% { transform: scaleY(1); }
  40.5%, 81%, 86.5% { transform: scaleY(0.1); }
  83.5% { transform: scaleY(1); }
}

@keyframes glance {
  0%, 16%, 36%, 56%, 74%, 100% { transform: translate(0, 0); }
  20%, 32% { transform: translate(-5px, 1px); }
  60%, 70% { transform: translate(5px, -1px); }
}

@keyframes ponder {
  0%, 100% { transform: translate(6px, -4px); }
  45%, 55% { transform: translate(-3px, -5px); }
}

@keyframes bounce {
  0%, 100% { transform: translateY(0); }
  50% { transform: translateY(-3px); }
}

@keyframes doze {
  0%, 100% { transform: translateY(0); }
  50% { transform: translateY(3px); }
}

@keyframes blink {
  0%, 92%, 100% { transform: scaleY(1); }
  95% { transform: scaleY(0.1); }
}

@media (prefers-reduced-motion: reduce) {
  .botAvatar .face .eyes { transition: none; }
  .botAvatar.follow .face i { animation: none; }
  .botAvatar.animate .face.portrait .open, .botAvatar.animate .gaze, .botAvatar.animate .eye { animation: none; }
}
</style>
