use std::fs;
use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap};

use crate::model::{DiagnosticCategory, SourceLocation};
use crate::tui::state::{ActivePane, DetailTab, TuiState};

pub fn draw(frame: &mut Frame, state: &TuiState) {
    let area = frame.area();
    let root_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .split(area);

    render_header(frame, root_chunks[0], state);

    if area.width >= 100 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(36), Constraint::Percentage(64)])
            .split(root_chunks[1]);
        let right_rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
            .split(cols[1]);

        render_list_pane(frame, cols[0], state);
        render_source_pane(frame, right_rows[0], state);
        render_detail_pane(frame, right_rows[1], state);
    } else {
        let stack = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(32),
                Constraint::Percentage(34),
                Constraint::Percentage(34),
            ])
            .split(root_chunks[1]);

        render_list_pane(frame, stack[0], state);
        render_source_pane(frame, stack[1], state);
        render_detail_pane(frame, stack[2], state);
    }

    render_footer(frame, root_chunks[2], state);

    if state.show_help {
        render_help_modal(frame, area);
    }
}

fn render_header(frame: &mut Frame, area: Rect, state: &TuiState) {
    let r = &state.report;
    let mut spans = vec![
        Span::styled(
            format!(" cargo-trait-xray v{} ", r.schema_version),
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            format!("Errors: {}", r.total_errors),
            Style::default()
                .fg(if r.total_errors > 0 {
                    Color::Red
                } else {
                    Color::Green
                })
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!(" ({} groups)", r.group_count)),
        Span::raw(" │ "),
        Span::styled(
            format!("Filter: {}", state.filter.label()),
            Style::default().fg(Color::Yellow),
        ),
        Span::raw(" │ "),
        Span::styled(
            format!(
                "{}→{} lines ({:.0}% saved)",
                r.token_stats.raw_lines, r.token_stats.xray_lines, r.token_stats.reduction_percent
            ),
            Style::default().fg(Color::Green),
        ),
    ];

    if state.watch_enabled {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            " WATCH ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ));
    }
    if state.is_refreshing {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            "⟳ checking...",
            Style::default().fg(Color::Yellow),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_list_pane(frame: &mut Frame, area: Rect, state: &TuiState) {
    let border_style = pane_border_style(state.active_pane == ActivePane::List);
    let title = if state.grouped {
        " Root-Cause Groups "
    } else {
        " Diagnostics "
    };

    let items: Vec<ListItem> = if state.grouped {
        state
            .visible_group_indices()
            .into_iter()
            .filter_map(|i| state.report.groups.get(i))
            .map(|g| {
                let badge_color = category_color(g.category);
                let count_tag = if g.count > 1 {
                    format!(" ×{}", g.count)
                } else {
                    String::new()
                };
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(
                            format!("[{}]", g.category.short_badge()),
                            Style::default()
                                .fg(badge_color)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(count_tag, Style::default().fg(Color::Magenta)),
                        Span::raw(format!(" {}", g.headline)),
                    ]),
                    Line::from(Span::styled(
                        format!(
                            "  {}",
                            g.primary_location
                                .as_ref()
                                .map(|l| l.display_short())
                                .unwrap_or_default()
                        ),
                        Style::default().fg(Color::DarkGray),
                    )),
                ])
            })
            .collect()
    } else {
        state
            .visible_diag_indices()
            .into_iter()
            .filter_map(|i| state.report.diagnostics.get(i))
            .map(|d| {
                let badge_color = category_color(d.category);
                let code = d.code.as_deref().unwrap_or("ERR");
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(
                            format!("[{}]", d.category.short_badge()),
                            Style::default()
                                .fg(badge_color)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::raw(format!(" {code} {}", d.root_cause)),
                    ]),
                    Line::from(Span::styled(
                        format!(
                            "  {}",
                            d.primary_location
                                .as_ref()
                                .map(|l| l.display_short())
                                .unwrap_or_default()
                        ),
                        Style::default().fg(Color::DarkGray),
                    )),
                ])
            })
            .collect()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(title);

    if items.is_empty() {
        let p = Paragraph::new("No diagnostics match the current filter.")
            .style(Style::default().fg(Color::DarkGray))
            .block(block);
        frame.render_widget(p, area);
        return;
    }

    let list = List::new(items)
        .block(block)
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    let mut list_state = ListState::default();
    list_state.select(Some(state.selected_index));
    frame.render_stateful_widget(list, area, &mut list_state);
}

