<template>
  <!-- 极简建筑矢量插画与微缩窗口图谱（零圆球/泡泡、无多余细线，自适应深浅双模式） -->
  <div class="guideArt" :class="variant" aria-hidden="true">
    <!-- 01 四产品家族建筑拓扑（精确 3 列栅格，连线与胶囊中心严丝合缝） -->
    <figure v-if="variant === 'family'" class="familyDiagram">
      <div class="coreNode">
        <span class="coreMark"><botAvatar neutral :size="26" /></span>
        <span class="nodeCaption">
          <strong>Coda Bot</strong>
          <span>KERNEL · CORE</span>
        </span>
      </div>

      <svg class="wireConnector" viewBox="0 0 48 156" fill="none" preserveAspectRatio="none">
        <path class="signal activeSignal" d="M2 78 C 22 78, 24 20, 46 20" />
        <path class="signal" d="M2 78 L 46 78" />
        <path class="signal" d="M2 78 C 22 78, 24 136, 46 136" />
        <rect class="anchorMark" x="0" y="75" width="5" height="6" rx="1.2" />
        <rect class="endMark activeEnd" x="43" y="17.5" width="5" height="5" rx="1.2" />
        <rect class="endMark" x="43" y="75.5" width="5" height="5" rx="1.2" />
        <rect class="endMark" x="43" y="133.5" width="5" height="5" rx="1.2" />
      </svg>

      <div class="branchStack">
        <div class="branchPill">
          <workMark :size="18" />
          <span class="branchTitle">Work</span>
          <span class="branchTag">画布 · 协作</span>
        </div>
        <div class="branchPill">
          <harnessMark :size="18" />
          <span class="branchTitle">Harness</span>
          <span class="branchTag">编程 · Diff</span>
        </div>
        <div class="branchPill">
          <scienceMark :size="18" />
          <span class="branchTitle">Science</span>
          <span class="branchTag">文献 · 圆桌</span>
        </div>
      </div>
    </figure>

    <!-- 02 Coda Bot 微缩工作流图谱 -->
    <figure v-else-if="variant === 'bot'" class="showcaseBox botShowcase">
      <div class="miniUserMsg">把秋季文案做成海报，截图按月归档</div>
      <div class="miniToolLine">
        <span class="miniSquareCheck" />
        <span>已归档 18 张 · 生成 3 张海报</span>
      </div>
      <div class="miniPosterGrid">
        <svg viewBox="0 0 84 62" fill="none" class="miniPoster">
          <rect width="84" height="62" rx="6" class="posterLightBg" />
          <path d="M16 50 L40 16 L64 50 Z" fill="var(--uiTextPrimary)" />
          <rect x="52" y="14" width="16" height="16" rx="3" fill="var(--uiBrand)" />
        </svg>
        <svg viewBox="0 0 84 62" fill="none" class="miniPoster">
          <rect width="84" height="62" rx="6" class="posterInkBg" />
          <path d="M14 48 H70" stroke="#F4F6F8" stroke-width="2" />
          <path d="M24 44 L42 18 L60 44 Z" fill="var(--uiBrand)" />
          <rect x="24" y="14" width="8" height="8" rx="1.5" fill="#F4F6F8" />
        </svg>
        <svg viewBox="0 0 84 62" fill="none" class="miniPoster">
          <rect width="84" height="62" rx="6" class="posterTintBg" />
          <rect x="16" y="14" width="22" height="34" rx="2" fill="var(--uiTextPrimary)" />
          <rect x="44" y="14" width="24" height="14" rx="2" fill="var(--uiBrand)" />
          <path d="M44 36 H68 M44 43 H60" stroke="var(--uiTextSecondary)" stroke-width="2" stroke-linecap="round" />
        </svg>
      </div>
      <div class="miniDockRow">
        <div class="miniDockCard active">
          <span class="cardHead">
            <span class="cardSwatch" />
            <span class="cardName">主助手</span>
          </span>
          <span class="cardMeta">群聊统筹</span>
        </div>
        <div class="miniDockCard">
          <span class="cardHead">
            <span class="cardSwatch" />
            <span class="cardName">视觉设计</span>
          </span>
          <span class="cardMeta">海报目录</span>
        </div>
        <div class="miniDockCard">
          <span class="cardHead">
            <span class="cardSwatch" />
            <span class="cardName">文件归档</span>
          </span>
          <span class="cardMeta">归档记忆</span>
        </div>
      </div>
    </figure>

    <!-- 03a Coda for Work 节点画布图谱 -->
    <figure v-else-if="variant === 'workCanvas'" class="showcaseBox canvasShowcase">
      <svg class="miniCanvasSvg" viewBox="0 0 300 176" fill="none">
        <path class="wireLine" d="M88 52 C 110 52, 108 88, 128 88" />
        <path class="wireLine brandWire" d="M204 88 C 222 88, 222 44, 240 44" />
        <path class="wireLine" d="M204 88 C 222 88, 222 130, 240 130" />

        <!-- 文本节点 -->
        <rect x="10" y="24" width="78" height="56" rx="8" class="nodeRect" />
        <rect x="18" y="33" width="24" height="10" rx="3" fill="var(--uiFillDefault)" />
        <path d="M18 52 H74 M18 60 H62 M18 68 H52" stroke="var(--uiTextTertiary)" stroke-width="2" stroke-linecap="round" />

        <!-- 图像生成节点 -->
        <rect x="128" y="48" width="76" height="80" rx="8" class="nodeRect highlightNode" />
        <rect x="136" y="57" width="28" height="10" rx="3" fill="var(--uiBrandTint)" />
        <rect x="136" y="74" width="60" height="44" rx="5" fill="var(--uiFillSubtle)" />
        <path d="M144 110 L164 82 L184 110 Z" fill="var(--uiTextPrimary)" />
        <rect x="174" y="80" width="12" height="12" rx="2" fill="var(--uiBrand)" />

        <!-- 视频分支 -->
        <rect x="240" y="18" width="52" height="52" rx="8" class="nodeRect" />
        <rect x="247" y="27" width="38" height="20" rx="4" fill="var(--uiFillDefault)" />
        <path d="M261 33 L269 37 L261 41 Z" fill="var(--uiBrand)" />
        <path d="M248 56 H280" stroke="var(--uiTextTertiary)" stroke-width="2" stroke-linecap="round" />

        <!-- 配乐分支 -->
        <rect x="240" y="104" width="52" height="52" rx="8" class="nodeRect" />
        <path
          d="M248 130 H255 L259 120 L264 140 L269 124 L274 134 L279 130 H284"
          stroke="var(--uiBrand)"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round" />
        <path d="M248 144 H276" stroke="var(--uiTextTertiary)" stroke-width="2" stroke-linecap="round" />
      </svg>
    </figure>

    <!-- 03b Coda for Work 协作空间图谱 -->
    <figure v-else-if="variant === 'workCollab'" class="showcaseBox collabShowcase">
      <div class="collabMiniHead">
        <span class="collabSpaceName">Q4 品牌协作空间</span>
        <span class="collabModeTag">Worker · v12</span>
      </div>
      <div class="collabMiniCols">
        <div class="miniKanbanCol">
          <span class="colLabel">待办</span>
          <div class="miniTaskCard">主视觉定稿</div>
          <div class="miniTaskCard">KV 分镜脚本</div>
        </div>
        <div class="miniKanbanCol">
          <span class="colLabel">进行中</span>
          <div class="miniTaskCard focusCard">Worker 节点发布</div>
          <div class="miniTaskCard">音频混缩导出</div>
        </div>
        <div class="miniKanbanCol">
          <span class="colLabel">已归档</span>
          <div class="miniTaskCard doneCard">文案终审定版</div>
        </div>
      </div>
      <div class="collabMiniDoc">
        <span class="docBadge">LOCKED · REV 12</span>
        <span>brandSpec.md — 版本锁协同就绪</span>
      </div>
    </figure>

    <!-- 04 Coda Harness 紧凑代码与 Diff 图谱 -->
    <figure v-else-if="variant === 'harness'" class="showcaseBox harnessShowcase">
      <div class="timelineRow">
        <span class="stepNode" />
        <span class="timelineText">read review.rs · edit policy · test</span>
        <span class="timelineCost">1.2s</span>
      </div>
      <div class="miniDiffBlock">
        <div class="diffHeader">src/review.rs</div>
        <div class="diffLine del"><span>-</span><span>pub fn review_mode() -> Mode { Mode::Prompt }</span></div>
        <div class="diffLine add"><span>+</span><span>pub fn review_mode(p: Policy) -> Decision {</span></div>
        <div class="diffLine add"><span>+</span><span>  p.evaluate_command(target)</span></div>
        <div class="diffLine add"><span>+</span><span>}</span></div>
      </div>
      <div class="miniTerminal">
        <span class="termPrompt">$ cargo test -p coda-core</span>
        <span class="termBadge">exit 0</span>
      </div>
    </figure>

    <!-- 05 Coda for Science 编辑部手稿与科研折线图谱 -->
    <figure v-else-if="variant === 'science'" class="showcaseBox scienceShowcase">
      <div class="scienceQuoteBlock">
        <span class="quoteTag">ROUNDTABLE CONSENSUS</span>
        <p class="serifExcerpt">基于三组对照与 48 篇 Zotero 文献核验，异步批处理在 p &lt; 0.01 下显著收敛。</p>
      </div>
      <div class="sciencePlotBlock">
        <svg viewBox="0 0 264 92" fill="none" class="plotSvg">
          <line x1="24" y1="14" x2="24" y2="76" stroke="var(--uiBorderSubtle)" stroke-width="1" />
          <line x1="24" y1="76" x2="252" y2="76" stroke="var(--uiBorderSubtle)" stroke-width="1" />
          <line x1="24" y1="45" x2="252" y2="45" stroke="var(--uiBorderSubtle)" stroke-dasharray="3 3" stroke-width="1" />
          <polyline
            points="32,68 86,58 140,42 194,27 244,18"
            stroke="var(--uiBrand)"
            stroke-width="2"
            stroke-linecap="round"
            stroke-linejoin="round" />
          <polyline
            points="32,71 86,64 140,56 194,48 244,41"
            stroke="var(--uiTextTertiary)"
            stroke-width="1.5"
            stroke-dasharray="4 3" />
          <rect x="83" y="55" width="6" height="6" rx="1.5" fill="var(--uiBrand)" />
          <rect x="137" y="39" width="6" height="6" rx="1.5" fill="var(--uiBrand)" />
          <rect x="191" y="24" width="6" height="6" rx="1.5" fill="var(--uiBrand)" />
          <rect x="241" y="15" width="6" height="6" rx="1.5" fill="var(--uiBrand)" />
        </svg>
        <div class="plotMeta">
          <code>sha256:8f3c…a91e</code>
          <span>三审通过 3/3</span>
        </div>
      </div>
    </figure>

    <!-- 06 安全审查网关 -->
    <figure v-else-if="variant === 'permission'" class="permissionDiagram">
      <svg class="gateSvg" viewBox="0 0 360 52" fill="none">
        <line class="rail" x1="16" y1="26" x2="150" y2="26" />
        <line class="rail accentRail" x1="210" y1="26" x2="344" y2="26" />
        <rect class="gateFrame" x="154" y="6" width="52" height="40" rx="10" />
        <path class="shieldStroke" d="M180 14 L189.5 18 V26 C189.5 31.6 185.3 36.1 180 38.2 C174.7 36.1 170.5 31.6 170.5 26 V18 L180 14 Z" />
        <path class="checkStroke" d="M176 26.2 L178.8 29 L184.5 23.2" />
      </svg>
      <div class="gateLabels">
        <span>工具调用请求</span>
        <span class="gateMid">reviewToolCall()</span>
        <span>本机安全执行</span>
      </div>
    </figure>

    <!-- 07 终页产品家族印记 -->
    <figure v-else class="finaleLockup">
      <span class="lockupMarks">
        <span class="coreFrame"><botAvatar neutral :size="24" /></span>
        <workMark :size="20" />
        <harnessMark :size="20" />
        <scienceMark :size="20" />
      </span>
    </figure>
  </div>
