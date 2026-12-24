//! Stateful, side-effect-free primitives for Ferret's interactive dashboard.
//!
//! This module intentionally owns no terminal and sends no signal. The live
//! runner adapts telemetry into [`TuiNode`] values and performs a confirmed
//! [`TuiAction::Confirmed`] operation outside this module.

mod advisor_view;
mod dashboard;
mod inspector;
#[cfg(test)]
#[path = "tui_tests.rs"]
mod tests;
mod tree;
mod types;

use std::collections::{BTreeSet, HashMap};

use crate::history_hydrate::{AdvisorSnapshot, HistoryStrip, HydratedHistory};

pub use dashboard::{render, render_dashboard};
pub(crate) use tree::{
    all_ids, collect_actionable_targets, collect_visible, find_node, find_parent_id,
    find_path_by_pid, node_matches_query, node_process_count, render_outcome,
    selectable_descendants, sort_nodes, visible_rows,
};
pub use types::{
    CheckState, Confirmation, NodeId, TuiAction, TuiKey, TuiNode, TuiOutcome, TuiSortMode, TuiTab,
    TuiTarget,
};

pub(crate) const RESET: &str = "\x1b[0m";
pub(crate) const BOLD: &str = "\x1b[1m";
pub(crate) const DIM: &str = "\x1b[2m";
pub(crate) const GREEN: &str = "\x1b[32m";
pub(crate) const YELLOW: &str = "\x1b[33m";
pub(crate) const RED: &str = "\x1b[31m";
pub(crate) const PURPLE: &str = "\x1b[35m";
pub(crate) const CYAN: &str = "\x1b[36m";
pub(crate) const ACTIVE_ROW: &str = "\x1b[48;5;237m\x1b[1m";
pub(crate) const BAR_WIDTH: usize = 16;
pub(crate) const ROOTS_PER_WINDOW: usize = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct TuiState {
    pub(crate) roots: Vec<TuiNode>,
    pub(crate) expanded: BTreeSet<NodeId>,
    pub(crate) selected: BTreeSet<NodeId>,
    pub(crate) cursor: Option<NodeId>,
    pub(crate) confirmation: Option<Confirmation>,
    pub(crate) confirmation_index: usize,
    pub(crate) outcome: Vec<String>,
    pub(crate) outcome_offset: usize,
    pub(crate) notice: Option<String>,
    pub(crate) tab: TuiTab,
    pub(crate) sort_mode: TuiSortMode,
    pub(crate) paused: bool,
    pub(crate) filter_active: bool,
    pub(crate) filter_query: String,
    pub(crate) history_strip: Option<HistoryStrip>,
    pub(crate) source_history: HashMap<String, String>,
    pub(crate) advisor: Option<AdvisorSnapshot>,
    pub(crate) advisor_cursor: usize,
    pub(crate) help_open: bool,
}

impl TuiState {
    pub fn new(roots: Vec<TuiNode>) -> Self {
        Self {
            cursor: roots.first().map(|node| node.id.clone()),
            roots,
            expanded: BTreeSet::new(),
            selected: BTreeSet::new(),
            confirmation: None,
            confirmation_index: 0,
            outcome: Vec::new(),
            outcome_offset: 0,
            notice: None,
            tab: TuiTab::Live,
            sort_mode: TuiSortMode::Heat,
            paused: false,
            filter_active: false,
            filter_query: String::new(),
            history_strip: None,
            source_history: HashMap::new(),
            advisor: None,
            advisor_cursor: 0,
            help_open: false,
        }
    }

