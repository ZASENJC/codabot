<template>
  <!-- 形状与文本框 -->
  <div v-if="element.kind === 'shape'" class="elShapeBox">
    <svg
      v-if="hasVisibleVector"
      class="shapeSvg"
      :style="flipOnlyStyle"
      :viewBox="`0 0 ${vbW} ${vbH}`"
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      <defs>
        <linearGradient
          v-if="element.fill?.kind === 'linearGradient'"
          :id="gradId"
          :gradientTransform="`rotate(${element.fill.angleDeg}, 0.5, 0.5)`"
        >
          <stop
            v-for="(st, si) in element.fill.stops"
            :key="si"
            :offset="`${Math.round(st.position * 100)}%`"
            :stop-color="st.color"
            :stop-opacity="st.alpha"
          />
        </linearGradient>
        <radialGradient v-else-if="element.fill?.kind === 'radialGradient'" :id="gradId">
          <stop
            v-for="(st, si) in element.fill.stops"
            :key="si"
            :offset="`${Math.round(st.position * 100)}%`"
            :stop-color="st.color"
            :stop-opacity="st.alpha"
          />
        </radialGradient>
        <pattern
          v-else-if="element.fill?.kind === 'picture' && pictureFillUrl"
          :id="gradId"
          patternUnits="objectBoundingBox"
          width="1"
          height="1"
        >
          <image
            :href="pictureFillUrl"
            :width="vbW"
            :height="vbH"
            preserveAspectRatio="xMidYMid slice"
          />
        </pattern>
      </defs>

      <template v-if="element.geometry.paths.length > 0">
        <path
          v-for="(sub, pi) in element.geometry.paths"
          :key="pi"
          :d="sub.d"
          :fill="pathFillFor(sub.fillMode)"
          :fill-opacity="pathFillOpacity(sub.fillMode)"
          :stroke="sub.stroke && element.stroke ? element.stroke.color : 'none'"
          :stroke-opacity="element.stroke ? element.stroke.alpha : 1"
          :stroke-width="sub.stroke && element.stroke ? strokeWidthSvg : 0"
          :stroke-dasharray="sub.stroke ? strokeDash : undefined"
          vector-effect="non-scaling-stroke"
        />
      </template>
      <rect
        v-else
        x="0"
        y="0"
        :width="vbW"
        :height="vbH"
        :fill="pathFillFor('norm')"
        :fill-opacity="pathFillOpacity('norm')"
        :stroke="element.stroke ? element.stroke.color : 'none'"
        :stroke-opacity="element.stroke ? element.stroke.alpha : 1"
        :stroke-width="element.stroke ? strokeWidthSvg : 0"
        :stroke-dasharray="strokeDash"
        vector-effect="non-scaling-stroke"
      />
    </svg>

    <div
      v-if="!isEditingThis && element.textBody && element.textBody.paragraphs.length > 0"
      class="shapeTextLayer"
      :style="textBoxContainerStyle"
    >
      <p
        v-for="(para, pi) in element.textBody.paragraphs"
        :key="pi"
        class="shapePara"
        :style="paragraphStyle(para)"
      >
        <span v-if="bulletText(para, pi)" class="paraBullet" :style="bulletColorStyle(para)">
          {{ bulletText(para, pi) }}
        </span>
        <span
          v-for="(run, ri) in para.runs"
          :key="ri"
          class="shapeRun"
          :style="runStyle(run, element.textBody)"
        >
          {{ run.text || (para.runs.length === 1 ? "\u00A0" : "") }}
        </span>
      </p>
    </div>
  </div>

  <!-- 图片 -->
  <div v-else-if="element.kind === 'image'" class="elImageBox">
    <img
      v-if="imageSrcUrl"
      :src="imageSrcUrl"
      :alt="element.alt || element.name || '图片'"
      class="slideImg"
      :style="imageStyle"
      draggable="false"
    />
    <div v-else class="assetFallback">
      <icon-photo :size="20" aria-hidden="true" />
      <span>{{ element.alt || "图片加载中…" }}</span>
    </div>
  </div>

  <!-- 表格 -->
  <div v-else-if="element.kind === 'table'" class="elTableBox">
    <table class="pptTable">
      <colgroup>
        <col
          v-for="(cw, ci) in colWidthPcts"
          :key="ci"
          :style="{ width: `${cw}%` }"
        />
      </colgroup>
      <tbody>
        <tr
          v-for="(row, ri) in element.rows"
          :key="ri"
          :style="{ height: `${Math.max(18, Math.round(row.heightEmu * scale))}px` }"
        >
          <template v-for="(cell, ci) in row.cells" :key="ci">
            <td
              v-if="!cell.hMerge && !cell.vMerge"
              class="pptCell"
              :class="{
                selectedCell:
                  isSelected &&
                  activeTableCell?.row === ri &&
                  activeTableCell?.col === ci,
              }"
              :colspan="cell.gridSpan > 1 ? cell.gridSpan : undefined"
              :rowspan="cell.rowSpan > 1 ? cell.rowSpan : undefined"
              :style="cellStyle(cell)"
              @pointerdown="emit('selectTableCell', ri, ci)"
              @dblclick.stop="emit('editTableCell', ri, ci)"
            >
              <textarea
                v-if="editingTableCell && editingTableCell.row === ri && editingTableCell.col === ci"
                ref="cellEditorRef"
                :value="editingCellDraft"
                class="cellInlineInput"
                aria-label="编辑表格单元格"
                @pointerdown.stop
                @mousedown.stop
                @dblclick.stop
                @input="emit('updateCellDraft', ($event.target as HTMLTextAreaElement).value)"
                @keydown="onCellKeydown"
                @blur="emit('commitCellEdit')"
              />
              <div v-else class="cellTextWrap">
                <p
                  v-for="(para, pi) in cell.textBody.paragraphs"
                  :key="pi"
                  class="cellPara"
                  :style="paragraphStyle(para)"
                >
                  <span
                    v-for="(run, rIdx) in para.runs"
                    :key="rIdx"
                    :style="runStyle(run, cell.textBody)"
                  >
                    {{ run.text || "\u00A0" }}
                  </span>
                </p>
              </div>
            </td>
          </template>
        </tr>
      </tbody>
    </table>
  </div>

  <!-- 组合图形（递归子坐标系） -->
  <div v-else-if="element.kind === 'group'" class="elGroupBox">
    <div
      v-for="child in element.children"
      :key="`${child.key.shapeId}:${child.key.order}`"
      class="groupChildWrap"
      :style="groupChildStyle(child, element.childSpace, element.transform)"
    >
      <slideElementView
        :element="child"
        :scale="groupChildScale(element.childSpace, element.transform)"
        :assetUrls="assetUrls"
        :uidPrefix="`${uidPrefix}g${element.key.shapeId}_`"
      />
    </div>
  </div>

  <!-- SmartArt（只读渲染 drawing 形状 + 保护徽标） -->
  <div v-else-if="element.kind === 'smartArt'" class="elSmartArtBox">
    <template v-if="element.drawing && element.drawing.length > 0">
      <div
        v-for="child in element.drawing"
        :key="`${child.key.shapeId}:${child.key.order}`"
        class="smartArtChild"
        :style="smartArtChildStyle(child, element.transform)"
      >
        <slideElementView
          :element="child"
          :scale="scale"
          :assetUrls="assetUrls"
          :uidPrefix="`${uidPrefix}sa${element.key.shapeId}_`"
        />
      </div>
    </template>
    <div v-else class="preservedPlaceholder">
      <icon-hierarchy :size="20" aria-hidden="true" />
      <span>SmartArt 图形（原生保留）</span>
    </div>
    <span class="nativeBadge">SmartArt</span>
  </div>

  <!-- 原生保留对象（图表、OLE、3D、媒体等） -->
  <div v-else class="elPreservedBox">
    <img
      v-if="preservedFallbackUrl"
      :src="preservedFallbackUrl"
      :alt="element.kindLabel"
      class="preservedFallbackImg"
      draggable="false"
    />
    <div v-else class="preservedPlaceholder">
      <icon-puzzle :size="16" class="preservedIcon" aria-hidden="true" />
      <span class="preservedTitle">{{ element.kindLabel || "原生对象" }}</span>
      <span class="preservedHint">保存时原样保留</span>
    </div>
    <span v-if="preservedFallbackUrl" class="nativeBadge">原生保留</span>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconHierarchy, IconPhoto, IconPuzzle } from "@tabler/icons-vue";
