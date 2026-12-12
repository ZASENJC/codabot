<template>
  <section class="surveyView" aria-label="外部用户调研">
    <header class="moduleHeader">
      <div class="headerStart">
        <slot name="headerLeading" />
        <h2 class="moduleTitle">用户调研</h2>

        <dropdownMenu
          v-if="surveys.length"
          placement="bottom-start"
          menuLabel="切换调研问卷"
          @command="onSelectSurvey">
          <button type="button" class="surveyPickerPill">
            <span class="surveyStatusDot" :class="{ open: activeSurvey?.isOpen }" aria-hidden="true" />
            <span class="surveyPickerTitle">{{ activeSurvey?.title || "选择问卷" }}</span>
            <icon-chevron-down :size="13" aria-hidden="true" />
          </button>
          <template #dropdown>
            <dropdownItem
              v-for="sv in surveys"
              :key="sv.id"
              :command="sv.id"
              :selected="selectedSurveyId === sv.id">
              {{ sv.title }}（{{ sv.isOpen ? "收集中" : "已暂停" }}）
            </dropdownItem>
          </template>
        </dropdownMenu>

        <actionButton v-if="canWrite" variant="secondary" size="small" @click="createNewSurvey">
          <icon-plus :size="14" aria-hidden="true" />
          <span>新建</span>
        </actionButton>

        <button
          v-if="activeSurvey && canDelete"
          type="button"
          class="miniIconBtn danger headerIconBtn"
          title="删除此问卷"
          aria-label="删除此问卷"
          :disabled="deletingSurvey"
          @click="confirmDeleteSurvey">
          <icon-trash :size="16" aria-hidden="true" />
        </button>
      </div>

      <div class="headerEnd">
        <div v-if="activeSurvey" class="tabSegmented" role="tablist" aria-label="调研工作标签">
          <button
            type="button"
            role="tab"
            class="segBtn"
            :class="{ active: activeTab === 'design' }"
            :aria-selected="activeTab === 'design'"
            @click="activeTab = 'design'">
            <icon-forms :size="14" aria-hidden="true" />
            <span>表单设计</span>
          </button>
          <button
            type="button"
            role="tab"
            class="segBtn"
            :class="{ active: activeTab === 'responses' }"
            :aria-selected="activeTab === 'responses'"
            @click="switchToResponses">
            <icon-table :size="14" aria-hidden="true" />
            <span>样本表</span>
          </button>
          <button
            type="button"
            role="tab"
            class="segBtn"
            :class="{ active: activeTab === 'report' }"
            :aria-selected="activeTab === 'report'"
            @click="activeTab = 'report'">
            <icon-sparkles :size="14" aria-hidden="true" />
            <span>洞察报告</span>
          </button>
        </div>

        <slot name="headerTrailing" />
      </div>
    </header>

    <div v-if="!activeSurvey" class="emptySurveyCard">
      <div class="emptyIconBox" aria-hidden="true">
        <icon-clipboard-list :size="36" stroke="1.25" />
      </div>
      <h3>尚未创建外部调研问卷</h3>
      <p>将说明文档与结构化表单合二为一，通过自建 Worker 公开链接 <code>/f/&lt;slug&gt;</code> 免登录收集，并支持 IP 风控与 AI 洞察报告。</p>
      <actionButton v-if="canWrite" variant="ink" size="medium" @click="createNewSurvey">
        <icon-plus :size="15" aria-hidden="true" />
        <span>创建第一份调研问卷</span>
      </actionButton>
    </div>

    <!-- 标签 1：表单与说明设计 -->
    <div v-else-if="activeTab === 'design'" class="designWorkspace">
      <div class="designMain">
        <section class="designCard">
          <div class="fieldGroup">
            <span class="fieldLabel">头图（显示在公网表单最上方，可选）</span>
            <div v-if="draft.coverDataUrl" class="coverPreview">
              <img :src="draft.coverDataUrl" alt="调研头图预览" />
              <div v-if="canWrite" class="coverActions">
                <button
                  type="button"
                  class="coverActionBtn"
                  title="更换头图"
                  aria-label="更换头图"
                  :disabled="processingCover"
                  @click="pickCover">
                  <icon-photo-edit :size="15" aria-hidden="true" />
                </button>
                <button
                  type="button"
                  class="coverActionBtn danger"
                  title="移除头图"
                  aria-label="移除头图"
                  :disabled="processingCover"
                  @click="removeCover">
                  <icon-trash :size="15" aria-hidden="true" />
                </button>
              </div>
            </div>
            <button v-else type="button" class="coverEmpty" :disabled="!canWrite || processingCover" @click="pickCover">
              <icon-photo-plus :size="18" aria-hidden="true" />
              <span class="coverEmptyTitle">{{ processingCover ? "正在处理图片…" : "上传头图" }}</span>
              <span class="coverEmptyHint">横幅图效果最好；PNG / JPEG / WebP / GIF，大图会自动压缩到 512 KiB 内</span>
            </button>
            <input
              ref="coverInput"
              type="file"
              accept="image/png,image/jpeg,image/webp,image/gif"
              class="hiddenFileInput"
              tabindex="-1"
              aria-hidden="true"
              @change="onCoverFileChange" />
          </div>

          <div class="twoCol">
            <div class="fieldGroup">
              <label class="fieldLabel">调研标题</label>
              <input v-model="draft.title" type="text" class="textInput" :disabled="!canWrite" />
            </div>
            <div class="fieldGroup">
              <span class="fieldLabel">所属空间</span>
              <dropdownMenu placement="bottom-start" menuLabel="选择所属空间" @command="onSelectDraftSpace">
                <button type="button" class="selectTrigger" :disabled="!canWrite">
                  <span>{{ spaceNameById(draft.spaceId) }}</span>
                  <icon-chevron-down :size="14" aria-hidden="true" />
                </button>
                <template #dropdown>
                  <dropdownItem
                    v-for="sp in spaces"
                    :key="sp.id"
                    :command="sp.id"
                    :selected="draft.spaceId === sp.id">
                    {{ sp.name }}
                  </dropdownItem>
                </template>
              </dropdownMenu>
            </div>
          </div>

          <div class="fieldGroup">
            <div class="labelRow">
              <label class="fieldLabel">调研说明文档（嵌入公网表单顶部，支持 Markdown）</label>
              <actionButton variant="link" size="compact" @click="introPreview = !introPreview">
                {{ introPreview ? "返回编辑" : "预览效果" }}
              </actionButton>
            </div>
            <div v-if="introPreview" class="introPreviewBox" v-html="renderedIntro" />
            <textarea
              v-else
              v-model="draft.introMd"
              class="textareaInput"
              rows="4"
              placeholder="介绍本次调研的背景、奖品激励或产品截图说明…"
              :disabled="!canWrite" />
          </div>
        </section>

        <!-- 9 种字段可视化构建器 -->
        <section class="designCard">
          <header class="cardHead">
            <h3>表单题目字段（{{ draft.fields.length }}）</h3>
            <div v-if="canWrite" class="fieldPalette">
              <button
                v-for="ft in fieldTypeCatalog"
                :key="ft.type"
                type="button"
                class="paletteChip"
                :disabled="ft.type === 'attachment' && !r2Enabled"
                :title="ft.type === 'attachment' && !r2Enabled ? '需在在线空间开启 R2 存储后方可使用附件字段' : `添加${ft.label}`"
                @click="addField(ft.type)">
                <icon-plus :size="12" aria-hidden="true" />
                <span>{{ ft.label }}</span>
              </button>
            </div>
          </header>

          <div v-if="!draft.fields.length" class="fieldsEmpty">点击上方字段类型按钮添加题目</div>

          <div v-else class="fieldList">
            <div v-for="(field, index) in draft.fields" :key="field.id" class="fieldItemCard">
              <div class="fieldItemTop">
                <span class="fieldIndex">{{ index + 1 }}</span>
                <span class="fieldTypeBadge">{{ fieldTypeLabel(field.type) }}</span>
                <input
                  v-model="field.label"
                  type="text"
                  class="textInput fieldTitleInput"
                  placeholder="请输入题目标题"
                  :disabled="!canWrite" />
                <label class="inlineCheck">
                  <input v-model="field.required" type="checkbox" :disabled="!canWrite" />
                  <span>必填</span>
                </label>
                <div v-if="canWrite" class="fieldOrderBtns">
                  <button type="button" class="miniIconBtn" :disabled="index === 0" title="上移" aria-label="上移题目" @click="moveField(index, -1)">
                    <icon-arrow-up :size="14" aria-hidden="true" />
                  </button>
                  <button type="button" class="miniIconBtn" :disabled="index === draft.fields.length - 1" title="下移" aria-label="下移题目" @click="moveField(index, 1)">
                    <icon-arrow-down :size="14" aria-hidden="true" />
                  </button>
                  <button type="button" class="miniIconBtn danger" title="删除题目" aria-label="删除题目" @click="removeField(index)">
                    <icon-trash :size="14" aria-hidden="true" />
                  </button>
                </div>
              </div>

              <div class="fieldExtras">
                <input
                  v-model="field.description"
                  type="text"
                  class="textInput"
                  placeholder="补充填写提示（可选）"
                  :disabled="!canWrite" />

                <template v-if="field.type === 'singleSelect' || field.type === 'multiSelect'">
                  <div class="optionsWrap">
                    <span class="miniLabel">选项列表（逗号分隔）：</span>
                    <input
                      :value="(field.options ?? []).map(o => o.label).join(', ')"
                      type="text"
                      class="textInput"
                      placeholder="选项A, 选项B, 选项C"
                      :disabled="!canWrite"
                      @input="updateFieldOptions(field, ($event.target as HTMLInputElement).value)" />
                  </div>
                </template>

                <template v-else-if="field.type === 'rating' || field.type === 'number'">
                  <div class="rangeRow">
                    <label>最小值</label>
                    <input v-model.number="field.min" type="number" class="textInput smallNum" :disabled="!canWrite" />
                    <label>最大值</label>
                    <input v-model.number="field.max" type="number" class="textInput smallNum" :disabled="!canWrite" />
                  </div>
                </template>

                <template v-else-if="field.type === 'contact'">
                  <dropdownMenu placement="bottom-start" menuLabel="选择联系方式格式" @command="(cmd: unknown) => onSelectContactKind(field, cmd)">
                    <button type="button" class="selectTrigger" :disabled="!canWrite">
                      <span>{{ contactKindLabel(field.contactKind) }}</span>
                      <icon-chevron-down :size="14" aria-hidden="true" />
                    </button>
                    <template #dropdown>
                      <dropdownItem command="any" :selected="!field.contactKind || field.contactKind === 'any'">邮箱或手机号</dropdownItem>
                      <dropdownItem command="email" :selected="field.contactKind === 'email'">仅邮箱</dropdownItem>
                      <dropdownItem command="phone" :selected="field.contactKind === 'phone'">仅手机号</dropdownItem>
                    </template>
                  </dropdownMenu>
                </template>
              </div>
            </div>
          </div>
        </section>
      </div>

      <!-- 发布与风控配置栏 -->
      <aside class="publishRail">
        <div class="designCard publishCard">
          <h3>发布与风控配置</h3>

          <div v-if="workspaceMode !== 'online'" class="offlineInfo">
            <icon-cloud-off :size="15" aria-hidden="true" />
            <span>公网免登录收集需部署或连接在线 Cloudflare Worker；当前离线模式支持本地 CSV 样本导入与 AI 洞察分析。</span>
          </div>

          <template v-else>
            <label class="inlineCheck">
              <input v-model="draft.isOpen" type="checkbox" :disabled="!canWrite" />
              <span>开放公网提交（/f/{{ draft.publicSlug || "..." }}）</span>
            </label>

            <div class="fieldGroup">
              <label class="fieldLabel">公网短链标识 (Slug)</label>
              <input v-model="draft.publicSlug" type="text" class="textInput mono" :disabled="!canWrite" />
            </div>

            <div v-if="publicFormUrl" class="shareUrlRow">
              <span class="urlText">{{ publicFormUrl }}</span>
              <actionButton variant="secondary" size="compact" @click="copyPublicUrl">
                <icon-copy :size="13" aria-hidden="true" />
                <span>复制</span>
              </actionButton>
            </div>
          </template>

          <div class="fieldGroup">
            <label class="fieldLabel">单 IP 最大提交次数（0 为不限）</label>
            <input v-model.number="draft.limitPerIp" type="number" min="0" class="textInput" :disabled="!canWrite" />
          </div>

          <div class="fieldGroup">
            <label class="fieldLabel">开始时间（可选）</label>
            <input v-model="draft.startsDate" type="datetime-local" class="textInput" :disabled="!canWrite" />
          </div>

          <div class="fieldGroup">
            <label class="fieldLabel">截止时间（可选）</label>
            <input v-model="draft.endsDate" type="datetime-local" class="textInput" :disabled="!canWrite" />
          </div>

          <div class="fieldGroup">
            <label class="fieldLabel">IP 采集隐私声明文案</label>
            <textarea v-model="draft.privacyNotice" class="textareaInput" rows="3" :disabled="!canWrite" />
          </div>

          <label class="inlineCheck" :class="{ muted: !r2Enabled }">
            <input v-model="draft.allowAttachment" type="checkbox" :disabled="!canWrite || !r2Enabled" />
            <span>允许受访者上传附件{{ r2Enabled ? "" : "（需开通 R2）" }}</span>
          </label>

          <div v-if="workspaceMode === 'online'" class="fieldGroup">
            <label class="fieldLabel">Cloudflare Turnstile Site Key（可选防刷）</label>
            <input v-model="draft.turnstileSiteKey" type="text" class="textInput mono" placeholder="0x4AAAAAA..." :disabled="!canWrite" />
          </div>

          <actionButton
            v-if="canWrite"
            variant="ink"
            size="medium"
            class="fullWidthBtn"
            :loading="savingSurvey"
            :disabled="!draft.title.trim()"
            @click="saveSurveyDesign">
            <icon-device-floppy :size="15" aria-hidden="true" />
            <span>保存问卷设计</span>
          </actionButton>
        </div>
      </aside>
    </div>

    <!-- 标签 2：回收样本数据表 -->
    <div v-else-if="activeTab === 'responses'" class="responsesPanel">
      <div class="responseToolbar">
        <div class="searchInputWrap">
          <icon-search :size="14" class="searchIcon" aria-hidden="true" />
          <input
            v-model="respKeyword"
            type="search"
            class="filterInput"
            placeholder="搜索答案文本或国家/IP…" />
        </div>

        <div class="tabSegmented" role="group" aria-label="按样本有效性筛选">
          <button
            type="button"
            class="segBtn"
            :class="{ active: respValidityFilter === 'all' }"
            @click="respValidityFilter = 'all'">
            全部 ({{ responses.length }})
          </button>
          <button
            type="button"
            class="segBtn"
            :class="{ active: respValidityFilter === 'valid' }"
            @click="respValidityFilter = 'valid'">
            有效
          </button>
          <button
            type="button"
            class="segBtn"
            :class="{ active: respValidityFilter === 'invalid' }"
            @click="respValidityFilter = 'invalid'">
            无效
          </button>
        </div>

        <div class="toolbarEnd">
          <actionButton v-if="canWrite && workspaceMode === 'local'" variant="secondary" size="medium" @click="importModalVisible = true">
            <icon-file-upload :size="15" aria-hidden="true" />
            <span>{{ isDesktop ? "导入 CSV / Excel" : "导入 CSV" }}</span>
          </actionButton>
          <actionButton variant="ink" size="medium" @click="exportModalVisible = true">
            <icon-download :size="15" aria-hidden="true" />
            <span>{{ isDesktop ? "导出数据" : "导出 CSV" }}</span>
          </actionButton>
        </div>
      </div>

      <div class="tableCard">
        <div v-if="!filteredResponses.length" class="tableEmpty">暂无回收样本记录</div>
        <table v-else class="respTable">
          <thead>
            <tr>
              <th>提交时间</th>
              <th>地区 / 来源 IP</th>
              <th>样本状态</th>
              <th v-for="field in activeSurvey.fields" :key="field.id">{{ field.label }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="row in filteredResponses" :key="row.id" :class="{ invalidRow: isRowInvalid(row) }">
              <td class="monoCell">{{ formatTime(row.submittedAt) }}</td>
              <td class="monoCell">
                <span>{{ row.submitterCountry || "—" }}</span>
                <span v-if="row.submitterIp"> · {{ row.submitterIp }}</span>
                <span v-else-if="row.submitterIpHash"> · {{ row.submitterIpHash.slice(0, 10) }}</span>
              </td>
              <td>
                <button
                  type="button"
                  class="validityPill"
                  :class="isRowInvalid(row) ? 'invalid' : 'valid'"
                  :disabled="!canWrite"
                  @click="toggleRowValidity(row)">
                  {{ isRowInvalid(row) ? "无效样本" : "有效" }}
                </button>
              </td>
              <td v-for="field in activeSurvey.fields" :key="field.id" class="answerCell">
                <button
                  v-if="field.type === 'attachment' && extractAttachmentAnswer(row.answers?.[field.id])"
                  type="button"
                  class="attachmentPreviewLink"
                  @click="openAttachmentPreview(extractAttachmentAnswer(row.answers?.[field.id])!)"
                >
                  {{ extractAttachmentAnswer(row.answers?.[field.id])!.fileName }}
                </button>
                <template v-else>{{ formatAnswer(row.answers?.[field.id]) }}</template>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <!-- 标签 3：AI 一键生成调研洞察报告 -->
    <div v-else-if="activeTab === 'report'" class="reportPanel">
      <div class="reportControlsCard">
        <div class="reportControlLeft">
          <dropdownMenu placement="bottom-start" menuLabel="选择分析模型" @command="onSelectModel">
            <button type="button" class="modelPickerPill" :disabled="!modelChoices.length">
              <span class="modelPickerText">{{ selectedModelLabel }}</span>
              <icon-chevron-down :size="13" aria-hidden="true" />
            </button>
            <template #dropdown>
              <dropdownItem
                v-for="m in modelChoices"
                :key="m.modelId"
                :command="m.modelId"
                :selected="selectedModelId === m.modelId">
                {{ m.label }}（{{ m.providerLabel }}）
              </dropdownItem>
            </template>
          </dropdownMenu>

          <actionButton
            variant="brand"
            size="medium"
            :loading="aiBusy"
            :disabled="!selectedModelId"
            @click="generateAiReport">
            <icon-sparkles :size="15" aria-hidden="true" />
            <span>{{ aiBusy ? "正在流式分析…" : "生成洞察报告" }}</span>
          </actionButton>
          <actionButton v-if="aiBusy" variant="secondary" size="medium" @click="stopAiReport">停止</actionButton>
        </div>

        <div class="reportControlRight">
          <actionButton
            v-if="activeSurvey.linkedReportDocId"
            variant="secondary"
            size="medium"
            @click="emit('openDoc', activeSurvey.linkedReportDocId)">
            <icon-file-text :size="15" aria-hidden="true" />
            <span>打开关联报告</span>
          </actionButton>
          <actionButton
            v-if="canWrite && reportMd.trim()"
            variant="ink"
            size="medium"
            :loading="savingReport"
            @click="saveReportAsDoc">
            <icon-device-floppy :size="15" aria-hidden="true" />
            <span>存为报告文档</span>
          </actionButton>
        </div>
      </div>

      <div v-if="summaryData" class="summaryStatsCard">
        <div class="statPill">总提交 {{ summaryData.totalResponses }}</div>
        <div class="statPill">有效样本 {{ summaryData.validResponses }}</div>
        <div class="statPill safe">已物理剥离原始 IP，仅向模型传入匿名统计与样本原话</div>
      </div>

      <div class="reportPreviewCard">
        <div v-if="!reportMd" class="reportEmpty">
          点击「生成洞察报告」，系统会先拉取去隐私化统计摘要，再自动聚类高频痛点、定量分布与代表性原话。
        </div>
        <div v-else class="readingMeasure proseHtml" v-html="renderedReport" />
      </div>
    </div>

    <!-- 导入 CSV 样本弹窗 -->
    <attachmentPreviewModal
      v-model="attachmentPreviewVisible"
      :workspaceId="workspaceId"
      :attachmentId="attachmentPreviewTarget.attachmentId"
      :fileName="attachmentPreviewTarget.fileName" />

    <collabModal v-model="importModalVisible" :title="isDesktop ? '导入本地 CSV / Excel 调研样本' : '导入本地 CSV 调研样本'" width="560px">
      <div class="csvModalBody">
        <div class="fieldGroup">
          <label class="fieldLabel">{{
            isDesktop
              ? "选择 CSV / Excel（.xlsx / .xls / .ods）文件或直接粘贴内容（首行表头匹配题目标题或字段 ID）"
              : "选择 CSV 文件或直接粘贴内容（首行表头匹配题目标题或字段 ID）"
          }}</label>
          <input
            type="file"
            :accept="isDesktop ? '.csv,.tsv,.xlsx,.xlsm,.xls,.ods,text/csv,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet' : '.csv,text/csv'"
            :disabled="parsingImportFile"
            @change="onImportCsvFile" />
        </div>
        <textarea v-model="importCsvText" class="textareaInput" rows="9" :placeholder="parsingImportFile ? '正在解析工作簿…' : '粘贴 CSV 文本…'" />
        <div class="modalFooterRow">
          <actionButton variant="secondary" size="medium" @click="importModalVisible = false">取消</actionButton>
          <actionButton variant="ink" size="medium" :loading="importingCsv || parsingImportFile" :disabled="!importCsvText.trim() || parsingImportFile" @click="submitImportCsv">
            确认导入样本
          </actionButton>
        </div>
      </div>
    </collabModal>

    <!-- 导出 CSV / Excel（三档 IP 隐私模式）弹窗 -->
    <collabModal v-model="exportModalVisible" :title="isDesktop ? '导出调研样本（CSV / Excel）' : '导出调研样本 CSV'" width="480px">
      <div class="csvModalBody">
        <p class="exportDesc">请选择导出文件中对受访者来源 IP 的脱敏处理档位：</p>
        <label class="radioCard" :class="{ active: exportIpMode === 'raw' }">
          <input v-model="exportIpMode" type="radio" value="raw" />
          <div>
            <strong>保留原始 IP (raw)</strong>
            <span>用于内部风控排查与渠道归因</span>
          </div>
        </label>
        <label class="radioCard" :class="{ active: exportIpMode === 'hash' }">
          <input v-model="exportIpMode" type="radio" value="hash" />
          <div>
            <strong>掩码脱敏与哈希指纹 (hash)</strong>
            <span>输出 IPv4 /24、IPv6 /48 掩码及哈希指纹，去重统计不暴露精确 IP</span>
          </div>
        </label>
        <label class="radioCard" :class="{ active: exportIpMode === 'none' }">
          <input v-model="exportIpMode" type="radio" value="none" />
          <div>
            <strong>不含任何 IP 字段 (none)</strong>
            <span>彻底移除 IP 与哈希列，适合对外分享数据表</span>
          </div>
        </label>
        <p v-if="isDesktop" class="exportDesc">Excel（.xlsx）导出包含「原始样本」与带真实汇总公式的「统计概览」双工作表，同样遵守上方 IP 脱敏档位。</p>
        <div class="modalFooterRow">
          <actionButton variant="secondary" size="medium" :disabled="exportingCsv || exportingXlsx" @click="exportModalVisible = false">取消</actionButton>
          <actionButton v-if="isDesktop" variant="secondary" size="medium" :loading="exportingCsv" :disabled="exportingXlsx" @click="submitExportCsv">
            导出 CSV
          </actionButton>
          <actionButton v-if="isDesktop" variant="ink" size="medium" :loading="exportingXlsx" :disabled="exportingCsv" @click="submitExportXlsx">
            导出 Excel (.xlsx)
          </actionButton>
          <actionButton v-else variant="ink" size="medium" :loading="exportingCsv" @click="submitExportCsv">
            导出并保存
          </actionButton>
        </div>
      </div>
    </collabModal>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import DOMPurify from "dompurify";
import { marked } from "marked";
import {
  IconArrowDown,
  IconArrowUp,
  IconChevronDown,
  IconClipboardList,
  IconCloudOff,
  IconCopy,
  IconDeviceFloppy,
  IconDownload,
  IconFileText,
  IconFileUpload,
  IconForms,
  IconPhotoEdit,
  IconPhotoPlus,
  IconPlus,
  IconSearch,
  IconSparkles,
  IconTable,
  IconTrash,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import collabModal from "./collabModal.vue";
import {
  attachmentReadUrl,
  createDoc,
  deleteSurvey,
  exportSurveyAsXlsx,
  exportSurveyCsv,
  fileToBase64,
  formatWorkspaceError,
  getSurveySummary,
  importSurveyCsv,
  importSurveyXlsx,
  isCasConflictError,
  listSurveyResponses,
  listSurveys,
  normalizeSurveySummary,
  setSurveyResponseValidity,
  upsertSurvey,
  type SurveyFieldSchema,
  type SurveyFieldType,
  type SurveyResponseRecord,
  type SurveySummaryData,
  type WorkspaceMode,
  type WorkspaceRole,
  type WorkspaceSpace,
  type WorkspaceSurvey,
} from "./api";
import { prepareSurveyCover, surveyCoverDataUrl } from "./surveyCover";
import attachmentPreviewModal from "./attachmentPreviewModal.vue";

const props = defineProps<{
  workspaceId: string;
  workspaceMode: WorkspaceMode;
  workerOrigin?: string;
  r2Enabled: boolean;
  role: WorkspaceRole;
  readOnly: boolean;
  spaces: WorkspaceSpace[];
}>();

const emit = defineEmits<{ openDoc: [docId: string] }>();

const { ai, confirmDialog, isDesktop, modelChoices, saveFile, toast, writeClipboardText, components: { actionButton, dropdownItem, dropdownMenu } } = useHost();

const surveys = ref<WorkspaceSurvey[]>([]);
const selectedSurveyId = ref("");
const activeTab = ref<"design" | "responses" | "report">("design");

const activeSurvey = computed(() => surveys.value.find(s => s.id === selectedSurveyId.value) ?? null);
const canWrite = computed(() => !props.readOnly && props.role !== "viewer");
// 删除会连同回复样本与附件永久删除：在线空间只给 owner / admin（Worker 端同样校验），本地空间本人即主人。
const canDelete = computed(() => canWrite.value && (props.workspaceMode !== "online" || props.role === "owner" || props.role === "admin"));
const deletingSurvey = ref(false);
const processingCover = ref(false);
const coverInput = ref<HTMLInputElement | null>(null);
const attachmentPreviewVisible = ref(false);
const attachmentPreviewTarget = ref({ attachmentId: "", fileName: "" });

function extractAttachmentAnswer(val: unknown): { attachmentId: string; fileName: string } | null {
  if (!val) return null;
  if (typeof val === "object" && !Array.isArray(val)) {
    const rec = val as Record<string, unknown>;
    const id = typeof rec.attachmentId === "string"
      ? rec.attachmentId
      : typeof rec.id === "string"
        ? rec.id
        : "";
    if (!id) return null;
    const fileName = typeof rec.fileName === "string"
      ? rec.fileName
      : typeof rec.name === "string"
        ? rec.name
        : id;
    return { attachmentId: id, fileName };
  }
  if (typeof val === "string") {
    const trimmed = val.trim();
    if (trimmed.includes("attachmentId=")) {
      try {
        const parsed = new URL(trimmed, window.location.origin);
        const id = parsed.searchParams.get("attachmentId")?.trim() || "";
        if (id) return { attachmentId: id, fileName: parsed.searchParams.get("fileName") || id };
      } catch {
        return null;
      }
    }
  }
  return null;
}

const previewableAttachmentExtRe =
  /\.(pdf|docx|docm|dotx|doc|rtf|odt|xlsx|xlsm|xltx|xlsb|xls|ods|csv|tsv|pptx|pptm|ppsx|ppsm|potx|ppt|pps|pot|odp)$/i;

function openAttachmentPreview(target: { attachmentId: string; fileName: string }) {
  if (isDesktop && previewableAttachmentExtRe.test(target.fileName)) {
    attachmentPreviewTarget.value = target;
    attachmentPreviewVisible.value = true;
    return;
  }
  const url = attachmentReadUrl(props.workspaceId, target.attachmentId);
  window.open(url, "_blank", "noopener,noreferrer");
}

function onSelectSurvey(cmd: unknown) { if (typeof cmd === "string") selectedSurveyId.value = cmd; }
function onSelectDraftSpace(cmd: unknown) { if (typeof cmd === "string") draft.spaceId = cmd; }
function onSelectContactKind(field: SurveyFieldSchema, cmd: unknown) {
  if (cmd === "any" || cmd === "email" || cmd === "phone") field.contactKind = cmd;
}
function onSelectModel(cmd: unknown) { if (typeof cmd === "string") selectedModelId.value = cmd; }

function spaceNameById(id: string): string {
  return props.spaces.find(s => s.id === id)?.name || props.spaces[0]?.name || "综合空间";
}

function contactKindLabel(kind?: string): string {
  if (kind === "email") return "仅邮箱";
  if (kind === "phone") return "仅手机号";
  return "邮箱或手机号";
}

const selectedModelLabel = computed(() => {
  if (!modelChoices.value.length) return "请先配置模型供应商";
  const matched = modelChoices.value.find(m => m.modelId === selectedModelId.value);
  return matched ? `${matched.label}（${matched.providerLabel}）` : "选择分析模型";
});

const introPreview = ref(false);
const savingSurvey = ref(false);

const draft = reactive<{
  id?: string;
  spaceId: string;
  title: string;
  introMd: string;
  /** introJson 里除头图以外的键，保存时原样带回。 */
  introJsonRest: Record<string, unknown>;
  coverDataUrl: string;
  fields: SurveyFieldSchema[];
  publicSlug: string;
  isOpen: boolean;
  startsDate: string;
  endsDate: string;
  limitPerIp: number;
  privacyNotice: string;
  allowAttachment: boolean;
  maxFileBytes: number;
  turnstileSiteKey: string;
  linkedReportDocId?: string | null;
  revision?: number;
}>({
  spaceId: "",
  title: "",
  introMd: "",
  introJsonRest: {},
  coverDataUrl: "",
  fields: [],
  publicSlug: "",
  isOpen: false,
  startsDate: "",
  endsDate: "",
  limitPerIp: 3,
  privacyNotice: "本问卷将记录提交者的网络 IP 用于防刷与去重风控，不会用于其他用途。",
  allowAttachment: false,
  maxFileBytes: 5 * 1024 * 1024,
  turnstileSiteKey: "",
});

const fieldTypeCatalog: { type: SurveyFieldType; label: string }[] = [
  { type: "singleText", label: "单行文本" },
  { type: "multiText", label: "多行文本" },
  { type: "singleSelect", label: "单选" },
  { type: "multiSelect", label: "多选" },
  { type: "rating", label: "量表评分" },
  { type: "number", label: "数字" },
  { type: "date", label: "日期" },
  { type: "contact", label: "联系方式" },
  { type: "attachment", label: "附件上传" },
];

const responses = ref<SurveyResponseRecord[]>([]);
const respKeyword = ref("");
const respValidityFilter = ref<"all" | "valid" | "invalid">("all");

const importModalVisible = ref(false);
const importCsvText = ref("");
const importingCsv = ref(false);
const parsingImportFile = ref(false);

const exportModalVisible = ref(false);
const exportIpMode = ref<"raw" | "hash" | "none">("hash");
const exportingCsv = ref(false);
const exportingXlsx = ref(false);

const selectedModelId = ref("");
const aiBusy = ref(false);
const savingReport = ref(false);
const summaryData = ref<SurveySummaryData | null>(null);
const reportMd = ref("");
let reportAbort: AbortController | undefined;

watch(
  () => modelChoices.value,
  choices => {
    if (!selectedModelId.value && choices.length) {
      selectedModelId.value = choices[0]!.modelId;
    }
  },
  { immediate: true },
);

const renderedIntro = computed(() => DOMPurify.sanitize(marked.parse(draft.introMd || "*暂无说明*", { async: false, gfm: true }) as string));
const renderedReport = computed(() => DOMPurify.sanitize(marked.parse(reportMd.value, { async: false, gfm: true }) as string));

const publicFormUrl = computed(() => {
  if (props.workspaceMode !== "online" || !props.workerOrigin || !draft.publicSlug.trim()) return "";
  return `${props.workerOrigin.replace(/\/+$/, "")}/f/${encodeURIComponent(draft.publicSlug.trim())}`;
});

function syncDraftFromSurvey(sv: WorkspaceSurvey) {
  draft.id = sv.id;
  draft.spaceId = sv.spaceId;
  draft.title = sv.title;
  draft.introMd = sv.introMd || "";
  const { cover: _cover, ...introJsonRest } = sv.introJson ?? {};
  draft.introJsonRest = introJsonRest;
  draft.coverDataUrl = surveyCoverDataUrl(sv);
  draft.fields = JSON.parse(JSON.stringify(sv.fields ?? [])) as SurveyFieldSchema[];
  draft.publicSlug = sv.publicSlug || sv.id;
  draft.isOpen = Boolean(sv.isOpen);
  draft.startsDate = sv.startsAt ? new Date(sv.startsAt).toISOString().slice(0, 16) : "";
  draft.endsDate = sv.endsAt ? new Date(sv.endsAt).toISOString().slice(0, 16) : "";
  draft.limitPerIp = sv.limitPerIp ?? 3;
  draft.privacyNotice = sv.privacyNotice || "本问卷将记录提交者的网络 IP 用于防刷与去重风控。";
  draft.allowAttachment = Boolean(sv.allowAttachment && props.r2Enabled);
  draft.maxFileBytes = sv.maxFileBytes ?? 5 * 1024 * 1024;
  draft.turnstileSiteKey = sv.turnstileSiteKey || "";
  draft.linkedReportDocId = sv.linkedReportDocId ?? null;
  draft.revision = sv.revision;
}

watch(activeSurvey, sv => {
  if (sv) {
    syncDraftFromSurvey(sv);
    responses.value = [];
    summaryData.value = null;
    if (activeTab.value === "responses") void loadResponses();
  }
});

async function loadSurveys() {
  if (!props.workspaceId) return;
  try {
    const res = await listSurveys({ workspaceId: props.workspaceId });
    surveys.value = res.surveys;
    if (res.surveys.length && !res.surveys.some(s => s.id === selectedSurveyId.value)) {
      selectedSurveyId.value = res.surveys[0]!.id;
    } else if (activeSurvey.value) {
      syncDraftFromSurvey(activeSurvey.value);
    }
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载调研列表失败"));
  }
}

onMounted(() => void loadSurveys());
watch(() => props.workspaceId, () => {
  selectedSurveyId.value = "";
  void loadSurveys();
});

async function createNewSurvey() {
  if (!canWrite.value) return;
  const researchSpace = props.spaces.find(s => s.kind === "research") ?? props.spaces[0];
  try {
    const { survey } = await upsertSurvey({
      workspaceId: props.workspaceId,
      spaceId: researchSpace?.id || "sp-general",
      title: `用户调研 ${surveys.value.length + 1}`,
      introMd: "感谢参与本次用户调研，你的反馈将直接帮助我们改进产品体验。",
      fields: [
        { id: `f_${Date.now().toString(36)}`, type: "rating", label: "整体满意度评分", required: true, min: 1, max: 5 },
        { id: `f_${(Date.now() + 1).toString(36)}`, type: "multiText", label: "最希望改进的功能或痛点", required: false },
      ],
      isOpen: false,
      limitPerIp: 3,
      privacyNotice: "本问卷将记录提交者的网络 IP 用于防刷与去重风控。",
      allowAttachment: false,
    });
    surveys.value.unshift(survey);
    selectedSurveyId.value = survey.id;
    activeTab.value = "design";
    toast.success("已新建调研问卷");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "新建调研问卷失败"));
  }
}

