<template>
  <teleport to="body">
    <dialog
      v-if="dialogOpen"
      ref="dialogRef"
      open
      class="imageEditorDialog chatImagePreview"
      :class="{
        isEntering: entering,
        isClosing: closing,
        hasSidePanel: showSidePanel,
        isFlattened: isFlattenedForDraw,
        isGenerating: generating,
        isCompactViewport: compactViewport,
      }"
      :style="{ zIndex: overlayZIndex }"
      aria-modal="true"
      :aria-label="editorAriaLabel"
      @cancel.prevent="requestClose">
      <div
        class="ambientBackdrop"
        aria-hidden="true"
        :style="backdropStyle" />
      <div class="ambientVignette" aria-hidden="true" />

      <header class="editorTopbar">
        <div class="topbarLeft">
          <button
            ref="closeBtnRef"
            type="button"
            class="topCircleBtn chatImageClose"
            aria-label="关闭图片编辑"
            title="返回 (Esc)"
            @click="requestClose">
            <icon-arrow-left :size="19" aria-hidden="true" />
          </button>
          <div v-if="titleText || versionStack.length > 1" class="topbarMeta">
            <span v-if="titleText" class="metaTitle">{{ titleText }}</span>
            <span v-if="versionStack.length > 1" class="versionBadge">
              {{ versionIndex + 1 }}/{{ versionStack.length }} · {{ currentVersion.label }}
            </span>
          </div>
        </div>

        <div class="topbarCenter" role="group" aria-label="缩放控制">
          <button
            type="button"
            class="zoomBtn"
            aria-label="缩小"
            title="缩小"
            :disabled="zoom <= minZoom + 0.01"
            @click="stepZoom(-0.25)">
            <icon-zoom-out :size="16" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="zoomReadout"
            title="重置为适应窗口"
            aria-label="重置缩放比例"
            @click="resetViewTransform">
            {{ Math.round(zoom * 100) }}%
          </button>
          <button
            type="button"
            class="zoomBtn"
            aria-label="放大"
            title="放大"
            :disabled="zoom >= maxZoom - 0.01"
            @click="stepZoom(0.25)">
            <icon-zoom-in :size="16" aria-hidden="true" />
          </button>
        </div>

        <div class="topbarRight">
          <div class="historyGroup" role="group" aria-label="撤销与重做">
            <button
              type="button"
              class="topCircleBtn"
              aria-label="撤销"
              title="撤销"
              :disabled="!canUndoVersion || generating"
              @click="undoVersion">
              <icon-arrow-back-up :size="17" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="topCircleBtn"
              aria-label="重做"
              title="重做"
              :disabled="!canRedoVersion || generating"
              @click="redoVersion">
              <icon-arrow-forward-up :size="17" aria-hidden="true" />
            </button>
          </div>
          <button
            type="button"
            class="topCircleBtn"
            aria-label="复制图片"
            title="复制图片"
            :disabled="copying || !imageReady"
            @click="copyCurrentImage">
            <icon-copy :size="17" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="topCircleBtn"
            aria-label="下载图片"
            title="下载图片"
            :disabled="downloading || !imageReady"
            @click="downloadCurrentImage">
            <icon-download :size="17" aria-hidden="true" />
          </button>
          <button
            v-if="showSaveAction"
            type="button"
            class="topSaveBtn"
            :disabled="saving || generating || !imageReady"
            @click="saveCurrentImage">
            <icon-loader-2 v-if="saving" class="spinIcon" :size="15" aria-hidden="true" />
            <icon-device-floppy v-else :size="15" aria-hidden="true" />
            <span>{{ effectiveSaveLabel }}</span>
          </button>
        </div>
      </header>

      <nav class="leftRail" aria-label="图片编辑工具">
        <div
          v-if="activeRailIndex >= 0"
          class="railActivePill"
          aria-hidden="true"
          :style="railPillStyle" />
        <button
          v-for="tool in availableTools"
          :key="tool.id"
          type="button"
          class="railBtn"
          :class="{ isActive: activeTool === tool.id }"
          :aria-label="tool.label"
          :aria-pressed="activeTool === tool.id"
          :disabled="generating"
          @click="selectTool(tool.id)">
          <component :is="tool.icon" :size="19" aria-hidden="true" />
          <span class="railTooltip" role="tooltip">{{ tool.label }}</span>
        </button>
      </nav>

      <aside
        v-if="showSidePanel"
        class="leftPanelDock"
        :class="{ isMinimalColumn: activeTool === 'inpaint' }"
        :aria-label="activeToolLabel">
        <template v-if="activeTool === 'inpaint'">
          <div class="inpaintMiniRail">
            <button
              type="button"
              class="miniActionBtn isAccent"
              aria-label="聚焦重绘说明"
              title="填写重绘要求"
              :disabled="!hasInpaintMask || generating"
              @click="focusPromptInput">
              <icon-check :size="18" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="miniActionBtn"
              :class="{ isSelected: inpaintMode === 'brush' }"
              aria-label="画笔涂抹"
              title="画笔涂抹"
              :disabled="generating"
              @click="inpaintMode = 'brush'">
              <icon-brush :size="17" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="miniActionBtn"
              :class="{ isSelected: inpaintMode === 'eraser' }"
              aria-label="橡皮擦除选区"
              title="橡皮擦"
              :disabled="generating"
              @click="inpaintMode = 'eraser'">
              <icon-eraser :size="17" aria-hidden="true" />
            </button>
            <taperedSlider
              v-model="inpaintBrushSize"
              :min="10"
              :max="96"
              :step="2"
              :disabled="generating"
              ariaLabel="重绘画笔粗细" />
            <button
              type="button"
              class="miniActionBtn"
              aria-label="清空选区"
              title="清空选区"
              :disabled="!hasInpaintMask || generating"
              @click="clearInpaintMask">
              <icon-trash :size="16" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="miniActionBtn"
              aria-label="退出局部重绘"
              title="退出局部重绘"
              :disabled="generating"
              @click="exitCurrentTool">
              <icon-x :size="17" aria-hidden="true" />
            </button>
          </div>
        </template>

        <template v-else-if="activeTool === 'mark'">
          <div
            ref="panelScrollRef"
            class="panelScrollArea"
            :class="panelMaskClass"
            @scroll="updatePanelFade">
            <div class="panelHeader">
              <span class="panelTitle">画面标记</span>
              <button
                type="button"
                class="panelIconBtn"
                aria-label="清空标记"
                title="清空标记"
                :disabled="!markStrokes.length"
                @click="clearMarkCanvas">
                <icon-trash :size="15" aria-hidden="true" />
              </button>
            </div>

            <div class="markSubTools" role="group" aria-label="绘制工具">
              <button
                v-for="item in markToolItems"
                :key="item.id"
                type="button"
                class="glassChipBtn"
                :class="{ isActive: markTool === item.id }"
                :aria-label="item.label"
                :title="item.label"
                @click="markTool = item.id">
                <component :is="item.icon" :size="16" aria-hidden="true" />
              </button>
            </div>

            <div class="markBodyRow">
              <div class="markSliderCol">
                <taperedSlider
                  v-model="markBrushSize"
                  :min="2"
                  :max="48"
                  :step="2"
                  ariaLabel="标记线条粗细" />
                <span class="sliderValueTag">{{ markBrushSize }}px</span>
              </div>
              <div class="markColorCol">
                <span class="sectionLabel">颜色</span>
                <div class="colorGrid">
                  <button
                    v-for="swatch in markPalette"
                    :key="swatch"
                    type="button"
                    class="colorDot"
                    :class="{ isActive: markColor.toLowerCase() === swatch.toLowerCase() }"
                    :style="{ backgroundColor: swatch }"
                    :aria-label="`选择颜色 ${swatch}`"
                    @click="markColor = swatch" />
                  <label class="colorPickerDot" title="自定义颜色">
                    <input v-model="markColor" type="color" aria-label="自定义颜色" />
                  </label>
                </div>
                <div class="markStepRow">
                  <button
                    type="button"
                    class="glassPillBtn"
                    :disabled="!markStrokes.length"
                    @click="undoMarkStroke">
                    <icon-arrow-back-up :size="14" aria-hidden="true" />
                    <span>撤销笔迹</span>
                  </button>
                  <button
                    type="button"
                    class="glassPillBtn"
                    :disabled="!markRedoStack.length"
                    @click="redoMarkStroke">
                    <icon-arrow-forward-up :size="14" aria-hidden="true" />
                  </button>
                </div>
              </div>
            </div>

            <p class="panelHint">悬停画布自动展平，可直接涂画或点击输入文字。</p>

            <button
              type="button"
              class="panelPrimaryBtn"
              :disabled="!markStrokes.length || applyingLocal"
              @click="commitMarkEdits()">
              <icon-check :size="16" aria-hidden="true" />
              <span>应用标记</span>
            </button>
          </div>
        </template>

        <template v-else-if="activeTool === 'lighting'">
          <div
            ref="panelScrollRef"
            class="panelScrollArea"
            :class="panelMaskClass"
            @scroll="updatePanelFade">
            <div class="panelHeader">
              <span class="panelTitle">光影重打</span>
              <button
                type="button"
                class="panelIconBtn"
                aria-label="重置打光参数"
                title="重置参数"
                :disabled="generating"
                @click="resetLighting">
                <icon-restore :size="15" aria-hidden="true" />
              </button>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">光影预设</span>
              <div class="presetGrid">
                <button
                  v-for="preset in lightingPresets"
                  :key="preset.id"
                  type="button"
                  class="presetCard"
                  :class="{ isActive: lighting.preset === preset.id }"
                  :disabled="generating"
                  @click="applyLightingPreset(preset.id)">
                  <span class="presetDot" :style="{ backgroundColor: preset.accent }" />
                  <span class="presetName">{{ preset.label }}</span>
                </button>
              </div>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">快捷方向</span>
              <div class="chipRow">
                <button
                  v-for="dir in lightingDirections"
                  :key="dir.label"
                  type="button"
                  class="glassChipBtn isText"
                  :class="{ isActive: lighting.azimuth === dir.azimuth && lighting.elevation === dir.elevation }"
                  :disabled="generating"
                  @click="lighting.azimuth = dir.azimuth; lighting.elevation = dir.elevation">
                  {{ dir.label }}
                </button>
              </div>
            </div>

            <div class="panelSection">
              <div class="sliderRow">
                <div class="sliderHeader">
                  <span>主光方位</span>
                  <span class="sliderVal">{{ lighting.azimuth }}°</span>
                </div>
                <input v-model.number="lighting.azimuth" class="glassRange" type="range" min="-180" max="180" step="5" :disabled="generating" />
              </div>
              <div class="sliderRow">
                <div class="sliderHeader">
                  <span>主光仰角</span>
                  <span class="sliderVal">{{ lighting.elevation }}°</span>
                </div>
                <input v-model.number="lighting.elevation" class="glassRange" type="range" min="-90" max="90" step="5" :disabled="generating" />
              </div>
              <div class="sliderRow">
                <div class="sliderHeader">
                  <span>主光强度</span>
                  <span class="sliderVal">{{ lighting.brightness }}%</span>
                </div>
                <input v-model.number="lighting.brightness" class="glassRange" type="range" min="0" max="100" step="5" :disabled="generating" />
              </div>
              <div class="inlineControlRow">
                <span class="sectionLabel">主光色彩</span>
                <label class="colorInline">
                  <span class="colorSwatchMini" :style="{ backgroundColor: lighting.lightColor }" />
                  <input v-model="lighting.lightColor" type="color" :disabled="generating" aria-label="主光色彩" />
                </label>
              </div>
            </div>

            <div class="panelSection">
              <div class="inlineControlRow">
                <span class="sectionLabel">轮廓背光</span>
                <button
                  type="button"
                  class="togglePill"
                  :class="{ isOn: lighting.rimLight }"
                  role="switch"
                  :aria-checked="lighting.rimLight"
                  :disabled="generating"
                  @click="lighting.rimLight = !lighting.rimLight">
                  <span class="toggleKnob" />
                </button>
              </div>
              <template v-if="lighting.rimLight">
                <div class="sliderRow">
                  <div class="sliderHeader">
                    <span>轮廓方位</span>
                    <span class="sliderVal">{{ lighting.rimAzimuth }}°</span>
                  </div>
                  <input v-model.number="lighting.rimAzimuth" class="glassRange" type="range" min="-180" max="180" step="5" :disabled="generating" />
                </div>
                <div class="sliderRow">
                  <div class="sliderHeader">
                    <span>轮廓仰角</span>
                    <span class="sliderVal">{{ lighting.rimElevation }}°</span>
                  </div>
                  <input v-model.number="lighting.rimElevation" class="glassRange" type="range" min="-90" max="90" step="5" :disabled="generating" />
                </div>
                <div class="sliderRow">
                  <div class="sliderHeader">
                    <span>轮廓强度</span>
                    <span class="sliderVal">{{ lighting.rimBrightness }}%</span>
                  </div>
                  <input v-model.number="lighting.rimBrightness" class="glassRange" type="range" min="0" max="100" step="5" :disabled="generating" />
                </div>
                <div class="inlineControlRow">
                  <span class="sectionLabel">轮廓色彩</span>
                  <label class="colorInline">
                    <span class="colorSwatchMini" :style="{ backgroundColor: lighting.rimColor }" />
                    <input v-model="lighting.rimColor" type="color" :disabled="generating" aria-label="轮廓光色彩" />
                  </label>
                </div>
              </template>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">补充氛围（可选）</span>
              <textarea
                v-model="lighting.smartDesc"
                class="glassTextarea"
                rows="2"
                placeholder="例如：窗边柔光、微微雾气感"
                :disabled="generating" />
            </div>

            <div class="panelSection">
              <span class="sectionLabel">生成模型</span>
              <modelSelect
                v-if="imageModels.length"
                v-model="selectedModelId"
                :models="imageModels"
                ariaLabel="选择图片模型"
                :disabled="generating" />
              <p v-else class="modelEmptyHint">{{ modelsError || (modelsLoading ? "正在读取图片模型…" : "暂无可用图片模型，请登录账号或在「设置 → 模型供应商」添加") }}</p>
            </div>

            <button
              type="button"
              class="panelPrimaryBtn"
              :disabled="generating || !selectedModelId || !imageReady"
              @click="runLightingGenerate">
              <icon-sparkles :size="16" aria-hidden="true" />
              <span>生成打光效果</span>
            </button>
          </div>
        </template>

        <template v-else-if="activeTool === 'multiAngle'">
          <div
            ref="panelScrollRef"
            class="panelScrollArea"
            :class="panelMaskClass"
            @scroll="updatePanelFade">
            <div class="panelHeader">
              <span class="panelTitle">多角度重拍</span>
              <button
                type="button"
                class="panelIconBtn"
                aria-label="重置视角"
                title="重置视角"
                :disabled="generating"
                @click="resetMultiAngle">
                <icon-restore :size="15" aria-hidden="true" />
              </button>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">机位预设</span>
              <div class="presetGrid">
                <button
                  v-for="preset in multiAnglePresets"
                  :key="preset.id"
                  type="button"
                  class="presetCard isCompact"
                  :class="{ isActive: multiAngle.azimuth === preset.settings.azimuth && multiAngle.elevation === preset.settings.elevation }"
                  :disabled="generating"
                  @click="multiAngle.azimuth = preset.settings.azimuth; multiAngle.elevation = preset.settings.elevation">
                  <span class="presetName">{{ preset.label }}</span>
                </button>
              </div>
            </div>

            <div class="panelSection">
              <div class="sliderRow">
                <div class="sliderHeader">
                  <span>水平环绕</span>
                  <span class="sliderVal">{{ multiAngle.azimuth }}°</span>
                </div>
                <input v-model.number="multiAngle.azimuth" class="glassRange" type="range" min="-180" max="180" step="5" :disabled="generating" />
              </div>
              <div class="sliderRow">
                <div class="sliderHeader">
                  <span>俯仰角度</span>
                  <span class="sliderVal">{{ multiAngle.elevation }}°</span>
                </div>
                <input v-model.number="multiAngle.elevation" class="glassRange" type="range" min="-80" max="80" step="5" :disabled="generating" />
              </div>
              <div class="sliderRow">
                <div class="sliderHeader">
                  <span>机位景别</span>
                  <span class="sliderVal">{{ multiAngleShotLabel }}</span>
                </div>
                <input v-model.number="multiAngle.distance" class="glassRange" type="range" min="2" max="10" step="0.2" :disabled="generating" />
              </div>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">镜头焦段</span>
              <div class="segmentedRow">
                <button
                  type="button"
                  class="segmentBtn"
                  :class="{ isActive: multiAngle.lens === 'standard' }"
                  :disabled="generating"
                  @click="multiAngle.lens = 'standard'">
                  标准 50mm
                </button>
                <button
                  type="button"
                  class="segmentBtn"
                  :class="{ isActive: multiAngle.lens === 'wide' }"
                  :disabled="generating"
                  @click="multiAngle.lens = 'wide'">
                  广角 24mm
                </button>
              </div>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">生成模型</span>
              <modelSelect
                v-if="imageModels.length"
                v-model="selectedModelId"
                :models="imageModels"
                ariaLabel="选择图片模型"
                :disabled="generating" />
              <p v-else class="modelEmptyHint">{{ modelsError || (modelsLoading ? "正在读取图片模型…" : "暂无可用图片模型，请登录账号或在「设置 → 模型供应商」添加") }}</p>
            </div>

            <button
              type="button"
              class="panelPrimaryBtn"
              :disabled="generating || !selectedModelId || !imageReady"
              @click="runMultiAngleGenerate">
              <icon-camera-rotate :size="16" aria-hidden="true" />
              <span>生成新视角</span>
            </button>
          </div>
        </template>

        <template v-else-if="activeTool === 'transform'">
          <div
            ref="panelScrollRef"
            class="panelScrollArea"
            :class="panelMaskClass"
            @scroll="updatePanelFade">
            <div class="panelHeader">
              <span class="panelTitle">画面调整</span>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">比例裁切</span>
              <div class="aspectGrid">
                <button
                  v-for="item in aspectOptions"
                  :key="item.id"
                  type="button"
                  class="aspectChip"
                  :class="{ isActive: cropAspectId === item.id }"
                  @click="selectCropAspect(item.id)">
                  <span
                    class="aspectBox"
                    :style="{ width: `${item.iconW}px`, height: `${item.iconH}px` }"
                    aria-hidden="true" />
                  <span>{{ item.label }}</span>
                </button>
              </div>
              <button
                v-if="cropRect"
                type="button"
                class="panelPrimaryBtn isCompact"
                :disabled="applyingLocal"
                @click="applyCrop">
                <icon-check :size="15" aria-hidden="true" />
                <span>应用裁切（拖动框可调整位置）</span>
              </button>
            </div>

            <div class="panelSection">
              <span class="sectionLabel">旋转与翻转</span>
              <div class="transformBtnGrid">
                <button type="button" class="glassPillBtn" :disabled="applyingLocal" @click="applyRotate(-90)">
                  <icon-rotate-2 :size="15" aria-hidden="true" />
                  <span>左旋 90°</span>
                </button>
                <button type="button" class="glassPillBtn" :disabled="applyingLocal" @click="applyRotate(90)">
                  <icon-rotate-clockwise-2 :size="15" aria-hidden="true" />
                  <span>右旋 90°</span>
                </button>
                <button type="button" class="glassPillBtn" :disabled="applyingLocal" @click="applyFlip('horizontal')">
                  <icon-flip-horizontal :size="15" aria-hidden="true" />
                  <span>水平翻转</span>
                </button>
                <button type="button" class="glassPillBtn" :disabled="applyingLocal" @click="applyFlip('vertical')">
                  <icon-flip-vertical :size="15" aria-hidden="true" />
                  <span>垂直翻转</span>
                </button>
              </div>
            </div>

            <div class="panelSection">
              <div class="inlineControlRow">
                <span class="sectionLabel">宫格切分</span>
                <button
                  type="button"
                  class="togglePill"
                  :class="{ isOn: gridPreviewEnabled }"
                  role="switch"
                  :aria-checked="gridPreviewEnabled"
                  @click="gridPreviewEnabled = !gridPreviewEnabled">
                  <span class="toggleKnob" />
                </button>
              </div>
              <div class="chipRow">
                <button
                  v-for="preset in gridPresets"
                  :key="preset.label"
                  type="button"
                  class="glassChipBtn isText"
                  :class="{ isActive: gridRows === preset.rows && gridColumns === preset.columns && gridPreviewEnabled }"
                  @click="selectGridPreset(preset.rows, preset.columns)">
                  {{ preset.label }}
                </button>
              </div>
              <div class="gridStepInputs">
                <label class="gridNumField">
                  <span>行</span>
                  <input v-model.number="gridRows" type="number" min="1" max="5" @change="clampGridDims" />
                </label>
                <span class="gridTimes" aria-hidden="true">×</span>
                <label class="gridNumField">
                  <span>列</span>
                  <input v-model.number="gridColumns" type="number" min="1" max="5" @change="clampGridDims" />
                </label>
                <span class="gridCountTag">共 {{ gridRows * gridColumns }} 张</span>
              </div>
              <button
                type="button"
                class="panelPrimaryBtn isCompact"
                :disabled="splittingGrid || !imageReady || gridRows * gridColumns < 2"
                @click="runGridSplit">
                <icon-loader-2 v-if="splittingGrid" class="spinIcon" :size="15" aria-hidden="true" />
                <icon-layout-grid v-else :size="15" aria-hidden="true" />
                <span>{{ effectiveGridSplitLabel }}</span>
              </button>
            </div>
          </div>
        </template>
      </aside>

      <main
        ref="stageViewportRef"
        class="stageViewport"
        :class="{ canPan: canPanStage, isPanning }"
        @wheel.prevent="onStageWheel"
        @pointerdown="onStagePointerDown"
        @pointermove="onStagePointerMove"
        @pointerup="onStagePointerUp"
        @pointercancel="onStagePointerUp">
        <div
          class="stageCard3d"
          :style="stageCardStyle">
          <div
            ref="stageFrameRef"
            class="stageFrame"
            :class="{ isDrawingMode, isCustomBrushCursor: showBrushCursor }"
            :style="stageFrameStyle"
            @pointerenter="onFramePointerEnter"
            @pointerleave="onFramePointerLeave"
            @pointermove="onFramePointerMove">
            <prismaticCanvas
              ref="prismaticRef"
              :src="currentVersion.url"
              :alt="alt || titleText || '编辑中的图片'"
              :scanning="generating"
              @load="onImageLoad"
              @error="onImageError" />

            <div
              v-if="activeTool === 'lighting' && !generating"
              class="lightingPreviewGlow"
              aria-hidden="true"
              :style="lightingPreviewStyle" />

            <canvas
              v-show="activeTool === 'inpaint'"
              ref="inpaintCanvasRef"
              class="drawOverlayCanvas isInpaintMask"
              @pointerdown.stop="onInpaintPointerDown"
              @pointermove.stop="onInpaintPointerMove"
              @pointerup.stop="onInpaintPointerUp"
              @pointercancel.stop="onInpaintPointerUp" />

            <canvas
              v-show="activeTool === 'mark'"
              ref="markCanvasRef"
              class="drawOverlayCanvas"
              @pointerdown.stop="onMarkPointerDown"
              @pointermove.stop="onMarkPointerMove"
              @pointerup.stop="onMarkPointerUp"
              @pointercancel.stop="onMarkPointerUp" />

            <div
              v-if="activeTool === 'mark' && textDraft"
              class="markTextEditor"
              :style="{ left: `${textDraft.xPercent}%`, top: `${textDraft.yPercent}%` }"
              @pointerdown.stop>
              <input
                ref="markTextInputRef"
                v-model="textDraft.text"
                type="text"
                class="markTextInput"
                :style="{ color: markColor }"
                placeholder="输入文字后回车"
                @keydown.enter.prevent="commitMarkText"
                @keydown.esc.stop.prevent="textDraft = null"
                @blur="commitMarkText" />
            </div>

            <div
              v-if="activeTool === 'transform' && cropRect && !generating"
              class="cropOverlayLayer"
              @pointerdown.stop>
              <div
                class="cropBox"
                :style="cropBoxStyle"
                @pointerdown.stop="onCropDragStart">
                <span class="cropThirdV isFirst" aria-hidden="true" />
                <span class="cropThirdV isSecond" aria-hidden="true" />
                <span class="cropThirdH isFirst" aria-hidden="true" />
                <span class="cropThirdH isSecond" aria-hidden="true" />
              </div>
            </div>

            <div
              v-if="activeTool === 'transform' && gridPreviewEnabled && gridRows * gridColumns > 1 && !generating"
              class="gridPreviewLayer"
              :style="{ gridTemplateRows: `repeat(${gridRows}, 1fr)`, gridTemplateColumns: `repeat(${gridColumns}, 1fr)` }"
              aria-hidden="true">
              <div v-for="idx in gridRows * gridColumns" :key="idx" class="gridPreviewCell">
                <span class="gridCellIndex">{{ idx }}</span>
              </div>
            </div>

            <div
              v-if="showBrushCursor && brushCursor.visible"
              class="brushCursorRing"
              :class="{ isEraser: isCurrentEraser }"
              :style="brushCursorStyle"
              aria-hidden="true" />
          </div>
        </div>
      </main>

      <div v-if="generating" class="generatingStatusPill" role="status" aria-live="polite">
        <icon-loader-2 class="spinIcon" :size="16" aria-hidden="true" />
        <span>{{ generatingStatusText }}</span>
        <button type="button" class="cancelGenBtn" @click="cancelGeneration">取消</button>
      </div>

      <div
        v-else-if="showBottomPrompt"
        class="bottomPromptDock">
        <div class="promptMetaRow">
          <modelSelect
            v-if="imageModels.length"
            v-model="selectedModelId"
            :models="imageModels"
            size="small"
            placement="top-start"
            ariaLabel="选择图片模型" />
          <span v-else class="metaPillNotice">
            {{ modelsError || (modelsLoading ? "读取图片模型…" : "暂无可用图片模型，请登录账号或在「设置 → 模型供应商」添加") }}
          </span>
          <select
            v-if="activeModelRatios.length"
            v-model="selectedRatio"
            class="metaPillSelect isNarrow"
            aria-label="输出比例">
            <option value="">自动比例</option>
            <option v-for="ratio in activeModelRatios" :key="ratio" :value="ratio">{{ ratio }}</option>
          </select>
          <select
            v-if="activeModelSizes.length"
            v-model="selectedSize"
            class="metaPillSelect isNarrow"
            aria-label="输出分辨率">
            <option v-for="size in activeModelSizes" :key="size" :value="size">{{ size }}</option>
          </select>
        </div>

        <form class="promptBar" @submit.prevent="submitPromptBar">
          <input
            ref="promptInputRef"
            v-model="promptDraft"
            type="text"
            class="promptField"
            :placeholder="activeTool === 'inpaint' ? '描述涂抹区域的重绘要求（先在画布上涂抹选区）' : '描述想要对图片做的修改…'"
            :aria-label="activeTool === 'inpaint' ? '局部重绘提示词' : '图片修改提示词'" />
          <button
            type="submit"
            class="promptSubmitBtn"
            :disabled="!canSubmitPromptBar"
            aria-label="生成修改">
            <icon-arrow-up :size="18" aria-hidden="true" />
          </button>
        </form>
      </div>
    </dialog>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch, type Component } from "vue";