import { createImeGuard } from "../core/imeGuard";
import type {
  PptChildTransformSpace,
  PptPathFillMode,
  PptSlideElement,
  PptTableCell,
  PptTextBodyIr,
  PptTextParagraphIr,
  PptTextRunIr,
  PptTransformEmu,
} from "../types";
import {
  applyPathFillShade,
  emuPerPt,
  fillToCss,
  safeBlobUrl,
  sanitizeFontFamily,
  sanitizeHexColor,
  strokeDashArray,
} from "./presetCatalog";

defineOptions({ name: "slideElementView" });

const props = withDefaults(
  defineProps<{
    element: PptSlideElement;
    scale: number;
    assetUrls: Record<string, string>;
    uidPrefix?: string;
    isSelected?: boolean;
    isEditingThis?: boolean;
    activeTableCell?: { row: number; col: number } | null;
    editingTableCell?: { row: number; col: number } | null;
    editingCellDraft?: string;
  }>(),
  {
    uidPrefix: "el_",
    isSelected: false,
    isEditingThis: false,
    activeTableCell: null,
    editingTableCell: null,
    editingCellDraft: "",
  },
);

const emit = defineEmits<{
  selectTableCell: [row: number, col: number];
  editTableCell: [row: number, col: number];
  updateCellDraft: [value: string];
  commitCellEdit: [];
  cancelCellEdit: [];
}>();

