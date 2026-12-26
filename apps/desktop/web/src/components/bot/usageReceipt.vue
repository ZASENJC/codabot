<template>
  <article class="usageReceipt uiPaperSurface" :aria-labelledby="titleId">
    <button type="button" class="closeButton" aria-label="收起小票" title="收起" @click="emit('close')">
      <icon-x :size="16" aria-hidden="true" />
    </button>
    <div class="receiptScroll" tabindex="0" aria-label="小票内容">
      <header class="receiptHead">
        <p class="store">{{ view.store }}</p>
        <h2 :id="titleId" class="title">{{ view.title }}</h2>
        <dl class="meta">
          <div v-for="[label, value] in view.meta" :key="label"><dt>{{ label }}</dt><dd>{{ value }}</dd></div>
        </dl>
      </header>
      <p class="columns" aria-hidden="true"><span>{{ view.columns[0] }}</span><span>{{ view.columns[1] }}</span></p>
      <section v-for="vendor in view.vendors" :key="vendor.name" class="vendor" :aria-label="vendor.name">
        <h3 class="vendorName">{{ vendor.name }}</h3>
        <ul class="items">
          <li v-for="item in vendor.items" :key="item.key" class="item">
            <span class="itemName">{{ item.name }}</span>
            <span class="itemQuantity">{{ item.quantity }}</span>
            <span class="itemAmount">{{ item.amount }}</span>
            <span class="itemDetail">{{ item.detail }}</span>
          </li>
        </ul>
        <p class="subtotal"><span>{{ vendor.subtotal[0] }}</span><span>{{ vendor.subtotal[1] }}</span></p>
      </section>
      <dl class="totals">
        <div v-for="[label, value] in view.totals" :key="label"><dt>{{ label }}</dt><dd>{{ value }}</dd></div>
      </dl>
      <p class="due"><span>{{ view.due[0] }}</span><strong>{{ view.due[1] }}</strong></p>
      <p v-for="note in view.notes" :key="note" class="note">{{ note }}</p>
      <p class="pointsNote">{{ view.pointsNote }}</p>
      <footer class="receiptFoot">
        <p class="thanks">{{ view.thanks }}</p>
        <span class="barcode" aria-hidden="true" />
        <p class="serial">{{ view.serial }}</p>
      </footer>
    </div>
  </article>
</template>

<script setup lang="ts">
import { useId } from "vue";
import { IconX } from "@tabler/icons-vue";
import type { ReceiptView } from "./receiptView";

// 单日文本模型用量：白纸黑字（不随主题变化），按厂商分组列出请求次数、Token 与估价。
// 内容来自 receiptView，分享图按同一份内容重画。加 torn 类表示已从打印口撕下，下沿也是锯齿。
const { view } = defineProps<{ view: ReceiptView }>();
const emit = defineEmits<{ close: [] }>();
const titleId = useId();
</script>

