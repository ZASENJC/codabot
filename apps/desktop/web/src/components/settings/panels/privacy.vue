<template>
  <div class="privacy">
    <div class="settingRow">
      <div class="settingRowText">
        <span id="collectionTitle" class="settingRowTitle">匿名使用统计</span>
        <span class="settingRowDesc">统计不包含提示词、对话、文件内容、项目名称、路径、账号或密钥。</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="privacySettings.dataCollectionEnabled"
          aria-labelledby="collectionTitle"
          @change="value => settings.privacy = { ...privacySettings, dataCollectionEnabled: value === true }" />
      </div>
    </div>

    <div class="settingBlock">
      <div id="metricsTitle" class="settingSubTitle">统计内容</div>
      <dl class="metricList" aria-labelledby="metricsTitle">
        <div v-for="metric in metrics" :key="metric.label" class="settingRow metricRow">
          <dt class="settingRowTitle metricLabel">{{ metric.label }}</dt>
          <dd class="settingRowDesc metricValue">{{ metric.description }}</dd>
        </div>
      </dl>
    </div>

    <div class="settingBlock">
      <div id="anonymousIdTitle" class="settingSubTitle">匿名 ID</div>
      <code class="anonymousId" aria-labelledby="anonymousIdTitle">{{ privacySettings.anonymousId || "开启后自动生成" }}</code>
    </div>
  </div>
</template>

<script setup lang="ts">
import { translate } from "@coda/i18n/vue";

import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { privacySettings, settings } from "@/stores/settings";

const metrics = [
  { get label() { return translate("使用与回访"); }, get description() { return translate("随机匿名标识、访问次数与时间"); } },
  { get label() { return translate("使用活跃"); }, get description() { return translate("使用时长和交互次数，不含输入内容"); } },
  { get label() { return translate("运行环境"); }, get description() { return translate("软件版本、桌面/网页/手机端、系统、浏览器和语言"); } },
  { get label() { return translate("功能使用"); }, get description() { return translate("Coda、首页、工作台画布与文档的打开次数"); } },
  { get label() { return translate("使用规模"); }, get description() { return translate("项目数量，当前画布的节点与连线数量及节点类型"); } },
  { get label() { return translate("Agent 使用"); }, get description() { return translate("Coda 与 Work 的发送次数、完成情况和耗时"); } },
];
</script>

<style lang="scss" scoped>
.privacy {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .metricList {
    display: flex;
    flex-direction: column;
    min-width: 0;
    margin: 0;

    .metricRow {
      justify-content: space-between;
      min-height: 44px;
      padding: var(--uiSpace8) 0;

      .metricLabel {
        flex-shrink: 0;
      }

      .metricValue {
        margin: 0;
        text-align: right;
      }
    }
  }

  .anonymousId {
    display: block;
    margin-top: var(--uiSpace4);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    overflow-wrap: anywhere;
    user-select: text;
  }

  @media (max-width: 640px) {
    .metricList .metricRow {
      flex-direction: column;
      align-items: flex-start;
      gap: var(--uiSpace2);

      .metricValue {
        text-align: left;
      }
    }
  }
}
</style>
