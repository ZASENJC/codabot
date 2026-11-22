import type { AiAssistantMessage, AiAssistantMessageEvent, AiEventStream } from "@coda/contracts/ai";

class CodaAiEventStream implements AiEventStream {
  private queue: AiAssistantMessageEvent[] = [];
  private waiting: ((result: IteratorResult<AiAssistantMessageEvent>) => void)[] = [];
  private done = false;
  private finalResult: Promise<AiAssistantMessage>;
  private resolveResult!: (message: AiAssistantMessage) => void;
  private startedAt = Date.now();
  private startedAtMonotonic = performance.now();

  constructor() {
    this.finalResult = new Promise(resolve => { this.resolveResult = resolve; });
  }

  push(event: AiAssistantMessageEvent): void {
    if (this.done) return;
    if (event.type === "done") this.time(event.message);
    if (event.type === "error") this.time(event.error);
    if (event.type === "done" || event.type === "error") {
      this.done = true;
      this.resolveResult(event.type === "done" ? event.message : event.error);
    }
    const waiter = this.waiting.shift();
    if (waiter) waiter({ value: event, done: false });
    else this.queue.push(event);
  }

  end(result?: AiAssistantMessage): void {
    if (result !== undefined && !this.done) this.time(result);
    this.done = true;
    if (result !== undefined) this.resolveResult(result);
    for (const waiter of this.waiting.splice(0)) waiter({ value: undefined, done: true });
  }

  result(): Promise<AiAssistantMessage> {
    return this.finalResult;
  }

  async *[Symbol.asyncIterator](): AsyncIterator<AiAssistantMessageEvent> {
    while (true) {
      if (this.queue.length) yield this.queue.shift()!;
      else if (this.done) return;
      else {
        const result = await new Promise<IteratorResult<AiAssistantMessageEvent>>(resolve => { this.waiting.push(resolve); });
        if (result.done) return;
        yield result.value;
      }
    }
  }

  private time(message: AiAssistantMessage) {
    if (this.done || message.durationMs !== undefined || message.timestamp < this.startedAt) return;
    message.durationMs = Math.max(0, Math.round(performance.now() - this.startedAtMonotonic));
  }
}

export function createAiEventStream(): AiEventStream {
  return new CodaAiEventStream();
}
