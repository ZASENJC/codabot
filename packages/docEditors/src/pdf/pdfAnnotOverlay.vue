<template>
  <div
    ref="overlayRef"
    class="pdfAnnotOverlay"
    :class="{ drawingActive: isDrawingTool && !readOnly }"
    @pointerdown="onPointerDown"
    @pointermove="onPointerMove"
    @pointerup="onPointerUp"
    @pointercancel="onPointerCancel"
  >
    <!-- 现有批注热区（选择模式下可点选编辑或删除） -->
    <div v-if="overlay && overlay.annotations.length" class="existingAnnotLayer">
      <template v-for="annot in overlay.annotations" :key="annot.id">
        <button
          type="button"
          class="annotHitBox"
          :class="{
            selected: selectedAnnotId === annot.id,
            interactive: activeTool === 'select',
          }"
          :style="rectStyle(annot.rect)"
          :title="annotTooltip(annot)"
          @click.stop="selectAnnot(annot)"
        />
      </template>
    </div>

    <!-- 交互式 AcroForm 表单控件（选择模式下可直接在页内填写） -->
    <div v-if="overlay && overlay.formFields.length" class="formLayer">
      <template v-for="field in overlay.formFields" :key="field.fieldId">
        <div
          v-if="field.rect"
          class="formFieldWrap"
          :class="{ readOnlyField: field.readOnly || readOnly || field.kind === 'signature' }"
          :style="rectStyle(field.rect)"
          :title="fieldTitle(field)"
        >
          <input
            v-if="field.kind === 'text'"
            type="text"
            class="formTextInput"
            :value="formDraftValue(field)"
            :disabled="readOnly || field.readOnly || activeTool !== 'select'"
            :aria-label="field.name"
            @input="onFormDraftInput(field.fieldId, $event)"
            @blur="commitFormField(field)"
            @keydown.stop="onFormTextKeydown(field, $event)"
          />
          <select
            v-else-if="field.kind === 'radio' && field.options.length > 0"
            class="formSelectInput"
            :value="formDraftValue(field)"
            :disabled="readOnly || field.readOnly || activeTool !== 'select'"
            :aria-label="field.name"
            @change="onChoiceFieldChange(field, $event)"
            @keydown.stop
          >
            <option value="Off">未选</option>
            <option v-for="opt in field.options" :key="opt" :value="opt">{{ opt }}</option>
          </select>
          <label
            v-else-if="field.kind === 'checkbox' || field.kind === 'radio'"
            class="formCheckLabel"
          >
            <input
              type="checkbox"
              class="formCheckInput"
              :checked="isFieldChecked(field)"
              :disabled="readOnly || field.readOnly || activeTool !== 'select'"
              :aria-label="field.name"
              @change="onCheckFieldChange(field, $event)"
            />
          </label>
          <select
            v-else-if="field.kind === 'choice'"
            class="formSelectInput"
            :value="formDraftValue(field)"
            :disabled="readOnly || field.readOnly || activeTool !== 'select'"
            :aria-label="field.name"
            @change="onChoiceFieldChange(field, $event)"
            @keydown.stop
          >
            <option value="" />
            <option v-for="opt in field.options" :key="opt" :value="opt">{{ opt }}</option>
          </select>
          <span v-else-if="field.kind === 'signature'" class="formSigBadge">
            签名栏
          </span>
        </div>
      </template>
    </div>

    <!-- 正在手绘 / 框选 / 拉线时的实时 SVG 预览 -->
    <svg
      v-if="draftPreviewVisible"
      class="draftSvgLayer"
      viewBox="0 0 1000 1000"
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <polyline
        v-if="activeTool === 'ink' && inkPoints.length > 1"
        :points="inkSvgPoints"
        fill="none"
        :stroke="activeColorCss"
        stroke-width="3"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <rect
        v-else-if="activeTool === 'rect' && dragRect"
        :x="dragRect.x * 1000"
        :y="dragRect.y * 1000"
        :width="dragRect.w * 1000"
        :height="dragRect.h * 1000"
        fill="none"
        :stroke="activeColorCss"
        stroke-width="2.5"
      />
      <ellipse
        v-else-if="activeTool === 'ellipse' && dragRect"
        :cx="(dragRect.x + dragRect.w / 2) * 1000"
        :cy="(dragRect.y + dragRect.h / 2) * 1000"
        :rx="(dragRect.w / 2) * 1000"
        :ry="(dragRect.h / 2) * 1000"
        fill="none"
        :stroke="activeColorCss"
        stroke-width="2.5"
      />
      <line
        v-else-if="activeTool === 'line' && dragStart && dragCurrent"
        :x1="dragStart[0] * 1000"
        :y1="dragStart[1] * 1000"
        :x2="dragCurrent[0] * 1000"
        :y2="dragCurrent[1] * 1000"
        :stroke="activeColorCss"
        stroke-width="2.5"
        stroke-linecap="round"
      />
    </svg>

    <!-- 文本框 / 便签新建输入浮窗 -->
    <div
      v-if="textComposer"
      class="annotPopover composerPopover"
      :style="popoverStyle(textComposer.rect)"
      @pointerdown.stop
      @keydown.stop
    >
      <div class="popoverTitle">
        {{ textComposer.kind === "freeText" ? "添加文本框" : "添加便签批注" }}
      </div>
      <textarea
        ref="composerInputRef"
        v-model="textComposer.text"
        class="popoverTextarea"
        rows="3"
        placeholder="输入批注文字…"
        @keydown="onComposerKeydown"
      />
      <div class="popoverActions">
        <button type="button" class="popBtn" @click="textComposer = null">取消</button>
        <button
          type="button"
          class="popBtn primary"
          :disabled="!textComposer.text.trim()"
          @click="submitTextComposer"
        >
          确定
        </button>
      </div>
    </div>

    <!-- 印章选择浮窗（预设文字印章或 PNG/JPEG 图片印章） -->
    <div
      v-if="stampComposer"
      class="annotPopover stampPopover"
      :style="popoverStyle(stampComposer.rect)"
      @pointerdown.stop
      @keydown.stop
    >
      <div class="popoverTitle">放置印章（仅视觉遮盖，不删除原内容）</div>
      <div class="stampPresets">
        <button
          v-for="label in stampPresetLabels"
          :key="label"
          type="button"
          class="popBtn"
          @click="submitTextStamp(label)"
        >
          {{ label }}
        </button>
      </div>
      <div class="stampUploadRow">
        <input
          v-model="stampCustomText"
          type="text"
          class="popoverInput"
          placeholder="自定义印章文字…"
          @keydown="onStampInputKeydown"
        />
        <button
          type="button"
          class="popBtn primary"
          :disabled="!stampCustomText.trim()"
          @click="submitTextStamp(stampCustomText)"
        >
          文字章
        </button>
      </div>
      <div class="popoverActions">
        <button type="button" class="popBtn" @click="stampFileInputRef?.click()">
          选择图片 (PNG/JPG)
        </button>
        <button type="button" class="popBtn" @click="stampComposer = null">取消</button>
      </div>
      <input
        ref="stampFileInputRef"
        type="file"
        accept="image/png,image/jpeg"
        class="hiddenFileInput"
        @change="onStampImagePicked"
      />
    </div>

    <!-- 已选批注编辑 / 删除浮窗 -->
    <div
      v-if="selectedAnnot && !readOnly"
      class="annotPopover editPopover"
      :style="popoverStyle(selectedAnnot.rect)"
      @pointerdown.stop
      @keydown.stop
    >
      <div class="popoverTitle">
        <span>{{ annotKindLabel(selectedAnnot.subtype) }}</span>
        <span v-if="selectedAnnot.author" class="popoverAuthor">{{ selectedAnnot.author }}</span>
      </div>
      <textarea
        v-model="editContent"
        class="popoverTextarea"
        rows="2"
        placeholder="批注说明内容…"
      />
      <div class="popoverMetaRow">
        <label class="metaSlider">
          <span>不透明度</span>
          <input v-model.number="editOpacity" type="range" min="0.1" max="1" step="0.05" />
        </label>
      </div>
      <div class="popoverActions">
        <button type="button" class="popBtn danger" @click="deleteSelectedAnnot">删除</button>
        <button type="button" class="popBtn" @click="selectedAnnotId = ''">关闭</button>
        <button type="button" class="popBtn primary" @click="saveSelectedAnnot">更新</button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { createImeGuard } from "../core/index";
