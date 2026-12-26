use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::model::{
    BorrowTimeline, DiagnosticCategory, RawDiagnostic, RawSpan, TimelineEvent, TimelineEventKind,
    TimelineLane, TimelineRow,
};

pub fn build_borrow_timeline(
    raw: &RawDiagnostic,
    category: DiagnosticCategory,
    workspace_root: Option<&Path>,
) -> Option<BorrowTimeline> {
    if !matches!(
        category,
        DiagnosticCategory::BorrowConflict
            | DiagnosticCategory::OwnershipMove
            | DiagnosticCategory::Lifetime
            | DiagnosticCategory::AsyncSend
    ) {
        return None;
    }

    let primary = raw.primary_span()?;
    let target_file = primary.file_name.clone();
    let target_norm = target_file.replace('\\', "/");

    let mut events = Vec::new();
    let mut fallback_lines: BTreeMap<usize, String> = BTreeMap::new();

    collect_spans(
        &raw.spans,
        &target_norm,
        &mut events,
        &mut fallback_lines,
        category,
    );
    for child in &raw.children {
        collect_spans(
            &child.spans,
            &target_norm,
            &mut events,
            &mut fallback_lines,
            category,
        );
    }

    if events.is_empty() {
        return None;
    }

    events.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then_with(|| a.column_start.cmp(&b.column_start))
    });

    let min_ev_line = events.iter().map(|e| e.line).min()?;
    let max_ev_line = events.iter().map(|e| e.line).max()?;

    // Keep timeline compact if spans are very far apart
    let start_line = min_ev_line.saturating_sub(1).max(1);
    let end_line = max_ev_line + 1;

    let disk_lines = load_file_lines(&target_file, workspace_root);
    let line_map: BTreeMap<usize, String> = if !disk_lines.is_empty() {
        disk_lines
            .into_iter()
            .enumerate()
            .map(|(i, s)| (i + 1, s))
            .collect()
    } else {
        fallback_lines
    };

    let binding = events
        .iter()
        .find_map(|e| e.binding.clone())
        .or_else(|| extract_binding_from_message(&raw.message));

    let conflict_line = events
        .iter()
        .find(|e| e.kind == TimelineEventKind::Conflict || e.is_primary)
        .map(|e| e.line);

    let lanes = build_lanes(&events, category, min_ev_line, max_ev_line);
    let rail_start = lanes.first().map(|l| l.start_line).unwrap_or(min_ev_line);
    let rail_end = lanes
        .iter()
        .map(|l| l.end_line)
        .max()
        .unwrap_or(max_ev_line)
        .max(rail_start);

    let mut rows = Vec::new();
    for line_no in start_line..=end_line {
        let line_events: Vec<&TimelineEvent> =
            events.iter().filter(|e| e.line == line_no).collect();

        // Skip huge empty gaps when lines aren't within 2 lines of any event
        if (end_line - start_line) > 18
            && line_events.is_empty()
            && !events.iter().any(|e| e.line.abs_diff(line_no) <= 1)
        {
            if rows.last().is_some_and(|r: &TimelineRow| r.source != "...") {
                let gap_gutter = format!("⋮{}", "  ".repeat(lanes.len().max(1)));
                rows.push(TimelineRow {
                    line: line_no,
                    source: "...".to_owned(),
                    gutter: gap_gutter,
                    caret_line: None,
                    annotations: vec![],
                    is_conflict: false,
                    is_highlighted: false,
                });
            }
            continue;
        }

        let source = line_map.get(&line_no).cloned().unwrap_or_default();

        let is_conflict = line_events
            .iter()
            .any(|e| e.kind == TimelineEventKind::Conflict || e.is_primary);
        let is_highlighted = !line_events.is_empty();

        let gutter = compute_multi_lane_gutter(line_no, &lanes, is_conflict);
        let caret_line = compute_caret_line(&source, &line_events);
        let annotations: Vec<String> = line_events
            .iter()
            .map(|e| {
                let prefix = if e.kind == TimelineEventKind::Conflict || e.is_primary {
                    "✖ "
                } else {
                    ""
                };
                format!("{prefix}{}", e.label)
            })
            .collect();

        rows.push(TimelineRow {
            line: line_no,
            source,
            gutter,
            caret_line,
            annotations,
            is_conflict,
            is_highlighted,
        });
    }

    let window_summary = build_window_summary(
        category,
        binding.as_deref(),
        rail_start,
        rail_end,
        conflict_line,
    );

    Some(BorrowTimeline {
        file: target_file,
        binding,
        start_line,
        end_line,
        conflict_line,
        lanes,
        events,
        rows,
        window_summary,
    })
}

