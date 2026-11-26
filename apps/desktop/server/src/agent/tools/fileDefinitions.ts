// 这些声明也是模型提示词和程序化调用契约；运行时仅依赖宿主。

export const readDefinition = {
  name: "read",
  label: "read",
  description: "Read the contents of a file. Supports text files and images (jpg, png, gif, webp, bmp). Images are sent as attachments. For text files, output is truncated to 2000 lines or 50KB (whichever is hit first). Use offset/limit for large files. When you need the full file, continue with offset until complete.",
  promptSnippet: "Read file contents",
  promptGuidelines: ["Use read to examine files instead of cat or sed."],
  parameters: {
    type: "object",
    required: ["path"],
    properties: {
      path: { type: "string", description: "Path to the file to read (relative or absolute)" },
      offset: { type: "number", description: "Line number to start reading from (1-indexed)" },
      limit: { type: "number", description: "Maximum number of lines to read" },
    },
  },
  outputSchema: {
    anyOf: [
      { type: "string" },
      {
        type: "object",
        required: ["type", "data", "mimeType", "note"],
        properties: {
          type: { type: "string", const: "image" },
          data: { type: "string" },
          mimeType: { type: "string" },
          note: { type: "string" },
        },
      },
    ],
  },
  constrainedSampling: { type: "json_schema", strict: "prefer" },
};

export const writeDefinition = {
  name: "write",
  label: "write",
  description: "Write content to a file. Creates the file if it doesn't exist, overwrites if it does. Automatically creates parent directories.",
  promptSnippet: "Create or overwrite files",
  promptGuidelines: ["Use write only for new files or complete rewrites."],
  parameters: {
    type: "object",
    required: ["path", "content"],
    properties: {
      path: { type: "string", description: "Path to the file to write (relative or absolute)" },
      content: { type: "string", description: "Content to write to the file" },
    },
  },
  constrainedSampling: { type: "json_schema", strict: "prefer" },
};

export const editDefinition = {
  name: "edit",
  label: "edit",
  description: "Edit a single file using exact text replacement. Every edits[].oldText must match a unique, non-overlapping region of the original file. If two changes affect the same block or nearby lines, merge them into one edit instead of emitting overlapping edits. Do not include large unchanged regions just to connect distant changes.",
  promptSnippet: "Make precise file edits with exact text replacement, including multiple disjoint edits in one call",
  promptGuidelines: [
    "Use edit for targeted changes. Batch changes to one file in a single call.",
    "Each edits[].oldText must exactly and uniquely match the original file. Keep matches short and non-overlapping; merge nearby changes without including large unchanged regions.",
  ],
  parameters: {
    type: "object",
    required: ["path", "edits"],
    properties: {
      path: { type: "string", description: "Path to the file to edit (relative or absolute)" },
      edits: {
        type: "array",
        items: {
          type: "object",
          required: ["oldText", "newText"],
          properties: {
            oldText: {
              type: "string",
              description: "Exact text for one targeted replacement. It must be unique in the original file and must not overlap with any other edits[].oldText in the same call.",
            },
            newText: { type: "string", description: "Replacement text for this targeted edit." },
          },
        },
        description: "One or more targeted replacements. Each edit is matched against the original file, not incrementally. Do not include overlapping or nested edits. If two changes touch the same block or nearby lines, merge them into one edit instead.",
      },
    },
  },
  constrainedSampling: { type: "json_schema", strict: "prefer" },
  renderShell: "self",
};

export const lsDefinition = {
  name: "ls",
  label: "ls",
  description: "List directory contents. Returns entries sorted alphabetically, with '/' suffix for directories. Includes dotfiles. Output is truncated to 500 entries or 50KB (whichever is hit first).",
  promptSnippet: "List directory contents",
  parameters: {
    type: "object",
    properties: {
      path: { type: "string", description: "Directory to list (default: current directory)" },
      limit: { type: "number", description: "Maximum number of entries to return (default: 500)" },
    },
  },
};

export const bashDefinition = {
  name: "bash",
  label: "bash",
  description: "Execute a bash command in the current working directory. Returns stdout and stderr. Output is truncated to last 2000 lines or 50KB (whichever is hit first). If truncated, full output is saved to a temp file. Optionally provide a timeout in seconds.",
  promptSnippet: "Execute bash commands (ls, grep, find, etc.)",
  parameters: {
    type: "object",
    required: ["command"],
    properties: {
      command: { type: "string", description: "Shell command to execute" },
      timeout: { type: "number", description: "Timeout in seconds (optional, no default timeout)" },
    },
  },
  outputSchema: {
    type: "object",
    required: ["output", "truncated", "exit_code", "wall_time_seconds"],
    properties: {
      output: { type: "string", description: "Combined stdout and stderr, possibly truncated" },
      truncated: { type: "boolean" },
      full_output_path: { type: "string", description: "Full output, when truncated" },
      exit_code: { type: "number" },
      wall_time_seconds: { type: "number" },
    },
  },
  constrainedSampling: { type: "json_schema", strict: "prefer" },
};