import { useDocHost } from "../host";
import type {
  NormalizedRect,
  PdfAnnotKind,
  PdfAnnotation,
  PdfEditorTool,
  PdfFormField,
  PdfPageOverlay,
} from "../types";

const maxStampImageBytes = 16 * 1024 * 1024;
const stampPresetLabels = ["已审阅", "批准", "机密", "草稿", "归档"];

const props = defineProps<{
  page: number;
  readOnly: boolean;
  activeTool: PdfEditorTool;
  activeColor: [number, number, number];
  overlay: PdfPageOverlay | null;
}>();

const emit = defineEmits<{
  addAnnot: [op: Record<string, unknown>];
  updateAnnot: [page: number, annotId: string, patch: Record<string, unknown>];
  deleteAnnot: [page: number, annotId: string];
  fillForm: [fieldId: string, value: string | boolean];
}>();

const host = useDocHost();
const overlayRef = ref<HTMLElement | null>(null);
const composerInputRef = ref<HTMLTextAreaElement | null>(null);
const stampFileInputRef = ref<HTMLInputElement | null>(null);

const selectedAnnotId = ref("");
const editContent = ref("");
const editOpacity = ref(0.85);
const formDrafts = ref<Record<string, string>>({});

const textComposer = ref<{ kind: "freeText" | "note"; rect: NormalizedRect; text: string } | null>(null);
const stampComposer = ref<{ rect: NormalizedRect } | null>(null);
const stampCustomText = ref("");

