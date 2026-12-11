<template>
  <Teleport to="body">
    <div
      class="watermarkModalBackdrop"
      role="dialog"
      aria-modal="true"
      aria-label="添加 PDF 水印"
      @click.self="emit('close')"
      @keydown.stop="onModalKeydown"
    >
      <div ref="cardRef" class="watermarkModalCard" tabindex="-1">
      <header class="modalHeader">
        <h3>添加 PDF 水印</h3>
        <button type="button" class="closeBtn" aria-label="关闭" @click="emit('close')">×</button>
      </header>

      <div class="nonRedactionNotice" role="alert">
        安全提示：PDF 水印仅作视觉遮盖，不删除原内容，不可替代敏感信息脱敏（Redaction）。
      </div>

      <div class="modeRow">
        <button
          type="button"
          class="modeTab"
          :class="{ active: mode === 'text' }"
          @click="mode = 'text'"
        >
          文字水印
        </button>
        <button
          type="button"
          class="modeTab"
          :class="{ active: mode === 'image' }"
          @click="mode = 'image'"
        >
          图片水印 (PNG/JPG)
        </button>
      </div>

      <div v-if="mode === 'text'" class="fieldGroup">
        <label class="fieldLabel">水印文字</label>
        <input
          v-model="text"
          type="text"
          class="fieldInput"
          placeholder="例如：内部资料 仅供审阅"
          maxlength="120"
        />
        <div class="fieldRow">
          <label class="inlineField">
            <span>字号 (pt)</span>
            <input v-model.number="fontSizePt" type="number" min="12" max="144" class="numInput" />
          </label>
          <label class="inlineField">
            <span>颜色</span>
            <input v-model="colorHex" type="color" class="colorInput" />
          </label>
        </div>
      </div>

      <div v-else class="fieldGroup">
        <label class="fieldLabel">水印图片（仅支持 PNG / JPEG，≤ 16 MiB）</label>
        <div class="uploadRow">
          <button type="button" class="actionBtn" @click="fileInputRef?.click()">选择图片文件</button>
          <span class="fileName">{{ imageName || "未选择文件" }}</span>
        </div>
        <input
          ref="fileInputRef"
          type="file"
          accept="image/png,image/jpeg"
          class="hiddenInput"
          @change="onImagePicked"
        />
      </div>

      <div class="fieldGroup">
        <div class="fieldRow">
          <label class="inlineField grow">
            <span>不透明度 ({{ Math.round((Number.isFinite(opacity) ? opacity : 0.22) * 100) }}%)</span>
            <input v-model.number="opacity" type="range" min="0.05" max="0.8" step="0.05" />
          </label>
          <label class="inlineField">
            <span>旋转角度</span>
            <input v-model.number="angleDeg" type="number" min="-90" max="90" class="numInput" />
          </label>
        </div>
      </div>

      <div class="fieldGroup">
        <label class="fieldLabel">应用页面范围</label>
        <div class="scopeRow">
          <label class="radioOpt">
            <input v-model="pageScope" type="radio" value="all" />
            <span>全部页面 (1–{{ pageCount }})</span>
          </label>
          <label class="radioOpt">
            <input v-model="pageScope" type="radio" value="current" />
            <span>仅当前页 (第 {{ currentPage }} 页)</span>
          </label>
          <label class="radioOpt">
            <input v-model="pageScope" type="radio" value="custom" />
            <span>自定义</span>
          </label>
        </div>
        <input
          v-if="pageScope === 'custom'"
          v-model="customRangeText"
          type="text"
          class="fieldInput"
          placeholder="例如：1, 3-5, 8"
        />
      </div>

      <p v-if="errorText" class="errorMsg" role="alert">{{ errorText }}</p>

      <footer class="modalFooter">
        <button type="button" class="actionBtn" @click="emit('close')">取消</button>
        <button type="button" class="actionBtn primary" @click="submitWatermark">应用水印</button>
      </footer>
      </div>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { createImeGuard } from "../core/index";
import type { PdfWatermarkDraft } from "../types";