const cellEditorRef = ref<HTMLTextAreaElement | HTMLTextAreaElement[] | null>(null);
const cellIme = createImeGuard();
let detachCellIme: (() => void) | undefined;

watch(
  () => props.editingTableCell,
  async editing => {
    detachCellIme?.();
    detachCellIme = undefined;
    if (!editing) return;
    await nextTick();
    const raw = cellEditorRef.value;
    const el = Array.isArray(raw) ? raw[0] : raw;
    if (el) {
      detachCellIme = cellIme.attach(el);
      el.focus();
      el.select();
    }
  },
);

onBeforeUnmount(() => {
  detachCellIme?.();
});

function onCellKeydown(event: KeyboardEvent) {
  if (cellIme.shouldBlockKey(event)) return;
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    emit("cancelCellEdit");
  } else if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault();
    event.stopPropagation();
    emit("commitCellEdit");
  }
}

const gradId = computed(
  () => `${props.uidPrefix}grad_${props.element.key.shapeId}_${props.element.key.order}`,
);

const flipOnlyStyle = computed<Record<string, string>>(() => {
  const tf: string[] = [];
  if (props.element.transform.flipH) tf.push("scaleX(-1)");
  if (props.element.transform.flipV) tf.push("scaleY(-1)");
  const out: Record<string, string> = {};
  if (tf.length) out.transform = tf.join(" ");
  return out;
});

const pictureFillUrl = computed(() =>
  props.element.kind === "shape" && props.element.fill?.kind === "picture"
    ? safeBlobUrl(props.assetUrls, props.element.fill.assetId)
    : null,
);

const imageSrcUrl = computed(() =>
  props.element.kind === "image" ? safeBlobUrl(props.assetUrls, props.element.assetId) : null,
);

const preservedFallbackUrl = computed(() =>
  props.element.kind === "preservedObject" ? safeBlobUrl(props.assetUrls, props.element.fallbackAssetId) : null,
);

const vbW = computed(() =>
  props.element.kind === "shape" ? Math.max(1, props.element.geometry.viewBoxW || 100) : 100,
);
const vbH = computed(() =>
  props.element.kind === "shape" ? Math.max(1, props.element.geometry.viewBoxH || 100) : 100,
);

const hasVisibleVector = computed(() => {
  if (props.element.kind !== "shape") return false;
  const hasFill = Boolean(props.element.fill && props.element.fill.kind !== "none");
  const hasStroke = Boolean(props.element.stroke && props.element.stroke.widthEmu > 0);
  return hasFill || hasStroke;
});

const strokeWidthSvg = computed(() => {
  if (props.element.kind !== "shape" || !props.element.stroke) return 0;
  return Math.max(0.75, props.element.stroke.widthEmu * props.scale);
});

const strokeDash = computed(() =>
  props.element.kind === "shape" ? strokeDashArray(props.element.stroke, props.scale * emuPerPt) : undefined,
);