function fieldTypeLabel(type: SurveyFieldType): string {
  return fieldTypeCatalog.find(item => item.type === type)?.label || type;
}

function addField(type: SurveyFieldType) {
  const id = `f_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 5)}`;
  const field: SurveyFieldSchema = {
    id,
    type,
    label: `未命名${fieldTypeLabel(type)}题`,
    required: false,
    ...(type === "singleSelect" || type === "multiSelect"
      ? { options: [{ label: "选项一", value: "选项一" }, { label: "选项二", value: "选项二" }] }
      : {}),
    ...(type === "rating" ? { min: 1, max: 5 } : {}),
    ...(type === "contact" ? { contactKind: "any" } : {}),
  };
  draft.fields.push(field);
}

function moveField(index: number, delta: -1 | 1) {
  const target = index + delta;
  if (target < 0 || target >= draft.fields.length) return;
  const item = draft.fields.splice(index, 1)[0]!;
  draft.fields.splice(target, 0, item);
}

function removeField(index: number) {
  draft.fields.splice(index, 1);
}

function updateFieldOptions(field: SurveyFieldSchema, raw: string) {
  field.options = raw
    .split(/[,，]/)
    .map(s => s.trim())
    .filter(Boolean)
    .map(label => ({ label, value: label }));
}

async function saveSurveyDesign() {
  if (!canWrite.value || savingSurvey.value || !draft.title.trim()) return;
  savingSurvey.value = true;
  try {
    const { survey } = await upsertSurvey({
      workspaceId: props.workspaceId,
      id: draft.id,
      spaceId: draft.spaceId,
      title: draft.title.trim(),
      introMd: draft.introMd,
      introJson: { ...draft.introJsonRest, cover: draft.coverDataUrl ? { dataUrl: draft.coverDataUrl } : null },
      fields: draft.fields,
      publicSlug: draft.publicSlug.trim() || null,
      isOpen: draft.isOpen,
      startsAt: draft.startsDate ? new Date(draft.startsDate).getTime() : null,
      endsAt: draft.endsDate ? new Date(draft.endsDate).getTime() : null,
      limitPerIp: draft.limitPerIp,
      privacyNotice: draft.privacyNotice,
      allowAttachment: props.r2Enabled && draft.allowAttachment,
      maxFileBytes: draft.maxFileBytes,
      turnstileSiteKey: draft.turnstileSiteKey.trim(),
      linkedReportDocId: draft.linkedReportDocId ?? null,
      ...(draft.id ? { expectedRevision: draft.revision ?? activeSurvey.value?.revision ?? 1 } : {}),
    });
    const idx = surveys.value.findIndex(s => s.id === survey.id);
    if (idx >= 0) surveys.value.splice(idx, 1, survey);
    syncDraftFromSurvey(survey);
    toast.success(`调研设计已保存（v${survey.revision}）`);
  } catch (err) {
    if (isCasConflictError<WorkspaceSurvey>(err)) {
      toast.warning(`调研表已在其他端更新至 v${err.latest.revision}，请先刷新或核对后再保存`);
    } else {
      toast.error(formatWorkspaceError(err, "保存调研设计失败"));
    }
  } finally {
    savingSurvey.value = false;
  }
}

