<template>
  <el-card class="qqOfficialCard" shadow="never" @keydown.stop @keyup.stop>
    <div class="cardHeader">
      <span class="cardTitle">QQ 官方机器人</span>
      <el-tag size="small" :type="tagType">{{ statusLabel }}</el-tag>
    </div>
    <p v-if="summaryText" class="summaryText">{{ summaryText }}</p>
    <div v-if="qrDataUrl && !isConnected" class="qrBox">
      <img class="qrImage" :src="qrDataUrl" alt="QQ 官方机器人扫码绑定二维码" />
      <p class="qrHint">请使用手机 QQ 扫描二维码选择机器人并确认授权（单会话绑定单账号）</p>
      <el-button size="small" :loading="refreshing" @click="refreshQr">刷新二维码</el-button>
    </div>
  </el-card>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import axios from "axios";
import { ElButton, ElCard, ElTag } from "element-plus";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/button/style/css";
import "element-plus/es/components/card/style/css";
import "element-plus/es/components/tag/style/css";
import type { ToolCall } from "@coda/tools-scaffold/runtime";
import type { QqOfficialConnectionStatus } from "./officialTypes";

const props = defineProps<{ tool: ToolCall }>();
const liveStatus = ref<QqOfficialConnectionStatus>();
const statusChecked = ref(false);
const refreshing = ref(false);
let pollTimer: ReturnType<typeof setTimeout> | undefined;
let unmounted = false;

const ecCodewordsL = [0, 7, 10, 15, 20, 26, 18, 20, 24, 30, 18];
const numBlocksL = [0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4];
const totalCodewords = [0, 26, 44, 70, 100, 134, 172, 196, 242, 292, 346];
const alignmentPositions = [[], [], [6, 18], [6, 22], [6, 26], [6, 30], [6, 34], [6, 22, 38], [6, 24, 42], [6, 26, 46], [6, 28, 50]];
const formatCoords: [number, number][] = [
  [8, 0], [8, 1], [8, 2], [8, 3], [8, 4], [8, 5], [8, 7], [8, 8],
  [7, 8], [5, 8], [4, 8], [3, 8], [2, 8], [1, 8], [0, 8],
];
const gfExp = new Uint8Array(512);
const gfLog = new Uint8Array(256);
let gfVal = 1;
for (let i = 0; i < 255; i++) {
  gfExp[i] = gfVal;
  gfLog[gfVal] = i;
  gfVal = (gfVal << 1) ^ (gfVal & 0x80 ? 0x11d : 0);
}
for (let i = 255; i < 512; i++) gfExp[i] = gfExp[i - 255]!;
const gfMul = (a: number, b: number) => (a === 0 || b === 0 ? 0 : gfExp[gfLog[a]! + gfLog[b]!]!);

