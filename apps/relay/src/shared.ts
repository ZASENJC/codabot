import type { RelayAccount } from "./relayAccount";

export interface Env {
  RELAY: DurableObjectNamespace<RelayAccount>;
  SSO_ORIGIN: string;
  WORKBENCH_ORIGIN: string;
  RELAY_TICKET_SECRET: string;
}

export type Tenant = "coda" | "siteA" | "siteB";
export type Identity = { sub: string; tenant: Tenant; sid: string; azp: string; exp: number };

export const encoder = new TextEncoder();
export const decoder = new TextDecoder();
export const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const unavailableMessage = "服务暂时不可用，请稍后再试";
export const safeMethods = new Set(["GET", "HEAD", "OPTIONS"]);

export class RelayError extends Error {
  constructor(readonly status: number, message: string) {
    super(message);
  }
}

export function json(status: number, data: unknown, message = "", headers: Record<string, string> = {}) {
  return Response.json({ code: status, data, message }, { status, headers: { "cache-control": "no-store", ...headers } });
}

export function fail(status: number, message: string, headers: Record<string, string> = {}) {
  return json(status, null, message, headers);
}

export function errorResponse(error: unknown) {
  if (error instanceof RelayError) return fail(error.status, error.status >= 500 ? unavailableMessage : error.message);
  return fail(503, unavailableMessage);
}

export function fromBase64Url(value: string) {
  return Uint8Array.from(atob(value.replaceAll("-", "+").replaceAll("_", "/")), char => char.charCodeAt(0));
}
