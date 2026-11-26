use super::*;
use crate::policy::WorkPromptInput;
use coda_plugin_host::{PluginError, Result};

pub struct PromptResources {
    pub systemPrompt: String,
    pub runtimeContext: Vec<String>,
    pub expandSkillTemplates: bool,
}

#[derive(Clone, Copy)]
pub enum ResourceReload {
    /// 重发时仅当本轮有折叠组，才重载该分支的组状态与工具资源。
    SelectedBranch { hasGroups: bool },
    /// 工作区、角色、成员或插件绑定变化，或本轮展开了工具组。
    BotBindingOrGroups,
}

impl Profile {
    pub fn reloadResources(&self, cause: ResourceReload) -> bool {
        self.channel().is_some()
            && !self.chatOnly()
            && match cause {
                ResourceReload::SelectedBranch { hasGroups } => hasGroups,
                ResourceReload::BotBindingOrGroups => true,
            }
    }

    /// 默认正文为随包的 Work 模板；资源 I/O 先按 ownerContext / ownerMemory / skillAccess 取交集。
    /// 调用方另将获准的 AGENTS.md、memory 与技能目录依原顺序接到 runtimeContext。
    pub fn workResources(
        &self,
        cwd: &str,
        mut input: WorkPromptInput,
        childInstructions: &str,
        policy: &BotPolicy,
        cancel: Cancellation,
    ) -> Result<PromptResources> {
        if !matches!(self.entry, Entry::Work { .. }) {
            return Err(PluginError::invalid("此入口没有 Work 资源"));
        }
        if !self.ownerContext() {
            input.savedPrompt = None;
        }
        let mut system = policy.workPrompt(&input, cancel)?;
        if matches!(self.entry, Entry::Work { child: true, .. }) && !childInstructions.is_empty() {
            system.push_str("\n\n");
            system.push_str(childInstructions);
        }
        Ok(PromptResources {
            systemPrompt: system,
            runtimeContext: vec![workingDirectory(cwd)?],
            expandSkillTemplates: true,
        })
    }

    pub fn singleResources(
        &self,
        cwd: &str,
        systemPrompt: Option<&str>,
    ) -> Result<PromptResources> {
        if !matches!(self.entry, Entry::SingleAgent { .. }) {
            return Err(PluginError::invalid("此入口没有临时会话资源"));
        }
        Ok(PromptResources {
            systemPrompt: systemPrompt
                .filter(|s| !s.is_empty())
                .unwrap_or(
                    "You are Coda. Complete the user's task, using the provided tools as needed.",
                )
                .into(),
            runtimeContext: vec![workingDirectory(cwd)?],
            expandSkillTemplates: false,
        })
    }
}

fn workingDirectory(cwd: &str) -> Result<String> {
    Ok(format!(
        "Working directory: {}.",
        serde_json::to_string(cwd)?
    ))
}