const activePointerId = ref<number | null>(null);
const inkPoints = ref<Array<[number, number]>>([]);
const dragStart = ref<[number, number] | null>(null);
const dragCurrent = ref<[number, number] | null>(null);

const imeGuard = createImeGuard();
let detachIme: (() => void) | undefined;
let detachParentMouseUp: (() => void) | undefined;
let unmounted = false;

const isTextMarkupTool = computed(
  () =>
    props.activeTool === "highlight"
    || props.activeTool === "underline"
    || props.activeTool === "strikeout",
);

const isDrawingTool = computed(
  () => props.activeTool !== "select" && !isTextMarkupTool.value,
);

const activeColorCss = computed(() => {
  const [r, g, b] = props.activeColor;
  return `rgb(${Math.round(r * 255)}, ${Math.round(g * 255)}, ${Math.round(b * 255)})`;
});

const selectedAnnot = computed<PdfAnnotation | null>(() => {
  if (!selectedAnnotId.value || !props.overlay) return null;
  return props.overlay.annotations.find(a => a.id === selectedAnnotId.value) ?? null;
});

const dragRect = computed<NormalizedRect | null>(() => {
  if (!dragStart.value || !dragCurrent.value) return null;
  const x0 = Math.min(dragStart.value[0], dragCurrent.value[0]);
  const y0 = Math.min(dragStart.value[1], dragCurrent.value[1]);
  const x1 = Math.max(dragStart.value[0], dragCurrent.value[0]);
  const y1 = Math.max(dragStart.value[1], dragCurrent.value[1]);
  return { x: x0, y: y0, w: Math.max(x1 - x0, 0.004), h: Math.max(y1 - y0, 0.004) };
});

const draftPreviewVisible = computed(
  () =>
    (props.activeTool === "ink" && inkPoints.value.length > 1)
    || ((props.activeTool === "rect" || props.activeTool === "ellipse" || props.activeTool === "line")
      && Boolean(dragStart.value && dragCurrent.value)),
);

const inkSvgPoints = computed(() =>
  inkPoints.value.map(([x, y]) => `${(x * 1000).toFixed(1)},${(y * 1000).toFixed(1)}`).join(" "),
);

function clamp01(v: number): number {
  return Math.max(0, Math.min(1, v));
}

function rectStyle(rect: NormalizedRect) {
  return {
    left: `${rect.x * 100}%`,
    top: `${rect.y * 100}%`,
    width: `${Math.max(rect.w * 100, 1.2)}%`,
    height: `${Math.max(rect.h * 100, 1.2)}%`,
  };
}

