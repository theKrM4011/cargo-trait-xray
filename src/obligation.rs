use std::collections::{BTreeMap, HashSet};

use crate::model::{
    AnalyzedDiagnostic, DiagnosticCategory, DiagnosticGroup, ObligationFrame, ObligationFrameKind,
    ObligationTree, RawDiagnostic, SourceLocation,
};

pub fn build_obligation_tree(
    raw: &RawDiagnostic,
    category: DiagnosticCategory,
) -> Option<ObligationTree> {
    if !matches!(
        category,
        DiagnosticCategory::TraitBound | DiagnosticCategory::AsyncSend
    ) {
        return None;
    }

    let (mut leaf_type, mut leaf_trait) = extract_leaf_type_and_trait(raw);
    let mut enclosing_type: Option<String> = None;
    let mut await_binding: Option<String> = None;
    let mut await_location: Option<SourceLocation> = None;
    let mut hidden_redundant_count = 0usize;
    let mut frames = Vec::new();
    let mut seen_frames = HashSet::new();

    let call_site = raw
        .spans
        .iter()
        .find(|s| {
            s.label
                .as_deref()
                .is_some_and(|l| l.contains("required by a bound introduced by this call"))
        })
        .or_else(|| raw.primary_span())
        .map(|s| s.to_location());

    let mut push_unique = |kind: ObligationFrameKind,
                           summary: String,
                           detail: Option<String>,
                           location: Option<SourceLocation>,
                           label: Option<String>,
                           snippet: Option<String>| {
        let loc_key = location.as_ref().map(|l| {
            (
                l.normalized_file(),
                l.line_start,
                l.column_start,
                l.line_end,
            )
        });
        let key = (kind, summary.clone(), loc_key);
        if seen_frames.insert(key) {
            frames.push(ObligationFrame {
                index: frames.len(),
                kind,
                summary,
                detail,
                location,
                label,
                snippet,
            });
        }
    };

    for child in &raw.children {
        let msg = child.message.trim();
        let msg_lower = msg.to_ascii_lowercase();

        // Collapse rustc's "N redundant requirement(s) hidden" notes
        if let Some(count) = parse_hidden_redundant_count(&msg_lower) {
            hidden_redundant_count += count;
            continue;
        }

        // Skip machine-applicable replacement suggestions here (handled in fixes.rs)
        if msg_lower.starts_with("consider annotating")
            || msg_lower.starts_with("consider deriving")
            || msg_lower.starts_with("consider cloning")
            || msg_lower.starts_with("items from traits can only be used")
        {
            continue;
        }

        // Extract `within X, the trait Y is not implemented for Z`
        if let Some((within, tr, ty)) = parse_within_missing_trait(msg) {
            if enclosing_type.is_none() && !within.starts_with('{') {
                enclosing_type = Some(within.clone());
            }
            if leaf_type.is_none() {
                leaf_type = Some(ty.clone());
            }
            if leaf_trait.is_none() {
                leaf_trait = Some(tr.clone());
            }
            let loc = child.primary_span().map(|s| s.to_location());
            push_unique(
                ObligationFrameKind::LeafMissingTrait,
                format!("`{ty}` does not implement `{tr}` (inside `{within}`)"),
                None,
                loc,
                None,
                first_snippet(child),
            );
            continue;
        }

        // Async `.await` point where a `!Send` value is held
        if msg_lower.contains("used across an await") {
            let await_span = child.spans.iter().find(|s| {
                s.label
                    .as_deref()
                    .is_some_and(|l| l.contains("await occurs here"))
            });
            let binding_span = child.spans.iter().find(|s| {
                s.label
                    .as_deref()
                    .is_some_and(|l| l.contains("which is not `Send`"))
            });
            if let Some(sp) = await_span {
                await_location = Some(sp.to_location());
                if let Some(label) = sp.label.as_deref()
                    && let Some(binding) = extract_first_backticked_after(label, "with ")
                {
                    await_binding = Some(binding);
                }
            }
            if let Some(sp) = binding_span
                && let Some(label) = sp.label.as_deref()
                && let Some(ty) = extract_first_backticked_after(label, "has type ")
            {
                leaf_type = Some(ty);
                if leaf_trait.is_none() {
                    leaf_trait = Some("Send".to_owned());
                }
            }
            let summary = match (&await_binding, &leaf_type) {
                (Some(b), Some(t)) => format!("`{b}` (`{t}`) is held across `.await`"),
                (Some(b), None) => format!("`{b}` is held across `.await`"),
                (None, Some(t)) => format!("`{t}` is held across `.await`"),
                (None, None) => msg.to_owned(),
            };
            push_unique(
                ObligationFrameKind::AsyncAwaitPoint,
                summary,
                await_span.and_then(|s| s.label.clone()),
                await_location
                    .clone()
                    .or_else(|| child.primary_span().map(|s| s.to_location())),
                binding_span.and_then(|s| s.label.clone()),
                await_span
                    .and_then(|s| s.text.first().map(|t| t.text.trim().to_owned()))
                    .or_else(|| first_snippet(child)),
            );
            continue;
        }

        // `required because it appears within the type BadState`
        if let Some(ty) = extract_first_backticked_after(msg, "appears within the type ") {
            if enclosing_type.is_none() {
                enclosing_type = Some(ty.clone());
            }
            let loc = child.primary_span().map(|s| s.to_location());
            push_unique(
                ObligationFrameKind::StructField,
                format!("appears inside `{ty}`"),
                None,
                loc,
                child.primary_span().and_then(|s| s.label.clone()),
                first_snippet(child),
            );
            continue;
        }

        // `the trait Foo is conditionally implemented for Wrapper<S>`
        if msg_lower.contains("is conditionally implemented for")
            || msg_lower.contains("is implemented for")
        {
            let loc = child
                .spans
                .iter()
                .find(|s| s.is_primary)
                .or_else(|| child.spans.first())
                .map(|s| s.to_location());
            let detail = child
                .spans
                .iter()
                .filter_map(|s| s.label.as_deref())
                .find(|l| !l.is_empty())
                .map(ToOwned::to_owned);
            push_unique(
                ObligationFrameKind::WrapperImpl,
                msg.to_owned(),
                detail,
                loc,
                None,
                first_snippet(child),
            );
            continue;
        }

        // `required for SvcA<BadState> to implement Service`
        if msg_lower.starts_with("required for ") {
            let loc = child
                .spans
                .iter()
                .find(|s| s.label.is_some())
                .or_else(|| child.primary_span())
                .map(|s| s.to_location());
            push_unique(
                ObligationFrameKind::ConditionalImpl,
                msg.to_owned(),
                None,
                loc,
                child.spans.iter().find_map(|s| s.label.clone()),
                first_snippet(child),
            );
            continue;
        }

        // `required by a bound in serve`
        if msg_lower.starts_with("required by a bound in ") {
            let loc = child.primary_span().map(|s| s.to_location());
            push_unique(
                ObligationFrameKind::BoundRequirement,
                msg.to_owned(),
                None,
                loc,
                child.primary_span().and_then(|s| s.label.clone()),
                first_snippet(child),
            );
            continue;
        }

        // Help line suggesting a trait bound for E0599
        if msg_lower.contains("perhaps you need to restrict type parameter") {
            let loc = child.primary_span().map(|s| s.to_location());
            if leaf_trait.is_none()
                && let Some(repl) = child
                    .primary_span()
                    .and_then(|s| s.suggested_replacement.as_deref())
            {
                let cleaned = repl
                    .trim()
                    .trim_start_matches(':')
                    .trim_start_matches('+')
                    .trim();
                if !cleaned.is_empty() {
                    leaf_trait = Some(cleaned.to_owned());
                }
            }
            push_unique(
                ObligationFrameKind::HelpNote,
                msg.to_owned(),
                None,
                loc,
                None,
                first_snippet(child),
            );
            continue;
        }
    }

    // Ensure there is always a root leaf frame at the top of the tree
    let has_leaf = frames.iter().any(|f| {
        matches!(
            f.kind,
            ObligationFrameKind::LeafMissingTrait | ObligationFrameKind::AsyncAwaitPoint
        )
    });
    if !has_leaf {
        let summary = match (&leaf_type, &leaf_trait) {
            (Some(ty), Some(tr)) => format!("`{ty}` does not implement `{tr}`"),
            _ => raw.message.clone(),
        };
        frames.insert(
            0,
            ObligationFrame {
                index: 0,
                kind: ObligationFrameKind::LeafMissingTrait,
                summary,
                detail: raw.primary_span().and_then(|s| s.label.clone()),
                location: raw.primary_span().map(|s| s.to_location()),
                label: None,
                snippet: raw
                    .primary_span()
                    .and_then(|s| s.text.first().map(|t| t.text.trim().to_owned())),
            },
        );
        for (idx, frame) in frames.iter_mut().enumerate() {
            frame.index = idx;
        }
    }

    let leaf_reason = build_leaf_reason(
        category,
        leaf_type.as_deref(),
        leaf_trait.as_deref(),
        enclosing_type.as_deref(),
        await_binding.as_deref(),
        await_location.as_ref(),
        &raw.message,
    );

    Some(ObligationTree {
        leaf_type,
        leaf_trait,
        leaf_reason,
        enclosing_type,
        await_binding,
        call_site,
        frames,
        hidden_redundant_count,
    })
}

