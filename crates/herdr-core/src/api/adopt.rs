use super::{AdoptParams, AdoptResult, Ctx, not_stopping};
use crate::notes::{Job, parent_id};
use crate::rpc::RpcError;
use crate::terminals::{Public, address, parse_id};
use serde_json::json;

pub(super) async fn terminal_adopt(core: Ctx<'_>, p: AdoptParams) -> Result<AdoptResult, RpcError> {
    let local = |a: &str| crate::addr::local(a, &core.info.id, &core.info.name).map(str::to_string);
    let (moved, result) = {
        let mut st = core.lock();
        not_stopping(&st)?;
        let caller = p.caller.as_deref().and_then(parse_id).filter(|id| st.reg.terminals.contains_key(id));
        let parent = match (p.parent.as_deref(), caller) {
            (Some(parent), _) => st.reg.resolve(&local(parent)?)?,
            (None, Some(caller)) => caller,
            (None, None) => {
                return Err(RpcError::new(
                    "needs_target",
                    "no caller terminal to adopt under",
                    "use --parent <t> outside an hc terminal",
                ));
            }
        };
        if !st.reg.terminals[&parent].is_live() {
            return Err(RpcError::new(
                "finished",
                format!("new parent {} has finished", address(parent)),
                "choose a live parent",
            ));
        }
        let line = |from: u32| std::iter::successors(Some(from), |a| st.reg.terminals.get(a).and_then(parent_id));
        let lineage: Vec<u32> = line(parent).collect();
        // Their line of parents goes on to another machine, out of sight from here.
        let leaves = lineage
            .last()
            .and_then(|top| st.reg.terminals.get(top)?.parent.as_deref()?.rsplit_once('/'))
            .is_some_and(|(_, t)| parse_id(t).is_some());
        let parent_address = address(parent);
        let mut ids = Vec::new();
        for terminal in &p.terminals {
            let id = st.reg.resolve(&local(terminal)?)?;
            if lineage.contains(&id) {
                return Err(RpcError::invalid_params(format!(
                    "parent cycle: {} cannot be adopted under itself or a descendant",
                    address(id)
                )));
            }
            // It may come back down here only through work started elsewhere from
            // `id` or under it.
            if leaves
                && st.reg.terminals[&id].parent.as_deref() != Some(parent_address.as_str())
                && st.reg.terminals.values().any(|t| !t.afar.is_empty() && line(t.id()).any(|a| a == id))
            {
                return Err(RpcError::invalid_params(format!(
                    "possible parent cycle: {} comes from another machine, and {} has started work on one",
                    address(parent),
                    address(id)
                )));
            }
            if st.killing.contains(&id) {
                return Err(RpcError::new(
                    "unavailable",
                    format!("{} is being ended", address(id)),
                    format!("see `hc get {}`", address(id)),
                ));
            }
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let mut moved = false;
        for id in &ids {
            let t = st.reg.terminals.get_mut(id).expect("resolved");
            if t.parent.as_deref() == Some(parent_address.as_str()) {
                continue;
            }
            let was = t.clone();
            moved = true;
            crate::notes::rehome(t, parent_address.clone());
            core.emit_from(&mut st, "parent", *id, json!({"parent": parent_address}), Some(&was));
        }
        if moved {
            core.save(&st);
            drop(core.jobs.send(Job::Notes(parent)));
        }
        (moved, AdoptResult { terminals: ids.iter().map(|id| Public(st.reg.terminals[id].clone())).collect() })
    };
    if moved {
        core.flush_saved().await?;
    }
    Ok(result)
}