function pickCover() {
  if (!canWrite.value || processingCover.value) return;
  coverInput.value?.click();
}

async function onCoverFileChange(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file) return;
  processingCover.value = true;
  try {
    draft.coverDataUrl = await prepareSurveyCover(file);
    toast.success("头图已就绪，保存问卷设计后生效");
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "处理头图失败");
  } finally {
    processingCover.value = false;
  }
}

function removeCover() {
  draft.coverDataUrl = "";
}

async function confirmDeleteSurvey() {
  const target = activeSurvey.value;
  if (!target || !canDelete.value || deletingSurvey.value) return;
  const openHint = target.isOpen ? "问卷正在收集中，删除后公开链接立即失效。" : "";
  const ok = await confirmDialog.confirm(
    `确定删除调研问卷「${target.title}」吗？${openHint}全部回复样本（含提交 IP）与受访者上传的附件会一起永久删除，无法恢复；已保存的洞察报告文档会保留。`,
    "删除调研问卷",
    { confirmButtonText: "确认删除", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (!ok) return;
  deletingSurvey.value = true;
  try {
    if (aiBusy.value) stopAiReport();
    const res = await deleteSurvey({ workspaceId: props.workspaceId, surveyId: target.id, expectedRevision: target.revision });
    surveys.value = surveys.value.filter(s => s.id !== target.id);
    selectedSurveyId.value = surveys.value[0]?.id ?? "";
    responses.value = [];
    summaryData.value = null;
    reportMd.value = "";
    activeTab.value = "design";
    toast.success(res.responsesDeleted ? `已删除问卷及 ${res.responsesDeleted} 条回复样本` : "已删除问卷");
  } catch (err) {
    if (isCasConflictError(err)) {
      toast.warning("问卷已在其他端更新，已重新载入，请核对后再删除");
      void loadSurveys();
    } else {
      toast.error(formatWorkspaceError(err, "删除调研问卷失败"));
    }
  } finally {
    deletingSurvey.value = false;
  }
}

async function copyPublicUrl() {
  if (!publicFormUrl.value) return;
  await writeClipboardText(publicFormUrl.value);
  toast.success("已复制公网问卷链接");
}

function switchToResponses() {
  activeTab.value = "responses";
  void loadResponses();
}

async function loadResponses() {
  if (!activeSurvey.value) return;
  try {
    const res = await listSurveyResponses({
      workspaceId: props.workspaceId,
      surveyId: activeSurvey.value.id,
      limit: 500,
      offset: 0,
    });
    responses.value = res.responses;
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载回收样本失败"));
  }
}

function isRowInvalid(row: SurveyResponseRecord): boolean {
  return Boolean(row.flaggedInvalid ?? row.isInvalid);
}

const filteredResponses = computed(() => {
  const q = respKeyword.value.trim().toLowerCase();
  return responses.value.filter(row => {
    const invalid = isRowInvalid(row);
    if (respValidityFilter.value === "valid" && invalid) return false;
    if (respValidityFilter.value === "invalid" && !invalid) return false;
    if (!q) return true;
    const text = `${row.submitterCountry || ""} ${row.submitterIp || ""} ${JSON.stringify(row.answers)}`.toLowerCase();
    return text.includes(q);
  });
});

async function toggleRowValidity(row: SurveyResponseRecord) {
  if (!activeSurvey.value || !canWrite.value) return;
  const nextInvalid = !isRowInvalid(row);
  try {
    await setSurveyResponseValidity({
      workspaceId: props.workspaceId,
      surveyId: activeSurvey.value.id,
      responseId: row.id,
      isInvalid: nextInvalid,
    });
    row.flaggedInvalid = nextInvalid;
    row.isInvalid = nextInvalid;
  } catch (err) {
    toast.error(formatWorkspaceError(err, "更新样本有效性失败"));
  }
}

function formatAnswer(val: unknown): string {
  if (val === null || val === undefined) return "—";
  if (Array.isArray(val)) return val.join(", ");
  return String(val);
}

function escapeCsvCell(value: string): string {
  if (/[",\r\n]/.test(value)) {
    return `"${value.replace(/"/g, '""')}"`;
  }
  return value;
}

function rowsToCsvText(rows: string[][]): string {
  return rows.map(row => row.map(cell => escapeCsvCell(cell ?? "")).join(",")).join("\r\n");
}

function parseCsvRows(raw: string): string[][] {
  const text = raw.replace(/^\uFEFF/, "");
  const out: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]!;
    if (inQuotes) {
      if (ch === '"') {
        if (text[i + 1] === '"') {
          field += '"';
          i++;
        } else {
          inQuotes = false;
        }
      } else {
        field += ch;
      }
    } else if (ch === '"') {
      inQuotes = true;
    } else if (ch === ",") {
      row.push(field);
      field = "";
    } else if (ch === "\r") {
      if (text[i + 1] === "\n") i++;
      row.push(field);
      out.push(row);
      row = [];
      field = "";
    } else if (ch === "\n") {
      row.push(field);
      out.push(row);
      row = [];
      field = "";
    } else {
      field += ch;
    }
  }
  if (field.length > 0 || row.length > 0) {
    row.push(field);
    out.push(row);
  }
  return out;
}

async function onImportCsvFile(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file) return;
  if (isDesktop && /\.(xlsx|xlsm|xltx|xlsb|xls|ods|tsv)$/i.test(file.name)) {
    if (file.size > 20 * 1024 * 1024) {
      toast.warning("导入的表格文件不能超过 20 MB");
      return;
    }
    parsingImportFile.value = true;
    try {
      const xlsxBase64 = await fileToBase64(file);
      const parsed = await importSurveyXlsx({ xlsxBase64, fileName: file.name });
      importCsvText.value = rowsToCsvText([parsed.headers, ...parsed.rows]);
      toast.success(`已解析工作表「${parsed.sheetName}」（${parsed.totalRows} 条样本），请确认后导入`);
    } catch (err) {
      toast.error(formatWorkspaceError(err, "解析表格文件失败"));
    } finally {
      parsingImportFile.value = false;
    }
    return;
  }
  importCsvText.value = await file.text();
}