function pathFillFor(mode: PptPathFillMode): string {
  if (props.element.kind !== "shape" || mode === "none") return "none";
  const fill = props.element.fill;
  if (!fill || fill.kind === "none") return "none";
  if (fill.kind === "solid") return applyPathFillShade(fill.color, mode);
  if (fill.kind === "linearGradient" || fill.kind === "radialGradient" || fill.kind === "picture") {
    return `url(#${gradId.value})`;
  }
  return "none";
}

function pathFillOpacity(mode: PptPathFillMode): number {
  if (props.element.kind !== "shape" || mode === "none") return 0;
  const fill = props.element.fill;
  if (!fill || fill.kind === "none") return 0;
  if (fill.kind === "solid" || fill.kind === "picture") return fill.alpha;
  return 1;
}

const textBoxContainerStyle = computed(() => {
  if (props.element.kind !== "shape") return {};
  const tr = props.element.geometry.textRect ?? { l: 0, t: 0, r: 1, b: 1 };
  const tb = props.element.textBody;
  const padL = Math.max(2, Math.round((tb?.insetLeftEmu ?? 91_440) * props.scale));
  const padR = Math.max(2, Math.round((tb?.insetRightEmu ?? 91_440) * props.scale));
  const padT = Math.max(1, Math.round((tb?.insetTopEmu ?? 45_720) * props.scale));
  const padB = Math.max(1, Math.round((tb?.insetBottomEmu ?? 45_720) * props.scale));
  const justifyContent =
    tb?.anchor === "middle" ? "center" : tb?.anchor === "bottom" ? "flex-end" : "flex-start";
  return {
    left: `${(tr.l * 100).toFixed(2)}%`,
    top: `${(tr.t * 100).toFixed(2)}%`,
    width: `${Math.max(10, (tr.r - tr.l) * 100).toFixed(2)}%`,
    height: `${Math.max(10, (tr.b - tr.t) * 100).toFixed(2)}%`,
    padding: `${padT}px ${padR}px ${padB}px ${padL}px`,
    justifyContent,
  };
});

function autofitScale(tb?: PptTextBodyIr | null): number {
  if (!tb) return 1;
  if (typeof tb.autofit === "object" && tb.autofit !== null && "normAutofit" in tb.autofit) {
    // Rust pptxReader 已将 OOXML 万分比转为百分数（25..=100），此处按 /100 换算
    const raw = tb.autofit.normAutofit.fontScalePct;
    const ratio = raw > 500 ? raw / 100_000 : raw / 100;
    return Math.max(0.25, Math.min(1.5, ratio));
  }
  return 1;
}

function paragraphStyle(para: PptTextParagraphIr): Record<string, string> {
  const indentPx = Math.max(0, Math.round((para.marLEmu || 0) * props.scale));
  const mt = Math.round((para.spaceBeforePt || 0) * emuPerPt * props.scale);
  const mb = Math.round((para.spaceAfterPt || 0) * emuPerPt * props.scale);
  // Rust pptxReader 将 lineSpacingPct 存为行高倍率（如 1.2 / 1.5）；若上游传百分数（>10）则折算为倍率
  let lh = "1.28";
  if (typeof para.lineSpacingPct === "number" && Number.isFinite(para.lineSpacingPct) && para.lineSpacingPct > 0) {
    const ratio = para.lineSpacingPct > 10 ? para.lineSpacingPct / 100 : para.lineSpacingPct;
    lh = String(Math.max(0.9, Math.min(3, ratio)).toFixed(2));
  }
  return {
    textAlign: para.align || "left",
    paddingLeft: `${indentPx}px`,
    marginTop: `${mt}px`,
    marginBottom: `${mb}px`,
    lineHeight: lh,
  };
}

function runStyle(run: PptTextRunIr, tb?: PptTextBodyIr | null): Record<string, string> {
  const pt = (run.fontSizePt ?? 16) * autofitScale(tb);
  const px = Math.max(7, pt * emuPerPt * props.scale);
  const families = [
    sanitizeFontFamily(run.fontFamily),
    sanitizeFontFamily(run.fontFamilyEa),
    "system-ui",
    "sans-serif",
  ].filter(Boolean);
  const deco: string[] = [];
  if (run.underline) deco.push("underline");
  if (run.strike) deco.push("line-through");
  return {
    fontSize: `${px.toFixed(1)}px`,
    fontFamily: families.join(", "),
    fontWeight: run.bold ? "700" : "400",
    fontStyle: run.italic ? "italic" : "normal",
    textDecoration: deco.length ? deco.join(" ") : "none",
    color: sanitizeHexColor(run.color, "#14171D"),
    opacity: String(Math.max(0, Math.min(1, run.alpha ?? 1))),
  };
}

