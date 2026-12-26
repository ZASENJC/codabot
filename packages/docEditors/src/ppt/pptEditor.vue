<template>
  <docShell
    :title="displayTitle"
    :dirty="effectiveDirty"
    :saving="saving"
    :readOnly="isReadOnly"
    :canUndo="canUndo"
    :canRedo="canRedo"
    :showUndoRedo="!isReadOnly"
    :showSave="!isReadOnly && !isTemplate"
    :showZoom="true"
    :showOpenExternal="source.kind === 'workspaceFile'"
    :zoom="zoom"
    :defaultLeftOpen="defaultSidebarOpen && !narrowScreen"
    :defaultRightOpen="!narrowScreen"
    @save="saveInPlace"
    @undo="runUndoRedo('undo')"
    @redo="runUndoRedo('redo')"
    @search="openSearchBar"
    @zoomIn="stepZoom(1)"
    @zoomOut="stepZoom(-1)"
    @openExternal="openExternal"
  >
    <template #toolbarCenter>
      <div class="pptEditorToolbar">
        <button
          type="button"
          class="tbBtn iconOnly"
          :disabled="currentPage <= 1"
          title="上一页"
          @click="goToSlide(currentPage - 1)"
        >
          <icon-chevron-left :size="15" />
        </button>
        <span class="pageIndicator">{{ currentPage }} / {{ totalSlides }}</span>
        <button
          type="button"
          class="tbBtn iconOnly"
          :disabled="currentPage >= totalSlides"
          title="下一页"
          @click="goToSlide(currentPage + 1)"
        >
          <icon-chevron-right :size="15" />
        </button>

        <template v-if="!isReadOnly && sessionId && currentSlide">
          <span class="tbSep" aria-hidden="true" />
          <button
            type="button"
            class="tbBtn"
            title="插入文本框"
            @click="insertTextBox"
          >
            <icon-text-size :size="15" />
            <span>文本框</span>
          </button>

          <div class="popoverAnchor">
            <button
              type="button"
              class="tbBtn"
              :class="{ active: shapePickerOpen }"
              title="插入预设形状（支持全部 187 种 ECMA-376 预设）"
              @click.stop="toggleShapePicker"
            >
              <icon-shape :size="15" />
              <span>形状</span>
            </button>
            <div v-if="shapePickerOpen" class="floatingPopover shapePickerPopover" @click.stop>
              <div class="popoverSearchRow">
                <icon-search :size="14" class="searchIcon" />
                <input
                  v-model="shapeSearch"
                  type="search"
                  class="popoverSearchInput"
                  :placeholder="`搜索 ${presetNames.length || 187} 种预设形状…`"
                  aria-label="搜索预设形状"
                />
              </div>
              <div class="shapeCategoriesScroll">
                <div
                  v-for="cat in filteredPresetCategories"
                  :key="cat.id"
                  class="shapeCategory"
                >
                  <div class="categoryTitle">{{ cat.label }}（{{ cat.presets.length }}）</div>
                  <div class="presetGrid">
                    <button
                      v-for="prst in cat.presets"
                      :key="prst"
                      type="button"
                      class="presetBtn"
                      :title="prst"
                      @click="insertShape(prst)"
                    >
                      {{ presetDisplayName(prst) }}
                    </button>
                  </div>
                </div>
                <div v-if="filteredPresetCategories.length === 0" class="emptyPresetHint">
                  无匹配的预设形状
                </div>
              </div>
            </div>
          </div>

          <button
            type="button"
            class="tbBtn"
            title="插入本地图片（PNG / JPEG / GIF / WebP）"
            @click="triggerInsertImage"
          >
            <icon-photo-plus :size="15" />
            <span>图片</span>
          </button>

          <div class="popoverAnchor">
            <button
              type="button"
              class="tbBtn"
              :class="{ active: tablePickerOpen }"
              title="插入表格"
              @click.stop="toggleTablePicker"
            >
              <icon-table-plus :size="15" />
              <span>表格</span>
            </button>
            <div v-if="tablePickerOpen" class="floatingPopover tablePickerPopover" @click.stop>
              <div class="popoverTitle">选择表格规模</div>
              <div class="tablePresetList">
                <button
                  v-for="dim in tableSizePresets"
                  :key="`${dim.rows}x${dim.cols}`"
                  type="button"
                  class="tableDimBtn"
                  @click="insertTable(dim.rows, dim.cols)"
                >
                  {{ dim.rows }} 行 × {{ dim.cols }} 列
                </button>
              </div>
            </div>
          </div>
        </template>

        <span class="tbSep" aria-hidden="true" />

        <button
          type="button"
          class="tbBtn iconOnly"
          :class="{ active: searchOpen }"
          :title="`搜索幻灯片 (${searchShortcut})`"
          @click="toggleSearchBar"
        >
          <icon-search :size="15" />
        </button>

        <button
          v-if="canExportPdf && sessionId"
          type="button"
          class="tbBtn"
          :disabled="exporting"
          title="导出为 PDF"
          @click="exportAs('pdf')"
        >
          <icon-file-type-pdf :size="15" />
          <span>PDF</span>
        </button>

        <button
          v-if="sessionId && (isTemplate || isLegacyReadOnly)"
          type="button"
          class="tbBtn"
          :disabled="exporting"
          :title="isLegacyReadOnly ? '升级导出为可编辑 .pptx 副本' : '按模板新建 .pptx 副本'"
          @click="exportAs('pptx')"
        >
          <icon-file-export :size="15" />
          <span>{{ isLegacyReadOnly ? "升级 .pptx" : "按模板新建" }}</span>
        </button>

        <button
          type="button"
          class="tbBtn presentBtn"
          :disabled="!sessionId || totalSlides === 0"
          title="全屏放映（支持激光笔与备注）"
          @click="slideshowOpen = true"
        >
          <icon-player-play :size="14" />
          <span>放映</span>
        </button>
      </div>
    </template>

    <template #leftSidebar>
      <div class="slideRail">
        <div class="railTopBar">
          <span class="railTitle">幻灯片（{{ totalSlides }}）</span>
          <div v-if="!isReadOnly && sessionId" class="popoverAnchor">
            <button
              type="button"
              class="railAddBtn"
              title="新建幻灯片"
              @click.stop="toggleLayoutPicker"
            >
              <icon-plus :size="14" />
              <span>新建</span>
            </button>
            <div v-if="layoutPickerOpen" class="floatingPopover layoutPickerPopover" @click.stop>
              <div class="popoverTitle">选择版式新建幻灯片</div>
              <button
                type="button"
                class="layoutOptionBtn"
                @click="addSlideWithLayout(undefined)"
              >
                默认版式
              </button>
              <button
                v-for="ly in layouts"
                :key="ly.id"
                type="button"
                class="layoutOptionBtn"
                @click="addSlideWithLayout(ly.id)"
              >
                {{ ly.name || ly.kind || ly.id }}
              </button>
            </div>
          </div>
        </div>

        <div class="railList">
          <div
            v-for="(slide, idx) in slides"
            :key="slide.slideId"
            class="railCard"
            :class="{
              active: idx + 1 === currentPage,
              dragOver: dragOverIndex === idx,
              hasSearchHit: hitSlideIndices.has(idx),
            }"
            :draggable="!isReadOnly"
            @click="goToSlide(idx + 1)"
            @dragstart="onSlideDragStart($event, slide.slideId, idx)"
            @dragover.prevent="onSlideDragOver(idx)"
            @dragleave="onSlideDragLeave(idx)"
            @drop.prevent="onSlideDrop(idx)"
            @dragend="onSlideDragEnd"
          >
            <div class="railThumbBox" :style="thumbAspectStyle">
              <img
                v-if="thumbUrls[slide.slideId]"
                :src="thumbUrls[slide.slideId]"
                class="railThumbImg"
                :alt="`第 ${idx + 1} 页缩略图`"
                draggable="false"
              />
              <span v-else class="railThumbFallback">{{ idx + 1 }}</span>
            </div>

            <div class="railCardFooter">
              <span class="railNum">{{ idx + 1 }}</span>
              <span class="railLabel" :title="slide.titlePreview">{{ slide.titlePreview || `幻灯片 ${idx + 1}` }}</span>
              <div v-if="!isReadOnly" class="railActions" @click.stop>
                <button
                  type="button"
                  class="railActionBtn"
                  title="复制此页"
                  @click="duplicateSlide(slide.slideId)"
                >
                  <icon-copy :size="13" />
                </button>
                <button
                  type="button"
                  class="railActionBtn dangerAction"
                  :disabled="totalSlides <= 1"
                  title="删除此页"
                  @click="deleteSlide(slide.slideId)"
                >
                  <icon-trash :size="13" />
                </button>
              </div>
            </div>
          </div>
        </div>
      </div>
    </template>

    <template #rightSidebar>
      <div class="inspectorPanel">
        <!-- 无选中元素：展示幻灯片与文档元数据 -->
        <template v-if="selectedElements.length === 0">
          <div class="inspectorSection">
            <div class="sectionHeading">当前幻灯片</div>
            <div class="kvRow">
              <span>版式</span>
              <strong>{{ currentSlide?.layoutName || "—" }}</strong>
            </div>
            <div class="kvRow">
              <span>尺寸</span>
              <strong>{{ slideDimLabel }}</strong>
            </div>
            <div class="kvRow">
              <span>元素数</span>
              <strong>{{ currentSlide?.elements.length ?? 0 }}</strong>
            </div>
            <div v-if="currentSlide?.hasPreservedAnimations" class="preserveNotice">
              <icon-sparkles :size="14" aria-hidden="true" />
              <span>本页含原生动画/切换，局部写回时原样保留</span>
            </div>
          </div>

          <div class="inspectorSection">
            <div class="sectionHeading">文档属性</div>
            <label class="fieldLabel">
              <span>标题</span>
              <input
                v-model="docTitleDraft"
                type="text"
                class="fieldInput"
                :disabled="isReadOnly"
                placeholder="未命名演示文稿"
                @change="commitDocProps"
              />
            </label>
            <label class="fieldLabel">
              <span>作者</span>
              <input
                v-model="docCreatorDraft"
                type="text"
                class="fieldInput"
                :disabled="isReadOnly"
                placeholder="作者姓名"
                @change="commitDocProps"
              />
            </label>
            <label class="fieldLabel">
              <span>主题</span>
              <input
                v-model="docSubjectDraft"
                type="text"
                class="fieldInput"
                :disabled="isReadOnly"
                placeholder="主题说明"
                @change="commitDocProps"
              />
            </label>
          </div>
        </template>

        <!-- 多选态 -->
        <template v-else-if="selectedElements.length > 1">
          <div class="inspectorSection">
            <div class="sectionHeading">已多选 {{ selectedElements.length }} 个元素</div>
            <p class="hintText">可直接在画布上拖动或使用方向键批量对齐移动。</p>
            <button
              v-if="!isReadOnly"
              type="button"
              class="dangerSoftBtn"
              @click="requestDeleteSelected"
            >
              <icon-trash :size="14" />
              <span>删除所选元素</span>
            </button>
          </div>
        </template>

        <!-- 单选元素属性栏 -->
        <template v-else-if="primarySelected">
          <div class="inspectorSection">
            <div class="sectionHeading">
              <span>{{ elementKindLabel(primarySelected) }}</span>
              <span class="elemIdTag">#{{ primarySelected.key.shapeId }}</span>
            </div>

            <template v-if="primarySelected.kind === 'smartArt' || primarySelected.kind === 'preservedObject'">
              <div class="preserveNotice warning">
                <icon-shield-check :size="15" aria-hidden="true" />
                <span>原生复杂对象在保存时按字节原样保留（含 XML、样式与关系），不支持直接拖拽变形。</span>
              </div>
            </template>

            <template v-else>
              <div class="grid2">
                <label class="fieldLabel">
                  <span>X (pt)</span>
                  <input
                    type="number"
                    class="fieldInput"
                    :disabled="isReadOnly"
                    :value="emuToPt(primarySelected.transform.x)"
                    @change="updateSelectedTransformField('x', ptToEmu(Number(($event.target as HTMLInputElement).value)))"
                  />
                </label>
                <label class="fieldLabel">
                  <span>Y (pt)</span>
                  <input
                    type="number"
                    class="fieldInput"
                    :disabled="isReadOnly"
                    :value="emuToPt(primarySelected.transform.y)"
                    @change="updateSelectedTransformField('y', ptToEmu(Number(($event.target as HTMLInputElement).value)))"
                  />
                </label>
                <label class="fieldLabel">
                  <span>宽 (pt)</span>
                  <input
                    type="number"
                    class="fieldInput"
                    min="8"
                    :disabled="isReadOnly"
                    :value="emuToPt(primarySelected.transform.cx)"
                    @change="updateSelectedTransformField('cx', Math.max(ptToEmu(8), ptToEmu(Number(($event.target as HTMLInputElement).value))))"
                  />
                </label>
                <label class="fieldLabel">
                  <span>高 (pt)</span>
                  <input
                    type="number"
                    class="fieldInput"
                    min="8"
                    :disabled="isReadOnly"
                    :value="emuToPt(primarySelected.transform.cy)"
                    @change="updateSelectedTransformField('cy', Math.max(ptToEmu(8), ptToEmu(Number(($event.target as HTMLInputElement).value))))"
                  />
                </label>
              </div>

              <div class="inlineRow">
                <label class="fieldLabel flex1">
                  <span>旋转 (°)</span>
                  <input
                    type="number"
                    class="fieldInput"
                    :disabled="isReadOnly"
                    :value="Math.round(primarySelected.transform.rotDeg)"
                    @change="updateSelectedTransformField('rotDeg', Number(($event.target as HTMLInputElement).value))"
                  />
                </label>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: primarySelected.transform.flipH }"
                  :disabled="isReadOnly"
                  title="水平翻转"
                  @click="updateSelectedTransformField('flipH', !primarySelected.transform.flipH)"
                >
                  <icon-flip-horizontal :size="15" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: primarySelected.transform.flipV }"
                  :disabled="isReadOnly"
                  title="垂直翻转"
                  @click="updateSelectedTransformField('flipV', !primarySelected.transform.flipV)"
                >
                  <icon-flip-vertical :size="15" />
                </button>
              </div>
            </template>
          </div>

          <!-- 形状专属样式 + 预设调整值 + 文本排版 -->
          <template v-if="primarySelected.kind === 'shape'">
            <div class="inspectorSection">
              <div class="sectionHeading">填充与描边</div>
              <div class="inlineRow">
                <label class="checkRow">
                  <input
                    type="checkbox"
                    :disabled="isReadOnly"
                    :checked="Boolean(primarySelected.fill && primarySelected.fill.kind !== 'none')"
                    @change="toggleShapeFill(($event.target as HTMLInputElement).checked)"
                  />
                  <span>纯色填充</span>
                </label>
                <input
                  v-if="primarySelected.fill?.kind === 'solid'"
                  type="color"
                  class="colorInput"
                  :disabled="isReadOnly"
                  :value="primarySelected.fill.color"
                  @change="updateShapeFillColor(($event.target as HTMLInputElement).value)"
                />
              </div>

              <div v-if="!isReadOnly && paletteSwatches.length" class="swatchRow" aria-label="主题色板">
                <button
                  v-for="sw in paletteSwatches"
                  :key="sw.label"
                  type="button"
                  class="swatchBtn"
                  :style="{ backgroundColor: sw.color }"
                  :title="`${sw.label} (${sw.color})`"
                  @click="updateShapeFillColor(sw.color)"
                />
              </div>

              <label v-if="primarySelected.fill?.kind === 'solid'" class="fieldLabel">
                <span>不透明度（{{ Math.round(primarySelected.fill.alpha * 100) }}%）</span>
                <input
                  type="range"
                  min="10"
                  max="100"
                  :disabled="isReadOnly"
                  :value="Math.round(primarySelected.fill.alpha * 100)"
                  @change="updateShapeFillAlpha(Number(($event.target as HTMLInputElement).value) / 100)"
                />
              </label>

              <div class="inlineRow">
                <label class="checkRow">
                  <input
                    type="checkbox"
                    :disabled="isReadOnly"
                    :checked="Boolean(primarySelected.stroke)"
                    @change="toggleShapeStroke(($event.target as HTMLInputElement).checked)"
                  />
                  <span>边框描边</span>
                </label>
                <input
                  v-if="primarySelected.stroke"
                  type="color"
                  class="colorInput"
                  :disabled="isReadOnly"
                  :value="primarySelected.stroke.color"
                  @change="updateShapeStroke({ color: ($event.target as HTMLInputElement).value })"
                />
              </div>

              <div v-if="primarySelected.stroke" class="grid2">
                <label class="fieldLabel">
                  <span>线宽 (pt)</span>
                  <input
                    type="number"
                    step="0.5"
                    min="0.5"
                    max="24"
                    class="fieldInput"
                    :disabled="isReadOnly"
                    :value="emuToPt(primarySelected.stroke.widthEmu)"
                    @change="updateShapeStroke({ widthEmu: Math.max(6350, ptToEmu(Number(($event.target as HTMLInputElement).value))) })"
                  />
                </label>
                <label class="fieldLabel">
                  <span>虚线样式</span>
                  <select
                    class="fieldInput"
                    :disabled="isReadOnly"
                    :value="primarySelected.stroke.dash || 'solid'"
                    @change="updateShapeStroke({ dash: ($event.target as HTMLSelectElement).value })"
                  >
                    <option value="solid">实线</option>
                    <option value="dash">虚线</option>
                    <option value="dot">点线</option>
                    <option value="dashDot">点划线</option>
                  </select>
                </label>
              </div>
            </div>

            <div
              v-if="Object.keys(primarySelected.geometry.adjustValues).length > 0"
              class="inspectorSection"
            >
              <div class="sectionHeading">几何调整参数（{{ presetDisplayName(primarySelected.geometry.preset) }}）</div>
              <label
                v-for="(val, adjKey) in primarySelected.geometry.adjustValues"
                :key="adjKey"
                class="fieldLabel"
              >
                <span>{{ adjKey }}（{{ val }}）</span>
                <input
                  type="range"
                  min="0"
                  max="100000"
                  step="500"
                  :disabled="isReadOnly"
                  :value="val"
                  @change="updateShapeAdjust(String(adjKey), Number(($event.target as HTMLInputElement).value))"
                />
              </label>
            </div>

            <div class="inspectorSection">
              <div class="sectionHeading">文本排版</div>
              <div class="inlineRow">
                <label class="fieldLabel flex1">
                  <span>字号 (pt)</span>
                  <input
                    type="number"
                    min="8"
                    max="144"
                    class="fieldInput"
                    :disabled="isReadOnly"
                    :value="currentTextFontSize"
                    @change="updateTextStyle({ fontSizePt: Math.max(8, Number(($event.target as HTMLInputElement).value)) })"
                  />
                </label>
                <input
                  type="color"
                  class="colorInput"
                  :disabled="isReadOnly"
                  :value="currentTextColor"
                  title="文字颜色"
                  @change="updateTextStyle({ color: ($event.target as HTMLInputElement).value })"
                />
              </div>

              <div class="btnGroup">
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextBold }"
                  :disabled="isReadOnly"
                  title="加粗"
                  @click="updateTextStyle({ bold: !currentTextBold })"
                >
                  <icon-bold :size="14" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextItalic }"
                  :disabled="isReadOnly"
                  title="斜体"
                  @click="updateTextStyle({ italic: !currentTextItalic })"
                >
                  <icon-italic :size="14" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextUnderline }"
                  :disabled="isReadOnly"
                  title="下划线"
                  @click="updateTextStyle({ underline: !currentTextUnderline })"
                >
                  <icon-underline :size="14" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextStrike }"
                  :disabled="isReadOnly"
                  title="删除线"
                  @click="updateTextStyle({ strike: !currentTextStrike })"
                >
                  <icon-strikethrough :size="14" />
                </button>
              </div>

              <div class="btnGroup">
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextAlign === 'left' }"
                  :disabled="isReadOnly"
                  title="左对齐"
                  @click="updateTextParagraph({ align: 'left' })"
                >
                  <icon-align-left :size="14" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextAlign === 'center' }"
                  :disabled="isReadOnly"
                  title="居中"
                  @click="updateTextParagraph({ align: 'center' })"
                >
                  <icon-align-center :size="14" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextAlign === 'right' }"
                  :disabled="isReadOnly"
                  title="右对齐"
                  @click="updateTextParagraph({ align: 'right' })"
                >
                  <icon-align-right :size="14" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextBulletKind === 'char' }"
                  :disabled="isReadOnly"
                  title="项目符号"
                  @click="toggleBullet('char')"
                >
                  <icon-list :size="14" />
                </button>
                <button
                  type="button"
                  class="miniToggleBtn"
                  :class="{ active: currentTextBulletKind === 'autoNum' }"
                  :disabled="isReadOnly"
                  title="数字编号"
                  @click="toggleBullet('autoNum')"
                >
                  <icon-list-numbers :size="14" />
                </button>
              </div>
            </div>
          </template>

          <!-- 图片专属：替换图片 + 四边裁剪 -->
          <template v-else-if="primarySelected.kind === 'image'">
            <div class="inspectorSection">
              <div class="sectionHeading">图片与裁剪</div>
              <button
                v-if="!isReadOnly"
                type="button"
                class="secondaryBtn"
                @click="triggerReplaceImage"
              >
                <icon-photo-edit :size="14" />
                <span>替换图片文件</span>
              </button>

              <div class="grid2">
                <label class="fieldLabel">
                  <span>左裁剪 ({{ Math.round((primarySelected.cropRect?.left ?? 0) * 100) }}%)</span>
                  <input
                    type="range"
                    min="0"
                    max="45"
                    :disabled="isReadOnly"
                    :value="Math.round((primarySelected.cropRect?.left ?? 0) * 100)"
                    @change="updateImageCrop('left', Number(($event.target as HTMLInputElement).value) / 100)"
                  />
                </label>
                <label class="fieldLabel">
                  <span>右裁剪 ({{ Math.round((primarySelected.cropRect?.right ?? 0) * 100) }}%)</span>
                  <input
                    type="range"
                    min="0"
                    max="45"
                    :disabled="isReadOnly"
                    :value="Math.round((primarySelected.cropRect?.right ?? 0) * 100)"
                    @change="updateImageCrop('right', Number(($event.target as HTMLInputElement).value) / 100)"
                  />
                </label>
                <label class="fieldLabel">
                  <span>上裁剪 ({{ Math.round((primarySelected.cropRect?.top ?? 0) * 100) }}%)</span>
                  <input
                    type="range"
                    min="0"
                    max="45"
                    :disabled="isReadOnly"
                    :value="Math.round((primarySelected.cropRect?.top ?? 0) * 100)"
                    @change="updateImageCrop('top', Number(($event.target as HTMLInputElement).value) / 100)"
                  />
                </label>
                <label class="fieldLabel">
                  <span>下裁剪 ({{ Math.round((primarySelected.cropRect?.bottom ?? 0) * 100) }}%)</span>
                  <input
                    type="range"
                    min="0"
                    max="45"
                    :disabled="isReadOnly"
                    :value="Math.round((primarySelected.cropRect?.bottom ?? 0) * 100)"
                    @change="updateImageCrop('bottom', Number(($event.target as HTMLInputElement).value) / 100)"
                  />
                </label>
              </div>
              <button
                v-if="!isReadOnly && primarySelected.cropRect"
                type="button"
                class="secondaryBtn"
                @click="resetImageCrop"
              >
                重置裁剪
              </button>
            </div>
          </template>

          <!-- 表格专属：单元格底色 -->
          <template v-else-if="primarySelected.kind === 'table'">
            <div class="inspectorSection">
              <div class="sectionHeading">表格单元格</div>
              <p v-if="!activeTableCell" class="hintText">点击表格内任意单元格选中，双击即可编辑内容。</p>
              <template v-else>
                <div class="kvRow">
                  <span>当前单元格</span>
                  <strong>第 {{ activeTableCell.row + 1 }} 行 · 第 {{ activeTableCell.col + 1 }} 列</strong>
                </div>
                <div v-if="!isReadOnly && paletteSwatches.length" class="swatchRow">
                  <button
                    v-for="sw in paletteSwatches"
                    :key="sw.label"
                    type="button"
                    class="swatchBtn"
                    :style="{ backgroundColor: sw.color }"
                    :title="sw.label"
                    @click="updateActiveTableCellFill(sw.color)"
                  />
                </div>
                <button
                  v-if="!isReadOnly"
                  type="button"
                  class="secondaryBtn"
                  @click="updateActiveTableCellFill(null)"
                >
                  清除单元格底色
                </button>
              </template>
            </div>
          </template>

          <div v-if="!isReadOnly" class="inspectorSection">
            <button type="button" class="dangerSoftBtn" @click="requestDeleteSelected">
              <icon-trash :size="14" />
              <span>删除元素</span>
            </button>
          </div>
        </template>
      </div>
    </template>

    <!-- 主画布与状态条 -->
    <div class="pptEditorStage" @click="closePopovers">
      <!-- 搜索条 -->
      <div v-if="searchOpen" class="searchBarStrip">
        <icon-search :size="14" class="searchStripIcon" />
        <input
          ref="searchInputRef"
          v-model="searchQuery"
          type="search"
          class="searchStripInput"
          placeholder="搜索全部幻灯片文字、表格与备注…"
          aria-label="搜索演示文稿"
          @keydown.enter.prevent="runSearch"
          @keydown.esc.stop="searchOpen = false"
        />
        <span v-if="searchHits.length > 0" class="searchHitSummary">
          {{ activeHitIndex + 1 }} / {{ searchHits.length }}
        </span>
        <button
          v-if="searchHits.length > 1"
          type="button"
          class="stripBtn"
          title="上一处"
          @click="stepSearchHit(-1)"
        >
          <icon-chevron-up :size="14" />
        </button>
        <button
          v-if="searchHits.length > 1"
          type="button"
          class="stripBtn"
          title="下一处"
          @click="stepSearchHit(1)"
        >
          <icon-chevron-down :size="14" />
        </button>
        <button type="button" class="stripBtn" @click="runSearch">查找</button>
        <button type="button" class="stripBtn iconOnly" title="关闭搜索" @click="searchOpen = false">
          <icon-x :size="14" />
        </button>
      </div>

      <!-- 各类提示横幅 -->
      <div v-if="conflictBanner" class="editorBanner danger" role="alert">
        <icon-alert-triangle :size="15" aria-hidden="true" />
        <span>{{ conflictBanner }}</span>
        <button type="button" class="bannerBtn" @click="openAndLoad">重新加载磁盘版本</button>
        <button type="button" class="bannerBtn" @click="exportAs('pptx')">导出本地副本</button>
      </div>
      <div v-else-if="workerLostBanner" class="editorBanner warning" role="status">
        <icon-alert-triangle :size="15" aria-hidden="true" />
        <span>{{ workerLostBanner }}</span>
      </div>
      <div v-else-if="isLegacyReadOnly" class="editorBanner warning" role="note">
        <icon-info-circle :size="15" aria-hidden="true" />
        <span>{{ formatBadge }} 为只读兼容格式，可预览大纲与放映，或点击顶栏「升级 .pptx」生成可编辑副本。</span>
      </div>
      <div v-else-if="isTemplate" class="editorBanner info" role="note">
        <icon-info-circle :size="15" aria-hidden="true" />
        <span>当前为模板文件（.potx），默认不自动覆写原模板，可点击顶栏「按模板新建」导出新的 .pptx。</span>
      </div>

      <div v-if="loadError" class="editorState" role="alert">
        <p>{{ loadError }}</p>
        <button type="button" class="secondaryBtn" @click="openAndLoad">重试</button>
      </div>
      <div v-else-if="loading && !currentSlide" class="editorState">正在加载演示文稿…</div>

      <div v-else-if="presentation && currentSlide" ref="canvasScrollRef" class="canvasScrollArea">
        <slideCanvas
          ref="slideCanvasRef"
          :slide="currentSlide"
          :slideWidthEmu="presentation.slideWidthEmu"
          :slideHeightEmu="presentation.slideHeightEmu"
          :zoom="zoom"
          :assetUrls="assetUrls"
          :selectedKeys="selectedKeys"
          :activeTableCell="activeTableCell"
          :readOnly="isReadOnly"
          @update:selectedKeys="keys => (selectedKeys = keys)"
          @update:activeTableCell="cell => (activeTableCell = cell)"
          @transformElements="handleTransformElements"
          @updateText="handleUpdateText"
          @updateTableCell="handleUpdateTableCellText"
          @requestDeleteSelected="requestDeleteSelected"
          @pendingDraftChange="v => (hasPendingCanvasDraft = v)"
        />
      </div>

      <!-- 底部演讲者备注栏（IME 组合态保护） -->
      <section v-if="currentSlide" class="notesBar" :class="{ collapsed: !notesExpanded }">
        <button
          type="button"
          class="notesBarToggle"
          :aria-expanded="notesExpanded"
          @click="notesExpanded = !notesExpanded"
        >
          <icon-notes :size="14" aria-hidden="true" />
          <span>演讲者备注</span>
          <span v-if="!notesExpanded && notesDraft" class="notesInlinePreview">{{ notesDraft }}</span>
          <icon-chevron-down v-if="notesExpanded" :size="14" class="notesToggleChevron" />
          <icon-chevron-up v-else :size="14" class="notesToggleChevron" />
        </button>
        <textarea
          v-if="notesExpanded"
          ref="notesTextareaRef"
          v-model="notesDraft"
          class="notesTextarea"
          :readonly="isReadOnly"
          placeholder="在此记录本页演讲者备注（放映时可按 N 键查看）…"
          aria-label="演讲者备注"
          @input="scheduleNotesCommit(false)"
          @compositionend="scheduleNotesCommit(true)"
          @blur="flushNotesCommit"
        />
      </section>

      <!-- 隐藏的图片文件选择器 -->
      <input
        ref="insertImageInputRef"
        type="file"
        accept="image/png,image/jpeg,image/gif,image/webp"
        class="hiddenInput"
        @change="onInsertImagePicked"
      />
      <input
        ref="replaceImageInputRef"
        type="file"
        accept="image/png,image/jpeg,image/gif,image/webp"
        class="hiddenInput"
        @change="onReplaceImagePicked"
      />

      <!-- 删除受保护原生对象（SmartArt / 图表 / OLE）或含保留内容的幻灯片显式确认弹窗 -->
      <teleport to="body">
        <div
          v-if="pendingProtectedDelete.length > 0 || pendingProtectedSlideDelete !== null"
          class="confirmBackdrop"
          role="dialog"
          aria-modal="true"
          aria-label="确认删除受保护内容"
          @mousedown.self="cancelProtectedDelete"
        >
          <div class="confirmCard">
            <div class="confirmHeader">
              <icon-alert-triangle :size="18" class="warnIcon" />
              <h3>{{ pendingProtectedSlideDelete !== null ? "确认删除含原生对象的幻灯片？" : "确认删除受保护的原生对象？" }}</h3>
            </div>
            <p class="confirmBody">
              <template v-if="pendingProtectedSlideDelete !== null">
                该幻灯片包含 SmartArt、原生复杂对象（图表 / OLE / 3D）或原生动画/切换。整页删除后这些原生内容将无法恢复，确定继续删除吗？
              </template>
              <template v-else>
                所选元素包含 {{ pendingProtectedDelete.length }} 个 SmartArt 或原生复杂对象（图表 / OLE / 3D）。
                删除后其原始 XML 与关联资源将无法恢复，确定继续删除吗？
              </template>
            </p>
            <div class="confirmFooter">
              <button type="button" class="secondaryBtn" @click="cancelProtectedDelete">取消</button>
              <button type="button" class="dangerSoftBtn" @click="confirmDeleteProtected">
                <icon-trash :size="14" />
                <span>确认删除</span>
              </button>
            </div>
          </div>
        </div>
      </teleport>

      <!-- 全屏放映覆盖层（复用只读查看器的高精度 Rust 页图放映组件） -->
      <pptSlideshow
        v-if="sessionId && presentation"
        :open="slideshowOpen"
        :sessionId="sessionId"
        :totalSlides="totalSlides"
        :initialPage="currentPage"
        :slideWidthEmu="presentation.slideWidthEmu"
        :slideHeightEmu="presentation.slideHeightEmu"
        :revisionTag="`${revision}-${sessionVersion}`"
        @close="slideshowOpen = false"
        @pageChange="p => goToSlide(p)"
      />
    </div>
  </docShell>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import {
  IconAlertTriangle,
  IconAlignCenter,
  IconAlignLeft,
  IconAlignRight,
  IconBold,
  IconChevronDown,
  IconChevronLeft,
  IconChevronRight,
  IconChevronUp,
  IconCopy,
  IconFileExport,
  IconFileTypePdf,
  IconFlipHorizontal,
  IconFlipVertical,
  IconInfoCircle,
  IconItalic,
  IconList,
  IconListNumbers,
  IconNotes,
  IconPhotoEdit,
  IconPhotoPlus,
  IconPlayerPlay,
  IconPlus,
  IconSearch,
  IconShape,
  IconShieldCheck,
  IconSparkles,
  IconStrikethrough,
  IconTablePlus,
  IconTextSize,
  IconTrash,
  IconUnderline,
  IconX,
} from "@tabler/icons-vue";
import { docShell } from "../core/index";
import { createImeGuard } from "../core/imeGuard";
import { hasDocHost, useDocHost } from "../host";
import {
  DocApiError,
  type DocEvent,
  type DocOp,
  type DocProps,
  type DocSource,
  type PptCropRect,
  type PptElementKey,
  type PptFillStyle,
  type PptPresentationIr,
  type PptPresetsCatalog,
  type PptSearchHit,
  type PptSlideElement,
  type PptSlideIr,
  type PptStrokeStyle,
  type PptTextAlign,
  type PptTextBodyIr,
  type PptTransformEmu,
} from "../types";
import { pptSlideshow } from "../viewer/ppt/index";
import {
  buildUpdatedTextBody,
  categorizePresets,
  elementKeyId,
  emuPerPt,
  emuToPt,
  presetDisplayName,
  ptToEmu,
  themeSwatches,
} from "./presetCatalog";
import slideCanvas from "./slideCanvas.vue";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
    defaultSidebarOpen?: boolean;
  }>(),
  {
    title: "",
    defaultSidebarOpen: true,
  },
);