    /// Applies one key transition without performing terminal IO or signalling
    /// a process. `Confirmed` is an instruction for the caller to revalidate
    /// and execute separately.
    pub fn handle(&mut self, key: TuiKey) -> TuiAction {
        if key != TuiKey::Export {
            self.notice = None;
        }
        if self.confirmation.is_some() {
            return self.handle_confirmation(key);
        }
        if self.help_open {
            return match key {
                TuiKey::Quit => TuiAction::Exit,
                TuiKey::Help | TuiKey::Esc | TuiKey::Enter => {
                    self.help_open = false;
                    TuiAction::None
                }
                _ => TuiAction::None,
            };
        }
        if self.filter_active {
            return self.handle_filter_input(key);
        }
        if key == TuiKey::Help {
            self.help_open = true;
            return TuiAction::None;
        }
        if self.tab == TuiTab::Advisor {
            return self.handle_advisor_key(key);
        }

        match key {
            TuiKey::Up => self.move_cursor(-1),
            TuiKey::Down => self.move_cursor(1),
            TuiKey::Right => self.expand_or_descend(),
            TuiKey::Left => self.collapse_or_ascend(),
            TuiKey::Space => self.toggle_cursor_subtree(),
            TuiKey::Delete | TuiKey::Backspace => {
                let targets = self.actionable_targets();
                if !targets.is_empty() {
                    self.confirmation = Some(Confirmation { targets });
                    self.confirmation_index = 0;
                    return TuiAction::OpenedConfirmation;
                }
            }
            TuiKey::PageUp => {
                self.outcome_offset = self.outcome_offset.saturating_sub(5);
            }
            TuiKey::PageDown => {
                let last = self.outcome.len().saturating_sub(1);
                self.outcome_offset = (self.outcome_offset + 5).min(last);
            }
            TuiKey::Export => return TuiAction::ExportRequested,
            TuiKey::Tab => {
                self.tab = TuiTab::Advisor;
                self.advisor_cursor = 0;
                return TuiAction::RefreshAdvisorRequested;
            }
            TuiKey::Sort => {
                self.sort_mode = self.sort_mode.next();
                self.sort_roots();
                self.notice = Some(format!("Sort order: {}", self.sort_mode.label()));
            }
            TuiKey::Pause => {
                self.paused = !self.paused;
                self.notice = Some(if self.paused {
                    "⏸ Live refresh paused (press p to resume)".to_owned()
                } else {
                    "▶ Live refresh resumed".to_owned()
                });
            }
            TuiKey::FilterStart => {
                self.filter_active = true;
            }
            TuiKey::Esc if !self.filter_query.is_empty() => {
                self.filter_query.clear();
                self.ensure_cursor_visible();
            }
            TuiKey::RefreshAdvisor => return TuiAction::RefreshAdvisorRequested,
            TuiKey::Help
            | TuiKey::Enter
            | TuiKey::Esc
            | TuiKey::FilterChar(_)
            | TuiKey::FilterBackspace => {}
            TuiKey::Quit => return TuiAction::Exit,
        }
        TuiAction::None
    }

    fn handle_confirmation(&mut self, key: TuiKey) -> TuiAction {
        match key {
            TuiKey::Esc => {
                self.confirmation = None;
                self.confirmation_index = 0;
                TuiAction::CancelledConfirmation
            }
            TuiKey::Enter => {
                let confirmation = self
                    .confirmation
                    .take()
                    .expect("checked confirmation presence");
                self.confirmation_index = 0;
                TuiAction::Confirmed(confirmation)
            }
            TuiKey::Up => {
                self.confirmation_index = self.confirmation_index.saturating_sub(1);
                TuiAction::None
            }
            TuiKey::Down => {
                let last = self
                    .confirmation
                    .as_ref()
                    .map(|c| c.targets.len().saturating_sub(1))
                    .unwrap_or(0);
                self.confirmation_index = (self.confirmation_index + 1).min(last);
                TuiAction::None
            }
            TuiKey::Quit => TuiAction::Exit,
            _ => TuiAction::None,
        }
    }

    fn handle_filter_input(&mut self, key: TuiKey) -> TuiAction {
        match key {
            TuiKey::Quit => return TuiAction::Exit,
            TuiKey::Esc => {
                self.filter_active = false;
                self.filter_query.clear();
                self.ensure_cursor_visible();
            }
            TuiKey::Enter => {
                self.filter_active = false;
                self.ensure_cursor_visible();
            }
            TuiKey::FilterBackspace | TuiKey::Backspace => {
                self.filter_query.pop();
                self.ensure_cursor_visible();
            }
            TuiKey::FilterChar(ch)
                if !ch.is_control() && self.filter_query.chars().count() < 40 =>
            {
                self.filter_query.push(ch);
                self.ensure_cursor_visible();
            }
            _ => {}
        }
        TuiAction::None
    }