const maxWatermarkBytes = 16 * 1024 * 1024;

const props = defineProps<{
  pageCount: number;
  currentPage: number;
}>();

const emit = defineEmits<{
  close: [];
  submit: [draft: PdfWatermarkDraft];
}>();

const mode = ref<"text" | "image">("text");
const text = ref("仅供内部审阅");
const fontSizePt = ref(42);
const colorHex = ref("#64748b");
const opacity = ref(0.22);
const angleDeg = ref(45);
const pageScope = ref<"all" | "current" | "custom">("all");
const customRangeText = ref("");
const imageBase64 = ref("");
const imageMime = ref("");
const imageName = ref("");
const errorText = ref("");
const fileInputRef = ref<HTMLInputElement | null>(null);
const cardRef = ref<HTMLElement | null>(null);
const imeGuard = createImeGuard();
let detachIme: (() => void) | undefined;

function onModalKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Escape") {
    event.preventDefault();
    emit("close");
  }
}

onMounted(() => {
  if (cardRef.value) {
    detachIme = imeGuard.attach(cardRef.value);
    cardRef.value.focus();
  }
});

onBeforeUnmount(() => {
  detachIme?.();
});

function hexToRgbTuple(hex: string): [number, number, number] {
  const clean = hex.replace(/^#/, "");
  if (clean.length !== 6) return [0.4, 0.45, 0.52];
  const r = parseInt(clean.slice(0, 2), 16) / 255;
  const g = parseInt(clean.slice(2, 4), 16) / 255;
  const b = parseInt(clean.slice(4, 6), 16) / 255;
  return [
    Number.isFinite(r) ? r : 0.4,
    Number.isFinite(g) ? g : 0.45,
    Number.isFinite(b) ? b : 0.52,
  ];
}

function parseCustomPages(raw: string, total: number): number[] | null {
  const set = new Set<number>();
  const parts = raw.split(/[,，\s]+/).filter(Boolean);
  if (!parts.length) return null;
  for (const part of parts) {
    const m = /^(\d+)(?:-(\d+))?$/.exec(part);
    if (!m) return null;
    const start = Number(m[1]);
    const end = m[2] ? Number(m[2]) : start;
    if (start < 1 || end < start || end > total) return null;
    for (let p = start; p <= end; p++) set.add(p);
  }
  return Array.from(set).sort((a, b) => a - b);
}

async function onImagePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  errorText.value = "";
  if (!file) return;
  const mime = file.type.toLowerCase();
  if (mime !== "image/png" && mime !== "image/jpeg") {
    errorText.value = "图片水印仅支持 PNG 或 JPEG 格式（拒绝 SVG / HTML）";
    return;
  }
  if (file.size > maxWatermarkBytes) {
    errorText.value = "图片水印文件不能超过 16 MiB";
    return;
  }
  try {
    imageBase64.value = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result ?? ""));
      reader.onerror = () => reject(new Error("读取图片失败"));
      reader.readAsDataURL(file);
    });
    imageMime.value = mime;
    imageName.value = file.name;
  } catch {
    errorText.value = "读取水印图片失败";
  }
}

function submitWatermark() {
  errorText.value = "";
  if (mode.value === "text" && !text.value.trim()) {
    errorText.value = "请输入水印文字";
    return;
  }
  if (mode.value === "image" && !imageBase64.value) {
    errorText.value = "请先选择 PNG 或 JPEG 图片";
    return;
  }

  let pages: number[] = [];
  if (pageScope.value === "current") {
    pages = [props.currentPage];
  } else if (pageScope.value === "custom") {
    const parsed = parseCustomPages(customRangeText.value, Math.max(1, props.pageCount));
    if (!parsed || !parsed.length) {
      errorText.value = `请输入有效的页码范围（1–${props.pageCount}），如 1, 3-5`;
      return;
    }
    pages = parsed;
  }

  const safeOpacity = Number.isFinite(opacity.value) ? opacity.value : 0.22;
  const safeAngle = Number.isFinite(angleDeg.value) ? angleDeg.value : 45;
  const safeFontSize = Number.isFinite(fontSizePt.value) ? fontSizePt.value : 42;
  emit("submit", {
    text: mode.value === "text" ? text.value.trim() : undefined,
    imageBase64: mode.value === "image" ? imageBase64.value : undefined,
    imageMime: mode.value === "image" ? imageMime.value : undefined,
    opacity: Math.max(0.05, Math.min(0.8, safeOpacity)),
    angleDeg: Math.max(-90, Math.min(90, safeAngle)),
    fontSizePt: Math.max(12, Math.min(144, safeFontSize)),
    color: hexToRgbTuple(colorHex.value),
    pages,
  });
}
</script>