const host = useDocHost();
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchShortcut = isLinux ? "Ctrl+F" : "Ctrl/Cmd+F";
const narrowScreen = computed(() => (hasDocHost() ? host.viewport.narrowScreen.value : false));

const tableSizePresets = [
  { rows: 2, cols: 2 },
  { rows: 3, cols: 3 },
  { rows: 4, cols: 3 },
  { rows: 4, cols: 4 },
  { rows: 5, cols: 4 },
];

// 会话状态
const sessionId = ref("");
const sessionVersion = ref(0);
const revision = ref("");
const dirty = ref(false);
const saving = ref(false);
const canUndo = ref(false);
const canRedo = ref(false);
const canEditInPlace = ref(false);
const canExport = ref<string[]>([]);
const docProps = ref<DocProps>({});

// 演示文稿状态
const presentation = ref<PptPresentationIr | null>(null);
const currentPage = ref(1);
const currentSlide = ref<PptSlideIr | null>(null);
const presetNames = ref<string[]>([]);
const zoom = ref(1);
const loading = ref(false);
const loadError = ref("");
const exporting = ref(false);
const conflictBanner = ref("");
const workerLostBanner = ref("");

// 选择与界面弹层状态
const canvasScrollRef = ref<HTMLElement | null>(null);
const slideCanvasRef = ref<InstanceType<typeof slideCanvas> | null>(null);
const hasPendingCanvasDraft = ref(false);
const selectedKeys = ref<PptElementKey[]>([]);
const activeTableCell = ref<{ key: PptElementKey; row: number; col: number } | null>(null);
const pendingProtectedDelete = ref<PptElementKey[]>([]);
const pendingProtectedSlideDelete = ref<number | null>(null);
const shapePickerOpen = ref(false);
const shapeSearch = ref("");
const tablePickerOpen = ref(false);
const layoutPickerOpen = ref(false);
const slideshowOpen = ref(false);

