<template>
  <modalDialog
    :modelValue="modelValue"
    :title="hostAlias ? `选择远端目录（${hostAlias}）` : '选择远端目录'"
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
          placeholder="输入路径后回车跳转，支持 ~"
          aria-label="远端目录路径"
          @keydown.enter.prevent="goTo(pathInput)" />
        <actionButton variant="ghost" size="small" @click="goTo('~')">家目录</actionButton>
        <actionButton variant="secondary" size="small" :disabled="!selected" @click="startCreate">新建文件夹</actionButton>
      </div>
      <div v-if="newName !== null" class="pathRow">
        <input
          ref="newNameRef"
          v-model.trim="newName"
          class="fieldInput"
          spellcheck="false"
          autocomplete="off"
          :placeholder="`在 ${selected} 下新建文件夹`"
          aria-label="新文件夹名称"
          @keydown.enter.prevent="createFolder" />
        <actionButton variant="ink" size="small" :loading="creating" :disabled="!nameValid" @click="createFolder">创建</actionButton>
        <actionButton variant="ghost" size="small" @click="newName = null">取消</actionButton>
      </div>
      <p v-if="error" class="notice" role="alert">{{ error }}</p>
      <div ref="treeRef" class="treeBox" role="tree" aria-label="远端目录">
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
            <button type="button" class="rowMain" :title="row.path" @click="select(row.path)" @dblclick="toggle(row.path)">
              <icon-folder :size="14" aria-hidden="true" /><span class="rowName">{{ row.name }}</span>
            </button>
          </div>
        </template>
      </div>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="emit('update:modelValue', false)">取消</actionButton>
      <actionButton variant="ink" size="small" :disabled="!selected" @click="confirm">选择此目录</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconChevronRight, IconFolder, IconLoader2 } from "@tabler/icons-vue";
import { useHost } from "../../host";
import { errorMessage } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { listRemoteFiles, makeRemoteDir } from "./filesApi";
import { baseName, joinRemote } from "./filesFormat";

// 远端目录树选择器：从根目录起逐级懒加载，只列目录；打开时展开到初始路径（缺省为主机默认目录，再缺省为家目录）。
// ACT: 只列 `dir`，指向目录的符号链接不在树里出现（可在路径框直接输入）；隐藏目录不列，但初始路径途经的隐藏目录会补进树里。
const props = defineProps<{ modelValue: boolean; hostId: string; initialPath?: string }>();
const emit = defineEmits<{ "update:modelValue": [value: boolean]; pick: [path: string] }>();

const { components: { modalDialog, actionButton } } = useHost();
const session = useRemoteSession();

type DirNode = { children?: string[]; truncated?: boolean; loading: boolean; expanded: boolean };
type Row = { key: string; path: string; name: string; depth: number; expanded: boolean; loading: boolean; note?: string };

const nodes = ref<Record<string, DirNode>>({});
const selected = ref("");
const pathInput = ref("");
const error = ref("");
const newName = ref<string | null>(null);
const creating = ref(false);
const treeRef = ref<HTMLElement>();
const newNameRef = ref<HTMLInputElement>();
let revealSeq = 0;

const hostAlias = computed(() => session.hosts.value.find(item => item.hostId === props.hostId)?.alias ?? "");
const nameValid = computed(() => Boolean(newName.value) && !/[/\0]/.test(newName.value ?? "") && newName.value !== "." && newName.value !== "..");

// 可见行：从根目录深度优先展开；列表被截断时在该目录下补一行说明。
const rows = computed(() => {
  const out: Row[] = [];
  const walk = (path: string, depth: number) => {
    const node = nodes.value[path];
    out.push({ key: path, path, name: path === "/" ? "/" : baseName(path), depth, expanded: Boolean(node?.expanded), loading: Boolean(node?.loading) });
    if (!node?.expanded) return;
    for (const child of node.children ?? []) walk(child, depth + 1);
    if (node.truncated) out.push({ key: `${path}\u0000note`, path, name: "", depth: depth + 1, expanded: false, loading: false, note: "目录项过多，只列出了一部分，可在上方输入路径直达" });
  };
  walk("/", 0);
  return out;
});

const indent = (depth: number) => `${depth * 14 + 4}px`;

function ensure(path: string): DirNode {
  nodes.value[path] ??= { loading: false, expanded: false };
  return nodes.value[path];
}

function setChildren(path: string, dir: string, entries: { name: string; kind: string }[], truncated: boolean) {
  const node = ensure(path);
  node.children = entries.filter(item => item.kind === "dir").map(item => joinRemote(dir, item.name));
  node.truncated = truncated;
}

async function loadChildren(path: string) {
  const node = ensure(path);
  node.loading = true;
  try {
    const result = await listRemoteFiles(props.hostId, { path });
    setChildren(path, result.path, result.entries, result.truncated);
  } finally {
    node.loading = false;
  }
}

// 祖先目录（不含自身）：`/a/b/c` → `/`、`/a`、`/a/b`。
function ancestors(path: string) {
  const parts = path.split("/").filter(Boolean);
  return parts.slice(0, -1).reduce<string[]>((list, part) => [...list, joinRemote(list.at(-1) ?? "/", part)], path === "/" ? [] : ["/"]);
}

// 解析并展开到目标目录：目标自身的子目录取自同一次读取，各级祖先并行读取；途经而未列出的（隐藏）目录补进父级。
async function reveal(target?: string) {
  const seq = ++revealSeq;
  error.value = "";
  try {
    const result = await listRemoteFiles(props.hostId, { path: target || undefined });
    if (seq !== revealSeq) return;
    const resolved = result.path;
    setChildren(resolved, resolved, result.entries, result.truncated);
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
    if (seq === revealSeq) error.value = errorMessage(failure, "读取远端目录失败");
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
      error.value = errorMessage(failure, "读取远端目录失败");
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
  if (path) void reveal(path);
}

async function startCreate() {
  newName.value = "";
  await nextTick();
  newNameRef.value?.focus();
}

async function createFolder() {
  const parent = selected.value;
  if (!parent || !nameValid.value || creating.value) return;
  creating.value = true;
  error.value = "";
  try {
    const target = joinRemote(parent, newName.value ?? "");
    await makeRemoteDir(props.hostId, target);
    await loadChildren(parent);
    const node = ensure(parent);
    // 隐藏目录（以 `.` 开头）不在列表里，新建后仍挂进树中以便看到选中项
    if (!node.children?.includes(target)) node.children = [...(node.children ?? []), target];
    node.expanded = true;
    newName.value = null;
    select(target);
  } catch (failure) {
    error.value = errorMessage(failure, "新建文件夹失败");
  } finally {
    creating.value = false;
  }
}

function confirm() {
  if (!selected.value) return;
  emit("pick", selected.value);
  emit("update:modelValue", false);
}

watch(() => props.modelValue, open => {
  if (!open) return;
  nodes.value = {};
  selected.value = "";
  newName.value = null;
  pathInput.value = props.initialPath ?? "";
  void reveal(props.initialPath);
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
