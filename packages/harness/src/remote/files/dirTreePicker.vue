<template>
  <modalDialog
    :modelValue="modelValue"
    :title="title"
    width="520px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => emit('update:modelValue', value)">
    <div class="dirPicker">
      <div class="pathRow">
        <input
          v-model.trim="pathInput"
          class="fieldInput"
          dir="ltr"
          spellcheck="false"
          autocomplete="off"
          :placeholder="source.placeholder"
          :aria-label="`${source.treeLabel}路径`"
          @keydown.enter.prevent="goTo(pathInput)" />
        <actionButton variant="ghost" size="small" @click="goTo(source.home.path)">{{ source.home.label }}</actionButton>
        <actionButton variant="secondary" size="small" :disabled="selected === null" @click="startCreate">新建文件夹</actionButton>
      </div>
      <div v-if="newName !== null" class="pathRow">
        <input
          ref="newNameRef"
          v-model.trim="newName"
          class="fieldInput"
          spellcheck="false"
          autocomplete="off"
          :placeholder="`在 ${selectedLabel} 下新建文件夹`"
          aria-label="新文件夹名称"
          @keydown.enter.prevent="createFolder" />
        <actionButton variant="ink" size="small" :loading="creating" :disabled="!nameValid" @click="createFolder">创建</actionButton>
        <actionButton variant="ghost" size="small" @click="newName = null">取消</actionButton>
      </div>
      <p v-if="error" class="notice" role="alert">{{ error }}</p>
      <div ref="treeRef" class="treeBox" role="tree" :aria-label="source.treeLabel">
        <template v-for="row in rows" :key="row.key">
          <p v-if="row.note" class="noteRow" :style="{ paddingLeft: indent(row.depth) }">{{ row.note }}</p>
          <div
            v-else
            class="treeRow"
            :class="{ active: row.path === selected }"
            :style="{ paddingLeft: indent(row.depth) }"
            role="treeitem"
            :aria-expanded="row.expanded"
            :aria-selected="row.path === selected">
            <button type="button" class="twisty" :aria-label="`${row.expanded ? '收起' : '展开'} ${row.name}`" @click="toggle(row.path)">
              <icon-loader-2 v-if="row.loading" class="spin" :size="12" aria-hidden="true" />
              <icon-chevron-right v-else :class="{ open: row.expanded }" :size="12" aria-hidden="true" />
            </button>
            <button type="button" class="rowMain" :title="row.path || source.rootLabel" :data-path="row.path" @click="select(row.path)" @dblclick="toggle(row.path)">
              <icon-folder :size="14" aria-hidden="true" /><span class="rowName">{{ row.name }}</span>
            </button>
          </div>
        </template>
      </div>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="emit('update:modelValue', false)">取消</actionButton>
      <actionButton variant="ink" size="small" :disabled="selected === null" @click="confirm">选择此目录</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconChevronRight, IconFolder, IconLoader2 } from "@tabler/icons-vue";
import { useHost } from "../../host";
import type { DirListing, DirSource } from "./dirSources";
import { baseName } from "./filesFormat";

// 目录树选择器：从来源的树根起逐级懒加载，只列目录；打开时展开到初始路径（空串为来源的默认目录：远端是主机默认目录再缺省为家目录，工程是工程根目录）。
// ACT: 远端只列 `dir`，指向目录的符号链接不在树里出现（可在路径框直接输入）；隐藏目录不列，但初始路径途经的隐藏目录会补进树里。
const props = defineProps<{ modelValue: boolean; title: string; source: DirSource; initialPath?: string }>();
const emit = defineEmits<{ "update:modelValue": [value: boolean]; pick: [path: string] }>();

const { components: { modalDialog, actionButton } } = useHost();

type DirNode = { children?: string[]; truncated?: boolean; loading: boolean; expanded: boolean };
type Row = { key: string; path: string; name: string; depth: number; expanded: boolean; loading: boolean; note?: string };

const nodes = ref<Record<string, DirNode>>({});
// 工程来源的根目录是空串，未选中用 `null` 表示
const selected = ref<string | null>(null);
const pathInput = ref("");
const error = ref("");
const newName = ref<string | null>(null);
const creating = ref(false);
const treeRef = ref<HTMLElement>();
const newNameRef = ref<HTMLInputElement>();
let revealSeq = 0;

const label = (path: string) => (path === props.source.root ? props.source.rootLabel : baseName(path));
const selectedLabel = computed(() => (selected.value === null ? "" : selected.value || props.source.rootLabel));
const nameValid = computed(() => Boolean(newName.value) && !/[/\0]/.test(newName.value ?? "") && newName.value !== "." && newName.value !== "..");

// 可见行：从树根深度优先展开；列表被截断时在该目录下补一行说明。
const rows = computed(() => {
  const out: Row[] = [];
  const walk = (path: string, depth: number) => {
    const node = nodes.value[path];
    out.push({ key: `\u0001${path}`, path, name: label(path), depth, expanded: Boolean(node?.expanded), loading: Boolean(node?.loading) });
    if (!node?.expanded) return;
    for (const child of node.children ?? []) walk(child, depth + 1);
    if (node.truncated) out.push({ key: `${path}\u0000note`, path, name: "", depth: depth + 1, expanded: false, loading: false, note: "目录项过多，只列出了一部分，可在上方输入路径直达" });
  };
  walk(props.source.root, 0);
  return out;
});

const indent = (depth: number) => `${depth * 14 + 4}px`;

function ensure(path: string): DirNode {
  nodes.value[path] ??= { loading: false, expanded: false };
  return nodes.value[path];
}