fn render_source_pane(frame: &mut Frame, area: Rect, state: &TuiState) {
    let border_style = pane_border_style(state.active_pane == ActivePane::Source);
    let mut lines: Vec<Line> = Vec::new();
    let mut title = " Source & Borrow Timeline ".to_owned();

    if let Some(diag) = state.selected_diagnostic() {
        // When browsing the Obligation Tree, jump the source pane to the selected frame!
        if state.detail_tab == DetailTab::ObligationTree
            && let Some((loc, Some(frame_label))) = state.active_source_target()
        {
            title = format!(" {} ", loc.display_short());
            lines.push(Line::from(Span::styled(
                frame_label,
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            let snippet_rows = load_snippet_window(&loc, state.workspace_root.as_deref());
            if !snippet_rows.is_empty() {
                for (line_no, src) in snippet_rows {
                    let is_target = line_no == loc.line_start;
                    let style = if is_target {
                        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::Gray)
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("{}{:>3} │ ", if is_target { "▸" } else { " " }, line_no),
                            style,
                        ),
                        Span::raw(src),
                    ]));
                }
            } else if let Some(snippet) = diag
                .obligation_tree
                .as_ref()
                .and_then(|t| t.frames.get(state.selected_frame_index))
                .and_then(|f| f.snippet.as_deref())
            {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("▸{:>3} │ ", loc.line_start),
                        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(snippet.to_owned()),
                ]));
            }
        } else {
            if let Some(loc) = &diag.primary_location {
                title = format!(" {} ", loc.display_short());
            }

            if let Some(tl) = &diag.borrow_timeline {
                lines.push(Line::from(Span::styled(
                    tl.window_summary.clone(),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )));
                if tl.lanes.len() > 1 {
                    let legend: Vec<String> = tl
                        .lanes
                        .iter()
                        .map(|l| {
                            format!(
                                "L{}:{} ({}..{})",
                                l.lane_id + 1,
                                l.kind,
                                l.start_line,
                                l.end_line
                            )
                        })
                        .collect();
                    lines.push(Line::from(Span::styled(
                        format!("Lanes: {}", legend.join("  ")),
                        Style::default().fg(Color::DarkGray),
                    )));
                }
                lines.push(Line::from(""));
                for row in &tl.rows {
                    let color = if row.is_conflict {
                        Color::Red
                    } else if row.is_highlighted {
                        Color::Yellow
                    } else {
                        Color::Gray
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("L{:>3} ", row.line),
                            Style::default().fg(Color::DarkGray),
                        ),
                        Span::styled(row.gutter.clone(), Style::default().fg(color)),
                        Span::raw(row.source.clone()),
                    ]));
                    if let Some(caret) = &row.caret_line {
                        let pad = 5 + row.gutter.chars().count();
                        lines.push(Line::from(Span::styled(
                            format!("{}{caret}", " ".repeat(pad)),
                            Style::default().fg(color).add_modifier(Modifier::BOLD),
                        )));
                    }
                    for ann in &row.annotations {
                        lines.push(Line::from(vec![
                            Span::raw("     "),
                            Span::styled(format!("↳ {ann}"), Style::default().fg(color)),
                        ]));
                    }
                }
            } else if let Some(ast) = &diag.ast_context {
                if let Some(item) = &ast.enclosing_item {
                    lines.push(Line::from(Span::styled(
                        format!(
                            "Scope: {item}{}",
                            if ast.is_async { " (async)" } else { "" }
                        ),
                        Style::default().fg(Color::Cyan),
                    )));
                }
                if !ast.existing_derives.is_empty() {
                    lines.push(Line::from(Span::styled(
                        format!("Derives: #[derive({})]", ast.existing_derives.join(", ")),
                        Style::default().fg(Color::DarkGray),
                    )));
                }
                lines.push(Line::from(""));
                let primary_line = diag
                    .primary_location
                    .as_ref()
                    .map(|l| l.line_start)
                    .unwrap_or(0);
                for (idx, src) in ast.snippet_lines.iter().enumerate() {
                    let line_no = ast.snippet_start_line + idx;
                    let is_target = line_no == primary_line;
                    let style = if is_target {
                        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::Gray)
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("{}{:>3} │ ", if is_target { "▸" } else { " " }, line_no),
                            style,
                        ),
                        Span::raw(src.clone()),
                    ]));
                }
            } else {
                lines.push(Line::from(Span::styled(
                    diag.title.clone(),
                    Style::default().fg(Color::Gray),
                )));
            }
        }
    } else {
        lines.push(Line::from("Select a diagnostic to inspect source context."));
    }

    let paragraph = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(border_style)
                .title(title),
        )
        .scroll((state.source_scroll, 0))
        .wrap(Wrap { trim: false });

    frame.render_widget(paragraph, area);
}