const hasAnyPopoverOpen = computed(() => shapePickerOpen.value || tablePickerOpen.value || layoutPickerOpen.value);
const hasPendingNotesDraft = computed(
  () =>
    !isReadOnly.value &&
    Boolean(currentSlide.value) &&
    notesSlideId === currentSlide.value?.slideId &&
    notesDraft.value !== (currentSlide.value?.notesText ?? ""),
);
const effectiveDirty = computed(() => dirty.value || hasPendingCanvasDraft.value || hasPendingNotesDraft.value);

// 搜索状态
const searchOpen = ref(false);
const searchInputRef = ref<HTMLInputElement | null>(null);
const searchQuery = ref("");
const searchHits = ref<PptSearchHit[]>([]);
const activeHitIndex = ref(0);

// 拖拽排序状态
const draggingSlideId = ref<number | null>(null);
const draggingFromIdx = ref<number | null>(null);
const dragOverIndex = ref<number | null>(null);

// 备注栏与属性栏表单
const notesExpanded = ref(false);
const notesDraft = ref("");
const notesTextareaRef = ref<HTMLTextAreaElement | null>(null);
const notesIme = createImeGuard();
let detachNotesIme: (() => void) | undefined;
let notesCommitTimer: ReturnType<typeof setTimeout> | undefined;
let notesSlideId: number | null = null;

