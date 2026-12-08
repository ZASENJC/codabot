import { z } from "zod";
import { newsTones } from "./news";

// `PUT /api/settings/save` 的请求结构。桌面 Rust 宿主（coda-runtime 的 settings 路由）与 Android 上的 Bun 路由共用同一份定义；
// 前者读取 `settingsSaveInput.json`（由 exportContracts 导出的 input JSON Schema）先做结构校验，再补做 Zod 的不可导出检查，
// 因此这里的任何字段、上限或取值改动都要重新导出并同步 Rust 一侧的 UTF-16 长度、整数、跨字段检查。
export const maxSystemPromptLength = 50000;
export const maxUpdateUrlLength = 2048;
export const updateSources = ["auto", "official", "github", "custom"] as const;
export const kernelValues = ["pi", "codacli"] as const;

export const updateUrlRequirement = "自定义更新源必须是不含账号、查询参数或锚点的 HTTP(S) 地址";
export const customUrlRequired = "选择自定义更新源前，请先填写有效地址";

// 与桌面更新读取共用：只接受不含账号、查询参数与锚点的 HTTP(S) 地址，前后不能有空白。
export function isValidUpdateUrl(value: unknown): value is string {
  if (typeof value !== "string" || !value || value.length > maxUpdateUrlLength || value.trim() !== value || !URL.canParse(value)) return false;
  const url = new URL(value);
  return (url.protocol === "http:" || url.protocol === "https:") && !url.username && !url.password && !url.search && !url.hash;
}

export interface SettingsSaveMessages {
  systemPromptTooLong(max: number): string;
}

// 表示“任意 JSON 值”，导出 JSON Schema 时对应空 schema。
export const settingsJsonValue = z.json();

export function settingsSaveShape(messages: SettingsSaveMessages) {
  return {
    settings: z.record(z.string(), settingsJsonValue).and(z.object({
      agentSystemPrompt: z.string().max(maxSystemPromptLength, { error: () => messages.systemPromptTooLong(maxSystemPromptLength) }).optional(),
      desktopUpdateSource: z.enum(updateSources).optional(),
      desktopUpdateCustomUrl: z.string().max(maxUpdateUrlLength).refine(value => !value || isValidUpdateUrl(value), updateUrlRequirement).optional(),
      mcp: z.object({ enabled: z.boolean().optional(), token: z.string().optional(), port: z.number().int().min(1).max(65535).optional() }).optional(),
      workbench: z.object({ enabled: z.boolean().optional() }).optional(),
      harness: z.object({ enabled: z.boolean().optional() }).optional(),
      science: z.object({ enabled: z.boolean().optional() }).optional(),
      news: z.object({
        enabled: z.boolean().optional(),
        useOfficialFeed: z.boolean().optional(),
        disabledChannels: z.array(z.string().max(64)).max(32).optional(),
        defaultTone: z.enum(newsTones).optional(),
        cloudBaseUrl: z.string().max(maxUpdateUrlLength).refine(value => !value || isValidUpdateUrl(value), updateUrlRequirement).optional(),
      }).optional(),
      agent: z.object({ kernel: z.enum(kernelValues).optional() }).optional(),
      deviceLink: z.object({ autoStart: z.boolean().optional(), startHidden: z.boolean().optional() }).optional(),
    })).refine(value => value.desktopUpdateSource !== "custom" || !!value.desktopUpdateCustomUrl, {
      path: ["desktopUpdateCustomUrl"], message: customUrlRequired,
    }),
  };
}
