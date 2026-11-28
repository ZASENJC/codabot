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
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use execute::runShell;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShellMode {
    Host,
    Coda,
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
