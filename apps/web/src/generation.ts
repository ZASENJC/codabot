import { defaultImageRatio, defaultImageSize, imageRatios } from "@coda/canvas/image";
import { autoModels, resolveModelChoice } from "@coda/contracts/modelCatalog";
import type { Card } from "./board";
import type { Model, Parameters } from "./types";

// 生成表单与「在本地 Coda 中打开」共用，带到桌面的内容与网页提交的一致。

// 没选过模型时用目录里的第一个，关联账号的只在亲自选过时用。
export function modelOf({ kind, params }: Card, models: Model[]) {
  const choices = models.filter(item => item.kind === kind);
  return params.modelId ? resolveModelChoice(params.modelId, choices) : autoModels(choices)[0];
}

// 有些音乐模型只支持自定义模式，不看用户上次选的是哪种。
export function usesCustom({ kind, params }: Card, model?: Model) {
  return kind === "music" && (!!params.custom || !!model?.music?.customOnly || model?.music?.simpleMode === false);
}

// 图片的尺寸与比例。没选过，或换了模型后不再支持时，与桌面取同样的默认值。
export function pictureOutput(params: Parameters, model?: Model) {
  const sizes = model?.sizes ?? [];
  const size = defaultImageSize(sizes, params.size);
  const ratios = imageRatios(model?.ratios ?? [], size);
  return { sizes, size, ratios, ratio: defaultImageRatio(ratios, params.ratio) };
}

// 连接的文本排在自己填写的内容前面。
export function withTexts(own: string | undefined, sources: Card[]) {
  return [...sources.filter(item => item.kind === "text").map(item => item.params.prompt), own].filter(Boolean).join("\n");
}
