import * as local from "./memoryLocal";
import { isProviderVaultAuthorityExpected, requireProviderVaultAuthority } from "./desktop/providerVaultAuthority";
import type { MemoryWrite, MemoryEntry } from "./memoryLocal";

export { memoryLimits, searchTerms, type MemoryEntry, type MemoryWrite } from "./memoryLocal";

export function usesNativeMemory() {
  return process.env.CODA_RUST_MEMORY === "1" || isProviderVaultAuthorityExpected();
}

function call<T>(op: string, args: object = {}) {
  return requireProviderVaultAuthority().memory<T>({ op, ...args });
}

export function configureMemory(enabled: boolean, model?: string) {
  if (usesNativeMemory()) return call<null>("configure", { enabled, model });
}

export async function memoryGeneration() {
  return usesNativeMemory() ? call<string>("generation") : String(local.memoryGeneration());
}

export async function addMemory(write: MemoryWrite, generation?: string) {
  if (usesNativeMemory()) return call<MemoryEntry>("add", { write, generation });
  assertGeneration(generation);
  return local.addMemory(write);
}

function assertGeneration(generation?: string) {
  if (generation !== undefined && generation !== String(local.memoryGeneration())) throw Object.assign(new Error("记忆库已变更"), { status: 409 });
}

export async function updateMemory(id: string, scopes: string[], write: Omit<MemoryWrite, "scope" | "pinned">, generation?: string) {
  if (usesNativeMemory()) return call<MemoryEntry>("update", { id, scopes, write, generation });
  assertGeneration(generation);
  return local.updateMemory(id, scopes, write);
}

export async function invalidateMemory(id: string, scopes: string[], reason: string, generation?: string) {
  if (usesNativeMemory()) return call<null>("invalidate", { id, scopes, reason, generation });
  assertGeneration(generation);
  local.invalidateMemory(id, scopes, reason);
}

export async function searchMemories(scopes: string[], query = "") {
  return usesNativeMemory() ? call<MemoryEntry[]>("search", { scopes, query }) : local.searchMemories(scopes, query);
}

export async function hybridSearch(scopes: string[], query: string, model: string, vector: Float32Array) {
  return usesNativeMemory() ? call<MemoryEntry[]>("hybrid", { scopes, query, model, vector: Array.from(vector) }) : local.hybridSearch(scopes, query, model, vector);
}

export async function pendingEmbeddings(model: string, limit: number) {
  if (usesNativeMemory()) return call<{ generation: string; rows: { id: string; content: string }[] }>("pending", { model });
  return { generation: String(local.memoryGeneration()), rows: local.pendingEmbeddings(model, limit) };
}

export async function saveEmbeddings(model: string, items: { id: string; vector: Float32Array }[], generation: string) {
  if (usesNativeMemory()) return call<null>("embeddings", { model, generation, items: items.map(({ id, vector }) => ({ id, vector: Array.from(vector) })) });
  if (generation === String(local.memoryGeneration())) local.saveEmbeddings(model, items);
}

export async function embeddingStats(model: string) {
  return usesNativeMemory() ? call<ReturnType<typeof local.embeddingStats>>("stats", { model }) : local.embeddingStats(model);
}

export async function pinnedMemories(scope: string) {
  return usesNativeMemory() ? call<string[]>("pinned", { scope }) : local.pinnedMemories(scope);
}

export async function countMemories() {
  return usesNativeMemory() ? call<number>("count") : local.countMemories();
}

export async function clearMemories() {
  return usesNativeMemory() ? call<number>("clear") : local.clearMemories();
}

export async function removeMemoryScopes(scopes: string[]) {
  return usesNativeMemory() ? call<number>("remove", { scopes }) : local.removeMemoryScopes(scopes);
}

export function memoryDocument(admin: boolean, content?: string, revision?: string) {
  return call<{ content: string; revision: string }>(content === undefined ? "readDocument" : "saveDocument", { admin, content, revision });
}

export function memoryNickname(nickname: string) {
  return call<{ content: string; revision: string }>("nickname", { nickname });
}
