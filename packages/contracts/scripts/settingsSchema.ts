import { resolve } from "node:path";
import { writeAtomic } from "@coda/file";
import { z } from "zod";
import { settingsJsonValue, settingsSaveShape } from "../src/settingsSave";

const root = resolve(import.meta.dirname, "../../..");
export const settingsSavePath = resolve(root, "packages/contracts/settingsSaveInput.json");

// 导出 `PUT /api/settings/save` 的 input JSON Schema（Draft 7）。以下 Zod 语义无法由 JSON Schema 表达，Rust 一侧另做同等检查：
// 1. 仓库锁定的 zod@4.6.7 中 `z.string().max()` 与 JSON Schema `maxLength` 一致，均按 Unicode 码点计（`v4/core/checks.js` 的 `util.codePointLength`），
//    但 `isValidUpdateUrl` 里的 `value.length` 与 `personalization.ts` 里的 `content.length` 按 JS UTF-16 码元计，Rust 须分别对齐；
// 2. `int()` 是 JS 安全整数，Schema 里只有 integer；
// 3. 自定义更新源地址的 `refine`（isValidUpdateUrl）与 `desktopUpdateSource === "custom"` 时必须填写地址的跨字段 `refine`；
// 4. Zod 的错误路径与逐语言文案、`refine` 仅在没有类型错误时才运行的顺序。
export async function exportSettingsSaveSchema() {
  const shape = settingsSaveShape({ systemPromptTooLong: max => `系统提示词不能超过 ${max} 个字符` });
  const document = z.toJSONSchema(z.object(shape), {
    target: "draft-7",
    io: "input",
    unrepresentable: "any",
    override({ zodSchema, jsonSchema }) {
      if (Object.is(zodSchema, settingsJsonValue)) for (const key of Object.keys(jsonSchema)) delete jsonSchema[key];
    },
  });
  document.title = "SettingsSaveInput";
  await writeAtomic(settingsSavePath, JSON.stringify(document, null, 2) + "\n");
}

if (import.meta.main) await exportSettingsSaveSchema();