import {
  IconArrowBackUp,
  IconArrowForwardUp,
  IconArrowLeft,
  IconArrowUp,
  IconBrush,
  IconCameraRotate,
  IconCheck,
  IconCircle,
  IconCopy,
  IconCrop,
  IconDeviceFloppy,
  IconDownload,
  IconEraser,
  IconFlipHorizontal,
  IconFlipVertical,
  IconLayoutGrid,
  IconLoader2,
  IconPencil,
  IconRestore,
  IconRotate2,
  IconRotateClockwise2,
  IconSparkles,
  IconSquare,
  IconSun,
  IconTrash,
  IconTypography,
  IconWand,
  IconX,
  IconZoomIn,
  IconZoomOut,
} from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { writeClipboardImage } from "@/lib/clipboard";
import { autoModels } from "@coda/contracts/modelCatalog";
import modelSelect from "@/components/modelSelect.vue";
import { acquireOverlayZIndex, registerEscDismiss } from "@coda/ui/floating";
import { isLinux } from "@/lib/platform";
import saveFile from "@/lib/saveFile";
import { narrowScreen } from "@/lib/viewport";
import {
  canvasToPngBlob,
  fetchImageModels,
  generateEditedImage,
  generateInpaintImage,
  loadImageElement,
  pickDefaultSize,
  pickNearestRatio,
  saveBlobToWorkspace,
  splitImageIntoGrid,
  srcToPngBlob,
  type EditorMediaModel,
} from "./editorApi";
import type { ImageEditorGridPayload, ImageEditorSavePayload } from "./editorContext";
import {
  aspectOptions,
  buildLightingPrompt,
  buildMultiAnglePrompt,
  createDefaultLightingSettings,
  createDefaultMultiAngleSettings,
  getMultiAngleShotLabel,
  lightingDirections,
  lightingPresets,
  markPalette,
  multiAnglePresets,
} from "./editorPresets";
import prismaticCanvas from "./prismaticCanvas.vue";
import taperedSlider from "./taperedSlider.vue";

