<template>
  <div class="developerPanel">
    <div v-if="developerLocked" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">确认进入开发者选项</div>
        <div class="settingRowDesc">仅供开发调试。安装未知节点或清除缓存可能导致程序异常或数据丢失。</div>
      </div>
      <div class="settingRowControl">
        <actionButton variant="secondary" size="medium" compactTouch @click="confirmDeveloper">
          <icon-code :size="16" aria-hidden="true" />
          <span>确认并继续</span>
        </actionButton>
      </div>
    </div>

    <template v-else>
      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">开发者工具</div>
          <div v-if="!isDesktop" class="settingRowDesc">浏览器模式请从浏览器菜单打开开发者工具。</div>
          <div v-if="requestError" class="settingRowDesc errorText" role="alert">{{ requestError }}</div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch :loading="opening" :disabled="!isDesktop" @click="openDevTools">
            <icon-terminal-2 v-if="!opening" :size="16" aria-hidden="true" />
            <span>打开 DevTools</span>
          </actionButton>
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">首次模式选择</div>
          <div class="settingRowDesc">当前{{ modeChosen ? "已选择" : "未选择" }}</div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch :loading="resettingMode" :disabled="importingStorage || writingStorage" @click="resetMode">
            <icon-refresh v-if="!resettingMode" :size="16" aria-hidden="true" />
            <span>重置并重新选择模式</span>
          </actionButton>
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">更新说明</div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch :loading="openingUpdateBox" @click="openUpdateBox">
            <icon-file-text v-if="!openingUpdateBox" :size="16" aria-hidden="true" />
            <span>查看更新说明</span>
          </actionButton>
        </div>
      </div>

      <kernelSettings v-if="!isRemoteConnection" />

      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">Agent 系统提示词</div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch @click="systemPromptVisible = true">
            <icon-edit :size="16" aria-hidden="true" />
            <span>编辑提示词</span>
          </actionButton>
        </div>
      </div>

      <div v-if="!isRemoteConnection" class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">自定义更新源</div>
          <div v-if="updateUrlError" class="settingRowDesc errorText" role="alert">{{ updateUrlError }}</div>
        </div>
        <div class="settingRowControl">
          <textInput
            v-model="customUpdateUrl"
            class="urlInput"
            dir="ltr"
            placeholder="https://example.com/desktopUpdates"
            aria-label="自定义更新源目录地址"
            clearable
            :disabled="savingUpdateUrl"
            @keyup.enter="saveCustomUpdateUrl" />
          <actionButton variant="secondary" size="medium" compactTouch :loading="savingUpdateUrl" @click="saveCustomUpdateUrl">保存</actionButton>
        </div>
      </div>

      <template v-if="!isRemoteConnection">
        <div class="settingSubTitle">手动安装插件</div>

        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">插件类型</div>
            <div class="settingRowDesc">{{ selectedInstaller.description }}</div>
          </div>
          <div class="settingRowControl">
            <selectBox
              :modelValue="installType"
              class="typeSelect"
              :disabled="!!installing"
              aria-label="安装插件类型"
              @update:modelValue="value => (installType = value as keyof typeof installTypes)">
              <selectOption v-for="(item, type) in installTypes" :key="type" :label="item.label" :value="type" />
              <selectOption label="Agent（暂未开放）" value="agent" disabled />
            </selectBox>
            <input ref="fileInput" class="fileInput" type="file" :accept="selectedInstaller.accept" @change="installFile" />
            <actionButton variant="secondary" size="medium" compactTouch :loading="installing === 'file'" :disabled="!!installing" @click="fileInput?.click()">
              <icon-file-upload v-if="installing !== 'file'" :size="16" aria-hidden="true" />
              <span>选择本地{{ selectedInstaller.label }}文件</span>
            </actionButton>
          </div>
        </div>

        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">强制安装</div>
            <div class="settingRowDesc">允许覆盖同版本或降级</div>
          </div>
          <div class="settingRowControl">
            <checkBox v-model="forceInstall" :disabled="!!installing">强制安装（允许覆盖同版本或降级）</checkBox>
          </div>
        </div>

        <div class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">从 URL 安装</div>
            <div v-if="installError" class="settingRowDesc errorText" role="alert">{{ installError }}</div>
            <div v-else-if="installedName" class="settingRowDesc successText" role="status">{{ installedName }} 已安装</div>
          </div>
          <div class="settingRowControl">
            <textInput
              v-model="pluginUrl"
              class="urlInput"
              dir="ltr"
              :disabled="!!installing"
              :placeholder="`https://example.com/${selectedInstaller.example}`"
              :aria-label="`${selectedInstaller.label}文件地址`"
              clearable
              @keyup.enter="installUrl" />
            <actionButton variant="secondary" size="medium" compactTouch :loading="installing === 'url'" :disabled="!!installing || !pluginUrl.trim()" @click="installUrl">
              <icon-download v-if="installing !== 'url'" :size="16" aria-hidden="true" />
              <span>从 URL 安装</span>
            </actionButton>
          </div>
        </div>
      </template>

      <div class="settingSubTitle">浏览器持久缓存</div>

      <div class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle">浏览器持久缓存</div>
          <div class="settingRowDesc">修改重新加载后生效，导入会覆盖同名项。</div>
          <div v-if="storageError" class="settingRowDesc errorText" role="alert">{{ storageError }}</div>
          <div v-else-if="storageMessage" class="settingRowDesc successText" role="status">{{ translate(storageMessage) }}</div>
        </div>
        <div class="settingRowControl">
          <input ref="storageFileInput" type="file" accept=".json,application/json" hidden @change="importStorage" />
          <actionButton variant="secondary" size="medium" compactTouch :loading="importingStorage" :disabled="storageBusy" @click="storageFileInput?.click()">
            <icon-file-upload v-if="!importingStorage" :size="16" aria-hidden="true" />
            <span>导入</span>
          </actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :disabled="storageBusy" @click="exportStorage">
            <icon-download :size="16" aria-hidden="true" />
            <span>导出</span>
          </actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :disabled="storageBusy" @click="loadStorage">
            <icon-refresh :size="16" aria-hidden="true" />
            <span>刷新列表</span>
          </actionButton>
        </div>
      </div>

      <div v-for="entry in storageEntries" :key="entry.key" class="settingRow">
        <div class="settingRowText">
          <div class="settingRowTitle" dir="ltr">{{ entry.key || "（空键名）" }}</div>
          <div v-if="editingKey !== entry.key" class="settingRowDesc storageValue" dir="ltr">{{ entry.value }}</div>
        </div>
        <div class="settingRowControl">
          <actionButton size="medium" compactTouch :disabled="storageBusy" :aria-label="`修改 ${entry.key}`" @click="editStorage(entry)">
            <icon-edit :size="16" aria-hidden="true" />
            <span>修改</span>
          </actionButton>
          <popConfirm title="确定删除这条缓存？" confirmButtonText="删除" cancelButtonText="取消" @confirm="writeStorage(entry, null)">
            <template #reference>
              <actionButton variant="danger" size="medium" compactTouch :disabled="storageBusy" :aria-label="`删除 ${entry.key}`">
                <icon-trash :size="16" aria-hidden="true" />
                <span>删除</span>
              </actionButton>
            </template>
          </popConfirm>
        </div>
        <div v-if="editingKey === entry.key" class="storageEditor">
          <textInput v-model="storageValue" type="textarea" dir="ltr" :rows="5" :disabled="storageBusy" :aria-label="`${entry.key} 的值`" />
          <div class="settingRowControl">
            <actionButton variant="secondary" size="medium" compactTouch :disabled="storageBusy" @click="editingKey = null">取消</actionButton>
            <actionButton variant="secondary" size="medium" compactTouch :loading="writingStorage" :disabled="storageBusy" @click="writeStorage(entry, storageValue)">保存</actionButton>
          </div>
        </div>
      </div>

      <systemPromptDialog v-if="systemPromptVisible" v-model="systemPromptVisible" />
      <updateBox v-if="updateBoxVisible" v-model="updateBoxVisible" :version="updateBoxBuild.version" :buildCode="updateBoxBuild.hash || translate('未提供')" />
    </template>
  </div>