function bulletText(para: PptTextParagraphIr, index: number): string {
  const b = para.bullet;
  if (!b || b.kind === "none") return "";
  if (b.kind === "char") return `${b.ch} `;
  if (b.kind === "autoNum") return `${b.startAt + index}. `;
  return "";
}

function bulletColorStyle(para: PptTextParagraphIr): Record<string, string> {
  const b = para.bullet;
  if (b && b.kind === "char" && b.color) {
    return { color: sanitizeHexColor(b.color, "#14171D") };
  }
  const firstColor = para.runs[0]?.color;
  return firstColor ? { color: sanitizeHexColor(firstColor, "#14171D") } : {};
}

const imageStyle = computed<Record<string, string>>(() => {
  const out: Record<string, string> = {};
  const tf: string[] = [];
  if (props.element.transform.flipH) tf.push("scaleX(-1)");
  if (props.element.transform.flipV) tf.push("scaleY(-1)");
  if (tf.length) out.transform = tf.join(" ");
  if (props.element.kind === "image" && props.element.cropRect) {
    const { left, top, right, bottom } = props.element.cropRect;
    out.clipPath = `inset(${(top * 100).toFixed(1)}% ${(right * 100).toFixed(1)}% ${(bottom * 100).toFixed(1)}% ${(left * 100).toFixed(1)}%)`;
  }
  return out;
});

const colWidthPcts = computed(() => {
  if (props.element.kind !== "table") return [];
  const total = props.element.colWidthsEmu.reduce((a, b) => a + Math.max(1, b), 0) || 1;
  return props.element.colWidthsEmu.map(w => (Math.max(1, w) / total) * 100);
});

function cellStyle(cell: PptTableCell): Record<string, string> {
  const bg = fillToCss(cell.fill);
  const style: Record<string, string> = {};
  if (bg) style.background = bg;
  if (cell.borderColor) style.borderColor = cell.borderColor;
  return style;
}

function groupChildScale(cs: PptChildTransformSpace, groupT: PptTransformEmu): number {
  const sx = cs.chCx > 0 ? groupT.cx / cs.chCx : 1;
  const sy = cs.chCy > 0 ? groupT.cy / cs.chCy : 1;
  return props.scale * ((sx + sy) * 0.5);
}

function groupChildStyle(
  child: PptSlideElement,
  cs: PptChildTransformSpace,
  groupT: PptTransformEmu,
): Record<string, string> {
  const chCx = Math.max(1, cs.chCx || groupT.cx);
  const chCy = Math.max(1, cs.chCy || groupT.cy);
  const leftPct = ((child.transform.x - cs.chX) / chCx) * 100;
  const topPct = ((child.transform.y - cs.chY) / chCy) * 100;
  const wPct = (child.transform.cx / chCx) * 100;
  const hPct = (child.transform.cy / chCy) * 100;
  const tf: string[] = [];
  if (child.transform.rotDeg) tf.push(`rotate(${child.transform.rotDeg}deg)`);
  if (child.transform.flipH) tf.push("scaleX(-1)");
  if (child.transform.flipV) tf.push("scaleY(-1)");
  return {
    left: `${leftPct.toFixed(3)}%`,
    top: `${topPct.toFixed(3)}%`,
    width: `${Math.max(0.5, wPct).toFixed(3)}%`,
    height: `${Math.max(0.5, hPct).toFixed(3)}%`,
    transform: tf.length ? tf.join(" ") : "none",
  };
}

