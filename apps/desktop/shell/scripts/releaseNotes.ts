// 发布说明：先按提交类型整理出功能与修复，再交给 DeepSeek 写成面向用户的英文与简体中文。
// DeepSeek 失败时照常发布，正文退回提交标题并带 <!-- notes:pending --> 标记，同时在仓库唯一的
// 提醒 issue 中留言；之后 `releaseNotes.ts retry` 只补写带该标记的发布。
// 用法：bun apps/desktop/shell/scripts/releaseNotes.ts retry [标签...]
// 环境：DEEPSEEK_API_KEY（或 CODA_DEEPSEEK_API_KEY_FILE）、可选 DEEPSEEK_MODEL / DEEPSEEK_URL；gh 已登录或 GH_TOKEN。
import { readFileSync } from "@coda/file";
import { resolve } from "node:path";
import { readKernelInfo } from "./cliRelease";
import { desktopProductProfiles, type DesktopAppProduct } from "./desktopConfig";
import { currentRepo, gh, git, listReleases, targetNamesForProduct, targetsForProduct, type ReleaseInfo, type TargetName } from "./releaseShared";

const zhMarker = "<!-- lang:zh -->";
export const pendingMarker = "<!-- notes:pending -->";
export const manualReinstallMarker = "<!-- notice:manualReinstall -->";
const manualReinstallEn = "> **Upgrade Notice:** This release switches to the new native desktop architecture and cannot be installed via in-app auto-update from earlier versions. Please download the full installer and overwrite-install once; automatic updates will work normally for future releases.";
const manualReinstallZh = "> **升级说明：** 本版本已切换为全新原生桌面架构，旧版本无法通过应用内自动更新升级。请前往下载页手动下载完整安装包覆盖重装一次，重装后后续版本恢复自动更新。";
const issueTitle = "发布说明未生成中英文版本";
const stripEmoji = (text: string) => text.replace(/[\p{Extended_Pictographic}\u{FE0F}\u{200D}]/gu, "").replace(/[ \t]{2,}/g, " ").trim();

type Sections = { features: string[]; fixes: string[] };

// 上一版：所选平台中最早的上一次发布，单平台发布也不漏掉该平台没发过的改动。
function previousRef(releases: ReleaseInfo[], tag: string, selected: TargetName[], commit: string, product: DesktopAppProduct) {
  const productTargets = targetsForProduct(product);
  const tagMatches = (releaseTag: string) => product === "bot" ? /^v\d/.test(releaseTag) : releaseTag.startsWith(`${product}-v`);
  const previous = selected
    .map(name => releases.find(r => !r.draft && r.tag !== tag && tagMatches(r.tag) && r.assets.some(productTargets[name].isInstaller)))
    .filter((r): r is ReleaseInfo => Boolean(r))
    .sort((a, b) => Date.parse(a.createdAt) - Date.parse(b.createdAt))[0];
  if (previous) {
    try {
      return git("rev-list", "-n", "1", previous.tag);
    } catch {
      // 标签不在本地历史中，改用版本推进提交。
    }
  }
  return git("log", `${commit}^`, "--grep=^chore.*推进版本至", "-n", "1", "--format=%H");
}

function collectSections(range: string): Sections {
  const subjects = git("log", "--no-merges", "--reverse", "--format=%s", range).split("\n").map(stripEmoji).filter(Boolean);
  const features: string[] = [], fixes: string[] = [], fallbacks: string[] = [];
  for (const raw of subjects) {
    const bump = /^chore(?:\([^)]*\))?:\s*推进版本至\s+\S+(?:\s*并(.+))?$/i.exec(raw);
    if (bump) {
      if (bump[1]) fallbacks.push(bump[1].trim());
      continue;
    }
    const match = /^([a-z]+)(?:\([^)]*\))?!?:\s*(.+)$/i.exec(raw);
    const type = match ? match[1]!.toLowerCase() : "feat";
    const text = (match ? match[2]! : raw).trim();
    if (!text || type === "docs" || type === "test") continue;
    if (type === "fix") fixes.push(text);
    else if (["feat", "perf", "refactor"].includes(type)) features.push(text);
    else fallbacks.push(text);
  }
  if (!features.length && !fixes.length) features.push(...fallbacks);
  return { features, fixes };
}

function render(version: string, sections: Sections, notice?: string, footer?: string) {
  const lines = [`## ${version}`];
  if (notice) lines.push("", notice);
  if (sections.features.length) lines.push("", "### Features", ...sections.features.map(item => `- ${item}`));
  if (sections.fixes.length) lines.push("", "### Bug Fixes", ...sections.fixes.map(item => `- ${item}`));
  if (footer) lines.push("", footer);
  return lines.join("\n");
}