pub fn group_diagnostics(
    diagnostics: &[AnalyzedDiagnostic],
    enabled: bool,
) -> Vec<DiagnosticGroup> {
    if !enabled {
        return diagnostics
            .iter()
            .enumerate()
            .map(|(i, d)| DiagnosticGroup {
                group_id: format!("G{:03}", i + 1),
                category: d.category,
                root_cause_key: d.id.clone(),
                headline: d.root_cause.clone(),
                leaf_type: d.obligation_tree.as_ref().and_then(|t| t.leaf_type.clone()),
                leaf_trait: d
                    .obligation_tree
                    .as_ref()
                    .and_then(|t| t.leaf_trait.clone()),
                primary_location: d.primary_location.clone(),
                diagnostic_ids: vec![d.id.clone()],
                affected_locations: d.primary_location.iter().cloned().collect(),
                count: 1,
                fixes: d.fixes.clone(),
            })
            .collect();
    }

    let mut buckets: BTreeMap<String, Vec<&AnalyzedDiagnostic>> = BTreeMap::new();
    for d in diagnostics {
        let key = root_cause_group_key(d);
        buckets.entry(key).or_default().push(d);
    }

    let mut groups: Vec<DiagnosticGroup> = buckets
        .into_iter()
        .map(|(key, members)| {
            let first = members[0];
            let mut traits: Vec<String> = Vec::new();
            let mut locations: Vec<SourceLocation> = Vec::new();
            let mut seen_locs = HashSet::new();

            for m in &members {
                if let Some(tr) = m
                    .obligation_tree
                    .as_ref()
                    .and_then(|t| t.leaf_trait.as_deref())
                    && !traits.iter().any(|existing| existing == tr)
                {
                    traits.push(tr.to_owned());
                }
                if let Some(loc) = &m.primary_location {
                    let lk = (loc.normalized_file(), loc.line_start, loc.column_start);
                    if seen_locs.insert(lk) {
                        locations.push(loc.clone());
                    }
                }
            }

            let leaf_type = first
                .obligation_tree
                .as_ref()
                .and_then(|t| t.leaf_type.clone());
            let enclosing = first
                .obligation_tree
                .as_ref()
                .and_then(|t| t.enclosing_type.clone());
            let leaf_trait = if traits.is_empty() {
                None
            } else {
                Some(traits.join(" + "))
            };

            let headline = if members.len() > 1
                && let (Some(ty), Some(tr)) = (&leaf_type, &leaf_trait)
            {
                if let Some(enc) = &enclosing {
                    format!(
                        "`{ty}` inside `{enc}` does not implement `{tr}` ({} errors merged)",
                        members.len()
                    )
                } else {
                    format!(
                        "`{ty}` does not implement `{tr}` ({} errors merged)",
                        members.len()
                    )
                }
            } else {
                first.root_cause.clone()
            };

            DiagnosticGroup {
                group_id: String::new(),
                category: first.category,
                root_cause_key: key,
                headline,
                leaf_type,
                leaf_trait,
                primary_location: first.primary_location.clone(),
                diagnostic_ids: members.iter().map(|m| m.id.clone()).collect(),
                affected_locations: locations,
                count: members.len(),
                fixes: first.fixes.clone(),
            }
        })
        .collect();

    groups.sort_by(|a, b| {
        b.count.cmp(&a.count).then_with(|| {
            let af = a
                .primary_location
                .as_ref()
                .map(|l| (l.normalized_file(), l.line_start));
            let bf = b
                .primary_location
                .as_ref()
                .map(|l| (l.normalized_file(), l.line_start));
            af.cmp(&bf)
        })
    });

    for (idx, g) in groups.iter_mut().enumerate() {
        g.group_id = format!("G{:03}", idx + 1);
    }

    groups
}