function setChildren(path: string, listing: DirListing) {
  const node = ensure(path);
  node.children = listing.dirs.map(name => props.source.join(listing.path, name));
  node.truncated = listing.truncated;
}

async function loadChildren(path: string) {
  const node = ensure(path);
  node.loading = true;
  try {
    setChildren(path, await props.source.list(path));
  } finally {
    node.loading = false;
  }
}

// 祖先目录（不含自身）：远端 `/a/b/c` → `/`、`/a`、`/a/b`；工程 `a/b` → 工程根（空串）、`a`。
function ancestors(path: string) {
  if (path === props.source.root) return [];
  const chain = [props.source.root];
  for (const part of path.split("/").filter(Boolean).slice(0, -1)) chain.push(props.source.join(chain.at(-1)!, part));
  return chain;
}

// 解析并展开到目标目录：目标自身的子目录取自同一次读取，各级祖先并行读取；途经而未列出的（隐藏）目录补进父级。
async function reveal(target: string) {
  const seq = ++revealSeq;
  error.value = "";
  try {
    const listing = await props.source.list(target);
    if (seq !== revealSeq) return;
    const resolved = listing.path;
    setChildren(resolved, listing);
    const chain = ancestors(resolved);
    await Promise.all(chain.filter(path => !nodes.value[path]?.children).map(path => loadChildren(path).catch(() => {})));
    if (seq !== revealSeq) return;
    chain.forEach((path, index) => {
      const node = ensure(path);
      const next = chain[index + 1] ?? resolved;
      // 读不了的祖先（无权限等）至少挂上通往目标的这一级，保证目标在树里可见
      if (!node.children) node.children = [next];
      else if (!node.children.includes(next)) node.children = [...node.children, next];
      node.expanded = true;
    });
    ensure(resolved).expanded = true;
    select(resolved);
    await nextTick();
    treeRef.value?.querySelector(".treeRow.active")?.scrollIntoView({ block: "nearest" });
  } catch (failure) {
    if (seq === revealSeq) error.value = props.source.errorText(failure, "读取目录失败");
  }
}

async function toggle(path: string) {
  const node = ensure(path);
  if (node.expanded) { node.expanded = false; return; }
  if (!node.children) {
    error.value = "";
    try {
      await loadChildren(path);
    } catch (failure) {
      error.value = props.source.errorText(failure, "读取目录失败");
      return;
    }
  }
  node.expanded = true;
}

function select(path: string) {
  selected.value = path;
  pathInput.value = path;
}

function goTo(path: string) {
  void reveal(path);
}

async function startCreate() {
  newName.value = "";
  await nextTick();
  newNameRef.value?.focus();
}

async function createFolder() {
  const parent = selected.value;
  if (parent === null || !nameValid.value || creating.value) return;
  creating.value = true;
  error.value = "";
  try {
    const target = props.source.join(parent, newName.value ?? "");
    await props.source.mkdir(target);
    await loadChildren(parent);
    const node = ensure(parent);
    // 隐藏目录（以 `.` 开头）不在列表里，新建后仍挂进树中以便看到选中项
    if (!node.children?.includes(target)) node.children = [...(node.children ?? []), target];
    node.expanded = true;
    newName.value = null;
    select(target);
  } catch (failure) {
    error.value = props.source.errorText(failure, "新建文件夹失败");
  } finally {
    creating.value = false;
  }
}

function confirm() {
  if (selected.value === null) return;
  emit("pick", selected.value);
  emit("update:modelValue", false);
}

watch(() => props.modelValue, open => {
  if (!open) return;
  nodes.value = {};
  selected.value = null;
  newName.value = null;
  pathInput.value = props.initialPath ?? "";
  void reveal(props.initialPath ?? "");
}, { immediate: true });
</script>

<style lang="scss" scoped>
@use "../sync/syncStyle" as *;

@keyframes dirPickerSpin {
  to {
    transform: rotate(360deg);
  }
}

.dirPicker {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;

  .pathRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .fieldInput {
    @include fieldInput;
    flex: 1;
    min-width: 0;
  }

  .notice {
    @include noticeBox("Danger");
    margin: 0;
  }

  .treeBox {
    height: 320px;
    padding: var(--uiSpace4);
    overflow-y: auto;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
  }

  .treeRow {
    display: flex;
    align-items: center;
    height: 26px;
    border-radius: var(--uiRadiusSm);

    &:hover {
      background: var(--uiFillDefault);
    }

    // 选中行与远端文件栏一致用中性填充，品牌色只留给拖放目标
    &.active {
      background: var(--uiFillStrong);
    }

    .twisty {
      display: grid;
      flex-shrink: 0;
      place-items: center;
      width: 20px;
      height: 20px;
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextTertiary);
      cursor: pointer;

      &:hover {
        color: var(--uiTextPrimary);
      }

      .open {
        transform: rotate(90deg);
      }

      .spin {
        animation: dirPickerSpin 0.8s linear infinite;
      }
    }

    .rowMain {
      display: inline-flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      height: 100%;
      padding: 0 var(--uiSpace4);
      border: 0;
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      text-align: left;
      cursor: pointer;

      &:focus-visible {
        outline: none;
        box-shadow: inset 0 0 0 1px var(--uiBrandText);
        border-radius: var(--uiRadiusSm);
      }
    }

    .rowName {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .noteRow {
    margin: 0;
    padding-top: var(--uiSpace2);
    padding-bottom: var(--uiSpace2);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }
}
</style>