async function submitImportCsv() {
  if (!activeSurvey.value || importingCsv.value || !importCsvText.value.trim()) return;
  importingCsv.value = true;
  try {
    const res = await importSurveyCsv({
      workspaceId: props.workspaceId,
      surveyId: activeSurvey.value.id,
      csvText: importCsvText.value,
    });
    importModalVisible.value = false;
    importCsvText.value = "";
    toast.success(`成功导入 ${res.importedCount} 条样本`);
    await loadResponses();
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导入样本失败"));
  } finally {
    importingCsv.value = false;
  }
}

async function submitExportCsv() {
  if (!activeSurvey.value || exportingCsv.value) return;
  exportingCsv.value = true;
  try {
    const { csv, fileName } = await exportSurveyCsv({
      workspaceId: props.workspaceId,
      surveyId: activeSurvey.value.id,
      ipMode: exportIpMode.value,
    });
    await saveFile(new Blob([csv], { type: "text/csv;charset=utf-8" }), fileName || `${activeSurvey.value.title}.csv`);
    exportModalVisible.value = false;
    toast.success("CSV 导出完成");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导出 CSV 失败"));
  } finally {
    exportingCsv.value = false;
  }
}

async function submitExportXlsx() {
  if (!activeSurvey.value || exportingXlsx.value) return;
  exportingXlsx.value = true;
  try {
    const survey = activeSurvey.value;
    const ipMode = exportIpMode.value;
    const { csv } = await exportSurveyCsv({
      workspaceId: props.workspaceId,
      surveyId: survey.id,
      ipMode,
    });
    const parsedRows = parseCsvRows(csv);
    const headerRow = parsedRows[0] ?? [];
    const colIdx = new Map<string, number>();
    headerRow.forEach((name, idx) => colIdx.set(name.trim(), idx));

    const includeIpColumn = ipMode !== "none";
    const fieldSpecs = survey.fields.map(f => ({
      id: f.id,
      label: f.label,
      fieldType: f.type,
      options: (f.options ?? []).map(o => o.label),
    }));

    const outRows: Array<Array<string | number | boolean | null>> = [];
    for (let r = 1; r < parsedRows.length; r++) {
      const cells = parsedRows[r]!;
      if (cells.length === 1 && !cells[0]?.trim()) continue;
      const cellAt = (name: string) => {
        const idx = colIdx.get(name);
        return idx === undefined ? "" : (cells[idx] ?? "");
      };
      const id = cellAt("id");
      const rawTs = Number(cellAt("submittedAt"));
      const submittedAt = Number.isFinite(rawTs) && rawTs > 0 ? formatTime(rawTs) : cellAt("submittedAt");
      const isInvalid = cellAt("flaggedInvalid").toLowerCase() === "true";
      const country = ipMode === "none" ? "" : cellAt("submitterCountry");
      const statusText = isInvalid ? "无效" : "有效";
      const regionStatus = country ? `${country} · ${statusText}` : statusText;

      const row: Array<string | number | boolean | null> = [id, submittedAt, regionStatus];
      if (includeIpColumn) {
        if (ipMode === "raw") {
          row.push(cellAt("submitterIp"));
        } else {
          const masked = cellAt("submitterIpMasked");
          const hash = cellAt("submitterIpHash");
          row.push([masked, hash ? hash.slice(0, 12) : ""].filter(Boolean).join(" / "));
        }
      }
      for (const field of survey.fields) {
        const rawVal = cellAt(field.id);
        if ((field.type === "number" || field.type === "rating") && rawVal.trim() !== "") {
          const num = Number(rawVal);
          row.push(Number.isFinite(num) ? num : rawVal);
        } else {
          row.push(rawVal || null);
        }
      }
      outRows.push(row);
    }

    const blob = await exportSurveyAsXlsx({
      title: survey.title,
      includeIpColumn,
      fields: fieldSpecs,
      rows: outRows,
    });
    const safeName = (survey.title || "survey").replace(/[\\/:*?"<>|]+/g, "_");
    await saveFile(blob, `${safeName}.xlsx`);
    exportModalVisible.value = false;
    toast.success("Excel 调研工作簿导出完成（含原始样本与公式统计概览）");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导出 Excel 失败"));
  } finally {
    exportingXlsx.value = false;
  }
}

async function generateAiReport() {
  if (!activeSurvey.value || aiBusy.value) return;
  const model = modelChoices.value.find(m => m.modelId === selectedModelId.value) ?? modelChoices.value[0];
  if (!model) {
    toast.warning("请先在设置中配置可用 AI 模型");
    return;
  }
  aiBusy.value = true;
  reportMd.value = "";
  reportAbort?.abort();
  reportAbort = new AbortController();

  try {
    const { summary } = await getSurveySummary({
      workspaceId: props.workspaceId,
      surveyId: activeSurvey.value.id,
    });
    const normalized = normalizeSurveySummary(summary);
    summaryData.value = normalized;

    const prompt = [
      `请基于以下已剥离原始 IP 的用户调研统计数据，撰写一份结构化的中文 Markdown 调研洞察报告。`,
      `报告必须包含以下四个一级小节：`,
      `1. ## 核心结论`,
      `2. ## 定量分布统计表（使用标准 Markdown 表格呈现各题目统计与均值）`,
      `3. ## 高频痛点聚类`,
      `4. ## 代表性原话摘录`,
      ``,
      `调研结构化摘要 JSON：`,
      "```json",
      JSON.stringify(normalized, null, 2),
      "```",
    ].join("\n");

    // 协作空间没有本地工程：不带工程目标，按不在工程内的纯文本生成调用（只给主人页面）。
    const result = await ai.run(
      {
        model: {
          modelId: model.modelId,
          label: model.label,
          providerLabel: model.providerLabel,
          protocol: "openai-completions",
          streaming: model.streaming,
        },
        systemPrompt: "你是资深用户研究与数据分析师，只依据提供的匿名统计样本生成客观、可落地的中文调研洞察报告。",
        prompt,
        onEvent(event) {
          if (event.type === "text") reportMd.value += event.delta;
        },
      },
      reportAbort.signal,
    );
    if (!reportMd.value && result.text) reportMd.value = result.text;
    toast.success("调研洞察报告生成完成");
  } catch (err) {
    if (!reportAbort.signal.aborted) {
      toast.error(formatWorkspaceError(err, "生成调研洞察报告失败"));
    }
  } finally {
    aiBusy.value = false;
  }
}

function stopAiReport() {
  reportAbort?.abort();
  aiBusy.value = false;
}

async function saveReportAsDoc() {
  if (!activeSurvey.value || !reportMd.value.trim() || savingReport.value) return;
  savingReport.value = true;
  try {
    const { doc } = await createDoc({
      workspaceId: props.workspaceId,
      spaceId: activeSurvey.value.spaceId,
      docType: "report",
      title: `${activeSurvey.value.title} · AI 调研洞察报告`,
      contentMd: reportMd.value,
    });
    const { survey } = await upsertSurvey({
      workspaceId: props.workspaceId,
      id: activeSurvey.value.id,
      spaceId: activeSurvey.value.spaceId,
      title: activeSurvey.value.title,
      fields: activeSurvey.value.fields,
      linkedReportDocId: doc.id,
      expectedRevision: activeSurvey.value.revision,
    });
    const idx = surveys.value.findIndex(s => s.id === survey.id);
    if (idx >= 0) surveys.value.splice(idx, 1, survey);
    syncDraftFromSurvey(survey);
    toast.success("已保存为在线报告文档并关联至本调研");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "保存调研报告失败"));
  } finally {
    savingReport.value = false;
  }
}

