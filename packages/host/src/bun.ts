import { createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { createConnection } from "node:net";
import { hostCallSchema, hostEventSchema, hostOperations, hostReplySchema, type HostEvent } from "@coda/contracts/hostApi";
import type * as hostApi from "./index";

type Host = typeof hostApi;
type Ticket = { port: number; secret: string };
const disconnected = () => new Error("Private host connection closed");

/** Trusted Bun adapter only. The loader exposes the returned call/events functions, not this factory. */
export async function connectHost(ticket: Ticket, lifetime: AbortSignal): Promise<Host> {
  lifetime.throwIfAborted();
  if (!Number.isInteger(ticket.port) || ticket.port < 1 || ticket.port > 65535
      || !/^[A-Za-z0-9+/]{43}=$/.test(ticket.secret)) throw new Error("Invalid host ticket");
  const socket = createConnection({ host: "127.0.0.1", port: ticket.port });
  const secret = Buffer.from(ticket.secret, "base64");
  const nonce = randomBytes(32);
  const ready = Promise.withResolvers<void>();
  const pending = new Map<string, ReturnType<typeof Promise.withResolvers<unknown>>>();
  const listeners = new Set<ReadableStreamDefaultController<HostEvent>>();
  let phase: "challenge" | "confirm" | "open" = "challenge";
  let stopped = false;
  let sequence = 0;
  let buffer = "";
  const timer = setTimeout(() => socket.destroy(disconnected()), 5000);
  const close = () => {
    if (stopped) return;
    stopped = true;
    clearTimeout(timer);
    lifetime.removeEventListener("abort", abort);
    secret.fill(0);
    ready.reject(disconnected());
    for (const request of pending.values()) request.reject(disconnected());
    pending.clear();
    for (const controller of listeners) controller.error(disconnected());
    listeners.clear();
    socket.destroy();
  };
  const abort = () => close();
  lifetime.addEventListener("abort", abort, { once: true });
  socket.on("error", close).on("close", close);
  socket.on("connect", () => socket.write(`${nonce.toString("base64")}\n`));

  function receive(line: string) {
    if (phase === "challenge") {
      const parts = line.match(/^([A-Za-z0-9+/]{43}=)\.([A-Za-z0-9+/]{43}=)$/);
      if (!parts) throw disconnected();
      const sign = (role: number) => createHmac("sha256", secret).update(Buffer.from([role]))
        .update(nonce).update(Buffer.from(parts[1], "base64")).digest();
      if (!timingSafeEqual(sign(1), Buffer.from(parts[2], "base64"))) throw disconnected();
      socket.write(`${sign(2).toString("base64")}\n`);
      secret.fill(0);
      phase = "confirm";
      return;
    }
    if (phase === "confirm") {
      if (line !== "ready") throw disconnected();
      phase = "open";
      clearTimeout(timer);
      ready.resolve();
      return;
    }
    const frame = JSON.parse(line);
    if (Object.hasOwn(frame, "type")) {
      const event = hostEventSchema.parse(frame);
      for (const listener of listeners) {
        if ((listener.desiredSize ?? 0) > 0) listener.enqueue(event);
        else { listener.error(new Error("Host event queue full")); listeners.delete(listener); }
      }
      return;
    }
    const reply = hostReplySchema.parse(frame);
    const request = pending.get(reply.id);
    if (!request) throw disconnected();
    pending.delete(reply.id);
    if (reply.state === "ok") request.resolve(reply.output);
    else request.reject(Object.assign(new Error(reply.error.message), reply.error));
  }

  socket.setEncoding("utf8");
  socket.on("data", (chunk: string) => {
    try {
      buffer += chunk;
      let end;
      while ((end = buffer.indexOf("\n")) !== -1) {
        if (end > 3 * 1024 * 1024) throw disconnected();
        receive(buffer.slice(0, end));
        buffer = buffer.slice(end + 1);
      }
      if (buffer.length > 3 * 1024 * 1024) throw disconnected();
    } catch { close(); }
  });
  await ready.promise;
  const call: Host["call"] = async (method, input, signal) => {
    signal?.throwIfAborted();
    if (stopped) throw disconnected();
    if (pending.size >= 4 || sequence >= 256) throw Object.assign(new Error("Host call limit"), { status: 429, code: "BUSY" });
    const id = String(++sequence);
    const data = JSON.stringify(hostCallSchema.parse({ version: 1, id, method, input }));
    if (Buffer.byteLength(data) > 128 * 1024) throw Object.assign(new Error("Host frame too large"), { status: 413, code: "FRAME_LIMIT" });
    signal?.throwIfAborted();
    const request = Promise.withResolvers<unknown>();
    pending.set(id, request);
    // Retain the slot until Rust acknowledges or the connection dies, even on a late cancellation.
    const cancel = () => { socket.write(`${JSON.stringify({ version: 1, id })}\n`); request.reject(signal?.reason); };
    signal?.addEventListener("abort", cancel, { once: true });
    socket.write(`${data}\n`);
    try {
      return hostOperations[method].output.parse(await request.promise) as Awaited<ReturnType<typeof hostApi.call<typeof method>>>;
    } finally {
      signal?.removeEventListener("abort", cancel);
    }
  };
  const events: Host["events"] = async function* (signal) {
    signal.throwIfAborted();
    if (stopped) throw disconnected();
    if (listeners.size >= 8) throw new Error("Too many host event subscribers");
    let listener!: ReadableStreamDefaultController<HostEvent>;
    const stream = new ReadableStream<HostEvent>({ start(controller) { listener = controller; } }, { highWaterMark: 8 });
    const reader = stream.getReader();
    const end = () => { if (listeners.delete(listener)) void reader.cancel(); };
    listeners.add(listener);
    signal.addEventListener("abort", end, { once: true });
    try {
      while (true) {
        const next = await reader.read();
        if (next.done || signal.aborted) return;
        yield next.value;
      }
    } finally {
      listeners.delete(listener);
      signal.removeEventListener("abort", end);
      reader.releaseLock();
    }
  };
  return { call, events };
}