type ToolId = "describe" | "inpaint" | "mark" | "lighting" | "multiAngle" | "transform";
type MarkSubTool = "brush" | "rect" | "circle" | "text" | "eraser";

type VersionEntry = {
  id: string;
  url: string;
  blob?: Blob;
  mimeType: string;
  workspacePath?: string;
  label: string;
  modified: boolean;
};

type MarkStroke =
  | { kind: "path"; mode: "brush" | "eraser"; color: string; size: number; points: { x: number; y: number }[] }
  | { kind: "rect" | "circle"; color: string; size: number; x1: number; y1: number; x2: number; y2: number }
  | { kind: "text"; color: string; size: number; x: number; y: number; text: string };

type CropRect = { x: number; y: number; w: number; h: number };

const props = withDefaults(defineProps<{
  open: boolean;
  src: string;
  alt?: string;
  title?: string;
  directory?: string;
  sourcePath?: string;
  mimeType?: string;
  allowAiEdit?: boolean;
  saveLabel?: string;
  gridSplitLabel?: string;
  handleDownload?: (url: string) => Promise<void>;
  onSave?: (payload: ImageEditorSavePayload) => Promise<void> | void;
  onGridSplit?: (payload: ImageEditorGridPayload) => Promise<void> | void;
}>(), {
  alt: "",
  title: "",
  allowAiEdit: true,
});

const emit = defineEmits<{
  "update:open": [value: boolean];
  close: [];
}>();

const minZoom = 0.6;
const maxZoom = 4;
const railButtonStride = 48;
const railPaddingTop = 6;
const gridPresets = [
  { label: "2×2", rows: 2, columns: 2 },
  { label: "2×3", rows: 2, columns: 3 },
  { label: "3×2", rows: 3, columns: 2 },
  { label: "3×3", rows: 3, columns: 3 },
  { label: "4×4", rows: 4, columns: 4 },
] as const;

const markToolItems: { id: MarkSubTool; label: string; icon: Component }[] = [
  { id: "brush", label: "画笔", icon: IconBrush },
  { id: "rect", label: "矩形", icon: IconSquare },
  { id: "circle", label: "圆形", icon: IconCircle },
  { id: "text", label: "文字", icon: IconTypography },
  { id: "eraser", label: "橡皮", icon: IconEraser },
];

const dialogRef = ref<HTMLDialogElement>();
const closeBtnRef = ref<HTMLButtonElement>();
const stageViewportRef = ref<HTMLElement>();
const stageFrameRef = ref<HTMLElement>();
const panelScrollRef = ref<HTMLElement>();
const prismaticRef = ref<InstanceType<typeof prismaticCanvas>>();
const inpaintCanvasRef = ref<HTMLCanvasElement>();
const markCanvasRef = ref<HTMLCanvasElement>();
const promptInputRef = ref<HTMLInputElement>();
const markTextInputRef = ref<HTMLInputElement>();

const dialogOpen = ref(false);
const entering = ref(false);
const closing = ref(false);
const overlayZIndex = ref(2060);
const compactViewport = computed(() => narrowScreen.value);

const viewportSize = reactive({ width: 1200, height: 800 });
const naturalSize = reactive({ width: 1024, height: 1024 });
const imageReady = ref(false);

const versionStack = ref<VersionEntry[]>([]);
const versionIndex = ref(0);
const currentVersion = computed<VersionEntry>(() => versionStack.value[versionIndex.value] ?? {
  id: "empty",
  url: props.src,
  mimeType: props.mimeType || "image/png",
  label: "原图",
  modified: false,
});
const canUndoVersion = computed(() => versionIndex.value > 0);
const canRedoVersion = computed(() => versionIndex.value < versionStack.value.length - 1);
const hasEdits = computed(() => currentVersion.value.modified);

const canAiEdit = computed(() => props.allowAiEdit && Boolean(props.directory));

const availableTools = computed<{ id: ToolId; label: string; icon: Component }[]>(() => {
  const tools: { id: ToolId; label: string; icon: Component }[] = [];
  if (canAiEdit.value) {
    tools.push(
      { id: "describe", label: "描述修改", icon: IconWand },
      { id: "inpaint", label: "局部重绘", icon: IconBrush },
    );
  }
  tools.push({ id: "mark", label: "画面标记", icon: IconPencil });
  if (canAiEdit.value) {
    tools.push(
      { id: "lighting", label: "光影重打", icon: IconSun },
      { id: "multiAngle", label: "多角度", icon: IconCameraRotate },
    );
  }
  tools.push({ id: "transform", label: "裁切与切分", icon: IconCrop });
  return tools;
});

const activeTool = ref<ToolId | null>(null);
const activeRailIndex = computed(() => availableTools.value.findIndex(item => item.id === activeTool.value));
const activeToolLabel = computed(() => availableTools.value.find(item => item.id === activeTool.value)?.label ?? "图片编辑");
const railPillStyle = computed(() => {
  if (compactViewport.value) {
    return { transform: `translate3d(${activeRailIndex.value * railButtonStride + railPaddingTop}px, 0, 0)` };
  }
  return { transform: `translate3d(0, ${activeRailIndex.value * railButtonStride + railPaddingTop}px, 0)` };
});

const showSidePanel = computed(() => activeTool.value !== null && activeTool.value !== "describe");
const showBottomPrompt = computed(() => canAiEdit.value && (activeTool.value === "describe" || activeTool.value === "inpaint"));
const isDrawingMode = computed(() => activeTool.value === "inpaint" || activeTool.value === "mark");

const zoom = ref(1);
const pan = reactive({ x: 0, y: 0 });
const isPanning = ref(false);
const canPanStage = computed(() => !isDrawingMode.value && zoom.value > 1.01);

const frameHovered = ref(false);
const drawingActive = ref(false);
const textDraft = ref<{ x: number; y: number; xPercent: number; yPercent: number; text: string } | null>(null);
const isFlattenedForDraw = computed(() =>
  isDrawingMode.value && (frameHovered.value || drawingActive.value || Boolean(textDraft.value)),
);
const showBrushCursor = computed(() =>
  !compactViewport.value && !generating.value && (
    activeTool.value === "inpaint" ||
    (activeTool.value === "mark" && (markTool.value === "brush" || markTool.value === "eraser"))
  ),
);
const isCurrentEraser = computed(() =>
  (activeTool.value === "inpaint" && inpaintMode.value === "eraser") ||
  (activeTool.value === "mark" && markTool.value === "eraser"),
);

const brushCursor = reactive({ visible: false, x: 0, y: 0 });

const inpaintMode = ref<"brush" | "eraser">("brush");
const inpaintBrushSize = ref(42);
const hasInpaintMask = ref(false);

const markTool = ref<MarkSubTool>("brush");
const markBrushSize = ref(10);
const markColor = ref<string>(markPalette[0]);
const markStrokes = ref<MarkStroke[]>([]);
const markRedoStack = ref<MarkStroke[]>([]);
let activeMarkStroke: MarkStroke | null = null;

const lighting = reactive(createDefaultLightingSettings());
const multiAngle = reactive(createDefaultMultiAngleSettings());
const multiAngleShotLabel = computed(() => getMultiAngleShotLabel(multiAngle.distance));

const cropAspectId = ref("original");
const cropRect = ref<CropRect | null>(null);
const gridRows = ref(2);
const gridColumns = ref(2);
const gridPreviewEnabled = ref(false);

const promptDraft = ref("");
const imageModels = ref<EditorMediaModel[]>([]);
const modelsLoading = ref(false);
const modelsError = ref("");
const selectedModelId = ref("");
const selectedRatio = ref("");
const selectedSize = ref("");

const generating = ref(false);
const generatingStatusText = ref("正在生成…");
const applyingLocal = ref(false);
const splittingGrid = ref(false);
const copying = ref(false);
const downloading = ref(false);
const saving = ref(false);

const panelFadeTop = ref(false);
const panelFadeBottom = ref(false);
const panelMaskClass = computed(() => ({
  fadeTop: panelFadeTop.value,
  fadeBottom: panelFadeBottom.value,
}));

const activeModel = computed(() => imageModels.value.find(item => item.modelId === selectedModelId.value));
const activeModelRatios = computed(() => activeModel.value?.imageRatios ?? []);
const activeModelSizes = computed(() => activeModel.value?.imageSizes ?? []);

const titleText = computed(() => {
  if (props.title) return props.title;
  if (props.sourcePath) return props.sourcePath.split(/[\\/]/).pop() || props.sourcePath;
  return props.alt || "";
});
const editorAriaLabel = computed(() => titleText.value ? `图片编辑：${titleText.value}` : "图片编辑");
const showSaveAction = computed(() => Boolean(props.onSave) || hasEdits.value || markStrokes.value.length > 0);
const effectiveSaveLabel = computed(() => {
  if (props.saveLabel) return props.saveLabel;
  if (props.onSave) return "保存";
  if (props.directory) return "存入工作区";
  return "导出图片";
});
const effectiveGridSplitLabel = computed(() => {
  if (props.gridSplitLabel) return props.gridSplitLabel;
  if (props.onGridSplit) return "切分并创建";
  if (props.directory) return "切分并存入工作区";
  return "导出切分图片";
});

const canSubmitPromptBar = computed(() => {
  if (generating.value || !selectedModelId.value || !imageReady.value) return false;
  if (!promptDraft.value.trim()) return false;
  if (activeTool.value === "inpaint" && !hasInpaintMask.value) return false;
  return true;
});

const backdropStyle = computed(() => {
  const url = currentVersion.value.url;
  return url ? { backgroundImage: `url("${url.replace(/"/g, '\\"')}")` } : undefined;
});

const fittedFrameDimensions = computed(() => {
  const vw = Math.max(320, viewportSize.width);
  const vh = Math.max(320, viewportSize.height);
  const topPad = compactViewport.value ? 72 : 84;
  const bottomPad = showBottomPrompt.value ? (compactViewport.value ? 156 : 146) : (compactViewport.value ? 96 : 56);
  const leftPad = compactViewport.value ? 20 : showSidePanel.value ? (activeTool.value === "inpaint" ? 168 : 376) : 96;
  const rightPad = compactViewport.value ? 20 : 68;
  const maxW = Math.max(220, vw - leftPad - rightPad);
  const maxH = Math.max(200, vh - topPad - bottomPad);
  const aspect = naturalSize.width / Math.max(1, naturalSize.height);
  let width = maxW;
  let height = width / aspect;
  if (height > maxH) {
    height = maxH;
    width = height * aspect;
  }
  return {
    width: Math.round(width),
    height: Math.round(height),
    offsetX: compactViewport.value ? 0 : Math.round((leftPad - rightPad) / 2),
    offsetY: compactViewport.value ? Math.round((topPad - bottomPad) / 2) : Math.round((topPad - bottomPad) / 2),
  };
});

const stageFrameStyle = computed(() => ({
  width: `${fittedFrameDimensions.value.width}px`,
  height: `${fittedFrameDimensions.value.height}px`,
}));

const stageCardStyle = computed(() => {
  const { offsetX, offsetY } = fittedFrameDimensions.value;
  if (compactViewport.value) {
    return {
      transform: `translate3d(${pan.x}px, ${pan.y + offsetY}px, 0) scale(${zoom.value})`,
    };
  }
  const tilted = showSidePanel.value && !isFlattenedForDraw.value && !generating.value;
  let rotY = tilted ? -9.5 : 0;
  let rotX = 0;
  if (activeTool.value === "multiAngle" && !generating.value) {
    rotY = -9.5 + Math.max(-14, Math.min(14, multiAngle.azimuth * 0.08));
    rotX = Math.max(-10, Math.min(10, -multiAngle.elevation * 0.12));
  }
  const scale = (tilted ? 0.925 : 1) * zoom.value;
  return {
    transform: `perspective(1200px) translate3d(${offsetX + pan.x}px, ${offsetY + pan.y}px, 0) rotateY(${rotY}deg) rotateX(${rotX}deg) scale(${scale})`,
  };
});

const lightingPreviewStyle = computed(() => {
  const rad = (lighting.azimuth - 90) * Math.PI / 180;
  const cx = 50 + Math.cos(rad) * 38;
  const cy = 50 - (lighting.elevation / 90) * 36;
  const intensity = 0.08 + (lighting.brightness / 100) * 0.24;
  return {
    background: `radial-gradient(circle at ${cx.toFixed(1)}% ${cy.toFixed(1)}%, ${lighting.lightColor} 0%, transparent 66%)`,
    opacity: intensity.toFixed(2),
  };
});