function formatTime(ts: number): string {
  return new Date(ts).toLocaleString("zh-CN", { hour12: false });
}

onBeforeUnmount(() => {
  reportAbort?.abort();
});
</script>

<style scoped lang="scss">
.surveyView {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  height: 100%;
  min-width: 0;
  min-height: 0;
}

.moduleHeader {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  min-height: 36px;
  padding-bottom: var(--uiSpace4);
  flex-shrink: 0;
}

.headerStart {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.headerEnd {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  flex-shrink: 0;
}

.moduleTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-family: var(--uiFontDisplayFamily);
  font-size: var(--uiFontHeading);
  font-weight: 600;
  line-height: var(--uiLineHeading);
  letter-spacing: -0.018em;
}

.surveyPickerPill,
.modelPickerPill {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  max-width: 240px;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) { background: var(--uiFillStrong); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.surveyStatusDot {
  flex-shrink: 0;
  width: 7px;
  height: 7px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);

  &.open { background: var(--uiSuccessIcon); }
}

.surveyPickerTitle,
.modelPickerText {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.filterInput,
.textInput {
  box-sizing: border-box;
  width: 100%;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontBodySm);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);

  &::placeholder { color: var(--uiTextTertiary); }
  &:hover:not(:focus, :disabled) { background: var(--uiFillStrong); }
  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: none;
  }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.selectTrigger {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  width: 100%;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillStrong); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.tabSegmented {
  display: inline-flex;
  gap: var(--uiSpace2);
  padding: var(--uiSpace2);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
}

.segBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 28px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) { color: var(--uiTextPrimary); }

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-weight: 600;
    box-shadow: none;
  }

  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
}

.emptySurveyCard {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  padding: var(--uiSpace40) var(--uiSpace24);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  color: var(--uiTextSecondary);
  box-shadow: none;
  text-align: center;

  .emptyIconBox {
    display: grid;
    place-items: center;
    width: 60px;
    height: 60px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
  }

  h3 { margin: 0; color: var(--uiTextPrimary); font-size: var(--uiFontTitle); font-weight: 600; }
  p { max-width: 460px; margin: 0; font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); text-wrap: pretty; }
}

.designWorkspace {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 304px;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
}

.designMain,
.publishRail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
}

.designCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: none;

  h3 {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
  }
}

.publishCard {
  background: var(--uiBgSurface);
  box-shadow: none;
}

.twoCol {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace12);
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
}

.labelRow,
.cardHead {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.textareaInput {
  box-sizing: border-box;
  width: 100%;
  padding: var(--uiSpace10) var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: 1.6;
  resize: vertical;

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: none;
  }
}

.introPreviewBox {
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.fieldPalette {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.paletteChip {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  height: 26px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontCaption);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) { background: var(--uiFillStrong); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.fieldsEmpty {
  padding: var(--uiSpace24);
  color: var(--uiTextTertiary);
  text-align: center;
  font-size: var(--uiFontLabel);
}

.fieldList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.fieldItemCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.fieldItemTop {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
}

.fieldIndex {
  display: grid;
  place-items: center;
  width: 20px;
  height: 20px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  flex-shrink: 0;
}

.fieldTypeBadge {
  padding: 2px var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgElevated);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
}

.fieldTitleInput {
  flex: 1 1 200px;
}

.fieldOrderBtns {
  display: flex;
  gap: var(--uiSpace4);
}

.headerIconBtn {
  width: 32px;
  height: 32px;
}

.hiddenFileInput {
  display: none;
}

.coverEmpty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace4);
  min-height: 112px;
  padding: var(--uiSpace16);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &:disabled { opacity: 0.5; cursor: not-allowed; }
}