function deepseekKey() {
  const direct = process.env.DEEPSEEK_API_KEY?.trim();
  if (direct) return direct;
  const path = process.env.CODA_DEEPSEEK_API_KEY_FILE;
  return path ? readFileSync(resolve(path), "utf8").trim() : "";
}

const isList = (value: unknown): value is string[] => Array.isArray(value) && value.every(item => typeof item === "string");

// 一次请求同时拿到英文与中文，按 JSON 返回，由本脚本排版，模型不决定格式。
async function translate(sections: Sections, productName = "Coda Bot"): Promise<{ en: Sections; zh: Sections } | string> {
  const key = deepseekKey();
  if (!key) return "未配置 DEEPSEEK_API_KEY";
  const prompt = [
    `You write release notes for ${productName}, a desktop AI application. Below are this release's changes, taken from commit subjects (mostly Chinese).`,
    "Rewrite them as short, user-facing items. Merge duplicates, drop purely internal ones, keep product names (Coda, Work, Harness, Science, SSO, MCP) as they are, never use emoji.",
    'Reply with JSON only: {"en":{"features":[...],"fixes":[...]},"zh":{"features":[...],"fixes":[...]}} where "zh" is Simplified Chinese with the same items.',
    "",
    JSON.stringify(sections),
  ].join("\n");
  let response: Response;
  try {
    response = await fetch(process.env.DEEPSEEK_URL || "https://api.deepseek.com/chat/completions", {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: `Bearer ${key}` },
      body: JSON.stringify({
        model: process.env.DEEPSEEK_MODEL || "deepseek-v4-pro",
        messages: [{ role: "user", content: prompt }],
        response_format: { type: "json_object" },
      }),
      signal: AbortSignal.timeout(300_000),
    });
  } catch (error) {
    return `请求失败：${error instanceof Error ? error.message : String(error)}`;
  }
  const raw = await response.text();
  if (!response.ok) return `HTTP ${response.status}：${raw.slice(0, 500)}`;
  try {
    const content = JSON.parse(raw).choices?.[0]?.message?.content;
    const parsed = JSON.parse(content);
    const parts = [parsed.en, parsed.zh];
    if (!parts.every(part => part && isList(part.features) && isList(part.fixes))) return `返回结构不符：${String(content).slice(0, 500)}`;
    const clean = (part: Sections): Sections => ({ features: part.features.map(stripEmoji).filter(Boolean), fixes: part.fixes.map(stripEmoji).filter(Boolean) });
    const en = clean(parsed.en), zh = clean(parsed.zh);
    if (!en.features.length && !en.fixes.length) return "返回内容为空";
    return { en, zh };
  } catch {
    return `返回内容无法解析：${raw.slice(0, 500)}`;
  }
}

export type ReleaseNotes = { body: string; bodyWithoutNotice: string; complete: boolean; reason?: string };

// 生成说明，不抛出 DeepSeek 的错误：说明写不成也不阻塞发布。
export async function writeNotes(options: {
  repo: string; version: string; commit: string; selected: TargetName[]; buildMarker: string; manualReinstallNotice?: boolean; product?: DesktopAppProduct; tag?: string;
}): Promise<ReleaseNotes> {
  const product = options.product ?? "bot";
  const tag = options.tag ?? (product === "bot" ? `v${options.version}` : `${product}-v${options.version}`);
  const from = previousRef(listReleases(options.repo), tag, options.selected, options.commit, product);
  const sections = collectSections(from ? `${from}..${options.commit}` : options.commit);
  const kernel = readKernelInfo();
  const kernelEn = `Embedded kernel: \`codacli\` ${kernel.version} (\`${kernel.shortCommit}\`)`;
  const kernelZh = `内置内核：\`codacli\` ${kernel.version}（\`${kernel.shortCommit}\`）`;
  const fallbackKernel = `${kernelZh}\n\n${kernelEn}`;
  const enNotice = options.manualReinstallNotice ? manualReinstallEn : undefined;
  const zhNotice = options.manualReinstallNotice ? manualReinstallZh : undefined;
  const fallbackNotice = options.manualReinstallNotice ? `${manualReinstallZh}\n\n${manualReinstallEn}` : undefined;
  const baseMarkers = [options.buildMarker].filter(Boolean);
  const markers = [...baseMarkers, ...(options.manualReinstallNotice ? [manualReinstallMarker] : [])];
  if (!sections.features.length && !sections.fixes.length) {
    return {
      body: `${render(options.version, sections, fallbackNotice, fallbackKernel)}\n\n${markers.join("\n")}\n`,
      bodyWithoutNotice: `${render(options.version, sections, undefined, fallbackKernel)}\n\n${baseMarkers.join("\n")}\n`,
      complete: true,
    };
  }
  const result = await translate(sections, desktopProductProfiles[product].name);
  if (typeof result === "string") {
    console.warn(`::warning::DeepSeek 未写出发布说明：${result}`);
    return {
      body: `${render(options.version, sections, fallbackNotice, fallbackKernel)}\n\n${[...markers, pendingMarker].join("\n")}\n`,
      bodyWithoutNotice: `${render(options.version, sections, undefined, fallbackKernel)}\n\n${[...baseMarkers, pendingMarker].join("\n")}\n`,
      complete: false,
      reason: result,
    };
  }
  const body = [render(options.version, result.en, enNotice, kernelEn), "", zhMarker, "", render(options.version, result.zh, zhNotice, kernelZh), "", ...markers, ""].join("\n");
  const bodyWithoutNotice = [render(options.version, result.en, undefined, kernelEn), "", zhMarker, "", render(options.version, result.zh, undefined, kernelZh), "", ...baseMarkers, ""].join("\n");
  return { body, bodyWithoutNotice, complete: true };
}

