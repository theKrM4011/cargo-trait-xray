use std::collections::HashMap;
use std::fmt::Write;

use crate::model::{AnalyzedDiagnostic, DiagnosticCategory, XrayReport};

struct Palette {
    bold: &'static str,
    dim: &'static str,
    red: &'static str,
    yellow: &'static str,
    cyan: &'static str,
    green: &'static str,
    magenta: &'static str,
    reset: &'static str,
}

impl Palette {
    fn new(use_color: bool) -> Self {
        if use_color {
            Self {
                bold: "\x1b[1m",
                dim: "\x1b[2m",
                red: "\x1b[31m",
                yellow: "\x1b[33m",
                cyan: "\x1b[36m",
                green: "\x1b[32m",
                magenta: "\x1b[35m",
                reset: "\x1b[0m",
            }
        } else {
            Self {
                bold: "",
                dim: "",
                red: "",
                yellow: "",
                cyan: "",
                green: "",
                magenta: "",
                reset: "",
            }
        }
    }

    fn category_color(&self, cat: DiagnosticCategory) -> &'static str {
        match cat {
            DiagnosticCategory::AsyncSend => self.magenta,
            DiagnosticCategory::TraitBound => self.cyan,
            DiagnosticCategory::BorrowConflict => self.red,
            DiagnosticCategory::OwnershipMove => self.yellow,
            DiagnosticCategory::Lifetime => self.red,
            DiagnosticCategory::Other => self.dim,
        }
    }
}

pub fn render_pretty(report: &XrayReport, use_color: bool) -> String {
    let p = Palette::new(use_color);
    let mut out = String::new();

    if report.diagnostics.is_empty() {
        let _ = writeln!(
            out,
            "{}{}✓ cargo-trait-xray: 0 errors{}",
            p.bold, p.green, p.reset
        );
        return out;
    }

    let _ = writeln!(
        out,
        "{}cargo-trait-xray v{}{} — {}{} error(s){}, {} group(s) | {}→{} lines ({:.1}% smaller, ~{}→{} tokens)",
        p.bold,
        report.schema_version,
        p.reset,
        p.red,
        report.total_errors,
        p.reset,
        report.group_count,
        report.token_stats.raw_lines,
        report.token_stats.xray_lines,
        report.token_stats.reduction_percent,
        report.token_stats.raw_est_tokens,
        report.token_stats.xray_est_tokens,
    );
    let _ = writeln!(out);

    let diag_map: HashMap<&str, &AnalyzedDiagnostic> = report
        .diagnostics
        .iter()
        .map(|d| (d.id.as_str(), d))
        .collect();

    for group in &report.groups {
        let cc = p.category_color(group.category);
        let loc = group
            .primary_location
            .as_ref()
            .map(|l| l.display_short())
            .unwrap_or_else(|| "<unknown>".to_owned());

        let _ = writeln!(
            out,
            "{}{}[{}]{} {}{}{} {}({} · {} diag){}",
            p.bold,
            cc,
            group.category.short_badge(),
            p.reset,
            p.bold,
            group.headline,
            p.reset,
            p.dim,
            loc,
            group.count,
            p.reset,
        );

        if let Some(first_id) = group.diagnostic_ids.first()
            && let Some(diag) = diag_map.get(first_id.as_str())
        {
            if let Some(ins) = &diag.framework_insight {
                let _ = writeln!(
                    out,
                    "  {}Framework [{}/{}]:{} {}",
                    p.magenta, ins.framework, ins.pattern, p.reset, ins.diagnosis
                );
            }

            if let Some(tree) = &diag.obligation_tree {
                let _ = writeln!(out, "  {}Obligation chain:{}", p.dim, p.reset);
                for (idx, frame) in tree.frames.iter().enumerate() {
                    let branch = if idx + 1 == tree.frames.len() && tree.hidden_redundant_count == 0
                    {
                        "└─"
                    } else {
                        "├─"
                    };
                    let f_loc = frame
                        .location
                        .as_ref()
                        .map(|l| {
                            format!(
                                " {}({}:{}){}",
                                p.dim,
                                l.normalized_file(),
                                l.line_start,
                                p.reset
                            )
                        })
                        .unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "    {} [{}] {}{}",
                        branch,
                        frame.kind.label(),
                        frame.summary,
                        f_loc
                    );
                }
                if tree.hidden_redundant_count > 0 {
                    let _ = writeln!(
                        out,
                        "    └─ {}({} redundant rustc requirement(s) hidden){}",
                        p.dim, tree.hidden_redundant_count, p.reset
                    );
                }
            }

            if let Some(tl) = &diag.borrow_timeline {
                let _ = writeln!(out, "  {}Timeline: {}{}", p.dim, tl.window_summary, p.reset);
                for row in &tl.rows {
                    let line_color = if row.is_conflict {
                        p.red
                    } else if row.is_highlighted {
                        p.yellow
                    } else {
                        p.dim
                    };
                    let _ = writeln!(
                        out,
                        "    {}L{:>3}{} {}{}{}",
                        line_color, row.line, p.reset, line_color, row.gutter, p.reset,
                    );
                    if let Some(last_line) = out.pop() {
                        debug_assert_eq!(last_line, '\n');
                    }
                    let _ = writeln!(out, "{}", row.source);
                    if let Some(caret) = &row.caret_line {
                        let pad = 9 + row.gutter.chars().count();
                        let _ =
                            writeln!(out, "{}{}{}{}", " ".repeat(pad), line_color, caret, p.reset);
                    }
                    for ann in &row.annotations {
                        let _ = writeln!(out, "         {}↳ {}{}", line_color, ann, p.reset);
                    }
                }
            }
        }

        if group.affected_locations.len() > 1 {
            let locs: Vec<String> = group
                .affected_locations
                .iter()
                .map(|l| l.display_short())
                .collect();
            let _ = writeln!(
                out,
                "  {}Affected locations:{} {}",
                p.dim,
                p.reset,
                locs.join(", ")
            );
        }

        if !group.fixes.is_empty() {
            let _ = writeln!(out, "  {}Fixes:{}", p.dim, p.reset);
            for fix in &group.fixes {
                let tag_color = if fix.rank == 1 { p.green } else { p.dim };
                let _ = writeln!(
                    out,
                    "    {}[Rank {} · {}]{} {}",
                    tag_color, fix.rank, fix.idiomatic_level, p.reset, fix.title
                );
                let _ = writeln!(out, "      {}{}{}", p.dim, fix.summary, p.reset);
            }
        }

        let _ = writeln!(out);
    }

    out
}

