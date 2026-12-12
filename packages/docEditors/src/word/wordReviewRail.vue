<template>
  <div class="wordReviewRail">
    <div class="railTabs" role="tablist">
      <button type="button" role="tab" class="railTab" :class="{ active: tab === 'outline' }" @click="tab = 'outline'">大纲</button>
      <button type="button" role="tab" class="railTab" :class="{ active: tab === 'revisions' }" @click="tab = 'revisions'">
        修订 ({{ revisions.length }})
      </button>
      <button type="button" role="tab" class="railTab" :class="{ active: tab === 'comments' }" @click="tab = 'comments'">
        批注 ({{ comments.length }})
      </button>
    </div>

    <div v-if="tab === 'outline'" class="railBody">
      <ul v-if="outline.length" class="outlineList">
        <li v-for="item in outline" :key="item.blockId">
          <button
            type="button"
            class="outlineItem"
            :style="{ paddingLeft: `${(item.level - 1) * 12 + 8}px` }"
            @click="emit('jumpToBlock', item.blockId)"
          >
            {{ item.title }}
          </button>
        </li>
      </ul>
      <p v-else class="railEmpty">文档暂无标题大纲</p>
    </div>

    <div v-else-if="tab === 'revisions'" class="railBody">
      <button v-if="codaCount || codaOnly" type="button" class="authorFilter" :aria-pressed="codaOnly"
        @click="codaOnly = !codaOnly">
        {{ codaOnly ? "查看全部修订" : `只看 Coda 署名（${codaCount}）` }}
      </button>
      <div v-if="!readOnly && revisions.length && !codaOnly" class="bulkActions">
        <button type="button" class="miniBtn accept" @click="emit('resolveAllRevisions', 'accept')">全部接受</button>
        <button type="button" class="miniBtn reject" @click="emit('resolveAllRevisions', 'reject')">全部拒绝</button>
      </div>
      <ul v-if="visibleRevisions.length" class="revList">
        <li v-for="(rev, index) in visibleRevisions" :key="`${rev.revId}-${rev.blockId}-${index}`" class="revCard">
          <div class="revHead">
            <span class="revKind" :data-kind="rev.kind">{{ kindLabel(rev.kind) }}</span>
            <span class="revAuthor">{{ rev.author || "修订" }}</span>
          </div>
          <button type="button" class="revSummary" title="定位到正文段落" @click="emit('jumpToBlock', rev.blockId)">
            <del v-if="rev.kind === 'delete' && rev.summary">{{ rev.summary }}</del>
            <ins v-else-if="rev.kind === 'insert' && rev.summary">{{ rev.summary }}</ins>
            <span v-else>{{ rev.summary || "定位到正文段落" }}</span>
          </button>
          <div v-if="!readOnly" class="revActions">
            <button type="button" class="miniBtn accept" @click="emit('resolveRevision', rev.revId, 'accept')">接受</button>
            <button type="button" class="miniBtn reject" @click="emit('resolveRevision', rev.revId, 'reject')">拒绝</button>
          </div>
        </li>
      </ul>
      <p v-else class="railEmpty">{{ codaOnly ? "已无 Coda 署名的待处理修订" : "当前无待处理修订" }}</p>
    </div>

    <div v-else class="railBody">
      <div v-if="!readOnly" class="newCommentBox">
        <textarea
          v-model="newCommentText"
          class="commentInput"
          rows="2"
          placeholder="为当前光标段落添加批注…"
        />
        <button
          type="button"
          class="miniBtn primary"
          :disabled="!newCommentText.trim()"
          @click="submitNewComment"
        >
          添加批注
        </button>
      </div>
      <ul v-if="comments.length" class="commentList">
        <li v-for="thread in comments" :key="thread.id" class="commentCard" :class="{ resolved: thread.resolved }">
          <div class="commentHead">
            <strong>{{ thread.root.author || "批注" }}</strong>
            <button
              v-if="!readOnly"
              type="button"
              class="miniBtn"
              @click="emit('resolveComment', thread.id, !thread.resolved)"
            >
              {{ thread.resolved ? "重新打开" : "标为已解决" }}
            </button>
          </div>
          <p class="commentBody" @click="thread.anchorBlockId && emit('jumpToBlock', thread.anchorBlockId)">
            {{ thread.root.text }}
          </p>
          <div v-for="rep in thread.replies" :key="rep.id" class="replyItem">
            <strong>{{ rep.author || "回复" }}：</strong>{{ rep.text }}
          </div>
          <div v-if="!readOnly" class="replyComposer">
            <input
              v-model="replyDrafts[thread.id]"
              type="text"
              class="replyInput"
              placeholder="回复此批注…"
              @keydown.enter.prevent="submitReply(thread.id)"
            />
            <button type="button" class="miniBtn" :disabled="!(replyDrafts[thread.id] || '').trim()" @click="submitReply(thread.id)">回复</button>
          </div>
        </li>
      </ul>
      <p v-else class="railEmpty">暂无批注线程</p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import type { WordCommentThread, WordOutlineEntry, WordRevisionMeta } from "../types";

