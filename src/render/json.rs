use crate::model::XrayReport;

pub fn render_json_pretty(report: &XrayReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_owned())
}

pub fn render_json_compact(report: &XrayReport) -> String {
    serde_json::to_string(report).unwrap_or_else(|_| "{}".to_owned())
}
