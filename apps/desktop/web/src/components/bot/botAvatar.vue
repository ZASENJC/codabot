<template>
  <span
    ref="root"
    class="botAvatar"
    :class="{ group: faces.length > 1, neutral: neutral && !avatar, follow }"
    :style="{ '--avatarSize': typeof size === 'number' ? `${size}px` : size, '--gazeX': gaze.x, '--gazeY': gaze.y }"
    aria-hidden="true">
    <span
      v-for="face in faces"
      :key="face.file"
      class="face"
      :class="{ portrait: face.portrait }"
      :data-shape="face.portrait ? undefined : neutral ? 1 : face.shape"
      :style="(neutral && !avatar) || face.portrait ? undefined : { background: `var(--uiNode${face.color}Mid)` }">
      <img v-if="face.portrait" :src="face.portrait" alt="" draggable="false" />
      <span v-else class="eyes"><i /><i /></span>
    </span>
  </span>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import defaultAvatar from "@/assets/codaAvatar.svg";
import { botLook, findBot } from "./botState";

// 随机分配的形象头像：文件名就是登记里的 avatar id（与 @coda/bot 的 botAvatarIds 一致）。SVG 自带眨眼与左右张望动画，用 img 加载即可播放。
const portraits = Object.fromEntries(
  Object.entries(import.meta.glob<string>("../../assets/avatars/*.svg", { eager: true, import: "default" }))
    .map(([path, url]) => [path.slice(path.lastIndexOf("/") + 1, -".svg".length), url]),
);

// 默认 Coda 是固定形象，新建的单个 Coda 是随机分到的形象；老的 Coda 或不认识的 id 没有形象，仍是色块。
function portraitOf(file: string) {
  const bot = findBot(file);
  return bot?.isDefault ? defaultAvatar : bot?.avatar ? portraits[bot.avatar] : undefined;
}

// 单个 bot 是一张有眼睛的色块或形象头像；群聊叠放前三位成员（各用各的头像）。neutral 为还没有名字的空白头像；follow 时色块的眼睛跟着指针并偶尔眨眼。
// size 可以是像素数，也可以是 CSS 长度（例如随断点变化的变量）。
const { file = "", avatar, members, size = 40, neutral = false, follow = false } = defineProps<{
  file?: string; avatar?: string; members?: string[]; size?: number | string; neutral?: boolean; follow?: boolean;
}>();
const faces = computed(() => (members?.length ? members.slice(0, 3) : [file]).map(item => ({
  file: item, portrait: avatar ? portraits[avatar] : neutral ? undefined : portraitOf(item), ...botLook(item),
})));
const root = ref<HTMLElement>();
const gaze = reactive({ x: 0, y: 0 });

let frame = 0;
function look(event: PointerEvent) {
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
onBeforeUnmount(() => {
  window.removeEventListener("pointermove", look);
  cancelAnimationFrame(frame);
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
  }

  &.neutral .face {
    background: var(--uiTextPrimary);

    i { background: var(--uiBgCanvas); }
  }

  &.follow .face i { animation: blink 5.2s var(--uiEaseStandard) infinite; }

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

@keyframes blink {
  0%, 92%, 100% { transform: scaleY(1); }
  95% { transform: scaleY(0.1); }
}

@media (prefers-reduced-motion: reduce) {
  .botAvatar .face .eyes { transition: none; }
  .botAvatar.follow .face i { animation: none; }
}
</style>