</template>

<script setup lang="ts">
import { locale, msg, translate, type MessageDescriptor } from "@coda/i18n/vue";
import { computed, defineAsyncComponent, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { useDeveloperStore } from "@/stores/developer";
import kernelSettings from "./kernelSettings.vue";
import { modeChosen, resetModeChoice } from "@/lib/appMode";
import { saveSettings, settings } from "@/stores/settings";
import { desktopUpdateSnapshot } from "@/stores/desktopUpdate";
import type { updateSnapshot } from "@coda/contracts/desktop";
import saveFile from "@/lib/saveFile";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { installPluginFile } from "../../installPluginFile";
import axios from "axios";
import { IconCode, IconTerminal2, IconFileUpload, IconFileText, IconDownload, IconRefresh, IconEdit, IconTrash } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import checkBox from "@/components/ui/checkBox.vue";
import popConfirm from "@/components/ui/popConfirm.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";

const developerStore = useDeveloperStore();
const router = useRouter();
const resettingMode = ref(false);
const systemPromptDialog = defineAsyncComponent(() => import("./systemPromptDialog.vue"));
const systemPromptVisible = ref(false);
const updateBox = defineAsyncComponent(() => import("@/components/updateBox.vue"));
const updateBoxVisible = ref(false);
const openingUpdateBox = ref(false);
const updateBoxBuild = ref({ version: import.meta.env.appVersion ?? "", hash: import.meta.env.DEV ? "dev" : "" });
const developerLocked = computed(() => !developerStore.developerConfirmed);
const customUpdateUrl = ref(typeof settings.value.desktopUpdateCustomUrl === "string" ? settings.value.desktopUpdateCustomUrl : "");
const savingUpdateUrl = ref(false);
const updateUrlError = ref("");

async function openUpdateBox() {
  if (openingUpdateBox.value) return;
  openingUpdateBox.value = true;
  try {
    if (isDesktop) {
      const snapshot = desktopUpdateSnapshot.value ?? (await axios.get<{ data: updateSnapshot }>("/api/desktop/update", { timeout: 10000 })).data.data;
      if (!snapshot?.version || !snapshot.hash) throw new Error("未能读取当前版本和构建代码，请重试。");
      updateBoxBuild.value = { version: snapshot.version, hash: snapshot.hash };
    }
    updateBoxVisible.value = true;
  } catch (error) {
    toast.error(axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : error instanceof Error ? error.message : "读取版本信息失败");
  } finally {
    openingUpdateBox.value = false;
  }
}

async function saveCustomUpdateUrl() {
  if (isRemoteConnection) return;
  if (savingUpdateUrl.value) return;
  const url = customUpdateUrl.value.trim();
  updateUrlError.value = "";
  try {
    if (url && !URL.canParse(url)) throw new Error("请输入有效的 HTTP(S) 目录地址");
    if (url) {
      const parsed = new URL(url);
      if (!["http:", "https:"].includes(parsed.protocol) || parsed.username || parsed.password || parsed.search || parsed.hash || url.length > 2048)
        throw new Error("请输入不含账号、查询参数或锚点的 HTTP(S) 目录地址");
    }
    savingUpdateUrl.value = true;
    await saveSettings(current => ({
      desktopUpdateCustomUrl: url,
      ...(url || current.desktopUpdateSource !== "custom" ? {} : { desktopUpdateSource: "auto" }),
    }));
    customUpdateUrl.value = url;
    toast.success("自定义更新源已保存");
  } catch (error) {
    updateUrlError.value = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : error instanceof Error ? error.message : "保存更新源失败";
  } finally {
    savingUpdateUrl.value = false;
  }
}

// 清除模式选择后回到首页，由首页上的左右分屏重新选。
async function resetMode() {
  if (storageBusy.value) return;
  resettingMode.value = true;
  try {
    await resetModeChoice();
    loadStorage();
    await router.replace("/home");
  } catch {
    toast.error("重置模式选择失败，请重试");
  } finally {
    resettingMode.value = false;
  }
}

function confirmDeveloper() {
  developerStore.developerConfirmed = true;
  loadStorage();
}

const installTypes = {
  node: { get label() { return translate("节点"); }, accept: ".umd.js", example: "imageNode.umd.js", get description() { return translate("选择脚手架打包的 .umd.js 文件。"); } },
  ext: { get label() { return translate("文件扩展"); }, accept: ".umd.js", example: "ext-image.umd.js", get description() { return translate("选择扩展脚手架打包的 ext-*.umd.js 文件。"); } },
  skill: { get label() { return translate("技能"); }, accept: ".zip,.md,.tar,.tar.gz,.tgz", example: "skill.zip", get description() { return translate("支持包含技能与资源的 .zip 包、SKILL.md，以及 .tar、.tar.gz、.tgz 包。"); } },
  tool: { get label() { return translate("工具"); }, accept: ".tool.js", example: "mediaGeneration.tool.js", get description() { return translate("选择脚手架打包的 .tool.js 文件。"); } },
};
const installType = ref<keyof typeof installTypes>("node");
const selectedInstaller = computed(() => installTypes[installType.value]);
const fileInput = ref<HTMLInputElement>();
const pluginUrl = ref("");
const forceInstall = ref(false);
const installing = ref<"file" | "url" | "">("");
const installError = ref("");
const installedName = ref("");
watch(installType, () => {
  pluginUrl.value = "";
  installError.value = "";
  installedName.value = "";
});
const storageEntries = ref<{ key: string; value: string }[]>([]);
const storageError = ref("");
const editingKey = ref<string | null>(null);
const storageValue = ref("");
const storageFileInput = ref<HTMLInputElement>();
const importingStorage = ref(false);
const writingStorage = ref(false);
const storageBusy = computed(() => importingStorage.value || writingStorage.value || resettingMode.value);
const storageMessage = ref<string | MessageDescriptor>("");

function readStorage() {
  return Object.fromEntries(Object.keys(localStorage).map(key => [key, localStorage.getItem(key) ?? ""]));
}

function saveStorage(entries: [string, string | null][]) {
  const previous = entries.map(([key]) => [key, localStorage.getItem(key)] as const);
  try {
    for (const [key, value] of entries) {
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    }
  } catch (error) {
    // ACT: localStorage 没有事务，写入失败时恢复本次修改的项。
    for (const [key, value] of previous.reverse()) {
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, value);
    }
    throw error;
  }
}

