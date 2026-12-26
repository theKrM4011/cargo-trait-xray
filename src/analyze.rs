use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::ast::extract_ast_context_with_binding;
use crate::classifier::classify_diagnostic;
use crate::fixes::{extract_compiler_suggestions, generate_fix_strategies};
use crate::frameworks::detect_framework_insight;
use crate::model::{
    AnalyzedDiagnostic, Confidence, DiagnosticCategory, SCHEMA_VERSION, TokenStats, XrayReport,
};
use crate::obligation::{build_obligation_tree, group_diagnostics};
use crate::parser::parse_diagnostic_stream;
use crate::timeline::build_borrow_timeline;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryFilter {
    All,
    Trait,
    Send,
    Borrow,
    Move,
    Lifetime,
    Other,
}

impl CategoryFilter {
    pub fn matches(self, cat: DiagnosticCategory) -> bool {
        match self {
            Self::All => true,
            Self::Trait => cat == DiagnosticCategory::TraitBound,
            Self::Send => cat == DiagnosticCategory::AsyncSend,
            Self::Borrow => cat == DiagnosticCategory::BorrowConflict,
            Self::Move => cat == DiagnosticCategory::OwnershipMove,
            Self::Lifetime => cat == DiagnosticCategory::Lifetime,
            Self::Other => cat == DiagnosticCategory::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Trait => "Trait",
            Self::Send => "Send",
            Self::Borrow => "Borrow",
            Self::Move => "Move",
            Self::Lifetime => "Lifetime",
            Self::Other => "Other",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Trait,
            Self::Trait => Self::Send,
            Self::Send => Self::Borrow,
            Self::Borrow => Self::Move,
            Self::Move => Self::Lifetime,
            Self::Lifetime => Self::Other,
            Self::Other => Self::All,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AnalyzeOptions {
    pub workspace_root: Option<PathBuf>,
    pub include_warnings: bool,
    pub filter: CategoryFilter,
    pub group_by_root_cause: bool,
}

impl Default for AnalyzeOptions {
    fn default() -> Self {
        Self {
            workspace_root: None,
            include_warnings: false,
            filter: CategoryFilter::All,
            group_by_root_cause: true,
        }
    }
}

pub fn analyze_json_str(input: &str, opts: &AnalyzeOptions) -> XrayReport {
    let parsed = parse_diagnostic_stream(input, opts.include_warnings);
    let mut diagnostics = Vec::new();
    let mut category_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut total_errors = 0usize;
    let mut total_warnings = 0usize;
    let mut raw_lines = 0usize;
    let mut raw_chars = 0usize;
    let mut xray_lines = 0usize;
    let mut xray_chars = 0usize;

    for item in parsed {
        let raw = &item.raw;
        let category = classify_diagnostic(raw);
        if !opts.filter.matches(category) {
            continue;
        }

        if raw.level == "warning" {
            total_warnings += 1;
        } else {
            total_errors += 1;
        }
        *category_counts
            .entry(category.as_str().to_owned())
            .or_insert(0) += 1;

        let primary_location = raw.primary_span().map(|s| s.to_location());
        let obligation_tree = build_obligation_tree(raw, category);
        let borrow_timeline = build_borrow_timeline(raw, category, opts.workspace_root.as_deref());
        let target_ty = obligation_tree
            .as_ref()
            .and_then(|t| t.enclosing_type.as_deref().or(t.leaf_type.as_deref()));
        let binding_name = obligation_tree
            .as_ref()
            .and_then(|t| t.await_binding.as_deref())
            .or_else(|| {
                borrow_timeline
                    .as_ref()
                    .and_then(|tl| tl.binding.as_deref())
            });
        let ast_context = primary_location.as_ref().and_then(|loc| {
            extract_ast_context_with_binding(
                loc,
                target_ty,
                binding_name,
                opts.workspace_root.as_deref(),
            )
        });
        let framework_insight = detect_framework_insight(
            raw,
            category,
            obligation_tree.as_ref(),
            ast_context.as_ref(),
        );
        let compiler_suggestions = extract_compiler_suggestions(raw);
        let fixes = generate_fix_strategies(
            raw,
            category,
            obligation_tree.as_ref(),
            ast_context.as_ref(),
            framework_insight.as_ref(),
            &compiler_suggestions,
        );

        let root_cause = if let Some(tree) = &obligation_tree {
            tree.leaf_reason.clone()
        } else if let Some(tl) = &borrow_timeline {
            format!("{} — {}", raw.message, tl.window_summary)
        } else {
            raw.message.clone()
        };

        let confidence = if obligation_tree.is_some()
            || borrow_timeline.is_some()
            || !compiler_suggestions.is_empty()
        {
            Confidence::Exact
        } else {
            Confidence::Heuristic
        };

        let raw_rendered = raw
            .rendered
            .clone()
            .unwrap_or_else(|| reconstruct_raw_fallback(raw));
        let d_raw_lines = raw_rendered.lines().count().max(1);
        let d_raw_chars = raw_rendered.len();

        // Compact X-ray summary lines for honest compression measurement
        let top_fix = fixes.first().map(|f| f.title.as_str()).unwrap_or("");
        let loc_str = primary_location
            .as_ref()
            .map(|l| l.display_short())
            .unwrap_or_default();
        let xray_summary = format!(
            "[{}] {} ({})\n  root: {}\n  fix: {}",
            category.short_badge(),
            raw.code_str().unwrap_or("ERR"),
            loc_str,
            root_cause,
            top_fix
        );
        let d_xray_lines = xray_summary.lines().count();
        let d_xray_chars = xray_summary.len();

        raw_lines += d_raw_lines;
        raw_chars += d_raw_chars;
        xray_lines += d_xray_lines;
        xray_chars += d_xray_chars;

        let id = format!("D{:03}", diagnostics.len() + 1);
        diagnostics.push(AnalyzedDiagnostic {
            id,
            code: raw.code_str().map(ToOwned::to_owned),
            level: raw.level.clone(),
            category,
            title: raw.message.clone(),
            root_cause,
            confidence,
            primary_location,
            package: item.package,
            target: item.target,
            obligation_tree,
            borrow_timeline,
            ast_context,
            framework_insight,
            compiler_suggestions,
            fixes,
            raw_rendered,
            raw_line_count: d_raw_lines,
            xray_line_count: d_xray_lines,
        });
    }

    let groups = group_diagnostics(&diagnostics, opts.group_by_root_cause);
    let group_count = groups.len();
    let reduction_percent = if raw_chars == 0 {
        0.0
    } else {
        ((raw_chars.saturating_sub(xray_chars)) as f64 / raw_chars as f64 * 100.0).clamp(0.0, 100.0)
    };

    XrayReport {
        schema_version: SCHEMA_VERSION.to_owned(),
        workspace_root: opts
            .workspace_root
            .as_ref()
            .map(|p| p.to_string_lossy().replace('\\', "/")),
        total_errors,
        total_warnings,
        group_count,
        token_stats: TokenStats {
            raw_lines,
            xray_lines,
            raw_chars,
            xray_chars,
            raw_est_tokens: raw_chars.div_ceil(4),
            xray_est_tokens: xray_chars.div_ceil(4),
            reduction_percent: (reduction_percent * 10.0).round() / 10.0,
        },
        category_counts,
        groups,
        diagnostics,
    }
}

fn reconstruct_raw_fallback(raw: &crate::model::RawDiagnostic) -> String {
    let mut out = String::new();
    let code = raw.code_str().map(|c| format!("[{c}]")).unwrap_or_default();
    out.push_str(&format!("{}{code}: {}\n", raw.level, raw.message));
    for sp in &raw.spans {
        out.push_str(&format!(
            "  --> {}:{}:{}\n",
            sp.file_name, sp.line_start, sp.column_start
        ));
    }
    for ch in &raw.children {
        out.push_str(&format!("  = {}: {}\n", ch.level, ch.message));
    }
    out
}