const props = defineProps<{
  readOnly: boolean;
  outline: WordOutlineEntry[];
  revisions: WordRevisionMeta[];
  comments: WordCommentThread[];
}>();

const emit = defineEmits<{
  jumpToBlock: [blockId: string];
  resolveRevision: [revId: number, action: "accept" | "reject"];
  resolveAllRevisions: [action: "accept" | "reject"];
  addComment: [text: string];
  replyComment: [commentId: number, text: string];
  resolveComment: [commentId: number, resolved: boolean];
}>();

const tab = ref<"outline" | "revisions" | "comments">("outline");
const codaOnly = ref(false);
const codaRevisions = computed(() => props.revisions.filter(rev => rev.author.trim() === "Coda"));
const codaCount = computed(() => codaRevisions.value.length);
const visibleRevisions = computed(() => codaOnly.value ? codaRevisions.value : props.revisions);
const newCommentText = ref("");
const replyDrafts = reactive<Record<number, string>>({});

function kindLabel(kind: WordRevisionMeta["kind"]): string {
  switch (kind) {
    case "insert": return "插入";
    case "delete": return "删除";
    case "format": return "格式修订";
    case "table": return "表格修订";
    case "move": return "移动修订";
  }
}

function submitNewComment() {
  const txt = newCommentText.value.trim();
  if (!txt) return;
  emit("addComment", txt);
  newCommentText.value = "";
}

function submitReply(commentId: number) {
  const txt = (replyDrafts[commentId] || "").trim();
  if (!txt) return;
  emit("replyComment", commentId, txt);
  replyDrafts[commentId] = "";
}
</script>

<style scoped lang="scss">
.wordReviewRail {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;

  .railTabs {
    display: flex;
    border-bottom: 1px solid var(--uiBorderSubtle);

    .railTab {
      flex: 1;
      height: 32px;
      border: 0;
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: 12px;
      cursor: pointer;

      &.active {
        color: var(--uiTextPrimary);
        font-weight: 600;
        border-bottom: 2px solid var(--uiBrand);
      }
    }
  }

  .railBody {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .railEmpty {
    margin: 12px 0;
    font-size: 12px;
    color: var(--uiTextTertiary);
    text-align: center;
  }

  .outlineList,
  .revList,
  .commentList {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .outlineItem {
    width: 100%;
    text-align: left;
    border: 0;
    background: transparent;
    color: var(--uiTextPrimary);
    font-size: 12px;
    padding: 4px 6px;
    border-radius: var(--uiRadiusSm);
    cursor: pointer;

    &:hover {
      background: var(--uiFillSubtle);
    }
  }

  .bulkActions,
  .revActions {
    display: flex;
    gap: 6px;
  }

  .revCard,
  .commentCard {
    padding: 8px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    font-size: 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;

    &.resolved {
      opacity: 0.6;
    }
  }

  .revHead,
  .commentHead {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 6px;
  }

  .revKind {
    font-size: 11px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
  }

  .revAuthor {
    font-size: 11px;
    color: var(--uiTextSecondary);
  }

  .authorFilter, .revSummary {
    border: none;
    background: transparent;
    text-align: start;
    font: inherit;
    padding: var(--uiSpace4);
    border-radius: var(--uiRadiusSm);
    &:hover, &:focus-visible { background: var(--uiFillStrong); }
  }

  .authorFilter {
    padding: var(--uiSpace6) var(--uiSpace12);
    border-radius: var(--uiRadiusFull);
    font-size: var(--uiFontLabel);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    cursor: pointer;
  }

  .revSummary,
  .commentBody {
    margin: 0;
    cursor: pointer;
    color: var(--uiTextPrimary);
    word-break: break-word;
  }

  .newCommentBox {
    display: flex;
    flex-direction: column;
    gap: 6px;

    .commentInput {
      width: 100%;
      box-sizing: border-box;
      padding: 6px 8px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgCanvas);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: 12px;
      resize: vertical;
    }
  }

  .replyItem {
    padding-left: 8px;
    border-left: 2px solid var(--uiBorderSubtle);
    color: var(--uiTextSecondary);
  }

  .replyComposer {
    display: flex;
    gap: 4px;

    .replyInput {
      flex: 1;
      min-width: 0;
      height: 24px;
      padding: 0 6px;
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgCanvas);
      color: var(--uiTextPrimary);
      font-size: 12px;
    }
  }

  .miniBtn {
    height: 24px;
    padding: 0 8px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-size: 11px;
    cursor: pointer;

    &.accept {
      border-color: var(--uiSuccessIcon);
      color: var(--uiSuccessIcon);
    }

    &.reject {
      border-color: var(--uiDangerIcon);
      color: var(--uiDangerIcon);
    }

    &.primary {
      background: var(--uiBrand);
      border-color: var(--uiBrand);
      color: var(--uiTextOnBrand);
    }

    &:disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }
  }
}
</style>