function popoverStyle(rect: NormalizedRect) {
  const leftPct = Math.min(Math.max(rect.x * 100, 2), 62);
  const topPct = rect.y > 0.65 ? Math.max((rect.y - 0.24) * 100, 2) : Math.min((rect.y + rect.h + 0.015) * 100, 76);
  return {
    left: `${leftPct}%`,
    top: `${topPct}%`,
  };
}

function annotTooltip(annot: PdfAnnotation): string {
  const parts = [annotKindLabel(annot.subtype)];
  if (annot.author) parts.push(annot.author);
  if (annot.contents) parts.push(annot.contents);
  return parts.join(" · ");
}

function annotKindLabel(subtype: string): string {
  const lower = subtype.toLowerCase();
  if (lower === "highlight") return "高亮";
  if (lower === "underline") return "下划线";
  if (lower === "strikeout") return "删除线";
  if (lower === "ink") return "手绘";
  if (lower === "freetext") return "文本框";
  if (lower === "square") return "矩形";
  if (lower === "circle") return "椭圆";
  if (lower === "line") return "直线";
  if (lower === "stamp") return "印章";
  if (lower === "text") return "便签";
  return subtype;
}

function fieldTitle(field: PdfFormField): string {
  if (field.kind === "signature") return `${field.name}（数字签名栏不可填写）`;
  return field.readOnly ? `${field.name}（只读表单项）` : field.name;
}

function formDraftValue(field: PdfFormField): string {
  if (Object.prototype.hasOwnProperty.call(formDrafts.value, field.fieldId)) {
    return formDrafts.value[field.fieldId] ?? "";
  }
  return field.value ?? "";
}

function isFieldChecked(field: PdfFormField): boolean {
  const val = (field.value ?? "").trim().toLowerCase();
  return Boolean(val) && val !== "off" && val !== "false" && val !== "0";
}

function onFormDraftInput(fieldId: string, event: Event) {
  formDrafts.value[fieldId] = (event.target as HTMLInputElement).value;
}

function commitFormField(field: PdfFormField) {
  if (props.readOnly || field.readOnly || imeGuard.active) return;
  const nextVal = formDraftValue(field);
  if (nextVal === (field.value ?? "")) return;
  emit("fillForm", field.fieldId, nextVal);
}

function onFormTextKeydown(field: PdfFormField, event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Enter") {
    event.preventDefault();
    commitFormField(field);
  }
}

function onComposerKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
    event.preventDefault();
    submitTextComposer();
  } else if (event.key === "Escape") {
    event.preventDefault();
    textComposer.value = null;
  }
}

function onStampInputKeydown(event: KeyboardEvent) {
  if (imeGuard.isComposingEvent(event)) return;
  if (event.key === "Enter") {
    event.preventDefault();
    submitTextStamp(stampCustomText.value);
  } else if (event.key === "Escape") {
    event.preventDefault();
    stampComposer.value = null;
  }
}

function onCheckFieldChange(field: PdfFormField, event: Event) {
  if (props.readOnly || field.readOnly) return;
  const checked = (event.target as HTMLInputElement).checked;
  emit("fillForm", field.fieldId, checked);
}

function onChoiceFieldChange(field: PdfFormField, event: Event) {
  if (props.readOnly || field.readOnly) return;
  const val = (event.target as HTMLSelectElement).value;
  formDrafts.value[field.fieldId] = val;
  emit("fillForm", field.fieldId, val);
}

function selectAnnot(annot: PdfAnnotation) {
  if (props.activeTool !== "select" || props.readOnly) return;
  selectedAnnotId.value = annot.id;
  editContent.value = annot.contents ?? "";
  editOpacity.value = Number.isFinite(annot.opacity) ? annot.opacity : 0.85;
}

function saveSelectedAnnot() {
  if (!selectedAnnot.value) return;
  emit("updateAnnot", props.page, selectedAnnot.value.id, {
    content: editContent.value,
    opacity: editOpacity.value,
  });
  selectedAnnotId.value = "";
}

function deleteSelectedAnnot() {
  if (!selectedAnnot.value) return;
  emit("deleteAnnot", props.page, selectedAnnot.value.id);
  selectedAnnotId.value = "";
}