const docTitleDraft = ref("");
const docCreatorDraft = ref("");
const docSubjectDraft = ref("");

const insertImageInputRef = ref<HTMLInputElement | null>(null);
const replaceImageInputRef = ref<HTMLInputElement | null>(null);

const thumbUrls = reactive<Record<number, string>>({});
const assetUrls = reactive<Record<string, string>>({});

let openAbort: AbortController | null = null;
let slideAbort: AbortController | null = null;
let thumbAbort: AbortController | null = null;
let autoSaveTimer: ReturnType<typeof setTimeout> | undefined;
let unsubscribeEvents: (() => void) | undefined;
let openSeq = 0;
let unmounted = false;
let patchQueue: Promise<unknown> = Promise.resolve();
let flushingNotes = false;
const maxImageBytes = 16 * 1024 * 1024;
const allowedAssetMimes = new Set(["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp"]);

const slides = computed(() => presentation.value?.slides ?? []);
const layouts = computed(() => presentation.value?.layouts ?? []);
const totalSlides = computed(() => slides.value.length);
const isLegacyReadOnly = computed(() => Boolean(presentation.value?.isLegacyReadOnly));
const isTemplate = computed(() => Boolean(presentation.value?.isTemplate));
const isReadOnly = computed(() => !canEditInPlace.value || isLegacyReadOnly.value);
const canExportPdf = computed(() => canExport.value.includes("pdf"));
const formatBadge = computed(() => (presentation.value?.format || "pptx").toUpperCase());

const displayTitle = computed(() => {
  if (props.title) return props.title;
  if (props.source.kind === "workspaceFile") {
    return props.source.path.split(/[\\/]/).filter(Boolean).at(-1) || "演示文稿";
  }
  return "演示文稿";
});

const thumbAspectStyle = computed(() => {
  const w = Math.max(1, presentation.value?.slideWidthEmu ?? 12_192_000);
  const h = Math.max(1, presentation.value?.slideHeightEmu ?? 6_858_000);
  return { aspectRatio: `${w} / ${h}` };
});

const slideDimLabel = computed(() => {
  if (!presentation.value) return "—";
  const wPt = Math.round(presentation.value.slideWidthEmu / emuPerPt);
  const hPt = Math.round(presentation.value.slideHeightEmu / emuPerPt);
  return `${wPt} × ${hPt} pt`;
});

const paletteSwatches = computed(() => themeSwatches(presentation.value?.themePalette));
const hitSlideIndices = computed(() => new Set(searchHits.value.map(h => h.slideIndex)));

const filteredPresetCategories = computed(() => {
  const cats = categorizePresets(presetNames.value);
  const q = shapeSearch.value.trim().toLowerCase();
  if (!q) return cats;
  return cats
    .map(cat => ({
      ...cat,
      presets: cat.presets.filter(
        p => p.toLowerCase().includes(q) || presetDisplayName(p).toLowerCase().includes(q),
      ),
    }))
    .filter(cat => cat.presets.length > 0);
});

const selectedElements = computed<PptSlideElement[]>(() => {
  if (!currentSlide.value || selectedKeys.value.length === 0) return [];
  const ids = new Set(selectedKeys.value.map(elementKeyId));
  return currentSlide.value.elements.filter(el => ids.has(elementKeyId(el.key)));
});

const primarySelected = computed<PptSlideElement | null>(() =>
  selectedElements.value.length === 1 ? (selectedElements.value[0] ?? null) : null,
);

const firstSelectedRun = computed(() => {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape") return null;
  return el.textBody?.paragraphs[0]?.runs[0] ?? null;
});

const firstSelectedPara = computed(() => {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape") return null;
  return el.textBody?.paragraphs[0] ?? null;
});

const currentTextFontSize = computed(() => Math.round(firstSelectedRun.value?.fontSizePt ?? 18));
const currentTextColor = computed(() => firstSelectedRun.value?.color || "#14171D");
const currentTextBold = computed(() => Boolean(firstSelectedRun.value?.bold));
const currentTextItalic = computed(() => Boolean(firstSelectedRun.value?.italic));
const currentTextUnderline = computed(() => Boolean(firstSelectedRun.value?.underline));
const currentTextStrike = computed(() => Boolean(firstSelectedRun.value?.strike));
const currentTextAlign = computed<PptTextAlign>(() => firstSelectedPara.value?.align ?? "left");
const currentTextBulletKind = computed(() => firstSelectedPara.value?.bullet?.kind ?? "none");

function elementKindLabel(el: PptSlideElement): string {
  if (el.kind === "shape") return el.isTextBox ? "文本框" : `形状 · ${presetDisplayName(el.geometry.preset)}`;
  if (el.kind === "image") return "图片";
  if (el.kind === "table") return `表格 (${el.rows.length}×${el.colWidthsEmu.length})`;
  if (el.kind === "group") return "组合图形";
  if (el.kind === "smartArt") return "SmartArt";
  return el.kindLabel || "原生对象";
}

function closePopovers() {
  shapePickerOpen.value = false;
  tablePickerOpen.value = false;
  layoutPickerOpen.value = false;
}

function toggleShapePicker() {
  const next = !shapePickerOpen.value;
  closePopovers();
  shapePickerOpen.value = next;
}

function toggleTablePicker() {
  const next = !tablePickerOpen.value;
  closePopovers();
  tablePickerOpen.value = next;
}

function toggleLayoutPicker() {
  const next = !layoutPickerOpen.value;
  closePopovers();
  layoutPickerOpen.value = next;
}

function revokeAllThumbs() {
  for (const k of Object.keys(thumbUrls)) {
    const id = Number(k);
    if (thumbUrls[id]) URL.revokeObjectURL(thumbUrls[id]);
    delete thumbUrls[id];
  }
}

function revokeAllAssets() {
  for (const k of Object.keys(assetUrls)) {
    if (assetUrls[k]) URL.revokeObjectURL(assetUrls[k]);
    delete assetUrls[k];
  }
}

function collectSlideAssetIds(slide: PptSlideIr): string[] {
  const ids = new Set<string>();
  if (slide.background.kind === "image") ids.add(slide.background.assetId);
  const walk = (els: PptSlideElement[]) => {
    for (const el of els) {
      if (el.kind === "image") ids.add(el.assetId);
      else if (el.kind === "shape" && el.fill?.kind === "picture") ids.add(el.fill.assetId);
      else if (el.kind === "preservedObject" && el.fallbackAssetId) ids.add(el.fallbackAssetId);
      else if (el.kind === "group") walk(el.children);
      else if (el.kind === "smartArt" && el.drawing) walk(el.drawing);
    }
  };
  walk(slide.elements);
  return [...ids];
}

async function hydrateSlideAssets(sid: string, slide: PptSlideIr, signal?: AbortSignal) {
  const needed = collectSlideAssetIds(slide).filter(id => !Object.hasOwn(assetUrls, id));
  await Promise.all(
    needed.map(async id => {
      try {
        const blob = await host.transport.fetchAsset(sid, id, signal);
        if (unmounted || signal?.aborted || sessionId.value !== sid) return;
        const mime = (blob.type || "").split(";")[0]?.trim().toLowerCase() || "";
        if (mime && !allowedAssetMimes.has(mime)) return;
        const prev = Object.hasOwn(assetUrls, id) ? assetUrls[id] : undefined;
        assetUrls[id] = URL.createObjectURL(blob);
        if (prev) URL.revokeObjectURL(prev);
      } catch {
        // 忽略受阻或缺失资源
      }
    }),
  );
}

async function renderSingleThumbnail(sid: string, slideId: number, page1Based: number, signal?: AbortSignal) {
  try {
    const { bitmap } = await host.transport.fetchTile(
      {
        sessionId: sid,
        page: page1Based,
        zoom: 0.35,
        dpr: 1,
        tileX: 0,
        tileY: 0,
        preview: true,
        format: "jpeg",
      },
      signal,
    );
    if (signal?.aborted || sessionId.value !== sid) {
      bitmap.close();
      return;
    }
    const off = document.createElement("canvas");
    off.width = bitmap.width;
    off.height = bitmap.height;
    const ctx = off.getContext("2d");
    ctx?.drawImage(bitmap, 0, 0);
    bitmap.close();
    const blob = await new Promise<Blob | null>(resolve => off.toBlob(resolve, "image/jpeg", 0.82));
    if (blob && !signal?.aborted && sessionId.value === sid) {
      const prev = thumbUrls[slideId];
      thumbUrls[slideId] = URL.createObjectURL(blob);
      if (prev) URL.revokeObjectURL(prev);
    }
  } catch {
    // 忽略单页缩略图失败
  }
}

async function loadAllThumbnails(sid: string, meta: PptPresentationIr, force = false) {
  thumbAbort?.abort();
  const controller = new AbortController();
  thumbAbort = controller;
  const activeIds = new Set(meta.slides.map(s => s.slideId));
  for (const key of Object.keys(thumbUrls)) {
    const id = Number(key);
    if (!activeIds.has(id)) {
      if (thumbUrls[id]) URL.revokeObjectURL(thumbUrls[id]);
      delete thumbUrls[id];
    }
  }
  const maxInitial = Math.min(meta.slides.length, 48);
  for (let i = 0; i < maxInitial; i += 1) {
    if (unmounted || controller.signal.aborted || sessionId.value !== sid) return;
    const s = meta.slides[i];
    if (!s || (!force && thumbUrls[s.slideId])) continue;
    await renderSingleThumbnail(sid, s.slideId, i + 1, controller.signal);
  }
}

async function closeCurrentSession() {
  if (autoSaveTimer) {
    clearTimeout(autoSaveTimer);
    autoSaveTimer = undefined;
  }
  const sid = sessionId.value;
  sessionId.value = "";
  if (sid) {
    await host.transport.close(sid).catch(() => {});
  }
}