function smartArtChildStyle(child: PptSlideElement, parentT: PptTransformEmu): Record<string, string> {
  const pw = Math.max(1, parentT.cx);
  const ph = Math.max(1, parentT.cy);
  // 对齐 Rust pptxRender：若子元素坐标已落在容器局部区间 [0..pw, 0..ph] 则按局部坐标处理，否则按全局幻灯片坐标平移
  const looksLocal =
    child.transform.x >= 0 &&
    child.transform.y >= 0 &&
    child.transform.x + child.transform.cx <= pw + 91_440 &&
    child.transform.y + child.transform.cy <= ph + 91_440 &&
    (parentT.x > 91_440 || parentT.y > 91_440);
  const ox = looksLocal ? child.transform.x : child.transform.x - parentT.x;
  const oy = looksLocal ? child.transform.y : child.transform.y - parentT.y;
  const leftPct = (ox / pw) * 100;
  const topPct = (oy / ph) * 100;
  const wPct = (child.transform.cx / pw) * 100;
  const hPct = (child.transform.cy / ph) * 100;
  const tf: string[] = [];
  if (child.transform.rotDeg) tf.push(`rotate(${child.transform.rotDeg}deg)`);
  if (child.transform.flipH) tf.push("scaleX(-1)");
  if (child.transform.flipV) tf.push("scaleY(-1)");
  return {
    left: `${leftPct.toFixed(2)}%`,
    top: `${topPct.toFixed(2)}%`,
    width: `${Math.max(1, wPct).toFixed(2)}%`,
    height: `${Math.max(1, hPct).toFixed(2)}%`,
    transform: tf.length ? tf.join(" ") : "none",
  };
}
</script>

<style scoped lang="scss">
.elShapeBox {
  position: relative;
  width: 100%;
  height: 100%;

  .shapeSvg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
    pointer-events: none;
  }

  .shapeTextLayer {
    position: absolute;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    box-sizing: border-box;
    pointer-events: none;

    .shapePara {
      margin: 0;
      word-break: break-word;
      white-space: pre-wrap;

      .paraBullet {
        margin-right: 2px;
      }
    }
  }
}

.elImageBox {
  width: 100%;
  height: 100%;
  overflow: hidden;
  display: flex;
  align-items: center;
  justify-content: center;

  .slideImg {
    width: 100%;
    height: 100%;
    object-fit: fill;
    display: block;
    user-select: none;
  }

  .assetFallback {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    background: var(--uiFillSubtle);
    border: 1px dashed var(--uiBorderDefault);
    color: var(--uiTextTertiary);
    font-size: 11px;
  }
}

.elTableBox {
  width: 100%;
  height: 100%;
  overflow: hidden;

  .pptTable {
    width: 100%;
    height: 100%;
    border-collapse: collapse;
    table-layout: fixed;

    .pptCell {
      border: 1px solid #cbd5e1;
      padding: 3px 5px;
      vertical-align: middle;
      overflow: hidden;
      position: relative;

      &.selectedCell {
        box-shadow: inset 0 0 0 2px var(--uiBrand);
      }

      .cellTextWrap {
        width: 100%;
        overflow: hidden;

        .cellPara {
          margin: 0;
          word-break: break-word;
        }
      }

      .cellInlineInput {
        width: 100%;
        height: 100%;
        min-height: 22px;
        border: none;
        outline: none;
        resize: none;
        padding: 2px 4px;
        box-sizing: border-box;
        border-radius: 3px;
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-size: 12px;
        line-height: 1.3;
      }
    }
  }
}

.elGroupBox,
.elSmartArtBox {
  position: relative;
  width: 100%;
  height: 100%;

  .groupChildWrap,
  .smartArtChild {
    position: absolute;
    pointer-events: none;
  }
}

.elPreservedBox,
.elSmartArtBox {
  position: relative;
  width: 100%;
  height: 100%;

  .preservedFallbackImg {
    width: 100%;
    height: 100%;
    object-fit: contain;
    display: block;
  }

  .preservedPlaceholder {
    width: 100%;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    padding: 4px 6px;
    box-sizing: border-box;
    border: 1.5px dashed var(--uiBorderDefault);
    border-radius: 6px;
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    text-align: center;
    overflow: hidden;

    .preservedIcon {
      flex-shrink: 0;
    }

    .preservedTitle {
      max-width: 100%;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: 11px;
      font-weight: 500;
      line-height: 1.25;
    }

    .preservedHint {
      max-width: 100%;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: 10px;
      line-height: 1.2;
      color: var(--uiTextTertiary);
    }
  }

  .nativeBadge {
    position: absolute;
    top: 3px;
    right: 3px;
    max-width: calc(100% - 6px);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: 1px 5px;
    border-radius: 999px;
    font-size: 9px;
    line-height: 1.3;
    background: rgba(20, 23, 29, 0.72);
    color: #ffffff;
    pointer-events: none;
  }
}
</style>