function pointerToNormalized(event: PointerEvent): [number, number] | null {
  const el = overlayRef.value;
  if (!el) return null;
  const bounds = el.getBoundingClientRect();
  if (bounds.width <= 0 || bounds.height <= 0) return null;
  return [
    clamp01((event.clientX - bounds.left) / bounds.width),
    clamp01((event.clientY - bounds.top) / bounds.height),
  ];
}

function onPointerDown(event: PointerEvent) {
  if (props.readOnly || !isDrawingTool.value || event.button !== 0) return;
  const pt = pointerToNormalized(event);
  if (!pt) return;
  selectedAnnotId.value = "";

  if (props.activeTool === "freeText" || props.activeTool === "note") {
    const w = props.activeTool === "freeText" ? 0.26 : 0.036;
    const h = props.activeTool === "freeText" ? 0.06 : 0.036;
    textComposer.value = {
      kind: props.activeTool,
      rect: { x: Math.min(pt[0], 1 - w), y: Math.min(pt[1], 1 - h), w, h },
      text: "",
    };
    void nextTick(() => composerInputRef.value?.focus());
    return;
  }

  if (props.activeTool === "stamp") {
    const w = 0.2;
    const h = 0.08;
    stampComposer.value = {
      rect: { x: Math.min(pt[0], 1 - w), y: Math.min(pt[1], 1 - h), w, h },
    };
    return;
  }

  activePointerId.value = event.pointerId;
  overlayRef.value?.setPointerCapture(event.pointerId);

  if (props.activeTool === "ink") {
    inkPoints.value = [pt];
  } else {
    dragStart.value = pt;
    dragCurrent.value = pt;
  }
}

function onPointerMove(event: PointerEvent) {
  if (activePointerId.value !== event.pointerId) return;
  const pt = pointerToNormalized(event);
  if (!pt) return;

  if (props.activeTool === "ink") {
    const last = inkPoints.value.at(-1);
    if (!last || Math.hypot(pt[0] - last[0], pt[1] - last[1]) >= 0.003) {
      if (inkPoints.value.length < 400) {
        inkPoints.value = [...inkPoints.value, pt];
      }
    }
  } else {
    dragCurrent.value = pt;
  }
}

function resetDrawState() {
  activePointerId.value = null;
  inkPoints.value = [];
  dragStart.value = null;
  dragCurrent.value = null;
}

function onPointerCancel() {
  resetDrawState();
}

function onPointerUp(event: PointerEvent) {
  if (activePointerId.value !== event.pointerId) return;
  try {
    overlayRef.value?.releasePointerCapture(event.pointerId);
  } catch {
    // ignore
  }

  if (props.activeTool === "ink") {
    const stroke = inkPoints.value;
    resetDrawState();
    if (stroke.length >= 2) {
      emit("addAnnot", {
        op: "pdf.annotAdd",
        page: props.page,
        kind: "ink" as PdfAnnotKind,
        points: [stroke],
        color: props.activeColor,
        borderWidth: 2,
      });
    }
    return;
  }

  if (props.activeTool === "line" && dragStart.value && dragCurrent.value) {
    const p0 = dragStart.value;
    const p1 = dragCurrent.value;
    const rect = dragRect.value;
    resetDrawState();
    if (Math.hypot(p1[0] - p0[0], p1[1] - p0[1]) >= 0.008 && rect) {
      emit("addAnnot", {
        op: "pdf.annotAdd",
        page: props.page,
        kind: "line" as PdfAnnotKind,
        rect,
        points: [[p0, p1]],
        color: props.activeColor,
        borderWidth: 2,
      });
    }
    return;
  }

  if ((props.activeTool === "rect" || props.activeTool === "ellipse") && dragRect.value) {
    const rect = dragRect.value;
    const kind = props.activeTool;
    resetDrawState();
    if (rect.w >= 0.008 && rect.h >= 0.008) {
      emit("addAnnot", {
        op: "pdf.annotAdd",
        page: props.page,
        kind,
        rect,
        color: props.activeColor,
        borderWidth: 2,
      });
    }
    return;
  }

  resetDrawState();
}