function syncDocPropsDrafts(propsObj: DocProps) {
  docProps.value = propsObj;
  docTitleDraft.value = propsObj.title ?? "";
  docCreatorDraft.value = propsObj.creator ?? "";
  docSubjectDraft.value = propsObj.subject ?? "";
}

async function openAndLoad() {
  const seq = ++openSeq;
  openAbort?.abort();
  slideAbort?.abort();
  thumbAbort?.abort();
  const controller = new AbortController();
  openAbort = controller;
  slideCanvasRef.value?.cancelPendingEdits();
  revokeAllThumbs();
  revokeAllAssets();
  await closeCurrentSession();
  if (unmounted || seq !== openSeq || controller.signal.aborted) return;

  loading.value = true;
  loadError.value = "";
  conflictBanner.value = "";
  workerLostBanner.value = "";
  presentation.value = null;
  currentSlide.value = null;
  selectedKeys.value = [];
  activeTableCell.value = null;

  try {
    const opened = await host.transport.open(props.source, controller.signal);
    if (unmounted || seq !== openSeq || controller.signal.aborted) {
      await host.transport.close(opened.sessionId).catch(() => {});
      return;
    }

    sessionId.value = opened.sessionId;
    sessionVersion.value = opened.sessionVersion;
    revision.value = opened.revision;
    dirty.value = opened.dirty;
    canUndo.value = opened.canUndo;
    canRedo.value = opened.canRedo;
    canEditInPlace.value = opened.capabilities.canEditInPlace;
    canExport.value = opened.capabilities.canExport ?? [];
    syncDocPropsDrafts(opened.docProps ?? {});

    const [meta, presets] = await Promise.all([
      host.transport.readRange<PptPresentationIr>(
        { sessionId: opened.sessionId, range: { section: "meta" } },
        controller.signal,
      ) as Promise<PptPresentationIr>,
      host.transport
        .readRange<PptPresetsCatalog>(
          { sessionId: opened.sessionId, range: { section: "presets" } },
          controller.signal,
        )
        .catch(() => ({ count: 0, names: [] })) as Promise<PptPresetsCatalog>,
    ]);
    if (unmounted || seq !== openSeq || controller.signal.aborted) return;

    presentation.value = meta;
    presetNames.value = Array.isArray(presets?.names) ? presets.names : [];

    if (meta.slides.length > 0) {
      await loadSlideByPage(1, false);
      await nextTick();
      if (!unmounted && seq === openSeq && sessionId.value === opened.sessionId) {
        fitSlideToViewport();
        void loadAllThumbnails(opened.sessionId, meta, true);
      }
    }
  } catch (err) {
    if (unmounted || seq !== openSeq || controller.signal.aborted) return;
    loadError.value = err instanceof Error ? err.message : "打开演示文稿失败";
  } finally {
    if (!unmounted && seq === openSeq && !controller.signal.aborted) loading.value = false;
  }
}

async function loadSlideByPage(page: number, preserveSelection = false) {
  if (!sessionId.value || !presentation.value || totalSlides.value === 0) return;
  const clamped = Math.min(Math.max(1, page), totalSlides.value);
  currentPage.value = clamped;
  slideAbort?.abort();
  const controller = new AbortController();
  slideAbort = controller;

  try {
    const slideIr = (await host.transport.readRange<PptSlideIr>(
      { sessionId: sessionId.value, range: { section: "slide", page: clamped } },
      controller.signal,
    )) as PptSlideIr;
    if (controller.signal.aborted) return;
    currentSlide.value = slideIr;
    notesSlideId = slideIr.slideId;
    notesDraft.value = slideIr.notesText ?? "";
    if (!preserveSelection) {
      selectedKeys.value = [];
      activeTableCell.value = null;
    } else {
      const existingIds = new Set(slideIr.elements.map(e => elementKeyId(e.key)));
      selectedKeys.value = selectedKeys.value.filter(k => existingIds.has(elementKeyId(k)));
    }
    void hydrateSlideAssets(sessionId.value, slideIr, controller.signal);
  } catch (err) {
    if (!controller.signal.aborted) {
      host.notify(err instanceof Error ? err.message : "加载幻灯片失败", "warning");
    }
  }
}

async function flushAllPendingEdits() {
  slideCanvasRef.value?.flushPendingEdits();
  await flushNotesCommit();
  await patchQueue;
}

async function goToSlide(page: number) {
  await flushAllPendingEdits();
  await loadSlideByPage(page, false);
}

async function refreshMetaAndCurrentSlide(preserveSelection = true, targetPage?: number) {
  const sid = sessionId.value;
  if (!sid) return;
  const meta = (await host.transport.readRange<PptPresentationIr>(
    { sessionId: sid, range: { section: "meta" } },
    openAbort?.signal,
  )) as PptPresentationIr;
  if (unmounted || sessionId.value !== sid) return;
  presentation.value = meta;
  const page = Math.min(Math.max(1, targetPage ?? currentPage.value), Math.max(1, meta.slides.length));
  await loadSlideByPage(page, preserveSelection);
  if (unmounted || sessionId.value !== sid) return;
  const sum = meta.slides[page - 1];
  if (sum) {
    void renderSingleThumbnail(sid, sum.slideId, page);
  }
}

function scheduleAutoSave() {
  if (isReadOnly.value || isTemplate.value || !sessionId.value) return;
  if (autoSaveTimer) clearTimeout(autoSaveTimer);
  autoSaveTimer = setTimeout(() => {
    autoSaveTimer = undefined;
    if (dirty.value && !saving.value && !conflictBanner.value) {
      void saveInPlace();
    }
  }, 2000);
}

async function applyOpsNow(
  ops: DocOp[],
  opts?: { targetPage?: number; preserveSelection?: boolean; refreshAllThumbs?: boolean },
): Promise<boolean> {
  const sid = sessionId.value;
  if (!sid || isReadOnly.value || unmounted) return false;
  try {
    const res = await host.transport.patch({
      sessionId: sid,
      sessionVersion: sessionVersion.value,
      ops,
    });
    if (unmounted || sessionId.value !== sid) return false;
    sessionVersion.value = res.sessionVersion;
    dirty.value = res.dirty;
    canUndo.value = res.canUndo;
    canRedo.value = res.canRedo;
    syncDocPropsDrafts(res.docProps ?? docProps.value);

    await refreshMetaAndCurrentSlide(opts?.preserveSelection ?? true, opts?.targetPage);
    if (opts?.refreshAllThumbs && presentation.value && sessionId.value === sid) {
      void loadAllThumbnails(sid, presentation.value, true);
    }
    scheduleAutoSave();
    return true;
  } catch (err) {
    if (err instanceof DocApiError && err.code === "SESSION_VERSION") {
      // 仅同步活会话版本号并刷新视图，严禁关闭重开会话丢弃未保存内存改动
      const latestVer = err.data?.currentSessionVersion;
      if (typeof latestVer === "number" && Number.isFinite(latestVer)) {
        sessionVersion.value = latestVer;
      }
      slideCanvasRef.value?.cancelPendingEdits();
      host.notify("文档会话版本已更新，已同步最新状态", "warning");
      await refreshMetaAndCurrentSlide(false);
      return false;
    }
    if (err instanceof DocApiError && err.code === "LOSSY_ROUNDTRIP_BLOCKED") {
      host.notify(err.message, "warning");
      return false;
    }
    host.notify(err instanceof Error ? err.message : "编辑操作失败", "danger");
    return false;
  }
}

function applyOps(
  ops: DocOp[],
  opts?: { targetPage?: number; preserveSelection?: boolean; refreshAllThumbs?: boolean },
): Promise<boolean> {
  const task = patchQueue.then(() => applyOpsNow(ops, opts));
  patchQueue = task.catch(() => false);
  return task;
}

async function runUndoRedo(op: "undo" | "redo") {
  if (!sessionId.value || isReadOnly.value) return;
  slideCanvasRef.value?.cancelPendingEdits();
  await flushNotesCommit();
  await applyOps([{ op }], { preserveSelection: false, refreshAllThumbs: true });
}

async function saveInPlace() {
  if (!sessionId.value || isReadOnly.value || saving.value) return;
  if (isTemplate.value) {
    host.notify("模板文件（.potx）默认不原位覆写，请点击顶栏「按模板新建」导出 .pptx 副本", "info");
    return;
  }
  await flushAllPendingEdits();
  if (!dirty.value) return;
  if (autoSaveTimer) {
    clearTimeout(autoSaveTimer);
    autoSaveTimer = undefined;
  }
  saving.value = true;
  try {
    const res = await host.transport.save({
      sessionId: sessionId.value,
      mode: "inPlace",
    });
    revision.value = res.revision;
    dirty.value = false;
    conflictBanner.value = "";
    host.notify("演示文稿已保存", "info");
  } catch (err) {
    if (err instanceof DocApiError && (err.status === 409 || err.code === "ESTALE")) {
      conflictBanner.value = "磁盘上的原文件已被外部程序修改，请重新加载或导出副本以免覆盖外部改动。";
    } else {
      host.notify(err instanceof Error ? err.message : "保存失败", "danger");
    }
  } finally {
    saving.value = false;
  }
}

// ---- 插入与画布回调 ----

async function insertTextBox() {
  if (!currentSlide.value) return;
  closePopovers();
  const wEmu = presentation.value?.slideWidthEmu ?? 12_192_000;
  const hEmu = presentation.value?.slideHeightEmu ?? 6_858_000;
  await applyOps([
    {
      op: "ppt.addElement",
      slideId: currentSlide.value.slideId,
      element: {
        kind: "textBox",
        transform: {
          x: Math.round(wEmu * 0.14),
          y: Math.round(hEmu * 0.25),
          cx: Math.round(wEmu * 0.45),
          cy: Math.round(hEmu * 0.16),
          rotDeg: 0,
          flipH: false,
          flipV: false,
        },
        textBody: buildUpdatedTextBody(null, "双击编辑文本内容"),
      },
    },
  ]);
}

async function insertShape(preset: string) {
  if (!currentSlide.value) return;
  closePopovers();
  const wEmu = presentation.value?.slideWidthEmu ?? 12_192_000;
  const hEmu = presentation.value?.slideHeightEmu ?? 6_858_000;
  const accent = presentation.value?.themePalette.accent1 || "#2563EB";
  await applyOps([
    {
      op: "ppt.addElement",
      slideId: currentSlide.value.slideId,
      element: {
        kind: "shape",
        preset,
        transform: {
          x: Math.round(wEmu * 0.32),
          y: Math.round(hEmu * 0.3),
          cx: Math.round(wEmu * 0.28),
          cy: Math.round(hEmu * 0.24),
          rotDeg: 0,
          flipH: false,
          flipV: false,
        },
        fill: { kind: "solid", color: accent, alpha: 1 },
        stroke: { color: "#1E3A8A", alpha: 1, widthEmu: 19_050, dash: "solid" },
      },
    },
  ]);
}

function triggerInsertImage() {
  closePopovers();
  insertImageInputRef.value?.click();
}

function triggerReplaceImage() {
  replaceImageInputRef.value?.click();
}

function readFileAsBase64(file: File): Promise<string> {
  if (file.size <= 0 || file.size > maxImageBytes) {
    return Promise.reject(new Error("图片不能为空且不能超过 16 MB"));
  }
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = result.indexOf(",");
      if (commaIdx < 0) {
        reject(new Error("图片编码失败"));
        return;
      }
      resolve(result.slice(commaIdx + 1));
    };
    reader.onerror = () => reject(new Error("读取图片文件失败"));
    reader.readAsDataURL(file);
  });
}