fn root_cause_group_key(d: &AnalyzedDiagnostic) -> String {
    let file = d
        .primary_location
        .as_ref()
        .map(|l| l.normalized_file())
        .unwrap_or_default();
    let line = d
        .primary_location
        .as_ref()
        .map(|l| l.line_start)
        .unwrap_or(0);

    match d.category {
        DiagnosticCategory::TraitBound | DiagnosticCategory::AsyncSend => {
            if let Some(tree) = &d.obligation_tree
                && let Some(ty) = &tree.leaf_type
            {
                let enc = tree.enclosing_type.as_deref().unwrap_or("");
                let tr_family = match tree.leaf_trait.as_deref() {
                    Some("Send" | "Sync") => "thread_safety",
                    Some(other) => other,
                    None => "trait",
                };
                return format!(
                    "{}:{}:{}:{}:{}",
                    d.category.as_str(),
                    file,
                    ty,
                    enc,
                    tr_family
                );
            }
            format!("{}:{}:{}", d.category.as_str(), file, line)
        }
        _ => format!(
            "{}:{}:{}:{}",
            d.category.as_str(),
            d.code.as_deref().unwrap_or("none"),
            file,
            line
        ),
    }
}

fn build_leaf_reason(
    category: DiagnosticCategory,
    leaf_type: Option<&str>,
    leaf_trait: Option<&str>,
    enclosing_type: Option<&str>,
    await_binding: Option<&str>,
    await_location: Option<&SourceLocation>,
    fallback_msg: &str,
) -> String {
    if category == DiagnosticCategory::AsyncSend {
        let where_str = await_location
            .map(|l| format!(" at `{}:{}`", l.normalized_file(), l.line_start))
            .unwrap_or_default();
        return match (await_binding, leaf_type) {
            (Some(b), Some(t)) => {
                format!("`{b}` (`{t}`) is `!Send` and held across `.await`{where_str}")
            }
            (None, Some(t)) => format!("`{t}` is `!Send` and held across `.await`{where_str}"),
            (Some(b), None) => format!("`{b}` is `!Send` and held across `.await`{where_str}"),
            (None, None) => format!("{fallback_msg}{where_str}"),
        };
    }

    match (leaf_type, leaf_trait, enclosing_type) {
        (Some(ty), Some(tr), Some(enc)) => {
            format!("`{ty}` inside `{enc}` does not implement `{tr}`")
        }
        (Some(ty), Some(tr), None) => format!("`{ty}` does not implement `{tr}`"),
        _ => fallback_msg.to_owned(),
    }
}