function handleTextSelectionMarkup() {
  if (props.readOnly || !isTextMarkupTool.value || !overlayRef.value) return;
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || sel.rangeCount === 0) return;

  const pageBox = overlayRef.value.parentElement;
  if (!pageBox) return;
  const range = sel.getRangeAt(0);
  if (!pageBox.contains(range.commonAncestorContainer)) return;

  const boxRect = pageBox.getBoundingClientRect();
  if (boxRect.width <= 0 || boxRect.height <= 0) return;

  const quads: NormalizedRect[] = [];
  for (const cr of Array.from(range.getClientRects())) {
    if (cr.width < 2 || cr.height < 2) continue;
    const x0 = clamp01((cr.left - boxRect.left) / boxRect.width);
    const y0 = clamp01((cr.top - boxRect.top) / boxRect.height);
    const x1 = clamp01((cr.right - boxRect.left) / boxRect.width);
    const y1 = clamp01((cr.bottom - boxRect.top) / boxRect.height);
    if (x1 - x0 >= 0.002 && y1 - y0 >= 0.002) {
      quads.push({ x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
    }
  }
  if (!quads.length) return;

  const minX = Math.min(...quads.map(q => q.x));
  const minY = Math.min(...quads.map(q => q.y));
  const maxX = Math.max(...quads.map(q => q.x + q.w));
  const maxY = Math.max(...quads.map(q => q.y + q.h));

  const selectedText = sel.toString().trim().slice(0, 200);
  sel.removeAllRanges();

  emit("addAnnot", {
    op: "pdf.annotAdd",
    page: props.page,
    kind: props.activeTool as PdfAnnotKind,
    rect: { x: minX, y: minY, w: maxX - minX, h: maxY - minY },
    quads,
    color: props.activeColor,
    opacity: props.activeTool === "highlight" ? 0.42 : 0.95,
    content: selectedText || undefined,
  });
}

function submitTextComposer() {
  if (!textComposer.value || imeGuard.active) return;
  const text = textComposer.value.text.trim();
  if (!text) return;
  const { kind, rect } = textComposer.value;
  textComposer.value = null;
  emit("addAnnot", {
    op: "pdf.annotAdd",
    page: props.page,
    kind,
    rect,
    content: text,
    color: props.activeColor,
    fontSizePt: 12,
  });
}

function submitTextStamp(label: string) {
  const clean = label.trim();
  if (!stampComposer.value || !clean) return;
  const { rect } = stampComposer.value;
  stampComposer.value = null;
  stampCustomText.value = "";
  emit("addAnnot", {
    op: "pdf.annotAdd",
    page: props.page,
    kind: "stamp" as PdfAnnotKind,
    rect,
    content: clean,
    color: props.activeColor,
    opacity: 0.92,
  });
}

async function onStampImagePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || !stampComposer.value) return;
  const mime = file.type.toLowerCase();
  if (mime !== "image/png" && mime !== "image/jpeg") {
    host.notify("印章图片仅支持 PNG 或 JPEG 格式（不支持 SVG/HTML）", "warning");
    return;
  }
  if (file.size > maxStampImageBytes) {
    host.notify("印章图片体积不能超过 16 MiB", "warning");
    return;
  }
  const targetRect = { ...stampComposer.value.rect };
  try {
    const dataUrl = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result ?? ""));
      reader.onerror = () => reject(new Error("读取图片失败"));
      reader.readAsDataURL(file);
    });
    if (unmounted || !stampComposer.value) return;
    stampComposer.value = null;
    emit("addAnnot", {
      op: "pdf.annotAdd",
      page: props.page,
      kind: "stamp" as PdfAnnotKind,
      rect: targetRect,
      imageBase64: dataUrl,
      opacity: 0.95,
    });
  } catch {
    if (!unmounted) host.notify("读取印章图片失败", "danger");
  }
}

watch(
  () => props.overlay,
  () => {
    formDrafts.value = {};
  },
);

watch(
  () => props.activeTool,
  () => {
    selectedAnnotId.value = "";
    textComposer.value = null;
    stampComposer.value = null;
    resetDrawState();
  },
);

onMounted(() => {
  if (overlayRef.value) {
    detachIme = imeGuard.attach(overlayRef.value);
    const parent = overlayRef.value.parentElement;
    if (parent) {
      const handler = () => handleTextSelectionMarkup();
      parent.addEventListener("mouseup", handler);
      detachParentMouseUp = () => parent.removeEventListener("mouseup", handler);
    }
  }
});