pub fn render_compact(report: &XrayReport) -> String {
    let mut out = String::new();
    if report.diagnostics.is_empty() {
        let _ = writeln!(out, "cargo-trait-xray: 0 errors");
        return out;
    }

    let _ = writeln!(
        out,
        "xray: {} error(s), {} group(s) ({}->{} lines, {:.1}% smaller)",
        report.total_errors,
        report.group_count,
        report.token_stats.raw_lines,
        report.token_stats.xray_lines,
        report.token_stats.reduction_percent
    );

    for g in &report.groups {
        let loc = g
            .primary_location
            .as_ref()
            .map(|l| l.display_short())
            .unwrap_or_default();
        let top_fix = g.fixes.first().map(|f| f.title.as_str()).unwrap_or("-");
        let _ = writeln!(
            out,
            "[{}] {} ({}) x{}",
            g.category.short_badge(),
            g.headline,
            loc,
            g.count
        );
        let _ = writeln!(out, "  fix: {top_fix}");
    }
    out
}

pub fn render_markdown(report: &XrayReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "## cargo-trait-xray Report (v{})",
        report.schema_version
    );
    let _ = writeln!(out);

    if report.diagnostics.is_empty() {
        let _ = writeln!(out, "No errors found.");
        return out;
    }

    let _ = writeln!(
        out,
        "- **Errors:** {} ({} root-cause group(s))",
        report.total_errors, report.group_count
    );
    let _ = writeln!(
        out,
        "- **Compression:** {} → {} lines ({:.1}% smaller, ~{} → {} tokens)",
        report.token_stats.raw_lines,
        report.token_stats.xray_lines,
        report.token_stats.reduction_percent,
        report.token_stats.raw_est_tokens,
        report.token_stats.xray_est_tokens,
    );
    let _ = writeln!(out);

    let diag_map: HashMap<&str, &AnalyzedDiagnostic> = report
        .diagnostics
        .iter()
        .map(|d| (d.id.as_str(), d))
        .collect();

    for g in &report.groups {
        let loc = g
            .primary_location
            .as_ref()
            .map(|l| l.display_short())
            .unwrap_or_else(|| "<unknown>".to_owned());
        let _ = writeln!(
            out,
            "### `[{}]` {} (`{}`)",
            g.category.short_badge(),
            g.headline,
            loc
        );

        if let Some(first_id) = g.diagnostic_ids.first()
            && let Some(diag) = diag_map.get(first_id.as_str())
        {
            if let Some(ins) = &diag.framework_insight {
                let _ = writeln!(
                    out,
                    "\n**Framework insight (`{}` · `{}`):** {}",
                    ins.framework, ins.pattern, ins.diagnosis
                );
            }
            if let Some(tree) = &diag.obligation_tree {
                let _ = writeln!(out, "\n**Obligation chain:**");
                for frame in &tree.frames {
                    let _ = writeln!(out, "- `[{}]` {}", frame.kind.label(), frame.summary);
                }
            }
            if let Some(tl) = &diag.borrow_timeline {
                let _ = writeln!(out, "\n**Borrow/Lifetime timeline:** {}", tl.window_summary);
                let _ = writeln!(out, "```text");
                for row in &tl.rows {
                    let _ = writeln!(out, "L{:>3} {}{}", row.line, row.gutter, row.source);
                    if let Some(caret) = &row.caret_line {
                        let pad = 5 + row.gutter.chars().count();
                        let _ = writeln!(out, "{}{}", " ".repeat(pad), caret);
                    }
                    for ann in &row.annotations {
                        let _ = writeln!(out, "     ↳ {ann}");
                    }
                }
                let _ = writeln!(out, "```");
            }
        }

        if !g.fixes.is_empty() {
            let _ = writeln!(out, "\n**Ranked fixes:**");
            for fix in &g.fixes {
                let _ = writeln!(
                    out,
                    "{}. **{}** (`{}`) — {}",
                    fix.rank, fix.title, fix.idiomatic_level, fix.summary
                );
            }
        }
        let _ = writeln!(out);
    }

    out
}