// 同一个打开的 issue 收集所有失败记录，不为每次发布新开。
export function reportMissingNotes(repo: string, tag: string, reason: string) {
  const message = [
    `${tag} 已发布，但 DeepSeek 没有写出中英文说明，正文暂为提交标题。`,
    `原因：${reason}`,
    "`insufficient_balance` 表示 DeepSeek 余额不足；未配置时设置 `DEEPSEEK_API_KEY`（CI 为仓库 Secret）。",
    "恢复后运行 `bun apps/desktop/shell/scripts/releaseNotes.ts retry`（CI 的 Release notes 工作流每小时也会补写），只改带 `<!-- notes:pending -->` 标记的发布。",
  ].join("\n\n");
  try {
    const found = gh(["issue", "list", "--state", "open", "--search", `"${issueTitle}" in:title`, "--json", "number,title",
      "-q", `.[] | select(.title == "${issueTitle}") | .number`], { repo }).split("\n")[0];
    if (found) gh(["issue", "comment", found, "--body-file", "-"], { repo, input: message });
    else gh(["issue", "create", "--title", issueTitle, "--body-file", "-"], { repo, input: message });
    console.log(found ? `已在 issue #${found} 留言` : "已新建发布说明提醒 issue");
  } catch (error) {
    console.warn(`::warning::提醒 issue 写入失败：${error instanceof Error ? error.message : String(error)}\n${message}`);
  }
}

// 补写：只处理带待补标记的发布，DeepSeek 一失败就停，等下一次再试。
async function retry(tags: string[]) {
  const repo = currentRepo();
  const releases = listReleases(repo);
  const todo = releases.filter(r => r.body.includes(pendingMarker) && (!tags.length || tags.includes(r.tag)));
  console.log(`待补写：${todo.map(r => r.tag).join(" ") || "无"}`);
  for (const release of todo) {
    const productMatch = /^(work|harness|science)-v(.+)$/.exec(release.tag);
    const product: DesktopAppProduct = (productMatch?.[1] as DesktopAppProduct | undefined) ?? "bot";
    const version = productMatch ? productMatch[2]! : release.tag.slice(1);
    const productTargets = targetsForProduct(product);
    const selected = targetNamesForProduct(product).filter(name => release.assets.some(productTargets[name].isInstaller));
    const buildMarker = /<!-- build:\w+ -->/.exec(release.body)?.[0] ?? "";
    const manualReinstallNotice = release.body.includes(manualReinstallMarker);
    const notes = await writeNotes({ repo, version, commit: git("rev-list", "-n", "1", release.tag), selected, buildMarker, manualReinstallNotice, product, tag: release.tag });
    if (!notes.complete) {
      console.warn(`::warning::${release.tag}：${notes.reason}；下次再试`);
      return;
    }
    gh(["release", "edit", release.tag, "--notes-file", "-"], { repo, input: notes.body });
    console.log(`${release.tag}：说明已补写`);
  }
}

if (import.meta.main) {
  const [command, ...rest] = process.argv.slice(2);
  if (command !== "retry") throw new Error("用法：bun apps/desktop/shell/scripts/releaseNotes.ts retry [标签...]");
  await retry(rest);
}
