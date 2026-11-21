import type { HostEvent, HostInput, HostMethod, HostOutput } from "@coda/contracts/hostApi";

/** Resolved by the plugin host, never by an ambient Node/Bun fallback. */
export function call<M extends HostMethod>(method: M, input: HostInput<M>, signal?: AbortSignal): Promise<HostOutput<M>>;
export function events(signal: AbortSignal): AsyncIterable<HostEvent>;