async function importStorage(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || storageBusy.value) return;
  importingStorage.value = true;
  storageError.value = "";
  storageMessage.value = "";
  try {
    const data: unknown = JSON.parse((await file.text()).replace(/^\uFEFF/, ""));
    if (!data || typeof data !== "object" || Array.isArray(data) || Object.values(data).some(value => typeof value !== "string")) {
      throw new Error("请选择键值均为字符串的 JSON 对象，例如 {\"key\":\"value\"}。");
    }
    const entries = Object.entries(data) as [string, string][];
    saveStorage(entries);
    loadStorage();
    storageMessage.value = msg`已导入 ${entries.length} 项，重新加载页面后生效。`;
  } catch (err) {
    storageError.value = err instanceof Error ? err.message : "导入缓存失败";
  } finally {
    importingStorage.value = false;
  }
}

async function exportStorage() {
  storageError.value = "";
  storageMessage.value = "";
  try {
    const data = readStorage();
    await saveFile(new Blob([JSON.stringify(data, null, 2)], { type: "application/json" }), "codaLocalStorage.json");
  } catch (err) {
    storageError.value = err instanceof Error ? err.message : "导出缓存失败";
  }
}

function loadStorage() {
  storageError.value = "";
  storageMessage.value = "";
  try {
    storageEntries.value = Object.entries(readStorage()).sort(([left], [right]) => left.localeCompare(right)).map(([key, value]) => ({ key, value }));
    editingKey.value = null;
  } catch (err) {
    storageError.value = err instanceof Error ? err.message : "读取缓存失败";
  }
}

