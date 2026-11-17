import { z } from "zod";
import type { ToolDefinition, ToolPlugin } from "@coda/tools-scaffold/runtime";
import { createSearchTools } from "./search.ts";

const configSchema = z.object({ readOnly: z.boolean().default(false) }).strict();
const downloadImageSchema = z.object({ url: z.string().trim().min(1).max(8192).describe("Public HTTP(S) direct image URL") }).strict();

const plugin: ToolPlugin = {
  validateConfig: config => configSchema.parse(config),
  createTools({ cwd, config, files, sdk }) {
    const { readOnly } = configSchema.parse(config);
    const tools: ToolDefinition[] = [
      sdk.defineTool(sdk.createReadToolDefinition(cwd, { operations: {
        readFile: path => files.readFile(path, true),
        access: path => files.access(path, true),
        detectImageMimeType: path => files.detectImageMimeType(path, true),
      } })),
      sdk.defineTool(sdk.createLsToolDefinition(cwd, { operations: {
        exists: async path => {
          try { await files.access(path, true); return true; }
          catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return false; throw error; }
        },
        stat: path => files.stat(path, true),
        readdir: path => files.readdir(path, true),
      } })),
      ...createSearchTools(files),
    ];
    if (!readOnly) {
      tools.splice(1, 0,
        sdk.defineTool(sdk.createWriteToolDefinition(cwd, { operations: {
          writeFile: files.writeFile,
          mkdir: path => files.mkdir(path, true),
        } })),
        sdk.defineTool(sdk.createEditToolDefinition(cwd, { operations: { readFile: files.readFile, access: files.access, writeFile: files.writeFile } })),
      );
      tools.push({
        name: "downloadImage",
        label: "下载图片",
        description: "Download a public HTTP(S) image into the current workspace and return its workspace-relative path and MIME type. Supports PNG, JPEG, WebP, GIF, AVIF and BMP up to 20 MB each; not images behind a login, SVG, or local and private-network addresses. The host chooses the output path.",
        promptSnippet: "Download a remote image into the workspace and return a relative path for previews and reference assets.",
        promptGuidelines: ["Save remote images with downloadImage, not web_fetch, write or FFmpeg; then show the returned workspace-relative path as a Markdown image, e.g. ![image](<assets/chatImages/name.jpg>)."],
        parameters: z.toJSONSchema(downloadImageSchema, { io: "input", target: "draft-07" }),
        executionMode: "sequential",
        async execute(toolCallId, params, signal) {
          signal?.throwIfAborted();
          const { url } = downloadImageSchema.parse(params);
          const result = await files.importImage(url);
          signal?.throwIfAborted();
          return {
            content: [{ type: "text", text: `图片已保存到工作区：${result.path}\nMIME 类型：${result.mimeType}\n![下载图片](<${result.path}>)` }],
            details: result,
          };
        },
      });
    }
    return tools.map(tool => ({
      ...tool,
      promptGuidelines: [
        ...(tool.promptGuidelines ?? []),
        ...(readOnly ? ["The file tools are read-only in this session; they cannot write or edit files. Other tools keep their own capabilities."] : []),
      ],
    }));
  },
};

export default plugin;