fn render_detail_pane(frame: &mut Frame, area: Rect, state: &TuiState) {
    let border_style = pane_border_style(state.active_pane == ActivePane::Detail);
    let inner = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(area);

    let tab_titles = [
        DetailTab::RootCauseAndFixes.title(),
        DetailTab::ObligationTree.title(),
        DetailTab::RawRustc.title(),
    ];
    let selected_tab = match state.detail_tab {
        DetailTab::RootCauseAndFixes => 0,
        DetailTab::ObligationTree => 1,
        DetailTab::RawRustc => 2,
    };

    let tabs = Tabs::new(tab_titles)
        .select(selected_tab)
        .block(
            Block::default()
                .borders(Borders::TOP | Borders::LEFT | Borders::RIGHT)
                .border_style(border_style),
        )
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_widget(tabs, inner[0]);

    let mut lines: Vec<Line> = Vec::new();
    if let Some(diag) = state.selected_diagnostic() {
        match state.detail_tab {
            DetailTab::RootCauseAndFixes => {
                lines.push(Line::from(vec![
                    Span::styled(
                        "Root cause: ",
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(diag.root_cause.clone()),
                ]));
                if let Some(ins) = &diag.framework_insight {
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("Framework [{} · {}]: ", ins.framework, ins.pattern),
                            Style::default()
                                .fg(Color::Magenta)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::raw(ins.diagnosis.clone()),
                    ]));
                }
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "Ranked fix strategies:",
                    Style::default().add_modifier(Modifier::BOLD),
                )));
                for fix in &diag.fixes {
                    let rank_color = if fix.rank == 1 {
                        Color::Green
                    } else if fix.rank == 2 {
                        Color::Yellow
                    } else {
                        Color::DarkGray
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("  [Rank {} · {}] ", fix.rank, fix.idiomatic_level),
                            Style::default().fg(rank_color).add_modifier(Modifier::BOLD),
                        ),
                        Span::raw(fix.title.clone()),
                    ]));
                    lines.push(Line::from(Span::styled(
                        format!("    {}", fix.summary),
                        Style::default().fg(Color::Gray),
                    )));
                    lines.push(Line::from(Span::styled(
                        format!("    Trade-off: {}", fix.trade_off),
                        Style::default().fg(Color::DarkGray),
                    )));
                    if let Some(hint) = &fix.code_hint {
                        for hl in hint.lines() {
                            lines.push(Line::from(Span::styled(
                                format!("      {hl}"),
                                Style::default().fg(Color::Cyan),
                            )));
                        }
                    }
                }
            }
            DetailTab::ObligationTree => {
                if let Some(tree) = &diag.obligation_tree {
                    let collapsed = state.collapsed_nodes.contains(&0);
                    let arrow = if collapsed { "▸" } else { "▾" };
                    lines.push(Line::from(Span::styled(
                        format!("{arrow} {}", tree.leaf_reason),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    )));
                    if !collapsed {
                        for (idx, frame_item) in tree.frames.iter().enumerate() {
                            let is_selected = idx == state.selected_frame_index;
                            let marker = if is_selected { "▸" } else { " " };
                            let branch = if idx + 1 == tree.frames.len()
                                && tree.hidden_redundant_count == 0
                            {
                                "└─"
                            } else {
                                "├─"
                            };
                            let loc = frame_item
                                .location
                                .as_ref()
                                .map(|l| format!(" ({}:{})", l.normalized_file(), l.line_start))
                                .unwrap_or_default();
                            let row_style = if is_selected {
                                Style::default()
                                    .bg(Color::DarkGray)
                                    .add_modifier(Modifier::BOLD)
                            } else {
                                Style::default()
                            };
                            lines.push(Line::from(vec![
                                Span::styled(format!("{marker} {branch} "), row_style),
                                Span::styled(
                                    format!("[{}] ", frame_item.kind.label()),
                                    row_style.fg(Color::Yellow),
                                ),
                                Span::styled(frame_item.summary.clone(), row_style),
                                Span::styled(loc, row_style.fg(Color::Gray)),
                            ]));
                        }
                        if tree.hidden_redundant_count > 0 {
                            lines.push(Line::from(Span::styled(
                                format!(
                                    "    └─ ({} redundant rustc requirement(s) hidden)",
                                    tree.hidden_redundant_count
                                ),
                                Style::default().fg(Color::DarkGray),
                            )));
                        }
                    } else {
                        lines.push(Line::from(Span::styled(
                            "  (collapsed — press Space/Enter to expand)",
                            Style::default().fg(Color::DarkGray),
                        )));
                    }
                } else {
                    lines.push(Line::from(Span::styled(
                        "No trait-obligation chain for this diagnostic category.",
                        Style::default().fg(Color::DarkGray),
                    )));
                }
            }
            DetailTab::RawRustc => {
                for l in diag.raw_rendered.lines() {
                    lines.push(Line::from(l.to_owned()));
                }
            }
        }
    } else {
        lines.push(Line::from("No diagnostic selected."));
    }

    let detail = Paragraph::new(lines)
        .block(
            Block::default()
                .borders(Borders::BOTTOM | Borders::LEFT | Borders::RIGHT | Borders::TOP)
                .border_style(border_style),
        )
        .scroll((state.detail_scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(detail, inner[1]);
}

fn render_footer(frame: &mut Frame, area: Rect, state: &TuiState) {
    let hints = "j/k:Move  Tab:Pane  1/2/3:Tab  [/]:Frame  o:Editor  y:Copy  f:Filter  /:Search  r:Rerun  ?:Help  q:Quit";
    let line = if state.search_mode {
        Line::from(vec![
            Span::styled(
                " /",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(state.search_query.clone()),
            Span::styled("█", Style::default().fg(Color::Yellow)),
            Span::styled(
                "   (Enter: apply, Esc: clear)",
                Style::default().fg(Color::DarkGray),
            ),
        ])
    } else if let Some(msg) = &state.status_message {
        Line::from(vec![
            Span::styled(format!(" {msg} │ "), Style::default().fg(Color::Green)),
            Span::styled(hints, Style::default().fg(Color::DarkGray)),
        ])
    } else {
        Line::from(Span::styled(
            format!(" {hints}"),
            Style::default().fg(Color::DarkGray),
        ))
    };
    frame.render_widget(Paragraph::new(line), area);
}

fn render_help_modal(frame: &mut Frame, area: Rect) {
    let popup_area = centered_rect(68, 66, area);
    frame.render_widget(Clear, popup_area);
    let text = vec![
        Line::from(Span::styled(
            "Keybindings",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from("  j / k or ↑ / ↓   Move selection / scroll active pane / jump frame"),
        Line::from("  [ / ]            Step through Obligation Tree frames & source"),
        Line::from("  Tab              Switch active pane (List -> Source -> Detail)"),
        Line::from("  1 / 2 / 3        Switch detail tab (Root/Fixes, Tree, Raw)"),
        Line::from("  Space / Enter    Collapse/expand obligation tree"),
        Line::from("  o                Open current file:line:col in $VISUAL / $EDITOR"),
        Line::from("  y                Copy diagnostic Markdown summary to clipboard"),
        Line::from("  f                Cycle category filter"),
        Line::from("  g                Toggle root-cause grouping"),
        Line::from("  /                Live search"),
        Line::from("  r                Re-run cargo check/test/clippy"),
        Line::from("  ?                Toggle help"),
        Line::from("  q / Esc          Quit (or clear search)"),
    ];
    let p = Paragraph::new(text).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(" cargo-trait-xray Help "),
    );
    frame.render_widget(p, popup_area);
}

fn load_snippet_window(
    loc: &SourceLocation,
    workspace_root: Option<&Path>,
) -> Vec<(usize, String)> {
    if loc.file.is_empty() || loc.file == "<anon>" {
        return Vec::new();
    }
    let path = Path::new(&loc.file);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(root) = workspace_root {
        root.join(path)
    } else {
        path.to_path_buf()
    };
    let Ok(content) = fs::read_to_string(resolved) else {
        return Vec::new();
    };
    let all: Vec<&str> = content.lines().collect();
    if all.is_empty() {
        return Vec::new();
    }
    let start = loc.line_start.saturating_sub(3).max(1);
    let end = (loc.line_end + 3).min(all.len());
    if start > end {
        return Vec::new();
    }
    (start..=end).map(|n| (n, all[n - 1].to_owned())).collect()
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

fn pane_border_style(active: bool) -> Style {
    if active {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    }
}

fn category_color(cat: DiagnosticCategory) -> Color {
    match cat {
        DiagnosticCategory::AsyncSend => Color::Magenta,
        DiagnosticCategory::TraitBound => Color::Cyan,
        DiagnosticCategory::BorrowConflict => Color::Red,
        DiagnosticCategory::OwnershipMove => Color::Yellow,
        DiagnosticCategory::Lifetime => Color::LightRed,
        DiagnosticCategory::Other => Color::Gray,
    }
}