async function onInsertImagePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || !currentSlide.value) return;
  try {
    const b64 = await readFileAsBase64(file);
    const wEmu = presentation.value?.slideWidthEmu ?? 12_192_000;
    const hEmu = presentation.value?.slideHeightEmu ?? 6_858_000;
    await applyOps([
      {
        op: "ppt.addElement",
        slideId: currentSlide.value.slideId,
        element: {
          kind: "image",
          transform: {
            x: Math.round(wEmu * 0.22),
            y: Math.round(hEmu * 0.22),
            cx: Math.round(wEmu * 0.42),
            cy: Math.round(hEmu * 0.42),
            rotDeg: 0,
            flipH: false,
            flipV: false,
          },
          assetBytesBase64: b64,
          mimeType: file.type || "image/png",
          alt: file.name,
        },
      },
    ]);
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "插入图片失败", "danger");
  }
}

async function onReplaceImagePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  const el = primarySelected.value;
  if (!file || !currentSlide.value || !el || el.kind !== "image") return;
  try {
    const b64 = await readFileAsBase64(file);
    await applyOps([
      {
        op: "ppt.replaceImage",
        slideId: currentSlide.value.slideId,
        key: el.key,
        assetBytesBase64: b64,
      },
    ]);
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "替换图片失败", "danger");
  }
}

async function insertTable(rows: number, cols: number) {
  if (!currentSlide.value) return;
  closePopovers();
  const wEmu = presentation.value?.slideWidthEmu ?? 12_192_000;
  const hEmu = presentation.value?.slideHeightEmu ?? 6_858_000;
  const headers = Array.from({ length: cols }, (_, i) => `列 ${i + 1}`);
  const data = Array.from({ length: Math.max(1, rows - 1) }, (_, r) =>
    Array.from({ length: cols }, (_, c) => `数据 ${r + 1}-${c + 1}`),
  );
  await applyOps([
    {
      op: "ppt.addElement",
      slideId: currentSlide.value.slideId,
      element: {
        kind: "table",
        transform: {
          x: Math.round(wEmu * 0.1),
          y: Math.round(hEmu * 0.24),
          cx: Math.round(wEmu * 0.8),
          cy: Math.round(hEmu * 0.48),
          rotDeg: 0,
          flipH: false,
          flipV: false,
        },
        rows,
        cols,
        headers,
        data,
      },
    },
  ]);
}

async function handleTransformElements(items: Array<{ key: PptElementKey; transform: PptTransformEmu }>) {
  if (!currentSlide.value || items.length === 0) return;
  const sid = currentSlide.value.slideId;
  await applyOps(
    items.map(it => ({
      op: "ppt.transform",
      slideId: sid,
      key: it.key,
      transform: it.transform,
    })),
  );
}

async function handleUpdateText(payload: { key: PptElementKey; textBody: PptTextBodyIr }) {
  if (!currentSlide.value) return;
  await applyOps([
    {
      op: "ppt.updateText",
      slideId: currentSlide.value.slideId,
      key: payload.key,
      textBody: payload.textBody,
    },
  ]);
}

async function handleUpdateTableCellText(payload: {
  key: PptElementKey;
  row: number;
  col: number;
  textBody: PptTextBodyIr;
}) {
  if (!currentSlide.value) return;
  await applyOps([
    {
      op: "ppt.updateTableCell",
      slideId: currentSlide.value.slideId,
      key: payload.key,
      row: payload.row,
      col: payload.col,
      textBody: payload.textBody,
    },
  ]);
}

// ---- 右侧属性栏操作 ----

async function updateSelectedTransformField<K extends keyof PptTransformEmu>(
  field: K,
  value: PptTransformEmu[K],
) {
  const el = primarySelected.value;
  if (!el || !currentSlide.value) return;
  await applyOps([
    {
      op: "ppt.transform",
      slideId: currentSlide.value.slideId,
      key: el.key,
      transform: { ...el.transform, [field]: value },
    },
  ]);
}

async function toggleShapeFill(enabled: boolean) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !currentSlide.value) return;
  const accent = presentation.value?.themePalette.accent1 || "#2563EB";
  const fill: PptFillStyle = enabled ? { kind: "solid", color: accent, alpha: 1 } : { kind: "none" };
  await applyOps([
    { op: "ppt.updateStyle", slideId: currentSlide.value.slideId, key: el.key, fill },
  ]);
}

async function updateShapeFillColor(color: string) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !currentSlide.value) return;
  const alpha = el.fill?.kind === "solid" ? el.fill.alpha : 1;
  await applyOps([
    {
      op: "ppt.updateStyle",
      slideId: currentSlide.value.slideId,
      key: el.key,
      fill: { kind: "solid", color, alpha },
    },
  ]);
}

async function updateShapeFillAlpha(alpha: number) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || el.fill?.kind !== "solid" || !currentSlide.value) return;
  await applyOps([
    {
      op: "ppt.updateStyle",
      slideId: currentSlide.value.slideId,
      key: el.key,
      fill: { kind: "solid", color: el.fill.color, alpha },
    },
  ]);
}

async function toggleShapeStroke(enabled: boolean) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !currentSlide.value) return;
  const stroke: PptStrokeStyle | null = enabled
    ? { color: presentation.value?.themePalette.dk2 || "#334155", alpha: 1, widthEmu: 19_050, dash: "solid" }
    : null;
  await applyOps([
    { op: "ppt.updateStyle", slideId: currentSlide.value.slideId, key: el.key, stroke },
  ]);
}

async function updateShapeStroke(patch: Partial<PptStrokeStyle>) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !el.stroke || !currentSlide.value) return;
  await applyOps([
    {
      op: "ppt.updateStyle",
      slideId: currentSlide.value.slideId,
      key: el.key,
      stroke: { ...el.stroke, ...patch },
    },
  ]);
}

async function updateShapeAdjust(adjKey: string, value: number) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !currentSlide.value) return;
  await applyOps([
    {
      op: "ppt.updateStyle",
      slideId: currentSlide.value.slideId,
      key: el.key,
      adjust: { ...el.geometry.adjustValues, [adjKey]: value },
    },
  ]);
}

async function updateTextStyle(patch: {
  fontSizePt?: number;
  color?: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
}) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !currentSlide.value) return;
  const base = el.textBody ?? buildUpdatedTextBody(null, "");
  const nextBody: PptTextBodyIr = {
    ...base,
    paragraphs: base.paragraphs.map(p => ({
      ...p,
      runs: p.runs.map(r => ({ ...r, ...patch })),
    })),
  };
  await applyOps([
    { op: "ppt.updateText", slideId: currentSlide.value.slideId, key: el.key, textBody: nextBody },
  ]);
}

async function updateTextParagraph(patch: { align?: PptTextAlign }) {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !currentSlide.value) return;
  const base = el.textBody ?? buildUpdatedTextBody(null, "");
  const nextBody: PptTextBodyIr = {
    ...base,
    paragraphs: base.paragraphs.map(p => ({ ...p, ...patch })),
  };
  await applyOps([
    { op: "ppt.updateText", slideId: currentSlide.value.slideId, key: el.key, textBody: nextBody },
  ]);
}

async function toggleBullet(mode: "char" | "autoNum") {
  const el = primarySelected.value;
  if (!el || el.kind !== "shape" || !currentSlide.value) return;
  const base = el.textBody ?? buildUpdatedTextBody(null, "");
  const isSame = currentTextBulletKind.value === mode;
  const nextBullet = isSame
    ? { kind: "none" as const }
    : mode === "char"
      ? { kind: "char" as const, ch: "•", font: null, color: null }
      : { kind: "autoNum" as const, scheme: "arabicPeriod", startAt: 1 };
  const nextBody: PptTextBodyIr = {
    ...base,
    paragraphs: base.paragraphs.map(p => ({ ...p, bullet: nextBullet })),
  };
  await applyOps([
    { op: "ppt.updateText", slideId: currentSlide.value.slideId, key: el.key, textBody: nextBody },
  ]);
}

async function updateImageCrop(side: keyof PptCropRect, value: number) {
  const el = primarySelected.value;
  if (!el || el.kind !== "image" || !currentSlide.value) return;
  const next: PptCropRect = {
    left: el.cropRect?.left ?? 0,
    top: el.cropRect?.top ?? 0,
    right: el.cropRect?.right ?? 0,
    bottom: el.cropRect?.bottom ?? 0,
    [side]: Math.max(0, Math.min(0.45, value)),
  };
  await applyOps([
    { op: "ppt.updateStyle", slideId: currentSlide.value.slideId, key: el.key, cropRect: next },
  ]);
}

async function resetImageCrop() {
  const el = primarySelected.value;
  if (!el || el.kind !== "image" || !currentSlide.value) return;
  await applyOps([
    { op: "ppt.updateStyle", slideId: currentSlide.value.slideId, key: el.key, cropRect: null },
  ]);
}

async function updateActiveTableCellFill(color: string | null) {
  const el = primarySelected.value;
  const cellPos = activeTableCell.value;
  if (!el || el.kind !== "table" || !cellPos || !currentSlide.value) return;
  const fill: PptFillStyle = color ? { kind: "solid", color, alpha: 1 } : { kind: "none" };
  await applyOps([
    {
      op: "ppt.updateTableCell",
      slideId: currentSlide.value.slideId,
      key: el.key,
      row: cellPos.row,
      col: cellPos.col,
      fill,
    },
  ]);
}

function requestDeleteSelected() {
  if (isReadOnly.value || !currentSlide.value || selectedElements.value.length === 0) return;
  const protectedKeys: PptElementKey[] = [];
  const normalKeys: PptElementKey[] = [];
  for (const el of selectedElements.value) {
    if (el.kind === "smartArt" || el.kind === "preservedObject") {
      protectedKeys.push(el.key);
    } else {
      normalKeys.push(el.key);
    }
  }
  if (protectedKeys.length > 0) {
    pendingProtectedDelete.value = [...normalKeys, ...protectedKeys];
    return;
  }
  void executeDeleteElements(normalKeys, false);
}

function cancelProtectedDelete() {
  pendingProtectedDelete.value = [];
  pendingProtectedSlideDelete.value = null;
}

async function confirmDeleteProtected() {
  if (pendingProtectedSlideDelete.value !== null) {
    const sid = pendingProtectedSlideDelete.value;
    pendingProtectedSlideDelete.value = null;
    await executeDeleteSlide(sid, true);
    return;
  }
  const keys = [...pendingProtectedDelete.value];
  pendingProtectedDelete.value = [];
  await executeDeleteElements(keys, true);
}

async function executeDeleteElements(keys: PptElementKey[], confirmPreserved: boolean) {
  if (!currentSlide.value || keys.length === 0) return;
  const sid = currentSlide.value.slideId;
  const ok = await applyOps(
    keys.map(key => ({
      op: "ppt.deleteElement",
      slideId: sid,
      key,
      confirmPreserved,
    })),
    { preserveSelection: false },
  );
  if (ok) {
    selectedKeys.value = [];
    activeTableCell.value = null;
  }
}

async function commitDocProps() {
  if (isReadOnly.value || !sessionId.value) return;
  await applyOps([
    {
      op: "setDocProps",
      title: docTitleDraft.value,
      creator: docCreatorDraft.value,
      subject: docSubjectDraft.value,
    },
  ]);
}

// ---- 幻灯片页面管理与拖拽排序 ----

async function addSlideWithLayout(layout?: string) {
  closePopovers();
  await flushAllPendingEdits();
  const targetIdx = currentPage.value; // 在当前页之后插入
  await applyOps(
    [
      {
        op: "ppt.slideManage",
        action: "add",
        targetIndex: targetIdx,
        layout,
      },
    ],
    { targetPage: targetIdx + 1, preserveSelection: false, refreshAllThumbs: true },
  );
}

async function duplicateSlide(slideId: number) {
  await flushAllPendingEdits();
  const idx = slides.value.findIndex(s => s.slideId === slideId);
  await applyOps(
    [{ op: "ppt.slideManage", action: "duplicate", slideId }],
    { targetPage: idx >= 0 ? idx + 2 : currentPage.value + 1, preserveSelection: false, refreshAllThumbs: true },
  );
}