onBeforeUnmount(() => {
  unmounted = true;
  detachIme?.();
  detachParentMouseUp?.();
});
</script>

<style scoped lang="scss">
.pdfAnnotOverlay {
  position: absolute;
  inset: 0;
  pointer-events: none;

  &.drawingActive {
    pointer-events: auto;
    cursor: crosshair;
    touch-action: none;
  }

  .existingAnnotLayer,
  .formLayer,
  .draftSvgLayer {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .draftSvgLayer {
    width: 100%;
    height: 100%;
  }

  .annotHitBox {
    position: absolute;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 2px;
    background: transparent;
    pointer-events: none;

    &.interactive {
      pointer-events: auto;
      cursor: pointer;

      &:hover {
        border-color: var(--uiBrand);
        background: var(--uiBrandTint);
      }
    }

    &.selected {
      border: 1.5px solid var(--uiBrand);
      background: var(--uiBrandTint);
    }
  }

  .formFieldWrap {
    position: absolute;
    display: flex;
    align-items: center;
    pointer-events: auto;
    border: 1px solid rgba(15, 23, 42, 0.32);
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.9);
    overflow: hidden;

    &.readOnlyField {
      background: transparent;
      border-style: dashed;
      pointer-events: none;
    }

    .formTextInput,
    .formSelectInput {
      width: 100%;
      height: 100%;
      padding: 0 4px;
      border: none;
      background: transparent;
      color: #111827;
      font-size: 11px;
      outline: none;
    }

    .formCheckLabel {
      width: 100%;
      height: 100%;
      display: flex;
      align-items: center;
      justify-content: center;
      cursor: pointer;

      .formCheckInput {
        margin: 0;
        cursor: pointer;
      }
    }

    .formSigBadge {
      padding: 0 4px;
      font-size: 10px;
      color: var(--uiWarningText);
      background: var(--uiWarningTint);
      white-space: nowrap;
    }
  }

  .annotPopover {
    position: absolute;
    z-index: var(--uiZPopover);
    width: 240px;
    padding: 10px;
    border: 1px solid var(--uiBorderDefault);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowFloat);
    pointer-events: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;

    .popoverTitle {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 6px;
      font-size: 12px;
      font-weight: 600;
      color: var(--uiTextPrimary);

      .popoverAuthor {
        font-weight: 400;
        color: var(--uiTextTertiary);
      }
    }

    .popoverTextarea,
    .popoverInput {
      width: 100%;
      box-sizing: border-box;
      padding: 6px 8px;
      border: 1px solid var(--uiBorderControl);
      border-radius: var(--uiRadiusXs);
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      font-size: 12px;
      resize: vertical;
      outline: none;

      &:focus {
        border-color: var(--uiBrand);
      }
    }

    .stampPresets {
      display: flex;
      flex-wrap: wrap;
      gap: 4px;
    }

    .stampUploadRow {
      display: flex;
      gap: 6px;
      align-items: center;
    }

    .popoverMetaRow {
      display: flex;
      align-items: center;
      gap: 8px;

      .metaSlider {
        display: flex;
        align-items: center;
        gap: 6px;
        width: 100%;
        font-size: 11px;
        color: var(--uiTextSecondary);

        input {
          flex: 1;
        }
      }
    }

    .popoverActions {
      display: flex;
      justify-content: flex-end;
      gap: 6px;
    }

    .popBtn {
      padding: 4px 9px;
      border: 1px solid var(--uiBorderControl);
      border-radius: var(--uiRadiusXs);
      background: var(--uiBgSurface);
      color: var(--uiTextPrimary);
      font-size: 12px;
      cursor: pointer;

      &:hover:not(:disabled) {
        background: var(--uiFillSubtle);
      }

      &:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }

      &.primary {
        border-color: transparent;
        background: var(--uiBrandFill);
        color: var(--uiTextOnBrand);
      }

      &.danger {
        border-color: transparent;
        background: var(--uiDangerTint);
        color: var(--uiDangerText);
      }
    }

    .hiddenFileInput {
      display: none;
    }
  }
}
</style>