const brushCursorStyle = computed(() => {
  const rawSize = activeTool.value === "inpaint" ? inpaintBrushSize.value : markBrushSize.value;
  const scaleRatio = fittedFrameDimensions.value.width / Math.max(1, naturalSize.width);
  const displayDiameter = Math.max(10, Math.min(140, Math.round(rawSize * scaleRatio * zoom.value)));
  return {
    left: `${brushCursor.x}px`,
    top: `${brushCursor.y}px`,
    width: `${displayDiameter}px`,
    height: `${displayDiameter}px`,
    borderColor: activeTool.value === "mark" && markTool.value === "brush" ? markColor.value : "#ffffff",
  };
});

const cropBoxStyle = computed(() => {
  if (!cropRect.value) return undefined;
  return {
    left: `${cropRect.value.x * 100}%`,
    top: `${cropRect.value.y * 100}%`,
    width: `${cropRect.value.w * 100}%`,
    height: `${cropRect.value.h * 100}%`,
  };
});

const ownedUrls = new Set<string>();
const reducedMotion = typeof window !== "undefined" ? window.matchMedia("(prefers-reduced-motion: reduce)") : undefined;
let releaseZIndex: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let activeAbort: AbortController | undefined;
let enterFrame = 0;
let closeTimer: ReturnType<typeof setTimeout> | undefined;
let viewportObserver: ResizeObserver | undefined;
let panStart = { x: 0, y: 0, originX: 0, originY: 0 };
let inpaintLastPoint: { x: number; y: number } | null = null;
let inpaintDrawing = false;

function trackOwnedUrl(blob: Blob): string {
  const url = URL.createObjectURL(blob);
  ownedUrls.add(url);
  return url;
}

function revokeAllOwnedUrls() {
  for (const url of ownedUrls) URL.revokeObjectURL(url);
  ownedUrls.clear();
}

function clearMotionTimers() {
  if (enterFrame) {
    cancelAnimationFrame(enterFrame);
    enterFrame = 0;
  }
  clearTimeout(closeTimer);
  closeTimer = undefined;
}

function resetEditorState() {
  activeAbort?.abort();
  activeAbort = undefined;
  generating.value = false;
  applyingLocal.value = false;
  splittingGrid.value = false;
  revokeAllOwnedUrls();
  versionStack.value = props.src
    ? [{ id: "origin", url: props.src, mimeType: props.mimeType || "image/png", workspacePath: props.sourcePath, label: "原图", modified: false }]
    : [];
  versionIndex.value = 0;
  imageReady.value = false;
  zoom.value = 1;
  pan.x = 0;
  pan.y = 0;
  frameHovered.value = false;
  drawingActive.value = false;
  textDraft.value = null;
  hasInpaintMask.value = false;
  markStrokes.value = [];
  markRedoStack.value = [];
  promptDraft.value = "";
  cropAspectId.value = "original";
  cropRect.value = null;
  gridRows.value = 2;
  gridColumns.value = 2;
  gridPreviewEnabled.value = false;
  Object.assign(lighting, createDefaultLightingSettings());
  Object.assign(multiAngle, createDefaultMultiAngleSettings());
  activeTool.value = canAiEdit.value ? "describe" : null;
}

let modelsPartial = false;
async function ensureImageModelsLoaded() {
  if (!canAiEdit.value || (imageModels.value.length && !modelsPartial) || modelsLoading.value) return;
  modelsLoading.value = true;
  modelsError.value = "";
  try {
    const { models, partial } = await fetchImageModels();
    imageModels.value = models;
    modelsPartial = partial;
    if (partial) setTimeout(() => void ensureImageModelsLoaded(), 4000);
    if (models.length && !models.some(item => item.modelId === selectedModelId.value)) {
      selectedModelId.value = autoModels(models)[0]?.modelId ?? "";
    }
  } catch (error) {
    modelsError.value = error instanceof Error ? error.message : "图片模型列表读取失败";
  } finally {
    modelsLoading.value = false;
  }
}

watch(activeModel, model => {
  if (!model) return;
  if (model.imageSizes?.length && !model.imageSizes.includes(selectedSize.value)) {
    selectedSize.value = pickDefaultSize(model.imageSizes);
  } else if (!model.imageSizes?.length) {
    selectedSize.value = "";
  }
  if (selectedRatio.value && model.imageRatios?.length && !model.imageRatios.includes(selectedRatio.value)) {
    selectedRatio.value = "";
  }
});

function syncOverlayCanvasSizes() {
  const w = Math.max(1, naturalSize.width);
  const h = Math.max(1, naturalSize.height);
  if (inpaintCanvasRef.value && (inpaintCanvasRef.value.width !== w || inpaintCanvasRef.value.height !== h)) {
    inpaintCanvasRef.value.width = w;
    inpaintCanvasRef.value.height = h;
    hasInpaintMask.value = false;
  }
  if (markCanvasRef.value && (markCanvasRef.value.width !== w || markCanvasRef.value.height !== h)) {
    markCanvasRef.value.width = w;
    markCanvasRef.value.height = h;
    redrawMarkCanvas();
  }
}

function onImageLoad(image: HTMLImageElement) {
  if (image.naturalWidth && image.naturalHeight) {
    naturalSize.width = image.naturalWidth;
    naturalSize.height = image.naturalHeight;
    imageReady.value = true;
    void nextTick(() => syncOverlayCanvasSizes());
  }
}

function onImageError() {
  imageReady.value = false;
}

function updateViewportMetrics() {
  viewportSize.width = window.innerWidth;
  viewportSize.height = window.innerHeight;
}

function updatePanelFade() {
  const el = panelScrollRef.value;
  if (!el) {
    panelFadeTop.value = false;
    panelFadeBottom.value = false;
    return;
  }
  panelFadeTop.value = el.scrollTop > 8;
  panelFadeBottom.value = el.scrollTop + el.clientHeight < el.scrollHeight - 8;
}

function selectTool(toolId: ToolId) {
  if (generating.value) return;
  if (activeTool.value === toolId) {
    activeTool.value = canAiEdit.value && toolId !== "describe" ? "describe" : null;
  } else {
    activeTool.value = toolId;
  }
  textDraft.value = null;
  if (activeTool.value !== "transform") {
    cropAspectId.value = "original";
    cropRect.value = null;
    gridPreviewEnabled.value = false;
  }
  if (isDrawingMode.value) {
    resetViewTransform();
  }
  void nextTick(() => {
    syncOverlayCanvasSizes();
    updatePanelFade();
  });
}

function exitCurrentTool() {
  activeTool.value = canAiEdit.value ? "describe" : null;
  textDraft.value = null;
}

function focusPromptInput() {
  promptInputRef.value?.focus();
}

function resetViewTransform() {
  zoom.value = 1;
  pan.x = 0;
  pan.y = 0;
}

function stepZoom(delta: number) {
  const next = Math.max(minZoom, Math.min(maxZoom, Number((zoom.value + delta).toFixed(isLinux ? 3 : 2))));
  zoom.value = next;
  if (next <= 1.01) {
    pan.x = 0;
    pan.y = 0;
  }
}

function onStageWheel(event: WheelEvent) {
  if (!isLinux) {
    if (event.ctrlKey || !isDrawingMode.value) {
      const step = event.deltaY < 0 ? 0.14 : -0.14;
      stepZoom(step);
    }
    return;
  }
  if (event.deltaY === 0) return;
  if (event.ctrlKey || !isDrawingMode.value) {
    // 兼容 Linux 触控板细粒度滚轮与双指捏合：按增量比例平滑缩放并限制单次幅度，避免微滑剧烈跳变。
    const normalizedDelta = event.deltaMode === 1
      ? event.deltaY * 32
      : event.deltaMode === 2
        ? event.deltaY * 400
        : event.deltaY;
    const factor = event.ctrlKey ? 0.006 : 0.0015;
    const step = Math.max(-0.24, Math.min(0.24, -normalizedDelta * factor));
    if (Math.abs(step) >= 0.001) stepZoom(step);
  }
}

function onStagePointerDown(event: PointerEvent) {
  if (event.button !== 0 || !canPanStage.value) return;
  isPanning.value = true;
  panStart = { x: event.clientX, y: event.clientY, originX: pan.x, originY: pan.y };
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
}

function onStagePointerMove(event: PointerEvent) {
  if (!isPanning.value) return;
  pan.x = panStart.originX + (event.clientX - panStart.x);
  pan.y = panStart.originY + (event.clientY - panStart.y);
}

function onStagePointerUp() {
  isPanning.value = false;
}

function onFramePointerEnter() {
  frameHovered.value = true;
  brushCursor.visible = true;
}

function onFramePointerLeave() {
  frameHovered.value = false;
  brushCursor.visible = false;
}

function onFramePointerMove(event: PointerEvent) {
  const frame = stageFrameRef.value;
  if (!frame) return;
  const rect = frame.getBoundingClientRect();
  brushCursor.x = event.clientX - rect.left;
  brushCursor.y = event.clientY - rect.top;
  brushCursor.visible = true;
}

function mapEventToCanvas(event: PointerEvent, canvas: HTMLCanvasElement): { x: number; y: number } {
  const rect = canvas.getBoundingClientRect();
  const nx = Math.max(0, Math.min(1, (event.clientX - rect.left) / Math.max(1, rect.width)));
  const ny = Math.max(0, Math.min(1, (event.clientY - rect.top) / Math.max(1, rect.height)));
  return { x: nx * canvas.width, y: ny * canvas.height };
}

function paintInpaintSegment(from: { x: number; y: number }, to: { x: number; y: number }) {
  const canvas = inpaintCanvasRef.value;
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.lineWidth = Math.max(4, inpaintBrushSize.value * (canvas.width / Math.max(320, fittedFrameDimensions.value.width)));
  if (inpaintMode.value === "eraser") {
    ctx.globalCompositeOperation = "destination-out";
    ctx.strokeStyle = "#000000";
  } else {
    ctx.globalCompositeOperation = "source-over";
    ctx.strokeStyle = "#ff2d2d";
  }
  ctx.beginPath();
  ctx.moveTo(from.x, from.y);
  ctx.lineTo(to.x, to.y);
  ctx.stroke();
  ctx.restore();
}

function detectCanvasHasInk(canvas: HTMLCanvasElement): boolean {
  const ctx = canvas.getContext("2d");
  if (!ctx || !canvas.width || !canvas.height) return false;
  const sampleW = Math.min(128, canvas.width);
  const sampleH = Math.min(128, canvas.height);
  const probe = document.createElement("canvas");
  probe.width = sampleW;
  probe.height = sampleH;
  const pCtx = probe.getContext("2d");
  if (!pCtx) return true;
  pCtx.drawImage(canvas, 0, 0, sampleW, sampleH);
  const data = pCtx.getImageData(0, 0, sampleW, sampleH).data;
  for (let i = 3; i < data.length; i += 4) {
    if (data[i]! > 10) return true;
  }
  return false;
}

function onInpaintPointerDown(event: PointerEvent) {
  if (event.button !== 0 || generating.value || !inpaintCanvasRef.value) return;
  inpaintDrawing = true;
  drawingActive.value = true;
  inpaintCanvasRef.value.setPointerCapture(event.pointerId);
  const pt = mapEventToCanvas(event, inpaintCanvasRef.value);
  inpaintLastPoint = pt;
  paintInpaintSegment(pt, { x: pt.x + 0.1, y: pt.y + 0.1 });
  if (inpaintMode.value === "brush") hasInpaintMask.value = true;
}

function onInpaintPointerMove(event: PointerEvent) {
  onFramePointerMove(event);
  if (!inpaintDrawing || !inpaintCanvasRef.value || !inpaintLastPoint) return;
  const pt = mapEventToCanvas(event, inpaintCanvasRef.value);
  paintInpaintSegment(inpaintLastPoint, pt);
  inpaintLastPoint = pt;
}

function onInpaintPointerUp() {
  if (!inpaintDrawing) return;
  inpaintDrawing = false;
  drawingActive.value = false;
  inpaintLastPoint = null;
  if (inpaintCanvasRef.value && inpaintMode.value === "eraser") {
    hasInpaintMask.value = detectCanvasHasInk(inpaintCanvasRef.value);
  }
}

function clearInpaintMask() {
  const canvas = inpaintCanvasRef.value;
  if (canvas) {
    canvas.getContext("2d")?.clearRect(0, 0, canvas.width, canvas.height);
  }
  hasInpaintMask.value = false;
}

function renderStroke(ctx: CanvasRenderingContext2D, stroke: MarkStroke) {
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  if (stroke.kind === "path") {
    ctx.lineWidth = stroke.size;
    if (stroke.mode === "eraser") {
      ctx.globalCompositeOperation = "destination-out";
      ctx.strokeStyle = "#000000";
    } else {
      ctx.globalCompositeOperation = "source-over";
      ctx.strokeStyle = stroke.color;
    }
    ctx.beginPath();
    const first = stroke.points[0];
    if (first) {
      ctx.moveTo(first.x, first.y);
      if (stroke.points.length === 1) {
        ctx.lineTo(first.x + 0.1, first.y + 0.1);
      } else {
        for (let i = 1; i < stroke.points.length; i++) {
          const p = stroke.points[i]!;
          ctx.lineTo(p.x, p.y);
        }
      }
      ctx.stroke();
    }
  } else if (stroke.kind === "rect") {
    ctx.strokeStyle = stroke.color;
    ctx.lineWidth = stroke.size;
    ctx.strokeRect(stroke.x1, stroke.y1, stroke.x2 - stroke.x1, stroke.y2 - stroke.y1);
  } else if (stroke.kind === "circle") {
    ctx.strokeStyle = stroke.color;
    ctx.lineWidth = stroke.size;
    const cx = (stroke.x1 + stroke.x2) / 2;
    const cy = (stroke.y1 + stroke.y2) / 2;
    const rx = Math.abs(stroke.x2 - stroke.x1) / 2;
    const ry = Math.abs(stroke.y2 - stroke.y1) / 2;
    ctx.beginPath();
    ctx.ellipse(cx, cy, Math.max(1, rx), Math.max(1, ry), 0, 0, Math.PI * 2);
    ctx.stroke();
  } else if (stroke.kind === "text") {
    const fontSize = Math.max(18, Math.round(stroke.size * 2.8));
    ctx.font = `600 ${fontSize}px -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif`;
    ctx.fillStyle = stroke.color;
    ctx.textBaseline = "top";
    ctx.shadowColor = "rgba(0, 0, 0, 0.45)";
    ctx.shadowBlur = Math.max(2, Math.round(fontSize * 0.14));
    ctx.fillText(stroke.text, stroke.x, stroke.y);
  }
  ctx.restore();
}

