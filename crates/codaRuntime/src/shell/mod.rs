//! 宿主在审查并绑定实际命令和工作目录后调用；手机本机不登记终端。
#![allow(non_snake_case, non_upper_case_globals)]

use serde_json::{Value, json};
use std::path::Path;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod execute;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod output;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod process;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub mod services;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use execute::{StreamEnd, runShell, runStream};
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod unsupported;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub use unsupported::{runShell, services};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShellMode {
    Host,
    /// Coda 对话：在 Coda 专属目录或绑定的工作区里运行。
    Coda,
    /// Harness 对话：在当前工程目录里运行，可把命令留在后台作为挂在会话上的服务。
    Work,
}

impl ShellMode {
    /// 宿主自己的命令不设上限；Agent 发起的命令统一限时、限输出。手机本机不执行命令，用不到。
    #[cfg_attr(not(any(target_os = "linux", target_os = "macos", windows)), allow(dead_code))]
    pub(crate) fn limited(self) -> bool {
        self != Self::Host
    }
}

pub struct ShellRequest<'a> {
    pub command: &'a str,
    pub cwd: &'a Path,
    pub shellPath: Option<&'a Path>,
    pub timeout: Option<f64>,
    pub mode: ShellMode,
}

pub fn descriptor(mode: ShellMode) -> Option<Value> {
    if !cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        return None;
    }
    let mut definition = json!({
        "name":"bash","label":"bash",
        "description":"Execute a bash command in the current working directory. Returns stdout and stderr. Output is truncated to last 2000 lines or 50KB (whichever is hit first). If truncated, full output is saved to a temp file. Optionally provide a timeout in seconds.",
        "promptSnippet":"Execute bash commands (ls, grep, find, etc.)",
        "parameters":{"type":"object","required":["command"],"properties":{
            "command":{"type":"string","description":"Shell command to execute"},
            "timeout":{"type":"number","description":"Timeout in seconds (optional, no default timeout)"}}},
        "outputSchema":{"type":"object","required":["output","truncated","exit_code","wall_time_seconds"],"properties":{
            "output":{"type":"string","description":"Combined stdout and stderr, possibly truncated"},
            "truncated":{"type":"boolean"},"full_output_path":{"type":"string","description":"Full output, when truncated"},
            "exit_code":{"type":"number"},"wall_time_seconds":{"type":"number"}}},
        "constrainedSampling":{"type":"json_schema","strict":"prefer"}
    });
    if mode == ShellMode::Work {
        return Some(workDescriptor(definition));
    }
    if mode == ShellMode::Coda {
        definition["label"] = json!("终端命令");
        definition["description"] = json!(
            "Execute a bash command in the current Coda's working directory (its ~/.coda/cd-<uuid> folder, with ../shared as the shared folder, or the folder the owner bound as its workspace) and return stdout and stderr. timeout is the limit for the whole command in seconds, at most 600; when omitted, a command that keeps printing may continue, and it stops after 120 seconds without output or at 600 seconds. Long output is truncated. Check the exit code in every result and investigate failures before moving on."
        );
        definition["promptSnippet"] = json!(
            "Run bash commands in this Coda's workspace (inspect, search and count files, or run scripts and programs once allowed)."
        );
        definition["promptGuidelines"] = json!([
            "Every command is reviewed under the owner's permission mode. In auto mode only deletion, privilege elevation, sending data out, installing software, touching credentials, writing outside the workspace, and inline code (python -c, node -e, PowerShell commands and similar) ask first; to run code, write it to a script file with write and run the file. In ask mode only read-only commands on workspace paths run directly. Known destructive commands (formatting disks, deleting the root or home folder) are blocked in every mode, and a deletion whose target contains variables or cannot be resolved statically needs confirmation every time, even with full access. This is command review, not an operating-system sandbox: if a command is rejected or blocked, report it and do not retry another way.",
            "Before any delete or move, verify that the resolved absolute target path is the intended one; never run it against a computed path you have not checked. An unset variable expands to an empty string, so guard variables in such paths with ${VAR:?}.",
            "Prefer read, write, edit, glob and grep for files; use bash for counting, batch processing and running programs. Never run interactive commands or long-lived processes.",
            "For exploratory questions, first spend a few seconds on targeted checks of the candidates most likely to answer directly, each with its own short timeout; skip slow probes. Do not inventory everything and then recheck layer by layer; widen the scope only when the user asks for complete results or the evidence is insufficient. Answer from measured data and mark estimates or unchecked parts.",
            "Make long jobs produce usable output in steps, and set timeout explicitly when a step may stay silent for long. Use the reported run time to decide whether to continue, and reuse finished results.",
            "To reach a server, use the name the owner gave as a local SSH alias (Host in ~/.ssh/config): ssh -o BatchMode=yes -o ConnectTimeout=10 <name> '<command>'; only if that fails, check ~/.ssh/config or ask the owner. Never ask the owner for passwords or private keys.",
        ]);
    }
    Some(definition)
}