function renderClientQrSvg(text: string): string {
  try {
    const data = new TextEncoder().encode(text);
    let version = 1;
    while (version <= 10) {
      const dataCap = totalCodewords[version]! - ecCodewordsL[version]! * numBlocksL[version]!;
      const lenBits = version <= 9 ? 8 : 16;
      if (4 + lenBits + data.length * 8 <= dataCap * 8) break;
      version++;
    }
    if (version > 10) return "";
    const numBlocks = numBlocksL[version]!;
    const ecPerBlock = ecCodewordsL[version]!;
    const totalCw = totalCodewords[version]!;
    const totalDataCw = totalCw - ecPerBlock * numBlocks;
    const bits: number[] = [];
    const pushBits = (val: number, len: number) => {
      for (let i = len - 1; i >= 0; i--) bits.push((val >>> i) & 1);
    };
    pushBits(0b0100, 4);
    pushBits(data.length, version <= 9 ? 8 : 16);
    for (const byte of data) pushBits(byte, 8);
    pushBits(0, Math.min(4, totalDataCw * 8 - bits.length));
    while (bits.length % 8 !== 0) bits.push(0);
    const codewords: number[] = [];
    for (let i = 0; i < bits.length; i += 8) {
      let byte = 0;
      for (let j = 0; j < 8; j++) byte = (byte << 1) | bits[i + j]!;
      codewords.push(byte);
    }
    let padByte = 0xec;
    while (codewords.length < totalDataCw) {
      codewords.push(padByte);
      padByte ^= 0xec ^ 0x11;
    }
    let generator = [1];
    for (let i = 0; i < ecPerBlock; i++) {
      const next = new Array<number>(generator.length + 1).fill(0);
      for (let j = 0; j < generator.length; j++) {
        next[j]! ^= generator[j]!;
        next[j + 1]! ^= gfMul(generator[j]!, gfExp[i]!);
      }
      generator = next;
    }
    const blocks: number[][] = [];
    const ecBlocks: Uint8Array[] = [];
    const shortLen = Math.floor(totalDataCw / numBlocks);
    const numShort = numBlocks - (totalDataCw % numBlocks);
    let offset = 0;
    for (let b = 0; b < numBlocks; b++) {
      const len = shortLen + (b < numShort ? 0 : 1);
      const block = codewords.slice(offset, offset + len);
      offset += len;
      blocks.push(block);
      const rem = new Uint8Array(ecPerBlock);
      for (const cw of block) {
        const factor = cw ^ rem[0]!;
        rem.copyWithin(0, 1);
        rem[ecPerBlock - 1] = 0;
        for (let j = 0; j < ecPerBlock; j++) rem[j]! ^= gfMul(generator[j + 1]!, factor);
      }
      ecBlocks.push(rem);
    }
    const finalCw: number[] = [];
    for (let i = 0; i <= shortLen; i++) {
      for (let b = 0; b < numBlocks; b++) if (i < blocks[b]!.length) finalCw.push(blocks[b]![i]!);
    }
    for (let i = 0; i < ecPerBlock; i++) {
      for (let b = 0; b < numBlocks; b++) finalCw.push(ecBlocks[b]![i]!);
    }
    const matrixSize = version * 4 + 17;
    const grid = Array.from({ length: matrixSize }, () => new Uint8Array(matrixSize));
    const isFunction = Array.from({ length: matrixSize }, () => new Uint8Array(matrixSize));
    const setModule = (r: number, c: number, val: boolean | number) => {
      grid[r]![c] = val ? 1 : 0;
      isFunction[r]![c] = 1;
    };
    const drawFinder = (r: number, c: number) => {
      for (let dy = -1; dy <= 7; dy++) {
        for (let dx = -1; dx <= 7; dx++) {
          const y = r + dy;
          const x = c + dx;
          if (y >= 0 && y < matrixSize && x >= 0 && x < matrixSize) {
            const inOuter = dy >= 0 && dy <= 6 && dx >= 0 && dx <= 6 && (dy === 0 || dy === 6 || dx === 0 || dx === 6);
            const inInner = dy >= 2 && dy <= 4 && dx >= 2 && dx <= 4;
            setModule(y, x, inOuter || inInner);
          }
        }
      }
    };
    drawFinder(0, 0);
    drawFinder(0, matrixSize - 7);
    drawFinder(matrixSize - 7, 0);
    for (let i = 8; i < matrixSize - 8; i++) {
      setModule(6, i, i % 2 === 0);
      setModule(i, 6, i % 2 === 0);
    }
    const align = alignmentPositions[version]!;
    for (const r of align) {
      for (const c of align) {
        if ((r === 6 && c === 6) || (r === 6 && c === matrixSize - 7) || (r === matrixSize - 7 && c === 6)) continue;
        for (let dy = -2; dy <= 2; dy++) {
          for (let dx = -2; dx <= 2; dx++) setModule(r + dy, c + dx, Math.max(Math.abs(dy), Math.abs(dx)) !== 1);
        }
      }
    }
    for (let i = 0; i < 9; i++) {
      if (i !== 6) {
        isFunction[8]![i] = 1;
        isFunction[i]![8] = 1;
      }
    }
    for (let i = 0; i < 8; i++) {
      isFunction[8]![matrixSize - 1 - i] = 1;
      isFunction[matrixSize - 1 - i]![8] = 1;
    }
    setModule(matrixSize - 8, 8, 1);
    if (version >= 7) {
      let rem = version;
      for (let i = 0; i < 12; i++) rem = (rem << 1) ^ ((rem >>> 11) * 0x1f25);
      const vBits = (version << 12) | rem;
      for (let i = 0; i < 18; i++) {
        const bit = (vBits >>> i) & 1;
        const a = matrixSize - 11 + (i % 3);
        const b = Math.floor(i / 3);
        setModule(a, b, bit);
        setModule(b, a, bit);
      }
    }
    let bitIdx = 0;
    for (let right = matrixSize - 1; right >= 1; right -= 2) {
      if (right === 6) right = 5;
      for (let vert = 0; vert < matrixSize; vert++) {
        for (let j = 0; j < 2; j++) {
          const c = right - j;
          const upward = ((right + 1) & 2) === 0;
          const r = upward ? matrixSize - 1 - vert : vert;
          if (!isFunction[r]![c]) {
            const bit = bitIdx < finalCw.length * 8 ? (finalCw[bitIdx >>> 3]! >>> (7 - (bitIdx & 7))) & 1 : 0;
            bitIdx++;
            grid[r]![c] = bit ^ ((r + c) % 2 === 0 ? 1 : 0);
          }
        }
      }
    }
    const dataBits = 0b01000;
    let rem = dataBits;
    for (let i = 0; i < 10; i++) rem = (rem << 1) ^ ((rem >>> 9) * 0x537);
    const fmt = ((dataBits << 10) | rem) ^ 0x5412;
    for (let i = 0; i < 15; i++) {
      const bit = (fmt >>> i) & 1;
      const coord = formatCoords[i]!;
      grid[coord[0]]![coord[1]] = bit;
      if (i < 8) grid[8]![matrixSize - 1 - i] = bit;
      else grid[matrixSize - 15 + i]![8] = bit;
    }
    const pad = 2;
    const viewSize = grid.length + pad * 2;
    let d = "";
    for (let r = 0; r < grid.length; r++) {
      const row = grid[r]!;
      let c = 0;
      while (c < row.length) {
        if (!row[c]) { c++; continue; }
        let len = 1;
        while (c + len < row.length && row[c + len]) len++;
        d += `M${c + pad},${r + pad}h${len}v1h-${len}z`;
        c += len;
      }
    }
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${viewSize} ${viewSize}" width="200" height="200"><rect width="100%" height="100%" fill="#FFFFFF"/><path d="${d}" fill="#18181B"/></svg>`;
    return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
  } catch {
    return "";
  }
}