.coverEmptyTitle {
  font-size: var(--uiFontLabel);
  font-weight: 600;
}

.coverEmptyHint {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  text-align: center;
}

.coverPreview {
  position: relative;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  img {
    display: block;
    width: 100%;
    max-height: 200px;
    object-fit: cover;
  }
}

.coverActions {
  position: absolute;
  top: var(--uiSpace8);
  right: var(--uiSpace8);
  display: flex;
  gap: var(--uiSpace4);
}

.coverActionBtn {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: color-mix(in srgb, var(--uiBgElevated) 88%, transparent);
  color: var(--uiTextPrimary);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) { background: var(--uiBgElevated); }
  &.danger:hover:not(:disabled) { background: var(--uiDangerTint); color: var(--uiDangerIcon); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &:disabled { opacity: 0.5; cursor: not-allowed; }
}

.miniIconBtn {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &.danger:hover:not(:disabled) {
    background: var(--uiDangerTint);
    color: var(--uiDangerIcon);
  }

  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  &:disabled { opacity: 0.35; cursor: not-allowed; }
}

.fieldExtras {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.optionsWrap,
.rangeRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);

  .miniLabel,
  label {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .smallNum {
    width: 84px;
  }
}

.inlineCheck {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  &.muted { opacity: 0.45; }
  input { accent-color: var(--uiAccent); }
}