async function deleteSlide(slideId: number) {
  if (totalSlides.value <= 1) return;
  const summary = slides.value.find(s => s.slideId === slideId);
  if (summary && (summary.hasPreservedAnimations || summary.preservedObjectCount > 0)) {
    pendingProtectedSlideDelete.value = slideId;
    return;
  }
  await executeDeleteSlide(slideId, false);
}

async function executeDeleteSlide(slideId: number, confirmPreserved: boolean) {
  if (totalSlides.value <= 1) return;
  await flushAllPendingEdits();
  const idx = slides.value.findIndex(s => s.slideId === slideId);
  const nextPage = Math.max(1, Math.min(currentPage.value, totalSlides.value - 1));
  await applyOps(
    [{ op: "ppt.slideManage", action: "delete", slideId, confirmPreserved }],
    { targetPage: idx >= 0 && idx + 1 < currentPage.value ? currentPage.value - 1 : nextPage, preserveSelection: false, refreshAllThumbs: true },
  );
}

function onSlideDragStart(event: DragEvent, slideId: number, idx: number) {
  if (isReadOnly.value) return;
  draggingSlideId.value = slideId;
  draggingFromIdx.value = idx;
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", String(slideId));
  }
}

function onSlideDragOver(idx: number) {
  if (draggingSlideId.value !== null) dragOverIndex.value = idx;
}

function onSlideDragLeave(idx: number) {
  if (dragOverIndex.value === idx) dragOverIndex.value = null;
}

async function onSlideDrop(targetIdx: number) {
  const slideId = draggingSlideId.value;
  const fromIdx = draggingFromIdx.value;
  draggingSlideId.value = null;
  draggingFromIdx.value = null;
  dragOverIndex.value = null;
  if (slideId === null || fromIdx === null || fromIdx === targetIdx) return;
  await flushAllPendingEdits();
  await applyOps(
    [{ op: "ppt.slideManage", action: "reorder", slideId, targetIndex: targetIdx }],
    { targetPage: targetIdx + 1, preserveSelection: false },
  );
}

function onSlideDragEnd() {
  draggingSlideId.value = null;
  draggingFromIdx.value = null;
  dragOverIndex.value = null;
}

// ---- 演讲者备注防抖提交（IME 安全） ----

function scheduleNotesCommit(force = false) {
  if (isReadOnly.value || (!force && notesIme.active)) return;
  if (notesCommitTimer) clearTimeout(notesCommitTimer);
  notesCommitTimer = setTimeout(() => {
    notesCommitTimer = undefined;
    void flushNotesCommit();
  }, 450);
}

async function flushNotesCommit() {
  if (notesCommitTimer) {
    clearTimeout(notesCommitTimer);
    notesCommitTimer = undefined;
  }
  if (flushingNotes || isReadOnly.value || !currentSlide.value || notesSlideId !== currentSlide.value.slideId) return;
  const nextNotes = notesDraft.value;
  if (nextNotes === (currentSlide.value.notesText ?? "")) return;
  flushingNotes = true;
  try {
    await applyOps([
      {
        op: "ppt.updateNotes",
        slideId: currentSlide.value.slideId,
        notesText: nextNotes,
      },
    ]);
  } finally {
    flushingNotes = false;
  }
}

watch(
  notesTextareaRef,
  (el, _prev, onCleanup) => {
    detachNotesIme?.();
    detachNotesIme = undefined;
    if (!el) return;
    detachNotesIme = notesIme.attach(el);
    onCleanup(() => {
      detachNotesIme?.();
      detachNotesIme = undefined;
    });
  },
  { flush: "post" },
);

// ---- 搜索、缩放与导出 ----

function fitSlideToViewport() {
  const el = canvasScrollRef.value;
  const pres = presentation.value;
  if (!el || !pres) return;
  const availW = Math.max(0, el.clientWidth - 56);
  const availH = Math.max(0, el.clientHeight - 56);
  if (availW < 120 || availH < 120) return;
  const baseW = 880;
  const baseH = (baseW * Math.max(1, pres.slideHeightEmu)) / Math.max(1, pres.slideWidthEmu);
  const raw = Math.min(availW / baseW, availH / baseH, 1);
  const fitted = Math.max(0.45, Math.min(1, Math.floor(raw * 20) / 20));
  zoom.value = Number(fitted.toFixed(2));
}

function stepZoom(delta: number) {
  zoom.value = Math.min(2.4, Math.max(0.45, Number((zoom.value + delta * 0.15).toFixed(2))));
}

async function openSearchBar() {
  searchOpen.value = true;
  await nextTick();
  searchInputRef.value?.focus();
  searchInputRef.value?.select();
}

function toggleSearchBar() {
  if (searchOpen.value) {
    searchOpen.value = false;
  } else {
    void openSearchBar();
  }
}

