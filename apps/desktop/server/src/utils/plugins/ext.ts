import { lstat, readFile } from "@coda/file";
import { dirname, resolve } from "node:path";
import { z } from "zod";
import { t } from "@/lib/i18n";
import conf from "@/utils/conf";
import { configFields, configRulesSchema, declaredConfig, validateNodeConfig } from "@/utils/plugins/nodes";
import { extNameSchema, parseExtMetadata } from "@coda/server-kit/plugins";

export { extNameSchema };
export const parseExt = parseExtMetadata;
export const extDirectory = resolve(dirname(conf.path), "ext");

export async function readExt(name: string) {
  extNameSchema.parse(name);
  const path = resolve(extDirectory, `${name}.umd.js`);
  const file = await lstat(path);
  if (!file.isFile()) throw Object.assign(new Error("文件扩展必须是普通文件"), { status: 400 });
  if (file.size > 20 * 1024 * 1024) throw Object.assign(new Error("文件扩展不能超过 20 MB"), { status: 413 });
  const source = await readFile(path, "utf8");
  return { ...parseExt(source, name), revision: Bun.hash(source).toString(16) };
}

export function getExtConfig(extension: { name: string; configRules: z.infer<typeof configRulesSchema> }) {
  const configs = conf.get("extConfigs", {});
  return validateExtConfig(extension.configRules, Object.hasOwn(configs, extension.name) ? configs[extension.name]! : {});
}

export function validateExtConfig(rules: z.infer<typeof configRulesSchema>, config: Record<string, unknown>) {
  const parsed = validateNodeConfig(rules, config);
  for (const { rule } of configFields(rules)) {
    if (typeof rule.field !== "string" || !Object.hasOwn(parsed, rule.field)) continue;
    const value = parsed[rule.field];
    const props = rule.props && typeof rule.props === "object" && !Array.isArray(rule.props) ? rule.props : {};
    const label = typeof rule.title === "string" && rule.title.trim() ? rule.title : rule.field;
    let message = "";
    if (rule.type === "inputNumber") {
      if (typeof value !== "number" || !Number.isFinite(value)) message = t`${label}必须为数字`;
      else if (typeof props.min === "number" && value < props.min) message = t`${label}不能小于${props.min}`;
      else if (typeof props.max === "number" && value > props.max) message = t`${label}不能大于${props.max}`;
    } else if (rule.type === "switch" && value !== (props.activeValue ?? true) && value !== (props.inactiveValue ?? false)) {
      message = t`${label}的开关值无效`;
    }
    // ACT: 仅校验已支持的标准控件；自定义控件保留其值，新增控件时再补对应规则。
    if (message) throw Object.assign(new Error(message), { status: 400 });
  }
  return parsed;
}
