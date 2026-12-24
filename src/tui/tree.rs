use std::collections::BTreeSet;

use super::{NodeId, TuiNode, TuiOutcome, TuiSortMode, TuiTarget};

pub(crate) fn sort_nodes(roots: &mut [TuiNode], mode: TuiSortMode) {
    roots.sort_by(|left, right| match mode {
        TuiSortMode::Heat => crate::process::heat_score(right.cpu_percent, right.gpu_percent)
            .total_cmp(&crate::process::heat_score(
                left.cpu_percent,
                left.gpu_percent,
            ))
            .then_with(|| left.label.cmp(&right.label)),
        TuiSortMode::Cpu => right
            .cpu_percent
            .total_cmp(&left.cpu_percent)
            .then_with(|| left.label.cmp(&right.label)),
        TuiSortMode::Gpu => right
            .gpu_percent
            .unwrap_or(0.0)
            .total_cmp(&left.gpu_percent.unwrap_or(0.0))
            .then_with(|| right.cpu_percent.total_cmp(&left.cpu_percent))
            .then_with(|| left.label.cmp(&right.label)),
        TuiSortMode::Memory => right
            .memory_bytes
            .cmp(&left.memory_bytes)
            .then_with(|| left.label.cmp(&right.label)),
    });
}

pub(crate) fn node_process_count(node: &TuiNode) -> usize {
    usize::from(node.id.starts_with("process:") || node.target.is_some())
        + node.children.iter().map(node_process_count).sum::<usize>()
}

pub(crate) fn find_node<'a>(nodes: &'a [TuiNode], id: &str) -> Option<&'a TuiNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = find_node(&node.children, id) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn find_parent_id(nodes: &[TuiNode], id: &str, parent: Option<&str>) -> Option<NodeId> {
    for node in nodes {
        if node.id == id {
            return parent.map(str::to_owned);
        }
        if let Some(found) = find_parent_id(&node.children, id, Some(&node.id)) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn find_path_by_pid(nodes: &[TuiNode], pid: u32) -> Option<(Vec<NodeId>, String)> {
    let prefix = format!("process:{pid}:");
    for node in nodes {
        let matched =
            node.id.starts_with(&prefix) || node.target.as_ref().is_some_and(|t| t.pid == pid);
        if matched {
            return Some((vec![node.id.clone()], node.label.clone()));
        }
        if let Some((mut rest, label)) = find_path_by_pid(&node.children, pid) {
            let mut full = Vec::with_capacity(rest.len() + 1);
            full.push(node.id.clone());
            full.append(&mut rest);
            return Some((full, label));
        }
    }
    None
}

pub(crate) fn node_matches_query(node: &TuiNode, query: &str) -> bool {
    if node.label.to_ascii_lowercase().contains(query)
        || node.id.to_ascii_lowercase().contains(query)
        || node
            .evidence
            .iter()
            .any(|e| e.to_ascii_lowercase().contains(query))
    {
        return true;
    }
    node.children
        .iter()
        .any(|child| node_matches_query(child, query))
}

pub(crate) fn selectable_descendants(node: &TuiNode) -> Vec<NodeId> {
    let mut ids = Vec::new();
    collect_selectable(node, &mut ids);
    ids
}

fn collect_selectable(node: &TuiNode, ids: &mut Vec<NodeId>) {
    if node.target.is_some() {
        ids.push(node.id.clone());
    }
    for child in &node.children {
        collect_selectable(child, ids);
    }
}

pub(crate) fn all_ids(nodes: &[TuiNode]) -> BTreeSet<NodeId> {
    let mut ids = BTreeSet::new();
    for node in nodes {
        ids.insert(node.id.clone());
        ids.extend(all_ids(&node.children));
    }
    ids
}

pub(crate) fn collect_visible(
    nodes: &[TuiNode],
    expanded: &BTreeSet<NodeId>,
    ids: &mut Vec<NodeId>,
) {
    for node in nodes {
        ids.push(node.id.clone());
        if expanded.contains(&node.id) {
            collect_visible(&node.children, expanded, ids);
        }
    }
}

pub(crate) fn collect_actionable_targets(
    nodes: &[TuiNode],
    selected: &BTreeSet<NodeId>,
    targets: &mut Vec<TuiTarget>,
) {
    for node in nodes {
        if selected.contains(&node.id) && node.target.is_some() {
            targets.push(node.target.clone().expect("checked target presence"));
        }
        collect_actionable_targets(&node.children, selected, targets);
    }
}

pub(crate) fn render_outcome(outcome: &TuiOutcome) -> Vec<String> {
    let icon = if outcome.success { "✓" } else { "⚠" };
    let mut lines = vec![format!("{icon} {}", outcome.summary)];
    for (label, before, after) in &outcome.measurements {
        lines.push(format!("  {label} {before} → {after}"));
    }
    lines.extend(outcome.details.iter().map(|detail| format!("  ↳ {detail}")));
    if let Some(respawn) = &outcome.respawn {
        lines.push(format!("⚠ {respawn}"));
    }
    lines
}

pub(crate) struct VisibleRow {
    pub(crate) id: NodeId,
    pub(crate) depth: usize,
    pub(crate) tree_prefix: String,
}

pub(crate) fn visible_rows(nodes: &[TuiNode], expanded: &BTreeSet<NodeId>) -> Vec<VisibleRow> {
    fn visit(
        nodes: &[TuiNode],
        expanded: &BTreeSet<NodeId>,
        depth: usize,
        ancestor_has_next_sibling: &mut Vec<bool>,
        rows: &mut Vec<VisibleRow>,
    ) {
        for (index, node) in nodes.iter().enumerate() {
            let is_last = index + 1 == nodes.len();
            let tree_prefix = if depth == 0 {
                String::new()
            } else {
                let mut prefix = ancestor_has_next_sibling
                    .iter()
                    .skip(1)
                    .map(|has_next| if *has_next { "│  " } else { "   " })
                    .collect::<String>();
                prefix.push_str(if is_last { "└─ " } else { "├─ " });
                prefix
            };
            rows.push(VisibleRow {
                id: node.id.clone(),
                depth,
                tree_prefix,
            });
            if expanded.contains(&node.id) {
                ancestor_has_next_sibling.push(!is_last);
                visit(
                    &node.children,
                    expanded,
                    depth + 1,
                    ancestor_has_next_sibling,
                    rows,
                );
                ancestor_has_next_sibling.pop();
            }
        }
    }

    let mut rows = Vec::new();
    let mut ancestor_has_next_sibling = Vec::new();
    visit(
        nodes,
        expanded,
        0,
        &mut ancestor_has_next_sibling,
        &mut rows,
    );
    rows
}
