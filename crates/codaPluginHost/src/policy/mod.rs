//! 内置 Bot 策略专用入口。每轮独占线程、Runtime、Context 和进度闭包。
//! 公开接口只接受枚举和 JSON；没有用户源码、模块加载器或 C1 宿主能力。

mod environment;
mod op;
pub use op::PolicyOp;

use crate::{Cancellation, PluginError, Result, maxStackBytes};
use rquickjs::{Context, Ctx, Error, Function, Module, Persistent, Runtime, Value as JsValue};
use serde_json::Value;
use std::{
    io::{self, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const source: &str = include_str!(concat!(env!("OUT_DIR"), "/botPolicy.js"));
const policyVersion: i32 = 1;
// 20 MiB 角色卡在求值时同时存在 Base64、字节视图和解码结果。
const heapBudget: usize = 160 * 1024 * 1024;
const wireBudget: usize = 32 * 1024 * 1024;
const timeBudget: Duration = Duration::from_secs(5);

struct Command {
    op: PolicyOp,
    json: Vec<u8>,
    cancel: Cancellation,
    reply: SyncSender<Result<Value>>,
}

// 有界写入，避免在调用处先完整复制超限参数再拒绝。
#[derive(Default)]
struct WireBuffer(Vec<u8>);

impl Write for WireBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > wireBudget - self.0.len() {
            return Err(io::Error::other("策略输入超限"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct PolicyWorker {
    commands: Option<SyncSender<Command>>,
    shutdown: Cancellation,
    thread: Option<JoinHandle<()>>,
}

impl PolicyWorker {
    pub fn start() -> Result<Self> {
        let (commands, receiver) = mpsc::sync_channel(1);
        let (ready, started) = mpsc::sync_channel(1);
        let shutdown = Cancellation::new();
        let stop = shutdown.clone();
        let thread = thread::Builder::new()
            .name("botPolicy".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || runWorker(receiver, ready, stop))
            .map_err(|_| PluginError::internal("无法启动内置策略线程"))?;
        let worker = Self {
            commands: Some(commands),
            shutdown,
            thread: Some(thread),
        };
        started.recv().map_err(|_| closed())??;
        Ok(worker)
    }

    /// 同步的进程内调用；异步回合应在阻塞线程上等结果。取消由另一线程的令牌即时通知。
    pub fn call(&self, op: PolicyOp, input: Value, cancellation: Cancellation) -> Result<Value> {
        if cancellation.isCancelled() {
            return Err(PluginError::cancelled());
        }
        let mut bytes = WireBuffer::default();
        serde_json::to_writer(&mut bytes, &input)
            .map_err(|_| PluginError::tooLarge("POLICY_LIMIT", "策略输入超限"))?;
        drop(input);
        let (reply, result) = mpsc::sync_channel(1);
        let command = Command {
            op,
            json: bytes.0,
            cancel: cancellation.clone(),
            reply,
        };
        self.commands
            .as_ref()
            .ok_or_else(closed)?
            .try_send(command)
            .map_err(|error| match error {
                TrySendError::Full(_) => PluginError::busy("内置策略线程正忙"),
                TrySendError::Disconnected(_) => closed(),
            })?;
        // 排队时前一项可能较慢，被取消的调用者也应能独立返回。
        loop {
            if cancellation.isCancelled() {
                return Err(PluginError::cancelled());
            }
            match result.recv_timeout(Duration::from_millis(10)) {
                Ok(reply) => return reply,
                Err(RecvTimeoutError::Disconnected) => return Err(closed()),
                Err(RecvTimeoutError::Timeout) => continue,
            }
        }
    }
}

impl Drop for PolicyWorker {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.commands.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn closed() -> PluginError {
    PluginError::internal("内置策略线程已关闭")
}

struct Budget {
    deadline: Instant,
    cancel: Cancellation,
    stop: Cancellation,
}

impl Budget {
    fn attach(rt: &Runtime, cancel: Cancellation, stop: &Cancellation) -> Self {
        let deadline = Instant::now() + timeBudget;
        let interrupted = cancel.clone();
        let shutdown = stop.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            interrupted.isCancelled() || shutdown.isCancelled() || Instant::now() >= deadline
        })));
        Self {
            deadline,
            cancel,
            stop: stop.clone(),
        }
    }

    fn check(&self) -> Result<()> {
        if self.cancel.isCancelled() || self.stop.isCancelled() {
            return Err(PluginError::cancelled());
        }
        if Instant::now() >= self.deadline {
            return Err(PluginError::cpuLimit());
        }
        Ok(())
    }
}

fn jsError(ctx: &Ctx<'_>, error: Error) -> PluginError {
    if error.is_exception()
        && let Some(exception) = ctx.catch().as_exception()
        && let Some(message) = exception.message()
    {
        return PluginError::new(400, "BOT_POLICY", message);
    }
    PluginError::from(error)
}

// 受信策略只使用内存异步操作。没有可运行的 job 又仍在等待意味着 bundle 不兼容。
fn settle<'js>(ctx: &Ctx<'js>, value: JsValue<'js>, budget: &Budget) -> Result<JsValue<'js>> {
    let Some(promise) = value.as_promise() else {
        return Ok(value);
    };
    loop {
        budget.check()?;
        if let Some(result) = promise.result() {
            return result.map_err(|e| jsError(ctx, e));
        }
        if !ctx.execute_pending_job() {
            return Err(PluginError::internal("内置策略等待不可用的异步能力"));
        }
    }
}

fn load(ctx: Ctx<'_>, budget: &Budget) -> Result<Persistent<Function<'static>>> {
    environment::install(&ctx)?;
    let module =
        Module::declare(ctx.clone(), "coda:bot-policy", source).map_err(|e| jsError(&ctx, e))?;
    let (module, evaluated) = module.eval().map_err(|e| jsError(&ctx, e))?;
    settle(&ctx, evaluated.into_value(), budget)?;
    let namespace = module.namespace()?;
    let names = namespace
        .keys::<String>()
        .collect::<rquickjs::Result<Vec<_>>>()?;
    if names.len() != 2
        || !names.iter().any(|s| s == "policyVersion")
        || !names.iter().any(|s| s == "callBot")
        || namespace.get::<_, JsValue>("policyVersion")?.as_int() != Some(policyVersion)
    {
        return Err(PluginError::internal("内置策略版本或导出不匹配"));
    }
    let call: Function = namespace.get("callBot")?;
    Ok(Persistent::save(&ctx, call))
}

struct Vm {
    // 持久引用先于上下文和运行时释放。
    call: Persistent<Function<'static>>,
    ctx: Context,
    rt: Runtime,
}

impl Vm {
    fn start(stop: &Cancellation) -> Result<Self> {
        let rt = Runtime::new()?;
        rt.set_memory_limit(heapBudget);
        rt.set_max_stack_size(maxStackBytes);
        let budget = Budget::attach(&rt, Cancellation::new(), stop);
        let ctx = Context::full(&rt)?;
        let call = ctx.with(|ctx| load(ctx, &budget));
        budget.check()?;
        Ok(Self {
            call: call?,
            ctx,
            rt,
        })
    }

    fn call(
        &self,
        op: PolicyOp,
        json: Vec<u8>,
        cancel: Cancellation,
        stop: &Cancellation,
    ) -> Result<Value> {
        let budget = Budget::attach(&self.rt, cancel, stop);
        let result = self.ctx.with(|ctx| {
            let input = ctx.json_parse(json).map_err(|e| jsError(&ctx, e))?;
            let call = self.call.clone().restore(&ctx)?;
            let value = call
                .call((op.as_str(), input))
                .map_err(|e| jsError(&ctx, e))?;
            let value = settle(&ctx, value, &budget)?;
            // TS 按 UTF-16 切片可能留下孤立代理项。进入 UTF-8 DTO 时按 TextEncoder 规则替换。
            let normalize: Function = ctx.globals().get("codaWireString")?;
            let text = ctx
                .json_stringify_replacer(value, normalize)?
                .ok_or_else(|| PluginError::internal("内置策略返回了空值"))?
                .to_cstring()?;
            if text.len() > wireBudget {
                return Err(PluginError::tooLarge("POLICY_LIMIT", "策略输出超限"));
            }
            serde_json::from_str(&text).map_err(|_| PluginError::internal("内置策略返回无效 JSON"))
        });
        budget.check()?;
        result
    }
}

fn runWorker(commands: Receiver<Command>, ready: SyncSender<Result<()>>, stop: Cancellation) {
    let vm = match Vm::start(&stop) {
        Ok(vm) => vm,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }
    for command in commands {
        if stop.isCancelled() {
            break;
        }
        if command.cancel.isCancelled() {
            // 尚未交给 VM，不会影响这个回合上一次已完成的进度状态。
            let _ = command.reply.send(Err(PluginError::cancelled()));
            continue;
        }
        let result = vm.call(command.op, command.json, command.cancel, &stop);
        // 超时或取消可能打断一次进度闭包更新，丢弃整轮 worker 防止复用半完成状态。
        let interrupted = result
            .as_ref()
            .is_err_and(|e| e.fatal || e.code == "CANCELLED");
        let _ = command.reply.send(result);
        if interrupted {
            break;
        }
    }
}
