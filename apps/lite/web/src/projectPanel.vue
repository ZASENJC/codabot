<template>
  <section class="projectBar" aria-label="项目管理">
    <label>当前项目<select :value="projectId" :disabled="busy" @change="emit('select', ($event.target as HTMLSelectElement).value)"><option value="">选择项目</option><option v-for="project in projects" :key="project.id" :value="project.id">{{ projectLabel(project) }}</option></select></label>
    <p v-if="readOnly(current)" class="readOnlyNote" role="status">此工程由桌面客户端创建，线上只读：不能改名、移除、上传或生成，只能查看已同步的素材和任务。</p>
    <details class="projectActions" :open="projects.length === 0"><summary>管理项目</summary><div class="projectActionsBody">
      <form @submit.prevent="save"><label for="projectName">项目名称<input id="projectName" v-model="name" maxlength="100" required /></label><button :disabled="busy">新建项目</button><button type="button" :disabled="busy || !projectId || !name.trim() || readOnly(current)" @click="rename">重命名</button></form>
      <button :disabled="busy || !projectId || readOnly(current)" @click="remove">移除项目</button>
    </div></details>
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { message, projectLabel, readOnly, request, type Project, type ProjectOrigin } from "./api";

const props = defineProps<{ projectId: string }>();
const emit = defineEmits<{ select: [id: string]; origin: [origin: ProjectOrigin]; failure: [message: string] }>();
const projects = ref<Project[]>([]);
const current = computed(() => projects.value.find(project => project.id === props.projectId));
const name = ref("");
const busy = ref(false);
async function load() {
  // ACT: 项目上限 1000，按接口允许的每页 100 条顺序读取。
  const result: Project[] = [];
  for (let offset = 0; offset < 1000; offset += 100) {
    const page = await request<Project[]>(`projects/list?limit=100&offset=${offset}`);
    result.push(...page);
    if (page.length < 100) break;
  }
  projects.value = result;
  if (!result.some(project => project.id === props.projectId)) emit("select", result[0]?.id ?? "");
  else emit("origin", current.value?.origin ?? "cloud");
}
async function perform(action: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  try { await action(); } catch (cause) { emit("failure", message(cause)); }
  finally { busy.value = false; }
}
function save() { return perform(async () => {
  // 网页只能创建线上工程；桌面来源工程必须由桌面客户端创建。
  const project = await request<Project>("projects/create", { method: "POST", body: { name: name.value } });
  name.value = ""; await load(); emit("select", project.id);
}); }
function rename() { return perform(async () => { await request("projects/rename", { method: "PUT", body: { projectId: props.projectId, name: name.value } }); name.value = ""; await load(); }); }
function remove() {
  if (!window.confirm(`移除项目「${projects.value.find(project => project.id === props.projectId)?.name ?? ""}」？`)) return;
  return perform(async () => { await request("projects/remove", { method: "DELETE", body: { projectId: props.projectId } }); await load(); });
}
watch(current, value => { if (value) emit("origin", value.origin); });
onMounted(() => perform(load));
</script>