function redrawMarkCanvas() {
  const canvas = markCanvasRef.value;
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  for (const stroke of markStrokes.value) renderStroke(ctx, stroke);
  if (activeMarkStroke) renderStroke(ctx, activeMarkStroke);
}

function onMarkPointerDown(event: PointerEvent) {
  if (event.button !== 0 || !markCanvasRef.value) return;
  const canvas = markCanvasRef.value;
  const pt = mapEventToCanvas(event, canvas);
  const scaleFactor = canvas.width / Math.max(320, fittedFrameDimensions.value.width);
  const strokeSize = Math.max(2, Math.round(markBrushSize.value * scaleFactor));

  if (markTool.value === "text") {
    if (textDraft.value) commitMarkText();
    const rect = canvas.getBoundingClientRect();
    textDraft.value = {
      x: pt.x,
      y: pt.y,
      xPercent: Math.max(4, Math.min(82, ((event.clientX - rect.left) / Math.max(1, rect.width)) * 100)),
      yPercent: Math.max(4, Math.min(88, ((event.clientY - rect.top) / Math.max(1, rect.height)) * 100)),
      text: "",
    };
    void nextTick(() => markTextInputRef.value?.focus());
    return;
  }

  drawingActive.value = true;
  canvas.setPointerCapture(event.pointerId);
  if (markTool.value === "brush" || markTool.value === "eraser") {
    activeMarkStroke = {
      kind: "path",
      mode: markTool.value,
      color: markColor.value,
      size: strokeSize,
      points: [pt],
    };
  } else {
    activeMarkStroke = {
      kind: markTool.value,
      color: markColor.value,
      size: strokeSize,
      x1: pt.x,
      y1: pt.y,
      x2: pt.x,
      y2: pt.y,
    };
  }
  redrawMarkCanvas();
}

function onMarkPointerMove(event: PointerEvent) {
  onFramePointerMove(event);
  if (!activeMarkStroke || !markCanvasRef.value) return;
  const pt = mapEventToCanvas(event, markCanvasRef.value);
  if (activeMarkStroke.kind === "path") {
    activeMarkStroke.points.push(pt);
  } else if (activeMarkStroke.kind === "rect" || activeMarkStroke.kind === "circle") {
    activeMarkStroke.x2 = pt.x;
    activeMarkStroke.y2 = pt.y;
  }
  redrawMarkCanvas();
}

function onMarkPointerUp() {
  if (!activeMarkStroke) return;
  markStrokes.value = [...markStrokes.value, activeMarkStroke];
  markRedoStack.value = [];
  activeMarkStroke = null;
  drawingActive.value = false;
  redrawMarkCanvas();
}

function commitMarkText() {
  const draft = textDraft.value;
  textDraft.value = null;
  if (!draft || !draft.text.trim() || !markCanvasRef.value) return;
  const scaleFactor = markCanvasRef.value.width / Math.max(320, fittedFrameDimensions.value.width);
  markStrokes.value = [
    ...markStrokes.value,
    {
      kind: "text",
      color: markColor.value,
      size: Math.max(6, Math.round(markBrushSize.value * scaleFactor)),
      x: draft.x,
      y: draft.y,
      text: draft.text.trim(),
    },
  ];
  markRedoStack.value = [];
  redrawMarkCanvas();
}

function undoMarkStroke() {
  if (!markStrokes.value.length) return;
  const last = markStrokes.value[markStrokes.value.length - 1]!;
  markStrokes.value = markStrokes.value.slice(0, -1);
  markRedoStack.value = [...markRedoStack.value, last];
  redrawMarkCanvas();
}

function redoMarkStroke() {
  if (!markRedoStack.value.length) return;
  const next = markRedoStack.value[markRedoStack.value.length - 1]!;
  markRedoStack.value = markRedoStack.value.slice(0, -1);
  markStrokes.value = [...markStrokes.value, next];
  redrawMarkCanvas();
}

function clearMarkCanvas() {
  markStrokes.value = [];
  markRedoStack.value = [];
  activeMarkStroke = null;
  textDraft.value = null;
  redrawMarkCanvas();
}

function pushVersion(entry: { blob: Blob; mimeType?: string; workspacePath?: string; label: string }) {
  const url = trackOwnedUrl(entry.blob);
  const nextEntry: VersionEntry = {
    id: crypto.randomUUID(),
    url,
    blob: entry.blob,
    mimeType: entry.mimeType || entry.blob.type || "image/png",
    workspacePath: entry.workspacePath,
    label: entry.label,
    modified: true,
  };
  const trimmed = versionStack.value.slice(0, versionIndex.value + 1);
  trimmed.push(nextEntry);
  versionStack.value = trimmed;
  versionIndex.value = trimmed.length - 1;
}

function undoVersion() {
  if (!canUndoVersion.value) return;
  versionIndex.value--;
  clearInpaintMask();
  clearMarkCanvas();
  cropAspectId.value = "original";
  cropRect.value = null;
}

function redoVersion() {
  if (!canRedoVersion.value) return;
  versionIndex.value++;
  clearInpaintMask();
  clearMarkCanvas();
  cropAspectId.value = "original";
  cropRect.value = null;
}

async function getCurrentImageElement(): Promise<HTMLImageElement> {
  const existing = prismaticRef.value?.getImageElement();
  if (existing && existing.complete && existing.naturalWidth > 0) {
    try {
      const probe = document.createElement("canvas");
      probe.width = 1;
      probe.height = 1;
      const ctx = probe.getContext("2d");
      ctx?.drawImage(existing, 0, 0, 1, 1);
      ctx?.getImageData(0, 0, 1, 1);
      return existing;
    } catch {
      // Fall through to CORS-enabled load
    }
  }
  return loadImageElement(currentVersion.value.url);
}

async function getCurrentPngBlob(): Promise<Blob> {
  // AI 版本的字节格式由服务端决定（可能是 JPEG / WebP），非 PNG 时统一转码，保存与覆盖写回的 .png 才名实相符。
  if (currentVersion.value.blob?.type === "image/png") return currentVersion.value.blob;
  return srcToPngBlob(currentVersion.value.url);
}

async function ensureMarksCommittedIfPending() {
  if (textDraft.value) commitMarkText();
  if (markStrokes.value.length && markCanvasRef.value) {
    await commitMarkEdits(true);
  }
}

async function commitMarkEdits(silent = false) {
  if (!markStrokes.value.length || !markCanvasRef.value || applyingLocal.value) return;
  applyingLocal.value = true;
  try {
    const img = await getCurrentImageElement();
    const out = document.createElement("canvas");
    out.width = img.naturalWidth;
    out.height = img.naturalHeight;
    const ctx = out.getContext("2d");
    if (!ctx) throw new Error("无法创建图片画布");
    ctx.drawImage(img, 0, 0);
    ctx.drawImage(markCanvasRef.value, 0, 0, out.width, out.height);
    const blob = await canvasToPngBlob(out);
    out.width = out.height = 0;
    pushVersion({ blob, label: "标记" });
    clearMarkCanvas();
    if (!silent) toast.success("已应用画面标记");
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "应用标记失败");
  } finally {
    applyingLocal.value = false;
  }
}

function selectCropAspect(id: string) {
  cropAspectId.value = id;
  const option = aspectOptions.find(item => item.id === id);
  if (!option || !option.ratio) {
    cropRect.value = null;
    return;
  }
  const imgAspect = naturalSize.width / Math.max(1, naturalSize.height);
  const targetRatio = option.ratio;
  let w = 1;
  let h = 1;
  if (targetRatio > imgAspect) {
    w = 1;
    h = imgAspect / targetRatio;
  } else {
    h = 1;
    w = targetRatio / imgAspect;
  }
  cropRect.value = { x: (1 - w) / 2, y: (1 - h) / 2, w, h };
}

function onCropDragStart(event: PointerEvent) {
  if (event.button !== 0 || !cropRect.value || !stageFrameRef.value) return;
  const frameRect = stageFrameRef.value.getBoundingClientRect();
  const startX = event.clientX;
  const startY = event.clientY;
  const origin = { ...cropRect.value };
  const target = event.currentTarget as HTMLElement;
  target.setPointerCapture(event.pointerId);
  const onMove = (moveEvent: PointerEvent) => {
    const dx = (moveEvent.clientX - startX) / Math.max(1, frameRect.width);
    const dy = (moveEvent.clientY - startY) / Math.max(1, frameRect.height);
    cropRect.value = {
      ...origin,
      x: Math.max(0, Math.min(1 - origin.w, origin.x + dx)),
      y: Math.max(0, Math.min(1 - origin.h, origin.y + dy)),
    };
  };
  const onUp = () => {
    target.removeEventListener("pointermove", onMove);
    target.removeEventListener("pointerup", onUp);
    target.removeEventListener("pointercancel", onUp);
  };
  target.addEventListener("pointermove", onMove);
  target.addEventListener("pointerup", onUp);
  target.addEventListener("pointercancel", onUp);
}

async function applyCrop() {
  if (!cropRect.value || applyingLocal.value) return;
  applyingLocal.value = true;
  try {
    const img = await getCurrentImageElement();
    const sx = Math.round(cropRect.value.x * img.naturalWidth);
    const sy = Math.round(cropRect.value.y * img.naturalHeight);
    const sw = Math.max(1, Math.round(cropRect.value.w * img.naturalWidth));
    const sh = Math.max(1, Math.round(cropRect.value.h * img.naturalHeight));
    const canvas = document.createElement("canvas");
    canvas.width = sw;
    canvas.height = sh;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("无法创建裁切画布");
    ctx.drawImage(img, sx, sy, sw, sh, 0, 0, sw, sh);
    const blob = await canvasToPngBlob(canvas);
    canvas.width = canvas.height = 0;
    const label = `裁切 ${cropAspectId.value}`;
    cropAspectId.value = "original";
    cropRect.value = null;
    pushVersion({ blob, label });
    toast.success("已完成裁切");
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "裁切失败");
  } finally {
    applyingLocal.value = false;
  }
}

async function applyRotate(deltaDeg: 90 | -90) {
  if (applyingLocal.value || !imageReady.value) return;
  applyingLocal.value = true;
  try {
    const img = await getCurrentImageElement();
    const canvas = document.createElement("canvas");
    canvas.width = img.naturalHeight;
    canvas.height = img.naturalWidth;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("无法创建旋转画布");
    ctx.translate(canvas.width / 2, canvas.height / 2);
    ctx.rotate((deltaDeg * Math.PI) / 180);
    ctx.drawImage(img, -img.naturalWidth / 2, -img.naturalHeight / 2);
    const blob = await canvasToPngBlob(canvas);
    canvas.width = canvas.height = 0;
    cropAspectId.value = "original";
    cropRect.value = null;
    pushVersion({ blob, label: deltaDeg > 0 ? "右旋 90°" : "左旋 90°" });
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "旋转失败");
  } finally {
    applyingLocal.value = false;
  }
}

async function applyFlip(axis: "horizontal" | "vertical") {
  if (applyingLocal.value || !imageReady.value) return;
  applyingLocal.value = true;
  try {
    const img = await getCurrentImageElement();
    const canvas = document.createElement("canvas");
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("无法创建翻转画布");
    ctx.translate(axis === "horizontal" ? canvas.width : 0, axis === "vertical" ? canvas.height : 0);
    ctx.scale(axis === "horizontal" ? -1 : 1, axis === "vertical" ? -1 : 1);
    ctx.drawImage(img, 0, 0);
    const blob = await canvasToPngBlob(canvas);
    canvas.width = canvas.height = 0;
    pushVersion({ blob, label: axis === "horizontal" ? "水平翻转" : "垂直翻转" });
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "翻转失败");
  } finally {
    applyingLocal.value = false;
  }
}

function selectGridPreset(rows: number, columns: number) {
  gridRows.value = rows;
  gridColumns.value = columns;
  gridPreviewEnabled.value = true;
}

function clampGridDims() {
  gridRows.value = Math.max(1, Math.min(5, Math.round(gridRows.value || 1)));
  gridColumns.value = Math.max(1, Math.min(5, Math.round(gridColumns.value || 1)));
}

async function runGridSplit() {
  if (splittingGrid.value || !imageReady.value) return;
  clampGridDims();
  if (gridRows.value * gridColumns.value < 2) return;
  splittingGrid.value = true;
  try {
    const img = await getCurrentImageElement();
    const tiles = await splitImageIntoGrid(img, gridRows.value, gridColumns.value);
    if (props.onGridSplit) {
      await props.onGridSplit({ rows: gridRows.value, columns: gridColumns.value, tiles });
      toast.success(`已切分 ${tiles.length} 张图片`);
    } else if (props.directory) {
      for (const tile of tiles) {
        await saveBlobToWorkspace(props.directory, tile.blob, "assets/edited", `grid-r${tile.row}c${tile.column}`);
      }
      toast.success(`已将 ${tiles.length} 张切图存入工作区 assets/edited`);
    } else {
      const base = buildDownloadBaseName();
      for (const tile of tiles) {
        await saveFile(tile.blob, `${base}-r${tile.row}c${tile.column}.png`);
      }
      toast.success(`已导出 ${tiles.length} 张切分图片`);
    }
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "宫格切分失败");
  } finally {
    splittingGrid.value = false;
  }
}

function applyLightingPreset(id: string) {
  const preset = lightingPresets.find(item => item.id === id);
  if (!preset) return;
  lighting.preset = id;
  Object.assign(lighting, preset.settings);
}

function resetLighting() {
  Object.assign(lighting, createDefaultLightingSettings());
}