</template>

<script setup lang="ts">
import botAvatar from "@/components/bot/botAvatar.vue";
import harnessMark from "@/components/bot/harnessMark.vue";
import scienceMark from "@/components/bot/scienceMark.vue";
import workMark from "@/components/bot/workMark.vue";

defineProps<{
  variant: "family" | "bot" | "workCanvas" | "workCollab" | "harness" | "science" | "permission" | "finale";
}>();
</script>

<style scoped lang="scss">
.guideArt {
  -webkit-user-select: none;
  user-select: none;

  figure {
    margin: 0;
  }

  .familyDiagram {
    display: grid;
    grid-template-columns: auto 48px minmax(0, 1fr);
    align-items: center;
    padding: var(--uiSpace8) 0;

    .coreNode {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace10);
      padding: var(--uiSpace12) var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgSurface);
      box-shadow: none;

      .coreMark {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 34px;
        height: 34px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);
      }

      .nodeCaption {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);

        strong {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 600;
          line-height: 16px;
          white-space: nowrap;
        }

        span {
          color: var(--uiBrandText);
          font-family: var(--uiFontMono);
          font-size: 10px;
          font-weight: 600;
          letter-spacing: 0.06em;
          line-height: 12px;
          white-space: nowrap;
        }
      }
    }

    .wireConnector {
      display: block;
      width: 48px;
      height: 156px;

      .signal {
        stroke: var(--uiBorderControl);
        stroke-width: 1.5;
      }

      .activeSignal {
        stroke: var(--uiBrand);
      }

      .anchorMark {
        fill: var(--uiBrand);
      }

      .endMark {
        fill: var(--uiTextTertiary);

        &.activeEnd {
          fill: var(--uiBrand);
        }
      }
    }

    .branchStack {
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      height: 156px;

      .branchPill {
        box-sizing: border-box;
        display: grid;
        grid-template-columns: auto auto 1fr;
        align-items: center;
        gap: var(--uiSpace8);
        height: 40px;
        padding: 0 var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgSurface);
        box-shadow: none;
      }

      .branchTitle {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        font-weight: 600;
        white-space: nowrap;
      }

      .branchTag {
        justify-self: end;
        color: var(--uiTextTertiary);
        font-size: 11px;
        white-space: nowrap;
      }
    }
  }

  // 02–05 窗内微缩示例底座（适配毛玻璃弹窗半透层次）
  .showcaseBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: color-mix(in oklch, var(--uiBgCanvas) 74%, transparent);
    box-shadow: none;
  }

  .botShowcase {
    .miniUserMsg {
      align-self: flex-end;
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: 11px;
      line-height: 1.55;
    }

    .miniToolLine {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      color: var(--uiTextSecondary);
      font-size: 11px;

      .miniSquareCheck {
        width: 8px;
        height: 8px;
        border-radius: 2px;
        background: var(--uiSuccessIcon);
      }
    }

    .miniPosterGrid {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: var(--uiSpace10);

      .miniPoster {
        display: block;
        width: 100%;
        height: auto;
        border-radius: 6px;
        box-shadow: none;
      }

      .posterLightBg { fill: var(--uiBgSurface); }
      .posterInkBg { fill: #14171D; }
      .posterTintBg { fill: var(--uiFillSubtle); }
    }

    .miniDockRow {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: var(--uiSpace8);
      padding-top: var(--uiSpace4);

      .miniDockCard {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);
        min-width: 0;
        padding: var(--uiSpace6) var(--uiSpace8);
        border-radius: 6px;
        background: var(--uiFillSubtle);
        pointer-events: none;

        .cardHead {
          display: flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;

          .cardSwatch {
            flex-shrink: 0;
            width: 6px;
            height: 6px;
            border-radius: 2px;
            background: var(--uiTextTertiary);
          }

          .cardName {
            overflow: hidden;
            color: var(--uiTextSecondary);
            font-size: 10.5px;
            font-weight: 500;
            line-height: 1.3;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .cardMeta {
          overflow: hidden;
          color: var(--uiTextTertiary);
          font-size: 10px;
          line-height: 1.3;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        &.active {
          background: var(--uiBgSurface);

          .cardHead {
            .cardSwatch {
              background: var(--uiBrand);
            }

            .cardName {
              color: var(--uiTextPrimary);
              font-weight: 600;
            }
          }
        }
      }
    }
  }

  .canvasShowcase {
    padding: var(--uiSpace8);

    .miniCanvasSvg {
      display: block;
      width: 100%;
      height: auto;
    }

    .wireLine {
      stroke: var(--uiBorderControl);
      stroke-width: 1.6;

      &.brandWire {
        stroke: var(--uiBrand);
      }
    }

    .nodeRect {
      fill: var(--uiBgSurface);
      stroke: var(--uiBorderSubtle);
      stroke-width: 1;

      &.highlightNode {
        stroke: color-mix(in oklch, var(--uiBrand) 45%, var(--uiBorderSubtle));
      }
    }
  }

  .collabShowcase {
    .collabMiniHead {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .collabSpaceName {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        font-weight: 600;
      }

      .collabModeTag {
        padding: 2px 7px;
        border-radius: 4px;
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-family: var(--uiFontMono);
        font-size: 10px;
        font-weight: 600;
      }
    }

    .collabMiniCols {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: var(--uiSpace8);

      .miniKanbanCol {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        padding: var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);
      }

      .colLabel {
        color: var(--uiTextTertiary);
        font-size: 10px;
        font-weight: 600;
      }

      .miniTaskCard {
        padding: var(--uiSpace6) var(--uiSpace8);
        border-radius: 4px;
        background: var(--uiBgSurface);
        box-shadow: none;
        color: var(--uiTextSecondary);
        font-size: 10.5px;
        line-height: 1.45;

        &.focusCard {
          color: var(--uiTextPrimary);
          font-weight: 500;
        }

        &.doneCard {
          color: var(--uiTextTertiary);
        }
      }
    }

    .collabMiniDoc {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgSurface);
      box-shadow: none;
      color: var(--uiTextSecondary);
      font-size: 11px;

      .docBadge {
        flex-shrink: 0;
        padding: 1px 5px;
        border-radius: 3px;
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);
        font-family: var(--uiFontMono);
        font-size: 9.5px;
        font-weight: 600;
      }
    }
  }

  .harnessShowcase {
    .timelineRow {
      display: grid;
      grid-template-columns: auto 1fr auto;
      align-items: center;
      gap: var(--uiSpace8);
      color: var(--uiTextSecondary);
      font-family: var(--uiFontMono);
      font-size: 11px;

      .stepNode {
        width: 7px;
        height: 7px;
        border-radius: 2px;
        background: var(--uiBrand);
      }

      .timelineText {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .timelineCost {
        color: var(--uiTextTertiary);
        font-variant-numeric: tabular-nums;
      }
    }

    .miniDiffBlock {
      overflow: hidden;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgSurface);
      box-shadow: none;
      font-family: var(--uiFontMono);
      font-size: 10.5px;
      line-height: 20px;

      .diffHeader {
        padding: var(--uiSpace4) var(--uiSpace10);
        background: var(--uiFillSubtle);
        color: var(--uiTextTertiary);
        font-size: 10px;
      }

      .diffLine {
        display: grid;
        grid-template-columns: 14px minmax(0, 1fr);
        padding: var(--uiSpace2) var(--uiSpace10);
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;

        &.del {
          background: var(--uiDiffDelTint);
          color: var(--uiDiffDelText);
        }

        &.add {
          background: var(--uiDiffAddTint);
          color: var(--uiDiffAddText);
        }
      }
    }

    .miniTerminal {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusSm);
      background: var(--uiTerminalBg);
      box-shadow: none;
      font-family: var(--uiFontMono);
      font-size: 11px;

      .termPrompt {
        color: var(--uiTextSecondary);
      }

      .termBadge {
        padding: 1px 6px;
        border-radius: 4px;
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);
        font-size: 10px;
        font-weight: 600;
      }
    }
  }

  .scienceShowcase {
    .scienceQuoteBlock {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
      padding: var(--uiSpace12) var(--uiSpace16);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgSurface);
      box-shadow: none;

      .quoteTag {
        color: var(--uiBrandText);
        font-family: var(--uiFontMono);
        font-size: 9.5px;
        font-weight: 600;
        letter-spacing: 0.06em;
      }

      .serifExcerpt {
        margin: 0;
        color: var(--uiTextPrimary);
        font-family: var(--uiFontSerif);
        font-size: 12px;
        line-height: 1.7;
      }
    }

    .sciencePlotBlock {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgSurface);
      box-shadow: none;

      .plotSvg {
        display: block;
        width: 100%;
        height: auto;
      }

      .plotMeta {
        display: flex;
        align-items: center;
        justify-content: space-between;
        color: var(--uiTextTertiary);
        font-size: 10px;

        code {
          font-family: var(--uiFontMono);
          color: var(--uiTextSecondary);
        }
      }
    }
  }

  .permissionDiagram {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: var(--uiSpace8) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .gateSvg {
      display: block;
      width: 100%;
      max-width: 280px;
      height: auto;
      margin: 0 auto;

      .rail {
        stroke: var(--uiBorderControl);
        stroke-width: 1.6;
        stroke-dasharray: 4 4;
      }

      .accentRail {
        stroke: var(--uiBrand);
        stroke-dasharray: none;
      }

      .gateFrame {
        fill: var(--uiBgSurface);
        stroke: var(--uiBorderControl);
        stroke-width: 1.4;
      }

      .shieldStroke {
        fill: var(--uiBrandTint);
        stroke: var(--uiBrand);
        stroke-width: 1.8;
        stroke-linejoin: round;
      }

      .checkStroke {
        stroke: var(--uiBrand);
        stroke-width: 1.8;
        stroke-linecap: round;
        stroke-linejoin: round;
      }
    }

    .gateLabels {
      display: grid;
      grid-template-columns: 1fr auto 1fr;
      align-items: center;
      color: var(--uiTextTertiary);
      font-size: 10.5px;
      text-align: center;
      white-space: nowrap;

      .gateMid {
        padding: 0 var(--uiSpace6);
        color: var(--uiBrandText);
        font-family: var(--uiFontMono);
        font-size: 10.5px;
        font-weight: 600;
      }
    }
  }

  .finaleLockup {
    display: inline-flex;
    align-items: center;

    .lockupMarks {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace12);
      padding: var(--uiSpace6) var(--uiSpace12);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgSurface);
      box-shadow: none;
    }

    .coreFrame {
      display: inline-flex;
      align-items: center;
    }
  }
}
</style>
