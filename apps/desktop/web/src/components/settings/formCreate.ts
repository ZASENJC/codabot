import { ensureElementPlus } from "@/lib/elementPlus";
import type formCreateRuntime from "@form-create/element-ui";

export type { Api, Options, Rule } from "@form-create/element-ui";
export type FormCreate = typeof formCreateRuntime;

let loading: Promise<FormCreate> | undefined;

export function loadFormCreate(): Promise<FormCreate> {
  return loading ??= Promise.all([
    ensureElementPlus(),
    import("@form-create/element-ui"),
  ]).then(([{ elementPlus }, { default: formCreate }]) => {
    for (const [name, component] of Object.entries({
      "el-form": elementPlus.ElForm,
      "el-form-item": elementPlus.ElFormItem,
      "el-row": elementPlus.ElRow,
      "el-col": elementPlus.ElCol,
      "el-input": elementPlus.ElInput,
      "el-input-number": elementPlus.ElInputNumber,
      "el-switch": elementPlus.ElSwitch,
      "el-select": elementPlus.ElSelect,
      "el-option": elementPlus.ElOption,
      "el-checkbox": elementPlus.ElCheckbox,
      "el-checkbox-group": elementPlus.ElCheckboxGroup,
      "el-radio": elementPlus.ElRadio,
      "el-radio-group": elementPlus.ElRadioGroup,
    })) formCreate.component(name, component);
    return formCreate;
  }).catch(error => {
    loading = undefined;
    throw error;
  });
}