function resetMultiAngle() {
  Object.assign(multiAngle, createDefaultMultiAngleSettings());
}

function effectiveRatioForModel(): string | undefined {
  if (selectedRatio.value) return selectedRatio.value;
  if (!activeModelRatios.value.length) return undefined;
  return pickNearestRatio(naturalSize.width / Math.max(1, naturalSize.height), activeModelRatios.value);
}

async function runAiTask(label: string, statusText: string, task: (signal: AbortSignal) => Promise<{ path: string; mimeType: string; blob: Blob }>) {
  if (generating.value) return;
  const controller = new AbortController();
  activeAbort = controller;
  generating.value = true;
  generatingStatusText.value = statusText;
  try {
    const result = await task(controller.signal);
    if (controller.signal.aborted) return;
    pushVersion({
      blob: result.blob,
      mimeType: result.mimeType,
      workspacePath: result.path,
      label,
    });
    toast.success(`${label}已完成`);
  } catch (error) {
    if (controller.signal.aborted || (error instanceof DOMException && error.name === "AbortError")) {
      toast.info("已取消本次生成");
    } else {
      toast.error(error instanceof Error ? error.message : `${label}失败`);
    }
  } finally {
    if (activeAbort === controller) activeAbort = undefined;
    generating.value = false;
  }
}

function cancelGeneration() {
  activeAbort?.abort();
}

async function submitPromptBar() {
  if (!canSubmitPromptBar.value || !props.directory) return;
  const prompt = promptDraft.value.trim();
  const modelId = selectedModelId.value;
  const ratio = effectiveRatioForModel();
  const size = selectedSize.value || undefined;

  if (activeTool.value === "inpaint") {
    const maskCanvas = inpaintCanvasRef.value;
    if (!maskCanvas) return;
    await runAiTask("局部重绘", "正在按涂抹区域重绘…", async signal => {
      const sourceImage = await getCurrentImageElement();
      return generateInpaintImage({
        directory: props.directory!,
        sourceImage,
        maskCanvas,
        modelId,
        prompt,
        ratio,
        size,
        signal,
      });
    });
    clearInpaintMask();
    promptDraft.value = "";
    return;
  }

  await runAiTask("描述修改", "正在按描述重塑画面…", async signal => {
    const sourceBlob = await getCurrentPngBlob();
    return generateEditedImage({
      directory: props.directory!,
      sourceBlob,
      modelId,
      prompt,
      ratio,
      size,
      signal,
    });
  });
  promptDraft.value = "";
}

async function runLightingGenerate() {
  if (!props.directory || !selectedModelId.value || generating.value) return;
  const prompt = buildLightingPrompt(lighting);
  const modelId = selectedModelId.value;
  const ratio = effectiveRatioForModel();
  const size = selectedSize.value || undefined;
  await runAiTask("光影重打", "正在重塑场景光影…", async signal => {
    const sourceBlob = await getCurrentPngBlob();
    return generateEditedImage({
      directory: props.directory!,
      sourceBlob,
      modelId,
      prompt,
      ratio,
      size,
      signal,
    });
  });
}

async function runMultiAngleGenerate() {
  if (!props.directory || !selectedModelId.value || generating.value) return;
  const prompt = buildMultiAnglePrompt(multiAngle);
  const modelId = selectedModelId.value;
  const ratio = effectiveRatioForModel();
  const size = selectedSize.value || undefined;
  await runAiTask("多角度", "正在生成新视角画面…", async signal => {
    const sourceBlob = await getCurrentPngBlob();
    return generateEditedImage({
      directory: props.directory!,
      sourceBlob,
      modelId,
      prompt,
      ratio,
      size,
      signal,
    });
  });
}

function buildDownloadBaseName(): string {
  const raw = (props.sourcePath?.split(/[\\/]/).pop() || props.title || props.alt || "image")
    .replace(/\.[a-z0-9]+$/i, "")
    .replace(/[^a-zA-Z0-9\u4e00-\u9fa5_-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return raw || "image";
}

async function copyCurrentImage() {
  if (copying.value || !imageReady.value) return;
  copying.value = true;
  try {
    await ensureMarksCommittedIfPending();
    const blob = await getCurrentPngBlob();
    await writeClipboardImage(blob);
    toast.success("已复制图片到剪贴板");
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "复制图片失败");
  } finally {
    copying.value = false;
  }
}

async function downloadCurrentImage() {
  if (downloading.value || !imageReady.value) return;
  downloading.value = true;
  try {
    await ensureMarksCommittedIfPending();
    if (!hasEdits.value && props.handleDownload) {
      await props.handleDownload(currentVersion.value.url);
      return;
    }
    const blob = await getCurrentPngBlob();
    const suffix = hasEdits.value ? "-edited" : "";
    const saved = await saveFile(blob, `${buildDownloadBaseName()}${suffix}.png`);
    if (saved) toast.success("已保存图片");
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "下载图片失败");
  } finally {
    downloading.value = false;
  }
}

async function saveCurrentImage() {
  if (saving.value || generating.value || !imageReady.value) return;
  saving.value = true;
  try {
    await ensureMarksCommittedIfPending();
    const blob = await getCurrentPngBlob();
    const payload: ImageEditorSavePayload = {
      blob,
      mimeType: blob.type || currentVersion.value.mimeType || "image/png",
      width: naturalSize.width,
      height: naturalSize.height,
      workspacePath: currentVersion.value.workspacePath,
      modified: currentVersion.value.modified,
      summary: currentVersion.value.label,
    };
    if (props.onSave) {
      await props.onSave(payload);
      toast.success("已保存编辑结果");
    } else if (props.directory) {
      const savedPath = currentVersion.value.workspacePath && currentVersion.value.modified
        ? currentVersion.value.workspacePath
        : await saveBlobToWorkspace(props.directory, blob, "assets/edited", buildDownloadBaseName());
      currentVersion.value.workspacePath = savedPath;
      toast.success(`已保存到工作区：${savedPath}`);
    } else {
      const saved = await saveFile(blob, `${buildDownloadBaseName()}-edited.png`);
      if (saved) toast.success("已导出编辑结果");
    }
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "保存失败");
  } finally {
    saving.value = false;
  }
}