/// 后台服务上限：每个会话同时运行的个数。
pub const maxSessionServices: usize = 5;

const reviewGuideline: &str = "Every command is reviewed under the owner's permission mode, including background ones. In auto mode only deletion, privilege elevation, sending data out, installing software, touching credentials, writing outside the workspace, and inline code (python -c, node -e, PowerShell commands and similar) ask first; to run code, write it to a script file with write and run the file. In ask mode only read-only commands on workspace paths run directly. Known destructive commands (formatting disks, deleting the root or home folder) are blocked in every mode, and a deletion whose target contains variables or cannot be resolved statically needs confirmation every time, even with full access. This is command review, not an operating-system sandbox: if a command is rejected or blocked, report it and do not retry another way.";

fn workDescriptor(mut definition: Value) -> Value {
    definition["label"] = json!("终端命令");
    definition["description"] = json!(
        "Execute a bash command on this computer in the project directory and return stdout and stderr. timeout is the limit for the whole command in seconds, at most 600; when omitted, a command that keeps printing may continue, and it stops after 120 seconds without output or at 600 seconds. Long output is truncated. Check the exit code in every result and investigate failures before moving on. Set background to true for anything meant to keep running (dev servers, file watchers, a web server for a test page, long test runs): it returns after a few seconds with the service id, early output and any local URLs, and keeps running across turns attached to this session until bashStop, the session is deleted, or Coda exits."
    );
    definition["promptSnippet"] = json!(
        "Run bash commands in the project directory on this computer; start dev servers and other long-running processes as background services."
    );
    definition["parameters"]["properties"]["background"] = json!({
        "type":"boolean",
        "description":"Run as a background service attached to this session instead of waiting for it to finish. The command itself is the service: do not append & or use nohup, setsid or disown. timeout is ignored."
    });
    definition["promptGuidelines"] = json!([
        reviewGuideline,
        "Before any delete or move, verify that the resolved absolute target path is the intended one; never run it against a computed path you have not checked. An unset variable expands to an empty string, so guard variables in such paths with ${VAR:?}.",
        "Prefer read, write, edit, glob and grep for files; use bash for building, testing, counting, batch processing and running programs. Never run interactive commands.",
        format!(
            "Start servers, watchers and other long-lived processes only with background: true, never with & or nohup in a normal call. Each session may run {maxSessionServices} background services at once; read new output with bashOutput, stop services you no longer need with bashStop, and before starting a server check with bashOutput (without id) whether one is already running. The owner sees running services in the session top bar and can stop them there."
        ),
        "Make long jobs produce usable output in steps, and set timeout explicitly when a step may stay silent for long. Use the reported run time to decide whether to continue, and reuse finished results.",
    ]);
    definition
}

/// Harness 对话的后台服务读取与停止工具。
pub fn serviceDescriptors() -> Vec<Value> {
    if !cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        return vec![];
    }
    vec![
        json!({
            "name":"bashOutput","label":"后台服务输出",
            "description":"Read a background service started with bash background: true in this session: returns its status, exit code once it has ended, local URLs found in its output, and the output printed since the last bashOutput call for that service (at most the last 16000 characters). Without id, lists every background service of this session.",
            "parameters":{"type":"object","properties":{
                "id":{"type":"string","description":"Service id returned when it was started"}}}
        }),
        json!({
            "name":"bashStop","label":"停止后台服务",
            "description":"Stop a background service of this session and everything it started, then remove it from the session's service list. Returns the exit status and the last lines of output. Also removes a service that has already ended.",
            "parameters":{"type":"object","required":["id"],"properties":{
                "id":{"type":"string","description":"Service id returned when it was started"}}}
        }),
    ]
}