const parsed = computed<Record<string, unknown> | undefined>(() => {
  if (!props.tool.result) return undefined;
  try {
    const data = JSON.parse(props.tool.result);
    return data && typeof data === "object" ? (data as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
});

const isQrFlow = computed(() =>
  props.tool.args?.action === "startQr" || parsed.value?.action === "startQr",
);

const isConnected = computed(() =>
  liveStatus.value?.connected === true || parsed.value?.connected === true,
);

const hasBoundCredentials = computed(() =>
  Boolean(liveStatus.value?.boundCredentials?.appId && liveStatus.value?.boundCredentials?.hasSecret),
);

const qrDataUrl = computed(() => {
  if (liveStatus.value) {
    if (liveStatus.value.phase !== "waitingScan" && liveStatus.value.phase !== "expired") {
      return "";
    }
    if (liveStatus.value.qrDataUrl?.startsWith("data:image/")) {
      return liveStatus.value.qrDataUrl;
    }
    if (typeof liveStatus.value.authUrl === "string" && liveStatus.value.authUrl) {
      return renderClientQrSvg(liveStatus.value.authUrl);
    }
  }
  if (!statusChecked.value) return "";
  const url = parsed.value?.qrDataUrl;
  if (typeof url === "string" && url.startsWith("data:image/")) return url;
  const authUrl = typeof parsed.value?.authUrl === "string" ? parsed.value.authUrl : "";
  return authUrl ? renderClientQrSvg(authUrl) : "";
});

const statusLabel = computed(() => {
  if (props.tool.status === "running") return "执行中…";
  if (props.tool.status === "error") return "操作失败";
  if (liveStatus.value?.phase === "ready" || isConnected.value) return "已绑定并连接";
  if (liveStatus.value?.phase === "connecting" || (hasBoundCredentials.value && liveStatus.value?.phase !== "waitingScan")) {
    return "已绑定 · 连接中";
  }
  if (liveStatus.value?.phase === "expired") return "二维码已过期";
  if (qrDataUrl.value) return "等待手机 QQ 扫码";
  if (parsed.value?.ok === true) return "已就绪";
  return "已完成";
});

const tagType = computed(() => {
  if (props.tool.status === "error" || liveStatus.value?.phase === "expired") return "danger";
  if (isConnected.value || parsed.value?.ok === true) return "success";
  if (hasBoundCredentials.value) return "primary";
  if (qrDataUrl.value) return "warning";
  return "info";
});

const summaryText = computed(() => {
  if (props.tool.status === "error") return props.tool.result || "调用失败";
  if (liveStatus.value?.connected) {
    const nickname = liveStatus.value.account?.nickname || "QQ官方机器人";
    const idLabel = liveStatus.value.account?.id
      ? `ID: ${liveStatus.value.account.id}`
      : liveStatus.value.boundCredentials?.appId
        ? `AppID: ${liveStatus.value.boundCredentials.appId}`
        : "";
    return `已绑定并连接官方机器人：${nickname}${idLabel ? `（${idLabel}）` : ""}`;
  }
  if (hasBoundCredentials.value && liveStatus.value?.phase !== "waitingScan" && liveStatus.value?.phase !== "expired") {
    return `已绑定官方机器人（AppID: ${liveStatus.value?.boundCredentials?.appId}），正在连接网关…`;
  }
  if (liveStatus.value?.phase === "expired") {
    return liveStatus.value.message || "二维码已过期，请点击下方「刷新二维码」重新扫描";
  }
  const r = parsed.value;
  if (!r) return "";
  if (isQrFlow.value && !qrDataUrl.value && !statusChecked.value) return "正在同步 QQ 官方机器人连接状态…";
  if (typeof r.message === "string" && r.message) return r.message;
  if (typeof r.selfNickname === "string" && r.connected === true) {
    return `已连接官方机器人：${r.selfNickname}${r.selfId ? `（ID: ${String(r.selfId)}）` : ""}`;
  }
  if (r.ok === true && typeof r.chatKey === "string") {
    return `已向 ${r.chatKey} 发送消息${r.messageId ? `（msgId: ${String(r.messageId)}）` : ""}`;
  }
  if (typeof r.savedPath === "string") {
    return `已保存图片至工作区：${r.savedPath}`;
  }
  if (r.action === "setReplyPolicy") {
    const groups = Array.isArray(r.proactiveGroupWhitelist) && r.proactiveGroupWhitelist.length ? r.proactiveGroupWhitelist.join("、") : "无";
    return `已更新回复策略：被@回复 ${String(r.autoReplyProbability ?? 100)}%，主动回复 ${String(r.proactiveReplyProbability ?? 0)}%，白名单群：${groups}`;
  }
  return "";
});

async function pollStatus() {
  if (unmounted || !isQrFlow.value || isConnected.value) return;
  try {
    const response = await axios.post(
      "/api/tools/action",
      { name: "qqOfficial", action: "status", input: {} },
      { headers: { "x-coda-workspace": "1" } },
    );
    if (response.data?.code === 200 && response.data.data) {
      liveStatus.value = response.data.data as QqOfficialConnectionStatus;
    }
  } catch {} finally {
    statusChecked.value = true;
  }
  const phase = liveStatus.value?.phase;
  const shouldContinuePolling = !isConnected.value && (phase === "waitingScan" || phase === "connecting");
  if (!unmounted && isQrFlow.value && shouldContinuePolling) {
    pollTimer = setTimeout(() => void pollStatus(), 2000);
  }
}

async function refreshQr() {
  if (refreshing.value) return;
  refreshing.value = true;
  if (pollTimer) clearTimeout(pollTimer);
  try {
    const response = await axios.post(
      "/api/tools/action",
      { name: "qqOfficial", action: "refreshQr", input: {} },
      { headers: { "x-coda-workspace": "1" } },
    );
    if (response.data?.code === 200 && response.data.data) {
      liveStatus.value = response.data.data as QqOfficialConnectionStatus;
      statusChecked.value = true;
      pollTimer = setTimeout(() => void pollStatus(), 2000);
    }
  } catch {} finally {
    refreshing.value = false;
  }
}

onMounted(() => {
  if (isQrFlow.value) {
    void pollStatus();
  }
});

onBeforeUnmount(() => {
  unmounted = true;
  if (pollTimer) clearTimeout(pollTimer);
});
</script>

<style scoped lang="scss">
.qqOfficialCard {
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

  .cardHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);

    .cardTitle {
      color: var(--uiTextPrimary);
      font-weight: 600;
    }
  }

  .summaryText {
    margin: var(--uiSpace8) 0 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .qrBox {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace12);

    .qrImage {
      display: block;
      width: 200px;
      height: 200px;
      object-fit: contain;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgFixedWhite);
      padding: var(--uiSpace6);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    }

    .qrHint {
      margin: 0;
      font-size: var(--uiFontLabel);
      color: var(--uiTextSecondary);
      text-align: center;
    }

    :deep(.el-button) {
      border-radius: var(--uiRadiusFull);
    }
  }
}
</style>