    fn handle_advisor_key(&mut self, key: TuiKey) -> TuiAction {
        let count = self.advisor.as_ref().map(|a| a.findings.len()).unwrap_or(0);
        match key {
            TuiKey::Quit => return TuiAction::Exit,
            TuiKey::Tab | TuiKey::Esc => {
                self.tab = TuiTab::Live;
            }
            TuiKey::Up if count > 0 => {
                self.advisor_cursor = if self.advisor_cursor == 0 {
                    count - 1
                } else {
                    self.advisor_cursor - 1
                };
            }
            TuiKey::Down if count > 0 => {
                self.advisor_cursor = (self.advisor_cursor + 1) % count;
            }
            TuiKey::Enter => self.jump_to_advisor_finding(),
            TuiKey::Export => return TuiAction::ExportRequested,
            TuiKey::RefreshAdvisor => return TuiAction::RefreshAdvisorRequested,
            _ => {}
        }
        TuiAction::None
    }

    fn jump_to_advisor_finding(&mut self) {
        let Some(finding) = self
            .advisor
            .as_ref()
            .and_then(|a| a.findings.get(self.advisor_cursor))
            .cloned()
        else {
            return;
        };

        // 1. Prefer exact live PID match (e.g. orphan node PID 28963).
        for &pid in &finding.jump_pids {
            if let Some((path, label)) = find_path_by_pid(&self.roots, pid) {
                self.focus_path(
                    path,
                    &format!("↳ Focused PID {pid} ({label}) · Space select · Delete stop"),
                );
                return;
            }
        }
        // 2. Fall back to matching live workload label.
        for needle in &finding.jump_labels {
            let lower = needle.to_ascii_lowercase();
            if let Some(root) = self
                .roots
                .iter()
                .find(|r| r.label.to_ascii_lowercase().contains(&lower))
            {
                let id = root.id.clone();
                let label = root.label.clone();
                self.focus_path(
                    vec![id],
                    &format!("↳ Focused {label} · → expand · Space select · Delete stop"),
                );
                return;
            }
        }
        self.notice = Some(
            "Target not currently running — historical logs grant no stop authority".to_owned(),
        );
    }

    fn focus_path(&mut self, path: Vec<NodeId>, notice: &str) {
        self.tab = TuiTab::Live;
        self.filter_active = false;
        self.filter_query.clear();
        for ancestor in path.iter().take(path.len().saturating_sub(1)) {
            self.expanded.insert(ancestor.clone());
        }
        if let Some(target_id) = path.last() {
            if path.len() == 1 {
                self.expanded.insert(target_id.clone());
            }
            self.cursor = Some(target_id.clone());
        }
        self.notice = Some(notice.to_owned());
    }

    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    pub(crate) fn roots(&self) -> &[TuiNode] {
        &self.roots
    }

    pub fn tab(&self) -> TuiTab {
        self.tab
    }

