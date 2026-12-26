pub mod cli;
pub mod json;

use crate::cli::OutputFormat;
use crate::model::XrayReport;

pub fn render_report(report: &XrayReport, format: OutputFormat, use_color: bool) -> String {
    match format {
        OutputFormat::Pretty => cli::render_pretty(report, use_color),
        OutputFormat::Compact => cli::render_compact(report),
        OutputFormat::Markdown => cli::render_markdown(report),
        OutputFormat::Json => json::render_json_pretty(report),
    }
}
