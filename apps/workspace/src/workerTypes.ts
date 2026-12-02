// 最小精简 Cloudflare Workers 运行时绑定类型声明，避免引入大型生成 d.ts 并兼容 oxc 纯 Rust 打包。

export interface D1Meta {
  changes?: number;
  last_row_id?: number;
  duration?: number;
}

export interface D1Result<T = Record<string, unknown>> {
  results: T[];
  success: boolean;
  meta: D1Meta;
}

export interface D1PreparedStatement {
  bind(...values: unknown[]): D1PreparedStatement;
  first<T = Record<string, unknown>>(colName?: string): Promise<T | null>;
  run<T = Record<string, unknown>>(): Promise<D1Result<T>>;
  all<T = Record<string, unknown>>(): Promise<D1Result<T>>;
}

export interface D1Database {
  prepare(query: string): D1PreparedStatement;
  batch<T = Record<string, unknown>>(statements: D1PreparedStatement[]): Promise<D1Result<T>[]>;
}

export interface R2HttpMetadata {
  contentType?: string;
  contentDisposition?: string;
  cacheControl?: string;
}

export interface R2PutOptions {
  httpMetadata?: R2HttpMetadata;
  customMetadata?: Record<string, string>;
}

export interface R2Range {
  offset?: number;
  length?: number;
  suffix?: number;
}

export interface R2GetOptions {
  range?: R2Range;
}

export interface R2Object {
  key: string;
  size: number;
  etag: string;
  httpMetadata?: R2HttpMetadata;
  range?: { offset: number; length: number };
}

export interface R2ObjectBody extends R2Object {
  body: ReadableStream<Uint8Array>;
  arrayBuffer(): Promise<ArrayBuffer>;
}

export interface R2Bucket {
  get(key: string, options?: R2GetOptions): Promise<R2ObjectBody | null>;
  head(key: string): Promise<R2Object | null>;
  put(
    key: string,
    value: ArrayBuffer | Uint8Array | ReadableStream<Uint8Array> | string | Blob,
    options?: R2PutOptions,
  ): Promise<R2Object | null>;
  delete(keys: string | string[]): Promise<void>;
}

export interface ExecutionContext {
  waitUntil(promise: Promise<unknown>): void;
  passThroughOnException(): void;
}

export interface Env {
  DB: D1Database;
  BUCKET?: R2Bucket;
  ADMIN_SECRET?: string;
  TURNSTILE_SECRET_KEY?: string;
}

export type MemberRole = "owner" | "admin" | "editor" | "viewer";
export type MemberStatus = "active" | "revoked";
export type SpaceKind = "general" | "docs" | "opsKb" | "research";
export type DocType = "doc" | "runbook" | "report";
export type ProposalSourceKind = "codaBot" | "localMcp" | "remoteMcp" | "manual";
export type ProposalStatus = "pending" | "approved" | "rejected";
export type TodoStatus = "todo" | "doing" | "done" | "archived";
export type TodoPriority = "low" | "medium" | "high" | "urgent";
export type AttachmentOwnerType = "doc" | "todo" | "surveyResponse";