    pub fn sort_mode(&self) -> TuiSortMode {
        self.sort_mode
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_filtering(&self) -> bool {
        self.filter_active
    }

    pub fn filter_query(&self) -> &str {
        &self.filter_query
    }

    pub fn advisor(&self) -> Option<&AdvisorSnapshot> {
        self.advisor.as_ref()
    }

    pub fn set_history(&mut self, history: HydratedHistory) {
        self.history_strip = history.strip;
        self.source_history = history.source_trends;
    }

    pub fn set_advisor(&mut self, advisor: Option<AdvisorSnapshot>) {
        let len = advisor.as_ref().map(|a| a.findings.len()).unwrap_or(0);
        if len == 0 {
            self.advisor_cursor = 0;
        } else {
            self.advisor_cursor = self.advisor_cursor.min(len - 1);
        }
        self.advisor = advisor;
    }

    pub fn check_state(&self, id: &str) -> CheckState {
        let Some(node) = find_node(&self.roots, id) else {
            return CheckState::Disabled;
        };
        let selectable = selectable_descendants(node);
        if selectable.is_empty() {
            return CheckState::Disabled;
        }
        let selected = selectable
            .iter()
            .filter(|candidate| self.selected.contains(*candidate))
            .count();
        if selected == 0 {
            CheckState::Empty
        } else if selected == selectable.len() {
            CheckState::Checked
        } else {
            CheckState::Partial
        }
    }

    pub fn pending_confirmation(&self) -> Option<&Confirmation> {
        self.confirmation.as_ref()
    }

    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    pub fn replace_roots(&mut self, mut roots: Vec<TuiNode>) {
        sort_nodes(&mut roots, self.sort_mode);
        let valid = all_ids(&roots);
        self.selected.retain(|id| valid.contains(id));
        self.expanded.retain(|id| valid.contains(id));
        self.roots = roots;
        self.ensure_cursor_visible();
    }

    pub fn sort_roots(&mut self) {
        sort_nodes(&mut self.roots, self.sort_mode);
    }

    pub fn record_outcome(&mut self, outcome: TuiOutcome) {
        self.outcome = render_outcome(&outcome);
        self.outcome_offset = 0;
    }

    pub fn record_notice(&mut self, notice: String) {
        self.notice = Some(notice);
    }

    pub(crate) fn active_roots(&self) -> Vec<TuiNode> {
        if self.filter_query.is_empty() {
            return self.roots.clone();
        }
        let query = self.filter_query.to_ascii_lowercase();
        self.roots
            .iter()
            .filter(|root| node_matches_query(root, &query))
            .cloned()
            .collect()
    }

    fn ensure_cursor_visible(&mut self) {
        let visible = self.visible_ids();
        if self
            .cursor
            .as_ref()
            .is_none_or(|id| !visible.iter().any(|candidate| candidate == id))
        {
            self.cursor = visible.first().cloned();
        }
    }

    fn visible_ids(&self) -> Vec<NodeId> {
        let roots = self.active_roots();
        let mut ids = Vec::new();
        collect_visible(&roots, &self.expanded, &mut ids);
        ids
    }

    fn move_cursor(&mut self, delta: isize) {
        let ids = self.visible_ids();
        if ids.is_empty() {
            self.cursor = None;
            return;
        }
        let Some(current) = self.cursor.as_ref() else {
            self.cursor = ids.first().cloned();
            return;
        };
        let Some(index) = ids.iter().position(|id| id == current) else {
            self.cursor = ids.first().cloned();
            return;
        };
        let next = (index as isize + delta).rem_euclid(ids.len() as isize);
        self.cursor = ids.get(next as usize).cloned();
    }

    fn expand_or_descend(&mut self) {
        let Some(id) = self.cursor.clone() else {
            return;
        };
        let Some(node) = find_node(&self.roots, &id) else {
            return;
        };
        if node.children.is_empty() {
            return;
        }
        if self.expanded.contains(&id) {
            self.cursor = Some(node.children[0].id.clone());
        } else {
            self.expanded.insert(id);
        }
    }

    fn collapse_or_ascend(&mut self) {
        let Some(id) = self.cursor.clone() else {
            return;
        };
        if self.expanded.remove(&id) {
            return;
        }
        if let Some(parent) = find_parent_id(&self.roots, &id, None) {
            self.cursor = Some(parent);
        }
    }

    fn toggle_cursor_subtree(&mut self) {
        let Some(id) = self.cursor.as_deref() else {
            return;
        };
        let Some(node) = find_node(&self.roots, id) else {
            return;
        };
        let descendants = selectable_descendants(node);
        if descendants.is_empty() {
            return;
        }
        let deselect = descendants
            .iter()
            .all(|candidate| self.selected.contains(candidate));
        for candidate in descendants {
            if deselect {
                self.selected.remove(&candidate);
            } else {
                self.selected.insert(candidate);
            }
        }
    }

    fn actionable_targets(&self) -> Vec<TuiTarget> {
        let mut targets = Vec::new();
        collect_actionable_targets(&self.roots, &self.selected, &mut targets);
        targets
    }
}
