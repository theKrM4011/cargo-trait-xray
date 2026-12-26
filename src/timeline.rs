use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::model::{
    BorrowTimeline, DiagnosticCategory, RawDiagnostic, RawSpan, TimelineEvent, TimelineEventKind,
    TimelineRow,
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

    // Determine active borrow span interval for visual rails
    let rail_start = events
        .iter()
        .find(|e| {
            matches!(
                e.kind,
                TimelineEventKind::ImmBorrowStart
                    | TimelineEventKind::MutBorrowStart
                    | TimelineEventKind::Decl
                    | TimelineEventKind::Move
            )
        })
        .map(|e| e.line)
        .unwrap_or(min_ev_line);

    let rail_end = events
        .iter()
        .rev()
        .find(|e| {
            matches!(
                e.kind,
                TimelineEventKind::BorrowUse
                    | TimelineEventKind::Drop
                    | TimelineEventKind::Escape
                    | TimelineEventKind::Conflict
            )
        })
        .map(|e| e.line)
        .unwrap_or(max_ev_line)
        .max(rail_start);

    let rail_is_mut = events
        .iter()
        .any(|e| e.line == rail_start && matches!(e.kind, TimelineEventKind::MutBorrowStart));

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
                rows.push(TimelineRow {
                    line: line_no,
                    source: "...".to_owned(),
                    gutter: "⋮  ".to_owned(),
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

        let gutter = compute_gutter(line_no, rail_start, rail_end, rail_is_mut, is_conflict);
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
        events,
        rows,
        window_summary,
    })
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

fn compute_gutter(
    line: usize,
    start: usize,
    end: usize,
    is_mut: bool,
    is_conflict: bool,
) -> String {
    if start == end {
        return if is_conflict {
            "✖  ".to_owned()
        } else {
            "   ".to_owned()
        };
    }
    let (open, mid, close) = if is_mut {
        ("╔═ ", "║  ", "╚═ ")
    } else {
        ("┌─ ", "│  ", "└─ ")
    };

    if line == start {
        if is_conflict {
            "✖┌ ".to_owned()
        } else {
            open.to_owned()
        }
    } else if line == end {
        if is_conflict {
            "✖└ ".to_owned()
        } else {
            close.to_owned()
        }
    } else if line > start && line < end {
        if is_conflict {
            "✖│ ".to_owned()
        } else {
            mid.to_owned()
        }
    } else if is_conflict {
        "✖  ".to_owned()
    } else {
        "   ".to_owned()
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
        assert!(tl.window_summary.contains("L3..L5"));
    }
}
