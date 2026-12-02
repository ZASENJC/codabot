<template>
  <svg
    class="qrCode"
    :class="{ borderless }"
    :width="size"
    :height="size"
    :viewBox="`0 0 ${viewSize} ${viewSize}`"
    role="img"
    aria-hidden="true">
    <rect width="100%" height="100%" fill="var(--uiBgFixedWhite)" />
    <path :d="pathData" fill="var(--uiOnNodeSolid)" />
  </svg>
</template>

<script setup lang="ts">
import { computed } from "vue";

const props = withDefaults(defineProps<{
  value: string;
  size?: number;
  borderless?: boolean;
}>(), {
  size: 160,
  borderless: false,
});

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

function encodeQrMatrix(text: string): Uint8Array[] {
  const data = new TextEncoder().encode(text);
  let version = 1;
  while (version <= 10) {
    const dataCap = totalCodewords[version]! - ecCodewordsL[version]! * numBlocksL[version]!;
    const lenBits = version <= 9 ? 8 : 16;
    if (4 + lenBits + data.length * 8 <= dataCap * 8) break;
    version++;
  }
  if (version > 10) version = 10;
  const numBlocks = numBlocksL[version]!;
  const ecPerBlock = ecCodewordsL[version]!;
  const totalCw = totalCodewords[version]!;
  const totalDataCw = totalCw - ecPerBlock * numBlocks;

  const bits: number[] = [];
  const pushBits = (val: number, len: number) => {
    for (let i = len - 1; i >= 0; i--) bits.push((val >>> i) & 1);
  };
  pushBits(0b0100, 4);
  pushBits(data.slice(0, totalDataCw - 2).length, version <= 9 ? 8 : 16);
  for (const byte of data.slice(0, totalDataCw - 2)) pushBits(byte, 8);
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
  return grid;
}

const matrix = computed(() => encodeQrMatrix(props.value || " "));
const pad = computed(() => (props.borderless ? 1 : 2));
const viewSize = computed(() => matrix.value.length + pad.value * 2);
const pathData = computed(() => {
  const rows = matrix.value;
  const p = pad.value;
  let d = "";
  for (let r = 0; r < rows.length; r++) {
    const row = rows[r]!;
    for (let c = 0; c < row.length; c++) {
      if (row[c]) d += `M${c + p},${r + p}h1v1h-1z`;
    }
  }
  return d;
});
</script>

<style scoped lang="scss">
.qrCode {
  display: block;
  flex-shrink: 0;
  border-radius: var(--uiRadiusSm);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  overflow: hidden;

  &.borderless {
    border-radius: var(--uiRadiusSm);
    box-shadow: none;
  }
}
</style>
