//! 先在完整声明中选择临时会话、团队成员或可展开的普通工具，再应用本轮白名单。
use super::{CatalogInput, Claims, RegisteredTools, SingleSelection, filterAllowed};
use crate::{
    approval::Asker,
    tools::{Registration, RunTools, Source, ToolSnapshot},
};
use anyhow::{Context, Result, ensure};
use coda_plugin_host::Cancellation;
use std::sync::Arc;

pub(super) struct SelectedTools {
    pub run: Option<RunTools>,
    pub snapshot: ToolSnapshot,
    pub asker: Option<Arc<dyn Asker>>,
}

fn fixedSnapshot(tools: Vec<Registration>) -> ToolSnapshot {
    ToolSnapshot {
        revision: 1,
        tools,
        groups: vec![],
        loaded: vec![],
    }
}

impl RegisteredTools {
    pub(super) fn select(
        &mut self,
        input: &mut CatalogInput,
        claims: &Claims,
        single: Option<SingleSelection<'_>>,
        external: bool,
    ) -> Result<SelectedTools> {
        let (run, mut snapshot, asker) = if let Some(selection) = single {
            let tools = crate::tools::singleAgentTools(
                &input.profile,
                &self.catalog,
                selection.refs,
                &input.policy,
                Cancellation::new(),
            )?;
            for (name, (raw, executor)) in selection.clients {
                ensure!(
                    tools
                        .iter()
                        .any(|r| r.name() == name && r.source == Source::Client),
                    "未授权的页面工具"
                );
                self.bind(&name, executor)
                    .context("页面工具冲突")?
                    .displayFrom(raw);
            }
            (None, fixedSnapshot(tools), selection.asker)
        } else if external {
            let list = crate::tools::kernelModuleTools(
                &input.profile,
                &self.catalog,
                &claims.bindings(),
                &input.policy,
            )?;
            (
                None,
                fixedSnapshot(list),
                input.pages.question.clone().map(|q| q as Arc<dyn Asker>),
            )
        } else if input.isMember() {
            let tools = self.memberTools(input, claims)?;
            (
                None,
                fixedSnapshot(tools),
                input.pages.question.clone().map(|q| q as Arc<dyn Asker>),
            )
        } else {
            let run = RunTools::open(
                input.target.clone(),
                input.profile.clone(),
                &self.catalog,
                claims.bindings(),
                &input.loadedGroups,
                &input.policy,
                Cancellation::new(),
            )?;
            let snapshot = run.current()?.clone();
            (
                Some(run),
                snapshot,
                input.pages.question.clone().map(|q| q as Arc<dyn Asker>),
            )
        };
        filterAllowed(&mut snapshot, input.allowedTools.as_deref());

        Ok(SelectedTools {
            run,
            snapshot,
            asker,
        })
    }

    fn memberTools(&self, input: &mut CatalogInput, claims: &Claims) -> Result<Vec<Registration>> {
        let memberSelection = input.delegation.as_ref().and_then(|d| d.memberSelection());
        let allowed = input
            .allowedTools
            .as_mut()
            .context("成员缺少宿主工具白名单")?;
        let private = self
            .catalog
            .tools
            .iter()
            .filter(|t| matches!(t.source, Source::TeamPlugin(_)))
            .cloned()
            .collect::<Vec<_>>();
        if memberSelection.is_none() {
            for t in &private {
                if !allowed.iter().any(|n| n == t.name()) {
                    allowed.push(t.name().into());
                }
            }
        }
        let support = self
            .catalog
            .tools
            .iter()
            .filter(|t| t.source == Source::Team)
            .cloned()
            .collect::<Vec<_>>();
        let selection = allowed
            .iter()
            .filter(|n| !support.iter().any(|t| t.name() == n.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        crate::tools::teamTools(
            &input.profile,
            &self.catalog,
            &claims.bindings(),
            crate::tools::TeamMember {
                selection: memberSelection.or(Some(&selection)),
                privateTools: &private,
                supportTools: &support,
                fromSubAgent: allowed.iter().any(|n| n == "memory"),
                canDelegate: support.iter().any(|t| t.name() == "delegate"),
                coordinatorInput: support.iter().any(|t| t.name() == "requestInput"),
            },
            &input.policy,
            Cancellation::new(),
        )
        .map_err(Into::into)
    }
}