<style scoped lang="scss">
.usageReceipt {
  --paper: var(--uiBgFixedWhite);
  --tooth: 6px;
  position: relative;
  width: min(320px, 100%);
  background: var(--paper);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-variant-numeric: tabular-nums;

  // 上沿是上一张撕下留下的锯齿；下沿连着打印口，撕下（torn）后也是锯齿。
  &::before {
    content: "";
    position: absolute;
    top: calc(var(--tooth) * -1);
    right: 0;
    left: 0;
    height: var(--tooth);
    background: conic-gradient(from 135deg at top, var(--paper) 90deg, transparent 0) 0 0 / calc(var(--tooth) * 2) 100% repeat-x;
  }

  &.torn::after {
    content: "";
    position: absolute;
    right: 0;
    bottom: calc(var(--tooth) * -1);
    left: 0;
    height: var(--tooth);
    background: conic-gradient(from -45deg at bottom, var(--paper) 90deg, transparent 0) 0 0 / calc(var(--tooth) * 2) 100% repeat-x;
  }

  .closeButton {
    position: absolute;
    top: var(--uiSpace6);
    right: var(--uiSpace6);
    z-index: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  }

  .receiptScroll {
    // 可视高度给下方留出 --receiptReserve（打印口里留给打印口，居中时留给分享按钮与说明），内容多时在纸里滚动。
    max-height: min(720px, calc(var(--appHeight) - var(--windowInsetTop) - var(--receiptReserve, 160px)));
    padding: var(--uiSpace20) var(--uiSpace20) var(--uiSpace16);
    overflow-y: auto;
    outline: none;
    scrollbar-width: thin;

    html[data-linux="1"] & {
      &::-webkit-scrollbar {
        width: 5px;
        height: 5px;
      }

      &::-webkit-scrollbar-track {
        background: transparent;
      }

      &::-webkit-scrollbar-thumb {
        border-radius: var(--uiRadiusFull);
        background: var(--uiBorderControl);

        &:hover {
          background: var(--uiTextTertiary);
        }
      }
    }

    &:focus-visible { background: var(--uiFillSubtle); }
  }

  p, h2, h3, dl, dd, ul { margin: 0; padding: 0; }

  .receiptHead {
    display: grid;
    gap: var(--uiSpace4);
    padding-bottom: var(--uiSpace12);
    text-align: center;

    .store {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      letter-spacing: 0.3em;
    }

    .title {
      font-size: var(--uiFontTitleSm);
      line-height: var(--uiLineTitleSm);
      font-weight: 600;
      letter-spacing: 0.1em;
    }

    .meta {
      display: grid;
      gap: var(--uiSpace2);
      margin-top: var(--uiSpace8);
      color: var(--uiTextSecondary);
      text-align: left;

      div { display: flex; justify-content: space-between; gap: var(--uiSpace8); }
    }
  }

  // 小票的虚线分隔是纸面印刷的一部分，不是组件外框。
  .columns, .vendor, .totals, .due, .receiptFoot { border-top: 1px dashed var(--uiBorderControl); }

  .columns {
    display: flex;
    justify-content: space-between;
    padding: var(--uiSpace6) 0;
    color: var(--uiTextTertiary);
  }

  .vendor {
    padding: var(--uiSpace8) 0;

    .vendorName { font-size: inherit; font-weight: 600; }

    .items { list-style: none; }

    .item {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      column-gap: var(--uiSpace8);
      padding-top: var(--uiSpace6);

      .itemName { grid-column: 1 / -1; overflow-wrap: anywhere; }
      .itemQuantity { padding-left: var(--uiSpace12); color: var(--uiTextSecondary); }
      .itemAmount { text-align: right; }

      .itemDetail {
        grid-column: 1 / -1;
        padding-left: var(--uiSpace12);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }
    }

    .subtotal {
      display: flex;
      justify-content: space-between;
      gap: var(--uiSpace8);
      margin-top: var(--uiSpace6);
      color: var(--uiTextSecondary);

      span:last-child { white-space: nowrap; }
    }
  }

  .totals {
    display: grid;
    gap: var(--uiSpace2);
    padding: var(--uiSpace8) 0;

    div { display: flex; justify-content: space-between; gap: var(--uiSpace8); }
    dt { color: var(--uiTextSecondary); }
  }

  .due {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) 0 var(--uiSpace6);
    border-top-style: double;
    border-top-width: 3px;

    strong {
      font-size: var(--uiFontTitleSm);
      line-height: var(--uiLineTitleSm);
      font-weight: 600;
    }
  }

  .note, .pointsNote {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .pointsNote { margin-top: var(--uiSpace6); text-align: right; }

  .receiptFoot {
    display: grid;
    justify-items: center;
    gap: var(--uiSpace6);
    margin-top: var(--uiSpace12);
    padding-top: var(--uiSpace12);

    .thanks { letter-spacing: 0.1em; }

    .barcode {
      width: 72%;
      height: 36px;
      background: repeating-linear-gradient(90deg,
        var(--uiTextPrimary) 0 2px, transparent 2px 3px, var(--uiTextPrimary) 3px 4px, transparent 4px 7px,
        var(--uiTextPrimary) 7px 10px, transparent 10px 11px, var(--uiTextPrimary) 11px 12px, transparent 12px 15px);
    }

    .serial {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      letter-spacing: 0.15em;
    }
  }
}
</style>