async function runSearch() {
  if (!sessionId.value) return;
  const q = searchQuery.value.trim();
  if (!q) {
    searchHits.value = [];
    return;
  }
  try {
    const res = await host.transport.search({
      sessionId: sessionId.value,
      query: q,
      maxHits: 200,
    });
    const list = (res.hits ?? res.matches ?? []) as unknown as PptSearchHit[];
    searchHits.value = list;
    activeHitIndex.value = 0;
    if (list[0]) {
      await jumpToSearchHit(list[0]);
    } else {
      host.notify("未找到匹配的幻灯片内容", "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : "搜索失败", "warning");
  }
}

async function jumpToSearchHit(hit: PptSearchHit) {
  await goToSlide(hit.slideIndex + 1);
  if (hit.key) {
    selectedKeys.value = [hit.key];
  }
  if (hit.source === "notes") {
    notesExpanded.value = true;
  }
}

function stepSearchHit(dir: number) {
  if (searchHits.value.length === 0) return;
  activeHitIndex.value = (activeHitIndex.value + dir + searchHits.value.length) % searchHits.value.length;
  const hit = searchHits.value[activeHitIndex.value];
  if (hit) void jumpToSearchHit(hit);
}

async function exportAs(fmt: "pdf" | "pptx") {
  if (!sessionId.value || exporting.value) return;
  exporting.value = true;
  try {
    await flushAllPendingEdits();
    const res = await host.transport.exportDoc({
      sessionId: sessionId.value,
      format: fmt,
    });
    if (res.blob) {
      const base = displayTitle.value.replace(/\.[^.]+$/, "") || "presentation";
      const url = URL.createObjectURL(res.blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${base}.${fmt}`;
      document.body.append(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
      host.notify(`已导出 ${base}.${fmt}`, "info");
    }
  } catch (err) {
    host.notify(err instanceof Error ? err.message : `导出 ${fmt.toUpperCase()} 失败`, "danger");
  } finally {
    exporting.value = false;
  }
}

function openExternal() {
  if (props.source.kind === "workspaceFile") {
    void host.openExternally(props.source.path, props.source.directory);
  }
}

// ---- 实时事件流订阅（支持 Agent docEdit 实时刷新、外部修改冲突、子进程恢复） ----

function onDocEvent(ev: DocEvent) {
  if (!sessionId.value || ev.sessionId !== sessionId.value) return;
  if (ev.type === "changed" && ev.origin === "agent") {
    slideCanvasRef.value?.cancelPendingEdits();
    sessionVersion.value = ev.sessionVersion;
    dirty.value = true;
    void refreshMetaAndCurrentSlide(true);
  } else if (ev.type === "saved") {
    revision.value = ev.revision;
    dirty.value = false;
  } else if (ev.type === "externalChange") {
    conflictBanner.value = "检测到原文件在磁盘上已被外部修改，请重新加载或导出副本。";
  } else if (ev.type === "workerLost") {
    workerLostBanner.value = "文档引擎子进程正在自动恢复，请稍候…";
  } else if (ev.type === "workerRecovered") {
    workerLostBanner.value = "";
    void refreshMetaAndCurrentSlide(true);
  }
}

function onGlobalPopoverPointerDown(event: PointerEvent) {
  const target = event.target as HTMLElement | null;
  if (target?.closest(".popoverAnchor")) return;
  closePopovers();
}

function onGlobalPopoverKeydown(event: KeyboardEvent) {
  if (event.key === "Escape") {
    event.stopPropagation();
    closePopovers();
  }
}

watch(hasAnyPopoverOpen, open => {
  if (open) {
    window.addEventListener("pointerdown", onGlobalPopoverPointerDown);
    window.addEventListener("keydown", onGlobalPopoverKeydown);
  } else {
    window.removeEventListener("pointerdown", onGlobalPopoverPointerDown);
    window.removeEventListener("keydown", onGlobalPopoverKeydown);
  }
});

unsubscribeEvents = host.transport.subscribe(onDocEvent);

watch(
  () => JSON.stringify(props.source),
  () => {
    void openAndLoad();
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  unmounted = true;
  openSeq += 1;
  window.removeEventListener("pointerdown", onGlobalPopoverPointerDown);
  window.removeEventListener("keydown", onGlobalPopoverKeydown);
  detachNotesIme?.();
  if (notesCommitTimer) clearTimeout(notesCommitTimer);
  if (autoSaveTimer) clearTimeout(autoSaveTimer);
  unsubscribeEvents?.();
  openAbort?.abort();
  slideAbort?.abort();
  thumbAbort?.abort();
  revokeAllThumbs();
  revokeAllAssets();
  void closeCurrentSession();
});
</script>

<style scoped lang="scss">
.pptEditorToolbar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 4px;
  min-width: 0;

  .pageIndicator {
    font-size: 12px;
    color: var(--uiTextSecondary);
    min-width: 44px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .tbSep {
    width: 1px;
    height: 16px;
    background: var(--uiBorderSubtle);
    margin: 0 3px;
  }

  .tbBtn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 28px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: 12px;
    cursor: pointer;
    white-space: nowrap;
    outline: none;

    &.iconOnly {
      padding: 0 6px;
    }

    &:hover:not(:disabled) {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &:focus-visible:not(:disabled) {
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    &.active {
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }

    &.presentBtn {
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);

      &:hover:not(:disabled) {
        background: var(--uiInkFillPressed);
      }
    }
  }
}

.popoverAnchor {
  position: relative;
}

.floatingPopover {
  position: absolute;
  top: calc(100% + 6px);
  left: 0;
  z-index: 60;
  background: var(--uiBgElevated);
  border: 1px solid var(--uiBorderDefault);
  border-radius: 10px;
  box-shadow: var(--uiShadowModal);
  padding: 10px;

  .popoverTitle {
    font-size: 12px;
    font-weight: 600;
    color: var(--uiTextPrimary);
    margin-bottom: 8px;
  }

  &.shapePickerPopover {
    width: 340px;

    .popoverSearchRow {
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 0 8px;
      height: 30px;
      border-radius: 6px;
      background: var(--uiFillSubtle);
      border: 1px solid var(--uiBorderSubtle);
      margin-bottom: 8px;

      .searchIcon {
        color: var(--uiTextTertiary);
      }

      .popoverSearchInput {
        flex: 1;
        border: none;
        background: transparent;
        color: var(--uiTextPrimary);
        font-size: 12px;
        outline: none;
      }
    }

    .shapeCategoriesScroll {
      max-height: 320px;
      overflow-y: auto;
      display: flex;
      flex-direction: column;
      gap: 10px;

      .shapeCategory {
        .categoryTitle {
          font-size: 11px;
          font-weight: 600;
          color: var(--uiTextTertiary);
          margin-bottom: 4px;
        }

        .presetGrid {
          display: grid;
          grid-template-columns: repeat(3, minmax(0, 1fr));
          gap: 4px;

          .presetBtn {
            height: 26px;
            padding: 0 6px;
            border: 1px solid var(--uiBorderSubtle);
            border-radius: 5px;
            background: var(--uiBgSurface);
            color: var(--uiTextPrimary);
            font-size: 11px;
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
            cursor: pointer;
            text-align: left;
            outline: none;

            &:hover,
            &:focus-visible {
              background: var(--uiBrandTint);
              border-color: var(--uiBrand);
              color: var(--uiBrandText);
            }
          }
        }
      }

      .emptyPresetHint {
        text-align: center;
        padding: 16px 0;
        font-size: 12px;
        color: var(--uiTextTertiary);
      }
    }
  }

  &.tablePickerPopover {
    width: 180px;

    .tablePresetList {
      display: flex;
      flex-direction: column;
      gap: 4px;

      .tableDimBtn {
        height: 28px;
        padding: 0 10px;
        border: 1px solid var(--uiBorderSubtle);
        border-radius: 6px;
        background: var(--uiBgSurface);
        color: var(--uiTextPrimary);
        font-size: 12px;
        text-align: left;
        cursor: pointer;
        outline: none;

        &:hover,
        &:focus-visible {
          background: var(--uiBrandTint);
          border-color: var(--uiBrand);
          color: var(--uiBrandText);
        }
      }
    }
  }

  &.layoutPickerPopover {
    width: 190px;
    right: 0;
    left: auto;
    display: flex;
    flex-direction: column;
    gap: 4px;

    .layoutOptionBtn {
      height: 28px;
      padding: 0 8px;
      border: none;
      border-radius: 6px;
      background: transparent;
      color: var(--uiTextPrimary);
      font-size: 12px;
      text-align: left;
      cursor: pointer;
      outline: none;

      &:hover {
        background: var(--uiFillSubtle);
      }

      &:focus-visible {
        background: var(--uiFocusPlate);
      }
    }
  }
}

.slideRail {
  display: flex;
  flex-direction: column;
  gap: 10px;

  .railTopBar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;

    .railTitle {
      font-size: 12px;
      font-weight: 600;
      color: var(--uiTextSecondary);
    }

    .railAddBtn {
      display: inline-flex;
      align-items: center;
      gap: 3px;
      height: 24px;
      padding: 0 8px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: 6px;
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
      font-size: 11px;
      cursor: pointer;
      outline: none;

      &:hover {
        background: var(--uiFillSubtle);
      }

      &:focus-visible {
        background: var(--uiFocusPlate);
      }
    }
  }

  .railList {
    display: flex;
    flex-direction: column;
    gap: 8px;

    .railCard {
      display: flex;
      flex-direction: column;
      gap: 5px;
      padding: 6px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: 8px;
      background: var(--uiBgElevated);
      cursor: pointer;
      transition: border-color 0.14s ease, background-color 0.14s ease;

      &:hover {
        background: var(--uiFillSubtle);
      }

      &.active {
        border-color: var(--uiBrand);
        background: var(--uiBrandTint);
      }

      &.dragOver {
        border-top: 2px solid var(--uiBrand);
      }

      &.hasSearchHit:not(.active) {
        border-color: var(--uiWarningIcon);
      }

      .railThumbBox {
        width: 100%;
        border-radius: 4px;
        overflow: hidden;
        background: #ffffff;
        border: 1px solid var(--uiBorderSubtle);
        display: flex;
        align-items: center;
        justify-content: center;

        .railThumbImg {
          width: 100%;
          height: 100%;
          object-fit: contain;
          display: block;
        }

        .railThumbFallback {
          font-size: 13px;
          color: #64748b;
        }
      }

      .railCardFooter {
        display: flex;
        align-items: center;
        gap: 5px;
        min-width: 0;

        .railNum {
          font-size: 11px;
          font-weight: 600;
          color: var(--uiTextTertiary);
          min-width: 16px;
          font-variant-numeric: tabular-nums;
        }

        .railLabel {
          flex: 1;
          min-width: 0;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          font-size: 11px;
          color: var(--uiTextPrimary);
        }

        .railActions {
          display: flex;
          align-items: center;
          gap: 2px;

          .railActionBtn {
            display: inline-flex;
            align-items: center;
            justify-content: center;
            width: 22px;
            height: 22px;
            border: none;
            border-radius: 4px;
            background: transparent;
            color: var(--uiTextTertiary);
            cursor: pointer;
            outline: none;

            &:hover:not(:disabled) {
              background: var(--uiFillDefault);
              color: var(--uiTextPrimary);
            }

            &:focus-visible:not(:disabled) {
              background: var(--uiFocusPlate);
              color: var(--uiTextPrimary);
            }

            &.dangerAction:hover:not(:disabled) {
              background: var(--uiDangerTint);
              color: var(--uiDangerText);
            }

            &:disabled {
              opacity: 0.35;
              cursor: not-allowed;
            }
          }
        }
      }
    }
  }
}

.inspectorPanel {
  display: flex;
  flex-direction: column;
  gap: 14px;

  .inspectorSection {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--uiBorderSubtle);

    &:last-child {
      border-bottom: none;
    }

    .sectionHeading {
      display: flex;
      align-items: center;
      justify-content: space-between;
      font-size: 12px;
      font-weight: 600;
      color: var(--uiTextPrimary);

      .elemIdTag {
        font-size: 11px;
        font-weight: 400;
        color: var(--uiTextTertiary);
        font-variant-numeric: tabular-nums;
      }
    }

    .kvRow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      font-size: 12px;
      color: var(--uiTextSecondary);

      strong {
        font-weight: 500;
        color: var(--uiTextPrimary);
      }
    }

    .hintText {
      margin: 0;
      font-size: 12px;
      line-height: 1.45;
      color: var(--uiTextSecondary);
    }

    .preserveNotice {
      display: flex;
      align-items: flex-start;
      gap: 6px;
      padding: 8px;
      border-radius: 6px;
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
      font-size: 11px;
      line-height: 1.45;

      &.warning {
        background: var(--uiWarningTint);
        color: var(--uiWarningText);
      }
    }

    .grid2 {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 6px;
    }

    .inlineRow {
      display: flex;
      align-items: flex-end;
      gap: 6px;

      .flex1 {
        flex: 1;
        min-width: 0;
      }
    }

    .checkRow {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      font-size: 12px;
      color: var(--uiTextPrimary);
      flex: 1;
      cursor: pointer;
    }

    .fieldLabel {
      display: flex;
      flex-direction: column;
      gap: 3px;
      font-size: 11px;
      color: var(--uiTextSecondary);

      .fieldInput {
        width: 100%;
        height: 28px;
        padding: 0 7px;
        box-sizing: border-box;
        border: 1px solid var(--uiBorderSubtle);
        border-radius: 6px;
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-size: 12px;
        outline: none;

        &:focus {
          background: var(--uiInputFocusBg);
          border-color: var(--uiBrand);
        }
      }
    }

    .colorInput {
      width: 30px;
      height: 28px;
      padding: 2px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: 6px;
      background: var(--uiBgElevated);
      cursor: pointer;
    }

    .swatchRow {
      display: grid;
      grid-template-columns: repeat(5, 1fr);
      gap: 5px;

      .swatchBtn {
        height: 20px;
        border-radius: 4px;
        border: 1px solid var(--uiBorderDefault);
        cursor: pointer;
        outline: none;

        &:hover,
        &:focus-visible {
          transform: scale(1.06);
          border-color: var(--uiBrand);
        }
      }
    }

    .btnGroup {
      display: flex;
      align-items: center;
      gap: 4px;
    }

    .miniToggleBtn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 30px;
      height: 28px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: 6px;
      background: var(--uiBgElevated);
      color: var(--uiTextSecondary);
      cursor: pointer;
      outline: none;

      &:hover:not(:disabled) {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &:focus-visible:not(:disabled) {
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &.active {
        background: var(--uiBrandTint);
        border-color: var(--uiBrand);
        color: var(--uiBrandText);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }
    }
  }
}

.secondaryBtn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  height: 30px;
  padding: 0 10px;
  border: 1px solid var(--uiBorderSubtle);
  border-radius: 6px;
  background: var(--uiBgElevated);
  color: var(--uiTextPrimary);
  font-size: 12px;
  cursor: pointer;
  outline: none;

  &:hover {
    background: var(--uiFillSubtle);
  }

  &:focus-visible {
    background: var(--uiFocusPlate);
  }
}

.dangerSoftBtn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  height: 30px;
  padding: 0 10px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  outline: none;

  &:hover,
  &:focus-visible {
    background: var(--uiDangerTintHover);
  }
}

.pptEditorStage {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--uiBgCanvas);

  .searchBarStrip {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 14px;
    background: var(--uiBgSurface);
    border-bottom: 1px solid var(--uiBorderSubtle);
    flex-shrink: 0;

    .searchStripIcon {
      color: var(--uiTextTertiary);
    }

    .searchStripInput {
      flex: 1;
      max-width: 340px;
      height: 26px;
      padding: 0 8px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: 6px;
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
      font-size: 12px;
      outline: none;
    }

    .searchHitSummary {
      font-size: 12px;
      color: var(--uiBrandText);
      font-variant-numeric: tabular-nums;
    }

    .stripBtn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      height: 26px;
      padding: 0 8px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: 6px;
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
      font-size: 12px;
      cursor: pointer;
      outline: none;

      &.iconOnly {
        width: 26px;
        padding: 0;
        border-color: transparent;
        background: transparent;
      }

      &:hover {
        background: var(--uiFillSubtle);
      }

      &:focus-visible {
        background: var(--uiFocusPlate);
      }
    }
  }

  .editorBanner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px;
    font-size: 12px;
    border-bottom: 1px solid var(--uiBorderSubtle);
    flex-shrink: 0;

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.info {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }

    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    .bannerBtn {
      margin-left: auto;
      height: 24px;
      padding: 0 8px;
      border: 1px solid currentColor;
      border-radius: 5px;
      background: transparent;
      color: inherit;
      font-size: 11px;
      cursor: pointer;
      outline: none;

      &:hover,
      &:focus-visible {
        background: var(--uiFocusPlate);
      }
    }
  }

  .editorState {
    margin: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }

  .canvasScrollArea {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    padding: 28px;

    > :deep(.slideCanvasRoot) {
      margin: auto;
    }
  }

  .notesBar {
    flex-shrink: 0;
    border-top: 1px solid var(--uiBorderSubtle);
    background: var(--uiBgSurface);
    display: flex;
    flex-direction: column;

    .notesBarToggle {
      display: flex;
      align-items: center;
      gap: 6px;
      width: 100%;
      padding: 7px 14px;
      border: none;
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: 12px;
      cursor: pointer;
      outline: none;

      &:hover {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      .notesInlinePreview {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        text-align: left;
        color: var(--uiTextTertiary);
        margin-left: 6px;
      }

      .notesToggleChevron {
        margin-left: auto;
      }
    }

    .notesTextarea {
      width: 100%;
      height: 84px;
      padding: 6px 14px 10px;
      box-sizing: border-box;
      border: none;
      border-top: 1px solid var(--uiBorderSubtle);
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
      font-size: 12px;
      line-height: 1.5;
      resize: vertical;
      outline: none;
      font-family: inherit;

      &:focus {
        background: var(--uiInputFocusBg);
      }
    }
  }

  .hiddenInput {
    display: none;
  }
}

.confirmBackdrop {
  position: fixed;
  inset: 0;
  z-index: var(--uiZTransitionMask);
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--uiScrim);

  .confirmCard {
    width: min(420px, calc(100vw - 32px));
    padding: 18px 20px;
    border-radius: 12px;
    background: var(--uiBgElevated);
    border: 1px solid var(--uiBorderSubtle);
    box-shadow: var(--uiShadowModal);
    display: flex;
    flex-direction: column;
    gap: 12px;

    .confirmHeader {
      display: flex;
      align-items: center;
      gap: 8px;

      .warnIcon {
        color: var(--uiWarningIcon);
        flex-shrink: 0;
      }

      h3 {
        margin: 0;
        font-size: 15px;
        font-weight: 600;
        color: var(--uiTextPrimary);
      }
    }

    .confirmBody {
      margin: 0;
      font-size: 13px;
      line-height: 1.55;
      color: var(--uiTextSecondary);
    }

    .confirmFooter {
      display: flex;
      justify-content: flex-end;
      gap: 8px;
      margin-top: 4px;
    }
  }
}
</style>