.offlineInfo {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg { flex-shrink: 0; margin-top: 1px; color: var(--uiInfoIcon); }
}

.shareUrlRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace6) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);

  .urlText {
    overflow: hidden;
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.mono {
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
}

.fullWidthBtn {
  width: 100%;
}

.responsesPanel,
.reportPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;
}

.responseToolbar,
.reportControlsCard {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  flex-shrink: 0;
}

.searchInputWrap {
  position: relative;
  flex: 1 1 220px;
  max-width: 340px;
  min-width: 180px;

  .searchIcon {
    position: absolute;
    top: 50%;
    left: var(--uiSpace10);
    transform: translateY(-50%);
    color: var(--uiTextTertiary);
    pointer-events: none;
  }

  .filterInput { padding-left: 30px; }
}

.toolbarEnd {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  margin-left: auto;
}

.tableCard {
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;
  overflow: auto;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: none;
}

.tableEmpty {
  padding: var(--uiSpace40);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontBodySm);
  text-align: center;
}

.respTable {
  width: max-content;
  min-width: 100%;
  border-collapse: collapse;
  font-size: var(--uiFontLabel);

  th,
  td {
    padding: var(--uiSpace10) var(--uiSpace12);
    border-bottom: 1px solid var(--uiBorderSubtle);
    text-align: left;
    vertical-align: top;
  }

  th {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--uiBgElevated);
    color: var(--uiTextSecondary);
    font-weight: 600;
    white-space: nowrap;
  }

  .invalidRow { opacity: 0.5; }

  .monoCell {
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums slashed-zero;
    white-space: nowrap;
  }

  .answerCell {
    max-width: 320px;
    overflow-wrap: anywhere;
  }
}

.validityPill {
  height: 22px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  font: inherit;
  font-size: var(--uiFontCaption);
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;

  &.valid { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
  &.invalid { background: var(--uiDangerTint); color: var(--uiDangerText); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
}

.reportControlLeft,
.reportControlRight {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
}

.summaryStatsCard {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
  flex-shrink: 0;
}

.statPill {
  padding: var(--uiSpace4) var(--uiSpace12);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgSurface);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  font-variant-numeric: tabular-nums;
  box-shadow: none;

  &.safe { background: var(--uiSuccessTint); color: var(--uiSuccessText); box-shadow: none; }
}

.reportPreviewCard {
  flex: 1 1 auto;
  min-height: 0;
  padding: var(--uiSpace24);
  overflow-y: auto;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: none;
}

.readingMeasure {
  max-width: 780px;
  margin: 0 auto;
}

.reportEmpty {
  padding: var(--uiSpace32);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontBodySm);
  text-align: center;
}

.proseHtml {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontProse);
  line-height: var(--uiLineProse);
  text-wrap: pretty;

  :deep(table) { width: 100%; border-collapse: collapse; margin: var(--uiSpace12) 0; display: block; overflow-x: auto; }
  :deep(th), :deep(td) { padding: var(--uiSpace6) var(--uiSpace10); border: 1px solid var(--uiBorderSubtle); }
}

.csvModalBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.exportDesc {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
}

.radioCard {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace10);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover { background: var(--uiFillDefault); }
  &.active { background: var(--uiFillDefault); box-shadow: none; }

  input { margin-top: 3px; accent-color: var(--uiAccent); }

  div {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);

    strong { font-size: var(--uiFontBodySm); color: var(--uiTextPrimary); }
    span { font-size: var(--uiFontCaption); color: var(--uiTextTertiary); }
  }
}

.attachmentPreviewLink {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--uiBrandText);
  font: inherit;
  text-decoration: underline;
  cursor: pointer;

  &:hover {
    opacity: 0.85;
  }
}

.modalFooterRow {
  display: flex;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);
}

// 页面布局：不分屏时按视口，分屏时按所在分区宽度（容器查询，docs/moduleSplitDesign.md §4.3）。
@media (max-width: 960px) {
  :where(:root:not(.moduleSplit)) {
    .designWorkspace,
    .twoCol {
      grid-template-columns: 1fr;
    }
  }
}

@container codaPane (max-width: 960px) {
  .designWorkspace,
  .twoCol {
    grid-template-columns: 1fr;
  }
}
</style>
