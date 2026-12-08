import type { InjectionKey, Ref } from "vue";

export type ImageEditorSavePayload = {
  blob: Blob;
  mimeType: string;
  width: number;
  height: number;
  /** 若本次编辑已在工作区落盘，则带回相对路径 */
  workspacePath?: string;
  /** 当前版本是否经过编辑（false 表示原图） */
  modified: boolean;
  /** 本次保存所基于的工具或步骤描述 */
  summary: string;
};

export type ImageEditorGridTile = {
  row: number;
  column: number;
  blob: Blob;
  width: number;
  height: number;
};

export type ImageEditorGridPayload = {
  rows: number;
  columns: number;
  tiles: ImageEditorGridTile[];
};

export type ImageEditorContext = {
  directory: Ref<string | undefined>;
  sourcePath: Ref<string | undefined>;
  allowAiEdit?: Ref<boolean | undefined>;
};

export const imageEditorContextKey: InjectionKey<ImageEditorContext> = Symbol("imageEditorContext");