fn build_lanes(
    events: &[TimelineEvent],
    category: DiagnosticCategory,
    min_line: usize,
    max_line: usize,
) -> Vec<TimelineLane> {
    let mut lanes = Vec::new();
    let max_lanes = 3usize;

    let find_end = |start_idx: usize, start_line: usize, kind: &str| -> usize {
        let rest = &events[start_idx + 1..];
        if matches!(kind, "imm" | "mut" | "lifetime")
            && let Some(last_use) = rest.iter().rev().find(|e| {
                matches!(
                    e.kind,
                    TimelineEventKind::BorrowUse
                        | TimelineEventKind::Drop
                        | TimelineEventKind::Escape
                ) && e.line >= start_line
            })
        {
            return last_use.line.max(start_line);
        }
        rest.iter()
            .find(|e| {
                matches!(
                    e.kind,
                    TimelineEventKind::BorrowUse
                        | TimelineEventKind::Drop
                        | TimelineEventKind::Escape
                        | TimelineEventKind::Conflict
                ) && e.line >= start_line
            })
            .map(|e| e.line)
            .unwrap_or(max_line)
            .max(start_line)
    };

    for (idx, ev) in events.iter().enumerate() {
        if lanes.len() >= max_lanes {
            break;
        }
        let kind = match ev.kind {
            TimelineEventKind::ImmBorrowStart => "imm",
            TimelineEventKind::MutBorrowStart => "mut",
            TimelineEventKind::Decl if category == DiagnosticCategory::AsyncSend => "async",
            TimelineEventKind::Decl if category == DiagnosticCategory::Lifetime => "lifetime",
            TimelineEventKind::Move => "move",
            _ => continue,
        };
        let end_line = find_end(idx, ev.line, kind);
        if lanes.iter().any(|l: &TimelineLane| {
            l.kind == kind && l.start_line == ev.line && l.end_line == end_line
        }) {
            continue;
        }
        lanes.push(TimelineLane {
            lane_id: lanes.len(),
            kind: kind.to_owned(),
            label: ev.label.clone(),
            start_line: ev.line,
            end_line,
        });
    }

    if lanes.is_empty() {
        let kind = match category {
            DiagnosticCategory::AsyncSend => "async",
            DiagnosticCategory::Lifetime => "lifetime",
            DiagnosticCategory::OwnershipMove => "move",
            _ => "imm",
        };
        lanes.push(TimelineLane {
            lane_id: 0,
            kind: kind.to_owned(),
            label: "active span".to_owned(),
            start_line: min_line,
            end_line: max_line,
        });
    }

    lanes
}

fn compute_multi_lane_gutter(line: usize, lanes: &[TimelineLane], is_conflict: bool) -> String {
    let mut out = String::with_capacity(lanes.len() * 2 + 2);
    out.push(if is_conflict { '✖' } else { ' ' });
    for lane in lanes {
        let (open, mid, close) = match lane.kind.as_str() {
            "mut" => ("╔═", "║ ", "╚═"),
            "lifetime" | "move" | "async" => ("╭─", "┆ ", "╰─"),
            _ => ("┌─", "│ ", "└─"),
        };
        if lane.start_line == lane.end_line {
            if line == lane.start_line {
                out.push_str("● ");
            } else {
                out.push_str("  ");
            }
        } else if line == lane.start_line {
            out.push_str(open);
        } else if line == lane.end_line {
            out.push_str(close);
        } else if line > lane.start_line && line < lane.end_line {
            out.push_str(mid);
        } else {
            out.push_str("  ");
        }
    }
    out.push(' ');
    out
}

fn compute_caret_line(source: &str, line_events: &[&TimelineEvent]) -> Option<String> {
    if source.trim().is_empty() || line_events.is_empty() {
        return None;
    }
    let src_len = source.chars().count();
    let target = line_events
        .iter()
        .find(|e| e.is_primary || e.kind == TimelineEventKind::Conflict)
        .or_else(|| line_events.first())?;
    if target.column_start == 0 {
        return None;
    }
    let start_col = target.column_start.saturating_sub(1).min(src_len);
    let raw_width = target.column_end.saturating_sub(target.column_start).max(1);
    let width = raw_width.min(src_len.saturating_sub(start_col).max(1));
    let mut caret = String::with_capacity(start_col + width);
    for _ in 0..start_col {
        caret.push(' ');
    }
    for _ in 0..width {
        caret.push('^');
    }
    Some(caret)
}

fn collect_spans(
    spans: &[RawSpan],
    target_norm: &str,
    events: &mut Vec<TimelineEvent>,
    fallback_lines: &mut BTreeMap<usize, String>,
    category: DiagnosticCategory,
) {
    for sp in spans {
        if sp.line_start == 0 || sp.file_name.replace('\\', "/") != target_norm {
            continue;
        }

        for (offset, txt) in sp.text.iter().enumerate() {
            fallback_lines
                .entry(sp.line_start + offset)
                .or_insert_with(|| txt.text.clone());
        }

        let Some(label) = sp.label.as_deref() else {
            continue;
        };
        let label_trimmed = label.trim();
        if label_trimmed.is_empty() {
            continue;
        }

        let kind = classify_span_label(label_trimmed, sp.is_primary, category);
        let binding = extract_binding_from_label(label_trimmed);

        events.push(TimelineEvent {
            line: sp.line_start,
            column_start: sp.column_start,
            column_end: sp.column_end,
            kind,
            binding,
            label: label_trimmed.to_owned(),
            is_primary: sp.is_primary,
        });
    }
}