fn extract_leaf_type_and_trait(raw: &RawDiagnostic) -> (Option<String>, Option<String>) {
    let msg = raw.message.as_str();

    // `the trait bound `NoClone: Clone` is not satisfied`
    if let Some(bound) = extract_first_backticked_after(msg, "the trait bound ")
        && let Some((ty, tr)) = split_trait_bound(&bound)
    {
        return (Some(ty), Some(tr));
    }

    // ``Rc<i32>` cannot be sent between threads safely`
    if msg.contains("cannot be sent between threads safely")
        && let Some(ty) = extract_leading_backticked(msg)
    {
        return (Some(ty), Some("Send".to_owned()));
    }

    // ``Rc<i32>` cannot be shared between threads safely`
    if msg.contains("cannot be shared between threads safely")
        && let Some(ty) = extract_leading_backticked(msg)
    {
        return (Some(ty), Some("Sync".to_owned()));
    }

    // E0599: `no method named `clone` found for type parameter `T` in the current scope`
    if msg.contains("found for type parameter")
        && let Some(ty) = extract_first_backticked_after(msg, "found for type parameter ")
    {
        let tr = raw.children.iter().find_map(|c| {
            let m = c.message.to_ascii_lowercase();
            if m.contains("restrict type parameter") {
                c.primary_span()
                    .and_then(|s| s.suggested_replacement.as_deref())
                    .map(|r| {
                        r.trim()
                            .trim_start_matches(':')
                            .trim_start_matches('+')
                            .trim()
                            .to_owned()
                    })
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        });
        return (Some(ty), tr);
    }

    // Fallback: inspect children for `the trait `X` is not implemented for `Y``
    for child in &raw.children {
        if let Some((_, tr, ty)) = parse_within_missing_trait(&child.message) {
            return (Some(ty), Some(tr));
        }
        if let Some(tr) = extract_first_backticked_after(&child.message, "the trait ")
            && let Some(ty) =
                extract_first_backticked_after(&child.message, "is not implemented for ")
        {
            return (Some(ty), Some(tr));
        }
    }

    (None, None)
}

fn split_trait_bound(bound: &str) -> Option<(String, String)> {
    // Find the first `:` that is NOT part of `::`
    let bytes = bound.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b':' {
            let prev_colon = i > 0 && bytes[i - 1] == b':';
            let next_colon = i + 1 < bytes.len() && bytes[i + 1] == b':';
            if !prev_colon && !next_colon {
                let ty = bound[..i].trim();
                let tr = bound[i + 1..].trim();
                if !ty.is_empty() && !tr.is_empty() {
                    return Some((ty.to_owned(), tr.to_owned()));
                }
            }
        }
    }
    None
}