<style scoped lang="scss">
.watermarkModalBackdrop {
  position: fixed;
  inset: 0;
  z-index: var(--uiZPopover);
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--uiScrim);

  .watermarkModalCard {
    width: min(440px, 92vw);
    padding: 16px;
    border: 1px solid var(--uiBorderDefault);
    border-radius: var(--uiRadiusCard);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowModal);
    display: flex;
    flex-direction: column;
    gap: 12px;

    .modalHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;

      h3 {
        margin: 0;
        font-size: 15px;
        color: var(--uiTextPrimary);
      }

      .closeBtn {
        border: none;
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: 18px;
        cursor: pointer;
      }
    }

    .nonRedactionNotice {
      padding: 8px 10px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: 12px;
      line-height: 1.5;
    }

    .modeRow {
      display: flex;
      gap: 6px;

      .modeTab {
        flex: 1;
        padding: 6px 10px;
        border: 1px solid var(--uiBorderControl);
        border-radius: var(--uiRadiusSm);
        background: var(--uiBgSurface);
        color: var(--uiTextSecondary);
        font-size: 12px;
        cursor: pointer;

        &.active {
          border-color: var(--uiBrand);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
          font-weight: 500;
        }
      }
    }

    .fieldGroup {
      display: flex;
      flex-direction: column;
      gap: 6px;

      .fieldLabel {
        font-size: 12px;
        color: var(--uiTextSecondary);
      }

      .fieldInput,
      .numInput {
        padding: 6px 8px;
        border: 1px solid var(--uiBorderControl);
        border-radius: var(--uiRadiusXs);
        background: var(--uiBgSurface);
        color: var(--uiTextPrimary);
        font-size: 13px;
        outline: none;

        &:focus {
          border-color: var(--uiBrand);
        }
      }

      .numInput {
        width: 74px;
      }

      .colorInput {
        width: 34px;
        height: 28px;
        padding: 0;
        border: 1px solid var(--uiBorderControl);
        border-radius: var(--uiRadiusXs);
        background: transparent;
      }

      .fieldRow {
        display: flex;
        align-items: center;
        gap: 12px;
      }

      .inlineField {
        display: flex;
        align-items: center;
        gap: 6px;
        font-size: 12px;
        color: var(--uiTextSecondary);

        &.grow {
          flex: 1;
          input {
            flex: 1;
          }
        }
      }

      .uploadRow {
        display: flex;
        align-items: center;
        gap: 8px;

        .fileName {
          font-size: 12px;
          color: var(--uiTextSecondary);
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }

      .scopeRow {
        display: flex;
        flex-wrap: wrap;
        gap: 10px;

        .radioOpt {
          display: inline-flex;
          align-items: center;
          gap: 4px;
          font-size: 12px;
          color: var(--uiTextPrimary);
        }
      }

      .hiddenInput {
        display: none;
      }
    }

    .errorMsg {
      margin: 0;
      font-size: 12px;
      color: var(--uiDangerText);
    }

    .modalFooter {
      display: flex;
      justify-content: flex-end;
      gap: 8px;
    }

    .actionBtn {
      padding: 6px 12px;
      border: 1px solid var(--uiBorderControl);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      font-size: 12px;
      cursor: pointer;

      &:hover {
        background: var(--uiFillSubtle);
      }

      &.primary {
        border-color: transparent;
        background: var(--uiBrandFill);
        color: var(--uiTextOnBrand);
      }
    }
  }
}
</style>