fn classify_span_label(
    label: &str,
    is_primary: bool,
    category: DiagnosticCategory,
) -> TimelineEventKind {
    let lower = label.to_ascii_lowercase();

    if lower.contains("await occurs here") {
        return TimelineEventKind::Conflict;
    }
    if lower.contains("which is not `send`") {
        return TimelineEventKind::Decl;
    }
    if lower.contains("declared here") {
        return TimelineEventKind::Decl;
    }
    if lower.contains("later used here") {
        return TimelineEventKind::BorrowUse;
    }
    if lower.contains("dropped here") {
        return TimelineEventKind::Drop;
    }
    if lower.contains("escapes the function") {
        return TimelineEventKind::Escape;
    }
    if lower.contains("must outlive") || lower.contains("lifetime requirement") {
        return TimelineEventKind::LifetimeBound;
    }
    if lower.contains("immutable borrow")
        || lower.contains("borrow of ")
        || lower.contains("is borrowed here")
    {
        return if is_primary && category == DiagnosticCategory::OwnershipMove {
            TimelineEventKind::Conflict
        } else {
            TimelineEventKind::ImmBorrowStart
        };
    }
    if lower.contains("mutable borrow") {
        return if is_primary {
            TimelineEventKind::Conflict
        } else {
            TimelineEventKind::MutBorrowStart
        };
    }
    if lower.contains("move occurs")
        || lower.contains("value moved here")
        || lower.contains("move out of")
    {
        return if is_primary {
            TimelineEventKind::Conflict
        } else {
            TimelineEventKind::Move
        };
    }
    if is_primary {
        TimelineEventKind::Conflict
    } else {
        TimelineEventKind::LifetimeBound
    }
}

fn build_window_summary(
    category: DiagnosticCategory,
    binding: Option<&str>,
    start: usize,
    end: usize,
    conflict: Option<usize>,
) -> String {
    let target = binding
        .map(|b| format!("`{b}`"))
        .unwrap_or_else(|| "value".to_owned());
    let conflict_part = conflict
        .map(|c| format!("; conflict at L{c}"))
        .unwrap_or_default();

    match category {
        DiagnosticCategory::BorrowConflict => {
            format!("Borrow of {target} spans L{start}..L{end}{conflict_part}")
        }
        DiagnosticCategory::OwnershipMove => {
            format!("Ownership/borrow of {target} spans L{start}..L{end}{conflict_part}")
        }
        DiagnosticCategory::Lifetime => {
            format!("Lifetime of {target} spans L{start}..L{end}{conflict_part}")
        }
        DiagnosticCategory::AsyncSend => {
            format!("!Send value {target} held across `.await` (L{start}..L{end}){conflict_part}")
        }
        _ => format!("Active window L{start}..L{end}{conflict_part}"),
    }
}

fn extract_binding_from_label(label: &str) -> Option<String> {
    let (_, after) = label.split_once('`')?;
    let (inner, _) = after.split_once('`')?;
    if inner.is_empty() || inner.starts_with('\'') {
        None
    } else {
        Some(inner.to_owned())
    }
}

fn extract_binding_from_message(msg: &str) -> Option<String> {
    let (_, after) = msg.split_once('`')?;
    let (inner, _) = after.split_once('`')?;
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_owned())
    }
}

