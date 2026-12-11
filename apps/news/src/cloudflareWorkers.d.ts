// ACT: 只声明 WorkflowEntrypoint 所需的 cloudflare:workers 运行时类型，保持 apps/news 零外部依赖。
declare module "cloudflare:workers" {
  export interface WorkflowEvent<Params = unknown> {
    readonly payload: Readonly<Params>;
    readonly timestamp: Date;
    readonly instanceId: string;
  }
  export interface WorkflowStepConfig {
    retries?: {
      limit: number;
      delay: string | number;
      backoff?: "constant" | "linear" | "exponential";
    };
    timeout?: string | number;
  }
  export interface WorkflowStep {
    do<T>(name: string, callback: () => Promise<T>): Promise<T>;
    do<T>(name: string, config: WorkflowStepConfig, callback: () => Promise<T>): Promise<T>;
  }
  export abstract class WorkflowEntrypoint<TEnv = unknown, TParams = unknown> {
    protected readonly env: TEnv;
    constructor(ctx: unknown, env: TEnv);
    abstract run(event: Readonly<WorkflowEvent<TParams>>, step: WorkflowStep): Promise<unknown>;
  }
}
