use std::collections::HashSet;
use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::analyze::CategoryFilter;
use crate::model::{AnalyzedDiagnostic, DiagnosticGroup, SourceLocation, XrayReport};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePane {
    List,
    Source,
    Detail,
}

impl ActivePane {
    pub fn next(self) -> Self {
        match self {
            Self::List => Self::Source,
            Self::Source => Self::Detail,
            Self::Detail => Self::List,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailTab {
    RootCauseAndFixes,
    ObligationTree,
    RawRustc,
}

impl DetailTab {
    pub fn title(self) -> &'static str {
        match self {
            Self::RootCauseAndFixes => "1:Root & Fixes",
            Self::ObligationTree => "2:Obligation Tree",
            Self::RawRustc => "3:Raw rustc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    None,
    Quit,
    Rerun,
    OpenEditor,
    CopySummary,
}

#[derive(Debug, Clone)]
pub struct TuiState {
    pub report: XrayReport,
    pub workspace_root: Option<PathBuf>,
    pub selected_index: usize,
    pub selected_frame_index: usize,
    pub active_pane: ActivePane,
    pub detail_tab: DetailTab,
    pub filter: CategoryFilter,
    pub grouped: bool,
    pub watch_enabled: bool,
    pub is_refreshing: bool,
    pub search_mode: bool,
    pub search_query: String,
    pub collapsed_nodes: HashSet<usize>,
    pub detail_scroll: u16,
    pub source_scroll: u16,
    pub show_help: bool,
    pub status_message: Option<String>,
}

impl TuiState {
    pub fn new(report: XrayReport, initial_filter: CategoryFilter, grouped: bool) -> Self {
        let workspace_root = report.workspace_root.as_ref().map(PathBuf::from);
        Self {
            report,
            workspace_root,
            selected_index: 0,
            selected_frame_index: 0,
            active_pane: ActivePane::List,
            detail_tab: DetailTab::RootCauseAndFixes,
            filter: initial_filter,
            grouped,
            watch_enabled: false,
            is_refreshing: false,
            search_mode: false,
            search_query: String::new(),
            collapsed_nodes: HashSet::new(),
            detail_scroll: 0,
            source_scroll: 0,
            show_help: false,
            status_message: None,
        }
    }

    pub fn replace_report(&mut self, report: XrayReport) {
        if let Some(root) = &report.workspace_root {
            self.workspace_root = Some(PathBuf::from(root));
        }
        self.report = report;
        self.collapsed_nodes.clear();
        self.selected_frame_index = 0;
        self.detail_scroll = 0;
        self.source_scroll = 0;
        self.clamp_selection();
    }

    pub fn visible_group_indices(&self) -> Vec<usize> {
        let query = self.search_query.trim().to_ascii_lowercase();
        self.report
            .groups
            .iter()
            .enumerate()
            .filter(|(_, g)| self.filter.matches(g.category))
            .filter(|(_, g)| {
                if query.is_empty() {
                    return true;
                }
                g.headline.to_ascii_lowercase().contains(&query)
                    || g.category
                        .short_badge()
                        .to_ascii_lowercase()
                        .contains(&query)
                    || g.primary_location
                        .as_ref()
                        .is_some_and(|l| l.display_short().to_ascii_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn visible_diag_indices(&self) -> Vec<usize> {
        let query = self.search_query.trim().to_ascii_lowercase();
        self.report
            .diagnostics
            .iter()
            .enumerate()
            .filter(|(_, d)| self.filter.matches(d.category))
            .filter(|(_, d)| {
                if query.is_empty() {
                    return true;
                }
                d.root_cause.to_ascii_lowercase().contains(&query)
                    || d.title.to_ascii_lowercase().contains(&query)
                    || d.code
                        .as_deref()
                        .is_some_and(|c| c.to_ascii_lowercase().contains(&query))
                    || d.primary_location
                        .as_ref()
                        .is_some_and(|l| l.display_short().to_ascii_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn visible_count(&self) -> usize {
        if self.grouped {
            self.visible_group_indices().len()
        } else {
            self.visible_diag_indices().len()
        }
    }

    pub fn selected_group(&self) -> Option<&DiagnosticGroup> {
        if !self.grouped {
            return None;
        }
        let vis = self.visible_group_indices();
        let idx = *vis.get(self.selected_index)?;
        self.report.groups.get(idx)
    }

    pub fn selected_diagnostic(&self) -> Option<&AnalyzedDiagnostic> {
        if self.grouped {
            let group = self.selected_group()?;
            let first_id = group.diagnostic_ids.first()?;
            self.report.diagnostics.iter().find(|d| &d.id == first_id)
        } else {
            let vis = self.visible_diag_indices();
            let idx = *vis.get(self.selected_index)?;
            self.report.diagnostics.get(idx)
        }
    }

    pub fn active_source_target(&self) -> Option<(SourceLocation, Option<String>)> {
        let diag = self.selected_diagnostic()?;
        if self.detail_tab == DetailTab::ObligationTree
            && let Some(tree) = &diag.obligation_tree
            && let Some(frame) = tree.frames.get(self.selected_frame_index)
            && let Some(loc) = &frame.location
        {
            return Some((
                loc.clone(),
                Some(format!("[{}] {}", frame.kind.label(), frame.summary)),
            ));
        }
        diag.primary_location
            .as_ref()
            .map(|loc| (loc.clone(), None))
    }

    pub fn clamp_selection(&mut self) {
        let len = self.visible_count();
        if len == 0 {
            self.selected_index = 0;
        } else if self.selected_index >= len {
            self.selected_index = len - 1;
        }
        self.clamp_frame_selection();
    }

    fn clamp_frame_selection(&mut self) {
        let frame_count = self
            .selected_diagnostic()
            .and_then(|d| d.obligation_tree.as_ref())
            .map(|t| t.frames.len())
            .unwrap_or(0);
        if frame_count == 0 {
            self.selected_frame_index = 0;
        } else if self.selected_frame_index >= frame_count {
            self.selected_frame_index = frame_count - 1;
        }
    }

    pub fn next_item(&mut self) {
        let len = self.visible_count();
        if len > 0 {
            self.selected_index = (self.selected_index + 1) % len;
            self.selected_frame_index = 0;
            self.detail_scroll = 0;
            self.source_scroll = 0;
            self.collapsed_nodes.clear();
        }
    }

    pub fn prev_item(&mut self) {
        let len = self.visible_count();
        if len > 0 {
            self.selected_index = if self.selected_index == 0 {
                len - 1
            } else {
                self.selected_index - 1
            };
            self.selected_frame_index = 0;
            self.detail_scroll = 0;
            self.source_scroll = 0;
            self.collapsed_nodes.clear();
        }
    }

    pub fn next_frame(&mut self) {
        if let Some(diag) = self.selected_diagnostic()
            && let Some(tree) = &diag.obligation_tree
            && !tree.frames.is_empty()
        {
            self.selected_frame_index = (self.selected_frame_index + 1) % tree.frames.len();
            self.source_scroll = 0;
        }
    }

    pub fn prev_frame(&mut self) {
        if let Some(diag) = self.selected_diagnostic()
            && let Some(tree) = &diag.obligation_tree
            && !tree.frames.is_empty()
        {
            self.selected_frame_index = if self.selected_frame_index == 0 {
                tree.frames.len() - 1
            } else {
                self.selected_frame_index - 1
            };
            self.source_scroll = 0;
        }
    }

    pub fn cycle_filter(&mut self) {
        self.filter = self.filter.next();
        self.selected_index = 0;
        self.selected_frame_index = 0;
        self.detail_scroll = 0;
        self.source_scroll = 0;
        self.status_message = Some(format!("Filter: {}", self.filter.label()));
    }

    pub fn toggle_group(&mut self) {
        self.grouped = !self.grouped;
        self.selected_index = 0;
        self.selected_frame_index = 0;
        self.detail_scroll = 0;
        self.status_message = Some(if self.grouped {
            "Grouping: ON".to_owned()
        } else {
            "Grouping: OFF".to_owned()
        });
    }

    pub fn toggle_first_tree_node(&mut self) {
        if let Some(diag) = self.selected_diagnostic()
            && let Some(tree) = &diag.obligation_tree
            && !tree.frames.is_empty()
            && !self.collapsed_nodes.remove(&0)
        {
            self.collapsed_nodes.insert(0);
        }
    }

    pub fn handle_key_event(&mut self, key: KeyEvent) -> KeyAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return KeyAction::Quit;
        }

        if self.show_help {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter
            ) {
                self.show_help = false;
            }
            return KeyAction::None;
        }

        if self.search_mode {
            match key.code {
                KeyCode::Esc => {
                    self.search_mode = false;
                    self.search_query.clear();
                    self.clamp_selection();
                }
                KeyCode::Enter => {
                    self.search_mode = false;
                    self.clamp_selection();
                }
                KeyCode::Backspace => {
                    self.search_query.pop();
                    self.selected_index = 0;
                    self.selected_frame_index = 0;
                }
                KeyCode::Char(c) => {
                    self.search_query.push(c);
                    self.selected_index = 0;
                    self.selected_frame_index = 0;
                }
                _ => {}
            }
            return KeyAction::None;
        }

        match key.code {
            KeyCode::Char('q') => return KeyAction::Quit,
            KeyCode::Esc => {
                if !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.clamp_selection();
                } else {
                    return KeyAction::Quit;
                }
            }
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Tab => self.active_pane = self.active_pane.next(),
            KeyCode::Char('1') => {
                self.detail_tab = DetailTab::RootCauseAndFixes;
                self.detail_scroll = 0;
            }
            KeyCode::Char('2') => {
                self.detail_tab = DetailTab::ObligationTree;
                self.detail_scroll = 0;
                self.clamp_frame_selection();
            }
            KeyCode::Char('3') => {
                self.detail_tab = DetailTab::RawRustc;
                self.detail_scroll = 0;
            }
            KeyCode::Char('f') => self.cycle_filter(),
            KeyCode::Char('g') => self.toggle_group(),
            KeyCode::Char('[') => self.prev_frame(),
            KeyCode::Char(']') => self.next_frame(),
            KeyCode::Char('o') => return KeyAction::OpenEditor,
            KeyCode::Char('y') => return KeyAction::CopySummary,
            KeyCode::Char('/') => {
                self.search_mode = true;
                self.status_message = Some("Search mode (Enter confirm, Esc clear)".to_owned());
            }
            KeyCode::Char('r') => return KeyAction::Rerun,
            KeyCode::Char(' ') | KeyCode::Enter => {
                if self.detail_tab == DetailTab::ObligationTree {
                    self.toggle_first_tree_node();
                }
            }
            KeyCode::Down | KeyCode::Char('j') => match self.active_pane {
                ActivePane::List => self.next_item(),
                ActivePane::Source => self.source_scroll = self.source_scroll.saturating_add(1),
                ActivePane::Detail => {
                    if self.detail_tab == DetailTab::ObligationTree {
                        self.next_frame();
                    } else {
                        self.detail_scroll = self.detail_scroll.saturating_add(1);
                    }
                }
            },
            KeyCode::Up | KeyCode::Char('k') => match self.active_pane {
                ActivePane::List => self.prev_item(),
                ActivePane::Source => self.source_scroll = self.source_scroll.saturating_sub(1),
                ActivePane::Detail => {
                    if self.detail_tab == DetailTab::ObligationTree {
                        self.prev_frame();
                    } else {
                        self.detail_scroll = self.detail_scroll.saturating_sub(1);
                    }
                }
            },
            _ => {}
        }

        KeyAction::None
    }
}
