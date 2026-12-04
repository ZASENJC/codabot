declare module "katex" {
  export interface KatexOptions {
    displayMode?: boolean;
    throwOnError?: boolean;
    strict?: boolean | "ignore" | "warn" | "error";
    macros?: Record<string, string>;
  }

  export function renderToString(tex: string, options?: KatexOptions): string;
}