function onEditorKeydown(event: KeyboardEvent) {
  if (!dialogOpen.value) return;
  const target = event.target as HTMLElement | null;
  const typing = Boolean(target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT" || target.isContentEditable));
  const mod = event.metaKey || event.ctrlKey;
  if (mod && !typing && event.key.toLowerCase() === "z") {
    event.preventDefault();
    if (event.shiftKey) {
      if (activeTool.value === "mark" && markRedoStack.value.length) redoMarkStroke();
      else redoVersion();
    } else {
      if (activeTool.value === "mark" && markStrokes.value.length) undoMarkStroke();
      else undoVersion();
    }
  } else if (mod && !typing && event.key.toLowerCase() === "y") {
    event.preventDefault();
    if (activeTool.value === "mark" && markRedoStack.value.length) redoMarkStroke();
    else redoVersion();
  } else if (mod && !typing && event.key.toLowerCase() === "c" && !window.getSelection()?.toString()) {
    event.preventDefault();
    void copyCurrentImage();
  }
}

function handleEscDismiss() {
  if (textDraft.value) {
    textDraft.value = null;
    return;
  }
  if (generating.value) {
    cancelGeneration();
    return;
  }
  requestClose();
}

function cleanupOverlayBindings() {
  window.removeEventListener("keydown", onEditorKeydown);
  window.removeEventListener("resize", updateViewportMetrics);
  viewportObserver?.disconnect();
  viewportObserver = undefined;
  unregisterEsc?.();
  unregisterEsc = undefined;
  releaseZIndex?.();
  releaseZIndex = undefined;
}

async function openEditor() {
  if (!props.src) return;
  clearMotionTimers();
  resetEditorState();
  updateViewportMetrics();
  const overlay = acquireOverlayZIndex();
  overlayZIndex.value = overlay.zIndex;
  releaseZIndex = overlay.release;
  unregisterEsc = registerEscDismiss(handleEscDismiss);
  window.addEventListener("keydown", onEditorKeydown);
  window.addEventListener("resize", updateViewportMetrics, { passive: true });
  closing.value = false;
  entering.value = !reducedMotion?.matches;
  dialogOpen.value = true;
  void ensureImageModelsLoaded();
  await nextTick();
  if (!dialogOpen.value) return;
  if (stageViewportRef.value && typeof ResizeObserver !== "undefined") {
    viewportObserver = new ResizeObserver(updateViewportMetrics);
    viewportObserver.observe(stageViewportRef.value);
  }
  updatePanelFade();
  if (entering.value) {
    enterFrame = requestAnimationFrame(() => {
      enterFrame = requestAnimationFrame(() => {
        enterFrame = 0;
        entering.value = false;
      });
    });
  }
  closeBtnRef.value?.focus();
}

function finishClose() {
  clearMotionTimers();
  activeAbort?.abort();
  activeAbort = undefined;
  entering.value = false;
  closing.value = false;
  dialogOpen.value = false;
  cleanupOverlayBindings();
  revokeAllOwnedUrls();
}

function requestClose() {
  if (!dialogOpen.value || closing.value) return;
  activeAbort?.abort();
  emit("update:open", false);
  emit("close");
  if (reducedMotion?.matches) {
    finishClose();
    return;
  }
  clearMotionTimers();
  entering.value = false;
  closing.value = true;
  closeTimer = setTimeout(finishClose, 260);
}

watch(() => props.open, open => {
  if (open) {
    if (!dialogOpen.value || closing.value) void openEditor();
  } else if (dialogOpen.value && !closing.value) {
    requestClose();
  }
}, { immediate: true });

watch(() => props.src, nextSrc => {
  if (dialogOpen.value && !closing.value && nextSrc && versionStack.value[0]?.url !== nextSrc) {
    resetEditorState();
  }
});

onBeforeUnmount(() => {
  finishClose();
});
</script>

<style scoped lang="scss">
.imageEditorDialog {
  position: fixed;
  inset: 0;
  width: 100vw;
  height: 100dvh;
  max-width: none;
  max-height: none;
  margin: 0;
  padding: 0;
  border: 0;
  overflow: hidden;
  background: #0d0e11;
  color: rgba(255, 255, 255, 0.94);
  font-family: var(--uiFontSans);
  transition: opacity 240ms var(--uiEaseOutExpo);

  &::backdrop {
    background: transparent;
  }

  // 编辑器始终是深色玻璃：模型选择框的取色跟着换，弹层挂在 body 上仍随主题。
  .modelSelect {
    --uiFillDefault: rgba(20, 22, 26, 0.62);
    --uiFillStrong: rgba(40, 43, 50, 0.72);
    --uiInputFocusBg: rgba(20, 22, 26, 0.86);
    --uiTextPrimary: rgba(255, 255, 255, 0.94);
    --uiTextSecondary: rgba(255, 255, 255, 0.74);
    --uiTextTertiary: rgba(255, 255, 255, 0.6);
  }

  .ambientBackdrop {
    position: absolute;
    inset: -44px;
    background-size: cover;
    background-position: center;
    filter: blur(84px) saturate(1.18) brightness(0.4);
    transform: scale(1.16);
    transition: background-image 360ms ease, opacity 260ms var(--uiEaseOutExpo);
    pointer-events: none;
  }

  .ambientVignette {
    position: absolute;
    inset: 0;
    background: radial-gradient(circle at 52% 48%, rgba(12, 13, 17, 0.28) 0%, rgba(10, 11, 15, 0.68) 100%);
    pointer-events: none;
  }

  .editorTopbar {
    position: absolute;
    top: max(14px, calc(max(var(--windowInsetTop, 0px), env(safe-area-inset-top, 0px)) + 6px));
    right: max(18px, calc(env(safe-area-inset-right, 0px) + 12px));
    left: max(18px, calc(env(safe-area-inset-left, 0px) + 12px));
    z-index: 6;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    pointer-events: none;
    transition: opacity 240ms var(--uiEaseOutExpo), transform 260ms var(--uiEaseOutExpo);

    .topbarLeft,
    .topbarCenter,
    .topbarRight {
      display: inline-flex;
      align-items: center;
      gap: 8px;
      pointer-events: auto;
    }

    .topbarLeft {
      min-width: 0;
    }

    .topbarMeta {
      display: inline-flex;
      align-items: center;
      gap: 8px;
      min-width: 0;
      max-width: min(360px, 34vw);
      padding: 6px 12px;
      border-radius: var(--uiRadiusFull);
      background: rgba(24, 26, 30, 0.56);
      -webkit-backdrop-filter: blur(20px) saturate(150%);
      backdrop-filter: blur(20px) saturate(150%);

      .metaTitle {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        font-size: var(--uiFontLabel);
        color: rgba(255, 255, 255, 0.88);
      }

      .versionBadge {
        flex-shrink: 0;
        padding: 2px 7px;
        border-radius: var(--uiRadiusFull);
        background: rgba(255, 255, 255, 0.14);
        font-size: var(--uiFontCaption);
        color: rgba(255, 255, 255, 0.92);
        font-variant-numeric: tabular-nums;
      }
    }

    .topbarCenter {
      gap: 2px;
      padding: 4px;
      border-radius: var(--uiRadiusFull);
      background: rgba(24, 26, 30, 0.58);
      -webkit-backdrop-filter: blur(20px) saturate(150%);
      backdrop-filter: blur(20px) saturate(150%);

      .zoomBtn,
      .zoomReadout {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        height: 30px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: rgba(255, 255, 255, 0.88);
        font: inherit;
        cursor: pointer;
        transition: background-color 140ms var(--uiEaseStandard), color 140ms var(--uiEaseStandard);

        &:hover:not(:disabled) {
          background: rgba(255, 255, 255, 0.12);
          color: #ffffff;
        }

        &:focus-visible {
          outline: none;
          background: rgba(255, 255, 255, 0.18);
        }

        &:disabled {
          opacity: 0.35;
          cursor: not-allowed;
        }
      }

      .zoomBtn {
        width: 30px;
      }

      .zoomReadout {
        min-width: 50px;
        padding: 0 8px;
        font-size: var(--uiFontCaption);
        font-variant-numeric: tabular-nums;
      }
    }

    .historyGroup {
      display: inline-flex;
      align-items: center;
      gap: 4px;
    }

    .topCircleBtn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 38px;
      height: 38px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: rgba(24, 26, 30, 0.58);
      -webkit-backdrop-filter: blur(20px) saturate(150%);
      backdrop-filter: blur(20px) saturate(150%);
      color: rgba(255, 255, 255, 0.9);
      cursor: pointer;
      transition: background-color 140ms var(--uiEaseStandard), transform 140ms var(--uiEaseStandard), opacity 140ms;

      &:hover:not(:disabled) {
        background: rgba(255, 255, 255, 0.16);
        color: #ffffff;
      }

      &:focus-visible {
        outline: none;
        background: rgba(255, 255, 255, 0.22);
      }

      &:disabled {
        opacity: 0.36;
        cursor: not-allowed;
      }
    }

    .topSaveBtn {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      height: 38px;
      padding: 0 16px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: rgba(255, 255, 255, 0.94);
      color: #14161a;
      font: inherit;
      font-size: var(--uiFontControl);
      font-weight: 500;
      cursor: pointer;
      transition: background-color 140ms var(--uiEaseStandard), opacity 140ms;

      &:hover:not(:disabled) {
        background: #ffffff;
      }

      &:focus-visible {
        outline: none;
        background: #dbe9ff;
      }

      &:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }
    }
  }

  .leftRail {
    position: absolute;
    top: 50%;
    left: max(18px, calc(env(safe-area-inset-left, 0px) + 12px));
    z-index: 6;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 6px;
    border-radius: var(--uiRadiusFull);
    background: rgba(24, 26, 30, 0.62);
    -webkit-backdrop-filter: blur(24px) saturate(160%);
    backdrop-filter: blur(24px) saturate(160%);
    transform: translateY(-50%);
    transition: opacity 240ms var(--uiEaseOutExpo), transform 280ms var(--uiEaseOutExpo);

    .railActivePill {
      position: absolute;
      top: 0;
      left: 6px;
      width: 40px;
      height: 40px;
      border-radius: var(--uiRadiusFull);
      background: rgba(255, 255, 255, 0.94);
      pointer-events: none;
      transition: transform 320ms cubic-bezier(0.32, 0.72, 0, 1);
    }

    .railBtn {
      position: relative;
      z-index: 1;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 40px;
      height: 40px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: rgba(255, 255, 255, 0.8);
      cursor: pointer;
      transition: color 180ms var(--uiEaseStandard), background-color 140ms var(--uiEaseStandard);

      &:hover:not(:disabled):not(.isActive) {
        background: rgba(255, 255, 255, 0.1);
        color: #ffffff;
      }

      &:focus-visible {
        outline: none;
        background: rgba(255, 255, 255, 0.16);
      }

      &.isActive {
        color: #14161a;
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }

      .railTooltip {
        position: absolute;
        left: calc(100% + 12px);
        top: 50%;
        padding: 6px 11px;
        border-radius: var(--uiRadiusFull);
        background: rgba(245, 246, 248, 0.95);
        color: #16181d;
        font-size: var(--uiFontCaption);
        font-weight: 500;
        white-space: nowrap;
        pointer-events: none;
        opacity: 0;
        transform: translate3d(-4px, -50%, 0);
        transition: opacity 150ms var(--uiEaseStandard), transform 180ms var(--uiEaseOutExpo);
      }

      &:hover .railTooltip,
      &:focus-visible .railTooltip {
        opacity: 1;
        transform: translate3d(0, -50%, 0);
      }
    }
  }

  .leftPanelDock {
    position: absolute;
    top: max(76px, calc(max(var(--windowInsetTop, 0px), env(safe-area-inset-top, 0px)) + 64px));
    bottom: 28px;
    left: max(84px, calc(env(safe-area-inset-left, 0px) + 78px));
    z-index: 5;
    display: flex;
    align-items: center;
    width: 268px;
    pointer-events: none;
    animation: panelSlideIn 280ms var(--uiEaseOutExpo);

    &.isMinimalColumn {
      width: auto;
    }

    .inpaintMiniRail {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 10px;
      padding: 10px 8px;
      border-radius: var(--uiRadiusFull);
      background: rgba(24, 26, 30, 0.56);
      -webkit-backdrop-filter: blur(22px) saturate(155%);
      backdrop-filter: blur(22px) saturate(155%);
      pointer-events: auto;

      .miniActionBtn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 36px;
        height: 36px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: rgba(255, 255, 255, 0.1);
        color: rgba(255, 255, 255, 0.9);
        cursor: pointer;
        transition: background-color 140ms var(--uiEaseStandard), color 140ms;

        &:hover:not(:disabled) {
          background: rgba(255, 255, 255, 0.2);
          color: #ffffff;
        }

        &:focus-visible {
          outline: none;
          background: rgba(255, 255, 255, 0.26);
        }

        &.isSelected {
          background: rgba(255, 255, 255, 0.94);
          color: #14161a;
        }

        &.isAccent {
          background: rgba(134, 197, 250, 0.92);
          color: #0e1622;
        }

        &:disabled {
          opacity: 0.34;
          cursor: not-allowed;
        }
      }
    }

    .panelScrollArea {
      display: flex;
      flex-direction: column;
      gap: 16px;
      width: 100%;
      max-height: 100%;
      padding: 14px 12px 18px 4px;
      overflow-y: auto;
      scrollbar-width: none;
      pointer-events: auto;

      &::-webkit-scrollbar {
        display: none;
      }

      &.fadeTop {
        -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 26px, #000 100%);
        mask-image: linear-gradient(to bottom, transparent 0, #000 26px, #000 100%);
      }

      &.fadeBottom {
        -webkit-mask-image: linear-gradient(to bottom, #000 0, #000 calc(100% - 28px), transparent 100%);
        mask-image: linear-gradient(to bottom, #000 0, #000 calc(100% - 28px), transparent 100%);
      }

      &.fadeTop.fadeBottom {
        -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 26px, #000 calc(100% - 28px), transparent 100%);
        mask-image: linear-gradient(to bottom, transparent 0, #000 26px, #000 calc(100% - 28px), transparent 100%);
      }

      .panelHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;

        .panelTitle {
          font-size: var(--uiFontTitleSm);
          font-weight: 600;
          letter-spacing: -0.01em;
          color: rgba(255, 255, 255, 0.96);
        }

        .panelIconBtn {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          width: 30px;
          height: 30px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: rgba(255, 255, 255, 0.1);
          color: rgba(255, 255, 255, 0.84);
          cursor: pointer;

          &:hover:not(:disabled) {
            background: rgba(255, 255, 255, 0.18);
            color: #ffffff;
          }

          &:focus-visible {
            outline: none;
            background: rgba(255, 255, 255, 0.24);
          }

          &:disabled {
            opacity: 0.35;
            cursor: not-allowed;
          }
        }
      }

      .panelSection {
        display: flex;
        flex-direction: column;
        gap: 9px;
      }

      .sectionLabel {
        font-size: var(--uiFontCaption);
        font-weight: 500;
        color: rgba(255, 255, 255, 0.64);
      }

      .panelHint,
      .modelEmptyHint {
        margin: 0;
        font-size: var(--uiFontCaption);
        line-height: 1.45;
        color: rgba(255, 255, 255, 0.58);
      }

      .markSubTools {
        display: grid;
        grid-template-columns: repeat(5, 1fr);
        gap: 6px;
      }

      .markBodyRow {
        display: flex;
        align-items: flex-start;
        gap: 14px;
        padding: 12px;
        border-radius: var(--uiRadiusLg);
        background: rgba(255, 255, 255, 0.08);
        -webkit-backdrop-filter: blur(18px);
        backdrop-filter: blur(18px);

        .markSliderCol {
          display: flex;
          flex-direction: column;
          align-items: center;
          gap: 6px;

          .sliderValueTag {
            font-size: 11px;
            color: rgba(255, 255, 255, 0.72);
            font-variant-numeric: tabular-nums;
          }
        }

        .markColorCol {
          display: flex;
          flex: 1;
          flex-direction: column;
          gap: 10px;
          min-width: 0;

          .colorGrid {
            display: grid;
            grid-template-columns: repeat(3, 28px);
            gap: 8px;

            .colorDot,
            .colorPickerDot {
              position: relative;
              width: 28px;
              height: 28px;
              padding: 0;
              border: 2px solid rgba(255, 255, 255, 0.24);
              border-radius: var(--uiRadiusFull);
              cursor: pointer;
              transition: transform 120ms var(--uiEaseStandard), border-color 120ms;

              &:hover {
                transform: scale(1.08);
              }

              &:focus-visible {
                outline: none;
                border-color: #86c5fa;
              }

              &.isActive {
                border-color: #ffffff;
                transform: scale(1.1);
              }
            }

            .colorPickerDot {
              overflow: hidden;
              background: conic-gradient(#ff4545, #ffd60a, #32d74b, #64d2ff, #a78bfa, #ff4545);

              input {
                position: absolute;
                inset: 0;
                opacity: 0;
                cursor: pointer;
              }
            }
          }

          .markStepRow {
            display: flex;
            gap: 6px;
            margin-top: 4px;
          }
        }
      }

      .presetGrid {
        display: grid;
        grid-template-columns: repeat(2, minmax(0, 1fr));
        gap: 7px;

        .presetCard {
          display: inline-flex;
          align-items: center;
          gap: 8px;
          height: 36px;
          padding: 0 11px;
          border: 1px solid rgba(255, 255, 255, 0.08);
          border-radius: var(--uiRadiusMd);
          background: rgba(255, 255, 255, 0.08);
          -webkit-backdrop-filter: blur(16px);
          backdrop-filter: blur(16px);
          color: rgba(255, 255, 255, 0.86);
          font: inherit;
          font-size: var(--uiFontLabel);
          cursor: pointer;
          transition: background-color 140ms, border-color 140ms, color 140ms;

          &.isCompact {
            justify-content: center;
            height: 32px;
          }

          &:hover:not(:disabled) {
            background: rgba(255, 255, 255, 0.14);
            color: #ffffff;
          }

          &:focus-visible {
            outline: none;
            background: rgba(255, 255, 255, 0.2);
          }

          &.isActive {
            border-color: rgba(255, 255, 255, 0.8);
            background: rgba(255, 255, 255, 0.92);
            color: #14161a;
            font-weight: 500;
          }

          .presetDot {
            flex-shrink: 0;
            width: 10px;
            height: 10px;
            border-radius: var(--uiRadiusFull);
          }

          .presetName {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }
      }

      .chipRow {
        display: flex;
        flex-wrap: wrap;
        gap: 6px;
      }

      .glassChipBtn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        height: 34px;
        padding: 0 10px;
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: rgba(255, 255, 255, 0.09);
        color: rgba(255, 255, 255, 0.86);
        font: inherit;
        font-size: var(--uiFontCaption);
        cursor: pointer;
        transition: background-color 140ms, color 140ms;

        &.isText {
          height: 30px;
          padding: 0 10px;
          border-radius: var(--uiRadiusFull);
        }

        &:hover:not(:disabled) {
          background: rgba(255, 255, 255, 0.16);
          color: #ffffff;
        }

        &:focus-visible {
          outline: none;
          background: rgba(255, 255, 255, 0.22);
        }

        &.isActive {
          background: rgba(255, 255, 255, 0.94);
          color: #14161a;
          font-weight: 500;
        }
      }

      .glassPillBtn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        gap: 6px;
        height: 32px;
        padding: 0 10px;
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: rgba(255, 255, 255, 0.1);
        color: rgba(255, 255, 255, 0.88);
        font: inherit;
        font-size: var(--uiFontCaption);
        cursor: pointer;
        transition: background-color 140ms, opacity 140ms;

        &:hover:not(:disabled) {
          background: rgba(255, 255, 255, 0.18);
          color: #ffffff;
        }

        &:focus-visible {
          outline: none;
          background: rgba(255, 255, 255, 0.24);
        }

        &:disabled {
          opacity: 0.35;
          cursor: not-allowed;
        }
      }

      .sliderRow {
        display: flex;
        flex-direction: column;
        gap: 5px;

        .sliderHeader {
          display: flex;
          align-items: center;
          justify-content: space-between;
          font-size: var(--uiFontCaption);
          color: rgba(255, 255, 255, 0.78);

          .sliderVal {
            color: rgba(255, 255, 255, 0.94);
            font-variant-numeric: tabular-nums;
          }
        }

        .glassRange {
          width: 100%;
          height: 4px;
          accent-color: #ffffff;
          cursor: pointer;
        }
      }

      .inlineControlRow {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;

        .colorInline {
          position: relative;
          display: inline-flex;
          align-items: center;
          cursor: pointer;

          .colorSwatchMini {
            width: 24px;
            height: 24px;
            border: 1.5px solid rgba(255, 255, 255, 0.35);
            border-radius: var(--uiRadiusFull);
          }

          input {
            position: absolute;
            inset: 0;
            opacity: 0;
            cursor: pointer;
          }
        }

        .togglePill {
          position: relative;
          width: 38px;
          height: 22px;
          padding: 2px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: rgba(255, 255, 255, 0.2);
          cursor: pointer;
          transition: background-color 180ms var(--uiEaseStandard);

          &:focus-visible {
            outline: none;
            background: rgba(134, 197, 250, 0.45);
          }

          .toggleKnob {
            display: block;
            width: 18px;
            height: 18px;
            border-radius: var(--uiRadiusFull);
            background: #ffffff;
            transition: transform 180ms var(--uiEaseOutExpo);
          }

          &.isOn {
            background: rgba(134, 197, 250, 0.9);

            .toggleKnob {
              transform: translateX(16px);
            }
          }
        }
      }

      .segmentedRow {
        display: grid;
        grid-template-columns: repeat(2, 1fr);
        gap: 4px;
        padding: 3px;
        border-radius: var(--uiRadiusMd);
        background: rgba(255, 255, 255, 0.08);

        .segmentBtn {
          height: 30px;
          border: 0;
          border-radius: var(--uiRadiusSm);
          background: transparent;
          color: rgba(255, 255, 255, 0.78);
          font: inherit;
          font-size: var(--uiFontCaption);
          cursor: pointer;

          &.isActive {
            background: rgba(255, 255, 255, 0.94);
            color: #14161a;
            font-weight: 500;
          }

          &:focus-visible {
            outline: none;
            background: rgba(255, 255, 255, 0.2);
          }
        }
      }

      .aspectGrid {
        display: grid;
        grid-template-columns: repeat(3, minmax(0, 1fr));
        gap: 6px;

        .aspectChip {
          display: flex;
          flex-direction: column;
          align-items: center;
          justify-content: center;
          gap: 5px;
          height: 52px;
          padding: 4px;
          border: 1px solid rgba(255, 255, 255, 0.08);
          border-radius: var(--uiRadiusMd);
          background: rgba(255, 255, 255, 0.08);
          color: rgba(255, 255, 255, 0.85);
          font: inherit;
          font-size: 11px;
          cursor: pointer;

          .aspectBox {
            border: 1.5px solid currentColor;
            border-radius: 2px;
          }

          &:hover {
            background: rgba(255, 255, 255, 0.15);
          }

          &:focus-visible {
            outline: none;
            background: rgba(255, 255, 255, 0.22);
          }

          &.isActive {
            border-color: rgba(255, 255, 255, 0.9);
            background: rgba(255, 255, 255, 0.94);
            color: #14161a;
            font-weight: 500;
          }
        }
      }

      .transformBtnGrid {
        display: grid;
        grid-template-columns: repeat(2, minmax(0, 1fr));
        gap: 6px;
      }

      .gridStepInputs {
        display: flex;
        align-items: center;
        gap: 6px;

        .gridNumField {
          display: inline-flex;
          align-items: center;
          gap: 5px;
          padding: 4px 8px;
          border-radius: var(--uiRadiusSm);
          background: rgba(255, 255, 255, 0.09);
          font-size: var(--uiFontCaption);
          color: rgba(255, 255, 255, 0.74);

          input {
            width: 34px;
            border: 0;
            background: transparent;
            color: #ffffff;
            font: inherit;
            text-align: center;

            &:focus {
              outline: none;
            }
          }
        }

        .gridTimes {
          color: rgba(255, 255, 255, 0.5);
        }

        .gridCountTag {
          margin-left: auto;
          font-size: 11px;
          color: rgba(255, 255, 255, 0.68);
        }
      }

      .glassTextarea {
        width: 100%;
        box-sizing: border-box;
        padding: 8px 10px;
        border: 1px solid rgba(255, 255, 255, 0.14);
        border-radius: var(--uiRadiusMd);
        background: rgba(20, 22, 26, 0.62);
        color: rgba(255, 255, 255, 0.94);
        font: inherit;
        font-size: var(--uiFontLabel);
        resize: none;

        &:focus {
          outline: none;
          border-color: rgba(134, 197, 250, 0.75);
        }
      }

      .panelPrimaryBtn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        gap: 7px;
        width: 100%;
        height: 40px;
        padding: 0 14px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: rgba(255, 255, 255, 0.94);
        color: #14161a;
        font: inherit;
        font-size: var(--uiFontControl);
        font-weight: 500;
        cursor: pointer;
        transition: background-color 140ms, opacity 140ms;

        &.isCompact {
          height: 35px;
          font-size: var(--uiFontLabel);
        }

        &:hover:not(:disabled) {
          background: #ffffff;
        }

        &:focus-visible {
          outline: none;
          background: #dbe9ff;
        }

        &:disabled {
          opacity: 0.4;
          cursor: not-allowed;
        }
      }
    }
  }

  .stageViewport {
    position: absolute;
    inset: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    touch-action: none;

    &.canPan {
      cursor: grab;
    }

    &.isPanning {
      cursor: grabbing;
    }

    .stageCard3d {
      flex: none;
      transform-style: preserve-3d;
      will-change: transform;
      transition: transform 520ms cubic-bezier(0.22, 1, 0.36, 1), opacity 260ms var(--uiEaseOutExpo);
    }

    &.isPanning .stageCard3d {
      transition: none;
    }

    .stageFrame {
      position: relative;
      border-radius: 0;
      box-shadow: 0 28px 82px rgba(0, 0, 0, 0.56);
      overflow: hidden;
      background: #141214;

      &.isCustomBrushCursor {
        cursor: none;
      }

      .lightingPreviewGlow {
        position: absolute;
        inset: 0;
        z-index: 3;
        mix-blend-mode: screen;
        pointer-events: none;
        transition: background 180ms ease, opacity 180ms ease;
      }

      .drawOverlayCanvas {
        position: absolute;
        inset: 0;
        z-index: 4;
        width: 100%;
        height: 100%;
        touch-action: none;

        &.isInpaintMask {
          opacity: 0.52;
        }
      }

      .markTextEditor {
        position: absolute;
        z-index: 5;

        .markTextInput {
          min-width: 132px;
          padding: 4px 8px;
          border: 1px solid rgba(255, 255, 255, 0.6);
          border-radius: var(--uiRadiusSm);
          background: rgba(18, 20, 24, 0.72);
          -webkit-backdrop-filter: blur(12px);
          backdrop-filter: blur(12px);
          font: inherit;
          font-size: var(--uiFontBody);
          font-weight: 600;

          &:focus {
            outline: none;
            border-color: #ffffff;
          }
        }
      }

      .cropOverlayLayer {
        position: absolute;
        inset: 0;
        z-index: 4;
        pointer-events: none;

        .cropBox {
          position: absolute;
          box-sizing: border-box;
          border: 1.5px solid #ffffff;
          box-shadow: 0 0 0 9999px rgba(8, 10, 14, 0.56);
          cursor: move;
          pointer-events: auto;

          .cropThirdV,
          .cropThirdH {
            position: absolute;
            background: rgba(255, 255, 255, 0.35);
            pointer-events: none;
          }

          .cropThirdV {
            top: 0;
            bottom: 0;
            width: 1px;

            &.isFirst { left: 33.333%; }
            &.isSecond { left: 66.666%; }
          }

          .cropThirdH {
            right: 0;
            left: 0;
            height: 1px;

            &.isFirst { top: 33.333%; }
            &.isSecond { top: 66.666%; }
          }
        }
      }

      .gridPreviewLayer {
        position: absolute;
        inset: 0;
        z-index: 4;
        display: grid;
        pointer-events: none;

        .gridPreviewCell {
          display: flex;
          align-items: flex-start;
          justify-content: flex-start;
          padding: 6px;
          box-sizing: border-box;
          border: 0.5px dashed rgba(255, 255, 255, 0.72);

          .gridCellIndex {
            padding: 1px 6px;
            border-radius: var(--uiRadiusFull);
            background: rgba(16, 18, 22, 0.68);
            color: rgba(255, 255, 255, 0.94);
            font-size: 11px;
            font-variant-numeric: tabular-nums;
          }
        }
      }

      .brushCursorRing {
        position: absolute;
        z-index: 6;
        border: 1.5px solid #ffffff;
        border-radius: var(--uiRadiusFull);
        box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.4);
        transform: translate(-50%, -50%);
        pointer-events: none;

        &.isEraser {
          border-style: dashed;
        }
      }
    }
  }

  .generatingStatusPill {
    position: absolute;
    bottom: max(26px, calc(env(safe-area-inset-bottom, 0px) + 16px));
    left: 50%;
    z-index: 7;
    display: inline-flex;
    align-items: center;
    gap: 10px;
    padding: 10px 16px;
    border-radius: var(--uiRadiusFull);
    background: rgba(24, 26, 30, 0.78);
    -webkit-backdrop-filter: blur(22px) saturate(155%);
    backdrop-filter: blur(22px) saturate(155%);
    color: rgba(255, 255, 255, 0.94);
    font-size: var(--uiFontControl);
    transform: translateX(-50%);

    .cancelGenBtn {
      padding: 4px 10px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: rgba(255, 255, 255, 0.14);
      color: #ffffff;
      font: inherit;
      font-size: var(--uiFontCaption);
      cursor: pointer;

      &:hover {
        background: rgba(255, 255, 255, 0.24);
      }

      &:focus-visible {
        outline: none;
        background: rgba(255, 255, 255, 0.3);
      }
    }
  }

  .bottomPromptDock {
    position: absolute;
    bottom: max(22px, calc(env(safe-area-inset-bottom, 0px) + 14px));
    left: 50%;
    z-index: 6;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    width: min(580px, calc(100vw - 40px));
    transform: translateX(-50%);
    transition: opacity 240ms var(--uiEaseOutExpo), transform 260ms var(--uiEaseOutExpo);

    .promptMetaRow {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: center;
      gap: 6px;

      .modelSelect {
        width: 220px;

        :deep(.selectTrigger) {
          border-radius: var(--uiRadiusFull);
          font-size: var(--uiFontCaption);
          -webkit-backdrop-filter: blur(18px);
          backdrop-filter: blur(18px);
        }
      }

      .metaPillSelect {
        height: 28px;
        max-width: 240px;
        padding: 0 10px;
        border: 1px solid rgba(255, 255, 255, 0.12);
        border-radius: var(--uiRadiusFull);
        background: rgba(24, 26, 30, 0.62);
        -webkit-backdrop-filter: blur(18px);
        backdrop-filter: blur(18px);
        color: rgba(255, 255, 255, 0.9);
        font: inherit;
        font-size: var(--uiFontCaption);
        cursor: pointer;

        &.isNarrow {
          max-width: 112px;
        }

        &:focus {
          outline: none;
          border-color: rgba(134, 197, 250, 0.8);
        }
      }

      .metaPillNotice {
        padding: 4px 10px;
        border-radius: var(--uiRadiusFull);
        background: rgba(24, 26, 30, 0.58);
        font-size: var(--uiFontCaption);
        color: rgba(255, 255, 255, 0.66);
      }
    }

    .promptBar {
      display: flex;
      align-items: center;
      gap: 8px;
      width: 100%;
      padding: 6px 6px 6px 18px;
      box-sizing: border-box;
      border: 1px solid rgba(255, 255, 255, 0.14);
      border-radius: var(--uiRadiusFull);
      background: rgba(24, 26, 30, 0.72);
      -webkit-backdrop-filter: blur(26px) saturate(160%);
      backdrop-filter: blur(26px) saturate(160%);

      .promptField {
        flex: 1;
        min-width: 0;
        height: 36px;
        border: 0;
        background: transparent;
        color: rgba(255, 255, 255, 0.96);
        font: inherit;
        font-size: var(--uiFontBodySm);

        &::placeholder {
          color: rgba(255, 255, 255, 0.48);
        }

        &:focus {
          outline: none;
        }
      }

      .promptSubmitBtn {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 36px;
        height: 36px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: rgba(255, 255, 255, 0.94);
        color: #14161a;
        cursor: pointer;
        transition: background-color 140ms, opacity 140ms;

        &:hover:not(:disabled) {
          background: #ffffff;
        }

        &:focus-visible {
          outline: none;
          background: #dbe9ff;
        }

        &:disabled {
          opacity: 0.34;
          cursor: not-allowed;
        }
      }
    }
  }

  &.isCompactViewport {
    .editorTopbar {
      .topbarMeta,
      .topbarCenter {
        display: none;
      }
    }

    .leftRail {
      top: auto;
      bottom: max(14px, calc(env(safe-area-inset-bottom, 0px) + 10px));
      left: 50%;
      flex-direction: row;
      transform: translateX(-50%);

      .railActivePill {
        top: 6px;
        left: 0;
      }

      .railBtn .railTooltip {
        display: none;
      }
    }

    .leftPanelDock {
      top: auto;
      right: 12px;
      bottom: max(76px, calc(env(safe-area-inset-bottom, 0px) + 70px));
      left: 12px;
      width: auto;
      max-height: 44dvh;

      .panelScrollArea {
        padding: 12px;
        border-radius: var(--uiRadiusLg);
        background: rgba(20, 22, 26, 0.84);
        -webkit-backdrop-filter: blur(22px);
        backdrop-filter: blur(22px);
      }

      &.isMinimalColumn {
        right: auto;
        top: 50%;
        bottom: auto;
        transform: translateY(-50%);
      }
    }

    .bottomPromptDock {
      bottom: max(74px, calc(env(safe-area-inset-bottom, 0px) + 68px));
    }
  }

  &.isEntering,
  &.isClosing {
    pointer-events: none;
    opacity: 0;

    .stageCard3d {
      opacity: 0;
      transform: scale(0.94) !important;
    }

    .editorTopbar {
      opacity: 0;
      transform: translateY(-8px);
    }

    .bottomPromptDock {
      opacity: 0;
      transform: translate(-50%, 10px);
    }
  }
}

.spinIcon {
  animation: editorSpin 900ms linear infinite;
}

@keyframes editorSpin {
  to { transform: rotate(360deg); }
}

@keyframes panelSlideIn {
  from {
    opacity: 0;
    transform: translate3d(-14px, 0, 0);
  }
}

@media (prefers-reduced-motion: reduce) {
  .imageEditorDialog,
  .imageEditorDialog .ambientBackdrop,
  .imageEditorDialog .editorTopbar,
  .imageEditorDialog .leftRail,
  .imageEditorDialog .leftRail .railActivePill,
  .imageEditorDialog .leftPanelDock,
  .imageEditorDialog .stageViewport .stageCard3d,
  .imageEditorDialog .bottomPromptDock {
    transition: none;
    animation: none;
  }
}

@media (prefers-reduced-transparency: reduce) {
  .imageEditorDialog {
    .ambientBackdrop {
      display: none;
    }

    .editorTopbar .topbarMeta,
    .editorTopbar .topbarCenter,
    .editorTopbar .topCircleBtn,
    .leftRail,
    .leftPanelDock .inpaintMiniRail,
    .bottomPromptDock .promptBar,
    .generatingStatusPill {
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
      background: #1b1d22;
    }
  }
}
</style>