fn parse_within_missing_trait(msg: &str) -> Option<(String, String, String)> {
    let within = extract_first_backticked_after(msg, "within ")?;
    let tr = extract_first_backticked_after(msg, "the trait ")?;
    let ty = extract_first_backticked_after(msg, "is not implemented for ")?;
    Some((within, tr, ty))
}

fn parse_hidden_redundant_count(msg_lower: &str) -> Option<usize> {
    if !msg_lower.contains("redundant requirement") || !msg_lower.contains("hidden") {
        return None;
    }
    msg_lower.split_whitespace().next()?.parse::<usize>().ok()
}

fn extract_leading_backticked(s: &str) -> Option<String> {
    let rest = s.trim_start().strip_prefix('`')?;
    let (inner, _) = rest.split_once('`')?;
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_owned())
    }
}

fn extract_first_backticked_after(s: &str, marker: &str) -> Option<String> {
    let (_, after) = s.split_once(marker)?;
    let (_, after_tick) = after.split_once('`')?;
    let (inner, _) = after_tick.split_once('`')?;
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_owned())
    }
}

fn first_snippet(diag: &RawDiagnostic) -> Option<String> {
    diag.primary_span()
        .and_then(|s| s.text.first())
        .map(|t| t.text.trim().to_owned())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Confidence, RawDiagnosticCode, RawSpan};

    #[test]
    fn extracts_nested_send_sync_and_groups_them() {
        let send_raw = RawDiagnostic {
            message: "`Rc<i32>` cannot be sent between threads safely".to_owned(),
            code: Some(RawDiagnosticCode {
                code: "E0277".to_owned(),
                explanation: None,
            }),
            level: "error".to_owned(),
            spans: vec![RawSpan {
                file_name: "src/main.rs".to_owned(),
                line_start: 10,
                column_start: 22,
                is_primary: true,
                ..Default::default()
            }],
            children: vec![
                RawDiagnostic {
                    message: "within `BadState`, the trait `Send` is not implemented for `Rc<i32>`"
                        .to_owned(),
                    level: "help".to_owned(),
                    ..Default::default()
                },
                RawDiagnostic {
                    message: "required because it appears within the type `BadState`".to_owned(),
                    level: "note".to_owned(),
                    spans: vec![RawSpan {
                        file_name: "src/main.rs".to_owned(),
                        line_start: 9,
                        column_start: 17,
                        is_primary: true,
                        label: Some("required by this field".to_owned()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                RawDiagnostic {
                    message: "1 redundant requirement hidden".to_owned(),
                    level: "note".to_owned(),
                    ..Default::default()
                },
            ],
            rendered: None,
        };

        let tree_send = build_obligation_tree(&send_raw, DiagnosticCategory::TraitBound).unwrap();
        assert_eq!(tree_send.leaf_type.as_deref(), Some("Rc<i32>"));
        assert_eq!(tree_send.leaf_trait.as_deref(), Some("Send"));
        assert_eq!(tree_send.enclosing_type.as_deref(), Some("BadState"));
        assert_eq!(tree_send.hidden_redundant_count, 1);

        let mut sync_raw = send_raw.clone();
        sync_raw.message = "`Rc<i32>` cannot be shared between threads safely".to_owned();
        sync_raw.children[0].message =
            "within `BadState`, the trait `Sync` is not implemented for `Rc<i32>`".to_owned();
        let tree_sync = build_obligation_tree(&sync_raw, DiagnosticCategory::TraitBound).unwrap();

        let analyzed = vec![
            AnalyzedDiagnostic {
                id: "D001".to_owned(),
                code: Some("E0277".to_owned()),
                level: "error".to_owned(),
                category: DiagnosticCategory::TraitBound,
                title: send_raw.message.clone(),
                root_cause: tree_send.leaf_reason.clone(),
                confidence: Confidence::Exact,
                primary_location: Some(SourceLocation {
                    file: "src/main.rs".to_owned(),
                    line_start: 10,
                    line_end: 10,
                    column_start: 22,
                    column_end: 30,
                }),
                package: None,
                target: None,
                obligation_tree: Some(tree_send),
                borrow_timeline: None,
                ast_context: None,
                framework_insight: None,
                compiler_suggestions: vec![],
                fixes: vec![],
                raw_rendered: String::new(),
                raw_line_count: 10,
                xray_line_count: 3,
            },
            AnalyzedDiagnostic {
                id: "D002".to_owned(),
                code: Some("E0277".to_owned()),
                level: "error".to_owned(),
                category: DiagnosticCategory::TraitBound,
                title: sync_raw.message.clone(),
                root_cause: tree_sync.leaf_reason.clone(),
                confidence: Confidence::Exact,
                primary_location: Some(SourceLocation {
                    file: "src/main.rs".to_owned(),
                    line_start: 10,
                    line_end: 10,
                    column_start: 22,
                    column_end: 30,
                }),
                package: None,
                target: None,
                obligation_tree: Some(tree_sync),
                borrow_timeline: None,
                ast_context: None,
                framework_insight: None,
                compiler_suggestions: vec![],
                fixes: vec![],
                raw_rendered: String::new(),
                raw_line_count: 10,
                xray_line_count: 3,
            },
        ];

        let groups = group_diagnostics(&analyzed, true);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].count, 2);
        assert_eq!(groups[0].leaf_trait.as_deref(), Some("Send + Sync"));
    }

    #[test]
    fn splits_module_qualified_trait_bounds() {
        assert_eq!(
            split_trait_bound("my_mod::Foo: std::fmt::Debug"),
            Some(("my_mod::Foo".to_owned(), "std::fmt::Debug".to_owned()))
        );
    }
}