fn load_file_lines(file: &str, workspace_root: Option<&Path>) -> Vec<String> {
    if file == "<anon>" || file.is_empty() {
        return Vec::new();
    }
    let path = Path::new(file);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(root) = workspace_root {
        root.join(path)
    } else {
        path.to_path_buf()
    };
    fs::read_to_string(resolved)
        .map(|s| s.lines().map(ToOwned::to_owned).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RawDiagnosticCode, RawSpanText};

    #[test]
    fn builds_e0502_visual_timeline_with_conflict_rail() {
        let raw = RawDiagnostic {
            message: "cannot borrow `*v` as mutable because it is also borrowed as immutable"
                .to_owned(),
            code: Some(RawDiagnosticCode {
                code: "E0502".to_owned(),
                explanation: None,
            }),
            level: "error".to_owned(),
            spans: vec![
                RawSpan {
                    file_name: "<anon>".to_owned(),
                    line_start: 4,
                    line_end: 4,
                    column_start: 5,
                    column_end: 15,
                    is_primary: true,
                    text: vec![RawSpanText {
                        text: "    v.push(42);".to_owned(),
                        highlight_start: 5,
                        highlight_end: 15,
                    }],
                    label: Some("mutable borrow occurs here".to_owned()),
                    ..Default::default()
                },
                RawSpan {
                    file_name: "<anon>".to_owned(),
                    line_start: 3,
                    line_end: 3,
                    column_start: 18,
                    column_end: 19,
                    is_primary: false,
                    text: vec![RawSpanText {
                        text: "    let first = &v[0];".to_owned(),
                        highlight_start: 18,
                        highlight_end: 19,
                    }],
                    label: Some("immutable borrow occurs here".to_owned()),
                    ..Default::default()
                },
                RawSpan {
                    file_name: "<anon>".to_owned(),
                    line_start: 5,
                    line_end: 5,
                    column_start: 13,
                    column_end: 18,
                    is_primary: false,
                    text: vec![RawSpanText {
                        text: "    let _ = first;".to_owned(),
                        highlight_start: 13,
                        highlight_end: 18,
                    }],
                    label: Some("immutable borrow later used here".to_owned()),
                    ..Default::default()
                },
            ],
            children: vec![],
            rendered: None,
        };

        let tl = build_borrow_timeline(&raw, DiagnosticCategory::BorrowConflict, None).unwrap();
        assert_eq!(tl.conflict_line, Some(4));
        assert!(
            tl.rows
                .iter()
                .any(|r| r.line == 3 && r.gutter.contains('┌'))
        );
        assert!(
            tl.rows
                .iter()
                .any(|r| r.line == 4 && r.is_conflict && r.gutter.contains('✖'))
        );
        assert!(
            tl.rows
                .iter()
                .any(|r| r.line == 5 && r.gutter.contains('└'))
        );
        assert!(tl.rows.iter().any(|r| {
            r.line == 4
                && r.caret_line
                    .as_deref()
                    .is_some_and(|c| c.contains("^^^^^^^^^^"))
        }));
        assert_eq!(tl.lanes.len(), 1);
        assert!(tl.window_summary.contains("L3..L5"));
    }

    #[test]
    fn builds_multi_lane_timeline_for_overlapping_borrows() {
        let raw = RawDiagnostic {
            message: "cannot borrow `*v` as mutable".to_owned(),
            code: Some(RawDiagnosticCode {
                code: "E0502".to_owned(),
                explanation: None,
            }),
            level: "error".to_owned(),
            spans: vec![
                RawSpan {
                    file_name: "<anon>".to_owned(),
                    line_start: 2,
                    line_end: 2,
                    column_start: 13,
                    column_end: 19,
                    is_primary: false,
                    text: vec![RawSpanText {
                        text: "    let a = &v[0];".to_owned(),
                        highlight_start: 13,
                        highlight_end: 19,
                    }],
                    label: Some("immutable borrow occurs here".to_owned()),
                    ..Default::default()
                },
                RawSpan {
                    file_name: "<anon>".to_owned(),
                    line_start: 3,
                    line_end: 3,
                    column_start: 13,
                    column_end: 23,
                    is_primary: false,
                    text: vec![RawSpanText {
                        text: "    let b = &mut v[1];".to_owned(),
                        highlight_start: 13,
                        highlight_end: 23,
                    }],
                    label: Some("first mutable borrow occurs here".to_owned()),
                    ..Default::default()
                },
                RawSpan {
                    file_name: "<anon>".to_owned(),
                    line_start: 4,
                    line_end: 4,
                    column_start: 5,
                    column_end: 14,
                    is_primary: true,
                    text: vec![RawSpanText {
                        text: "    v.push(1);".to_owned(),
                        highlight_start: 5,
                        highlight_end: 14,
                    }],
                    label: Some("second mutable borrow occurs here".to_owned()),
                    ..Default::default()
                },
                RawSpan {
                    file_name: "<anon>".to_owned(),
                    line_start: 5,
                    line_end: 5,
                    column_start: 5,
                    column_end: 10,
                    is_primary: false,
                    text: vec![RawSpanText {
                        text: "    let _ = (a, b);".to_owned(),
                        highlight_start: 5,
                        highlight_end: 10,
                    }],
                    label: Some("borrow later used here".to_owned()),
                    ..Default::default()
                },
            ],
            children: vec![],
            rendered: None,
        };

        let tl = build_borrow_timeline(&raw, DiagnosticCategory::BorrowConflict, None).unwrap();
        assert_eq!(tl.lanes.len(), 2);
        assert_eq!(tl.lanes[0].kind, "imm");
        assert_eq!(tl.lanes[1].kind, "mut");
        assert!(
            tl.rows
                .iter()
                .any(|r| r.line == 3 && r.gutter.contains('│') && r.gutter.contains('╔'))
        );
    }
}