function editStorage(entry: { key: string; value: string }) {
  editingKey.value = entry.key;
  storageValue.value = entry.value;
}

function writeStorage(entry: { key: string; value: string }, value: string | null) {
  if (storageBusy.value) return;
  writingStorage.value = true;
  storageError.value = "";
  storageMessage.value = "";
  try {
    if (readStorage()[entry.key] !== entry.value) throw new Error("这条数据已发生变化，请刷新列表后重试。");
    saveStorage([[entry.key, value]]);
    if (editingKey.value === entry.key) editingKey.value = null;
    loadStorage();
    storageMessage.value = msg`已保存，重新加载页面后生效。`;
  } catch (err) {
    storageError.value = err instanceof Error ? err.message : "更新缓存失败";
  } finally {
    writingStorage.value = false;
  }
}

loadStorage();

async function installFile(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || installing.value) return;
  await installPlugin("file", file);
}

async function installUrl() {
  if (!pluginUrl.value.trim() || installing.value) return;
  await installPlugin("url");
}

async function installPlugin(sourceType: "file" | "url", file?: File) {
  const type = installType.value;
  installing.value = sourceType;
  installError.value = "";
  installedName.value = "";
  try {
    if (file) {
      installedName.value = await installPluginFile(type, file, forceInstall.value);
    } else {
      const { data } = await axios.post(`/api/${type === "ext" ? "ext" : `${type}s`}/install`, { url: pluginUrl.value.trim(), force: forceInstall.value }, { headers: { "x-coda-workspace": "1" } });
      if (data.code !== 200) throw new Error(data.message || "安装失败");
      installedName.value = data.data.name;
      window.dispatchEvent(new CustomEvent("coda:plugin-installed", { detail: { type, name: data.data.name } }));
      if (type === "ext") window.dispatchEvent(new CustomEvent("coda:ext-updated", { detail: { name: data.data.name } }));
    }
  } catch (err) {
    installError.value = axios.isAxiosError<{ message?: string }>(err) ? err.response?.data.message || "安装失败，请检查网络后重试" : err instanceof Error ? err.message : "安装失败";
  } finally {
    installing.value = "";
  }
}

const opening = ref(false);
const requestError = ref("");

async function openDevTools() {
  if (!isDesktop || opening.value) return;
  opening.value = true;
  requestError.value = "";
  try {
    const response = await fetch("/api/desktop/devtools", { method: "POST", headers: { "x-coda-desktop": "1", "Accept-Language": locale.value } });
    if (!response.ok) throw new Error((await response.json()).message || "打开开发者工具失败，请重试。");
  } catch (error) {
    requestError.value = error instanceof Error ? error.message : "打开开发者工具失败，请重试。";
  } finally {
    opening.value = false;
  }
}
</script>

<style lang="scss" scoped>
.developerPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .errorText {
    color: var(--uiDangerText);
  }

  .successText {
    color: var(--uiSuccessText);
  }

  .fileInput {
    display: none;
  }

  .typeSelect {
    width: 140px;
  }

  .urlInput {
    width: min(260px, 100%);
  }

  .storageValue {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-family: var(--uiFontMono);
  }

  .storageEditor {
    display: flex;
    flex-basis: 100%;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;
  }
}
</style>
