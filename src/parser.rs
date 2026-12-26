use std::collections::HashSet;

use serde_json::Value;

use crate::model::{ParsedDiagnostic, RawDiagnostic};

pub fn parse_diagnostic_stream(input: &str, include_warnings: bool) -> Vec<ParsedDiagnostic> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let Some(parsed) = extract_diagnostic(value) else {
            continue;
        };

        if !should_keep(&parsed.raw, include_warnings) {
            continue;
        }

        let key = dedup_key(&parsed.raw);
        if seen.insert(key) {
            results.push(parsed);
        }
    }

    results
}

fn extract_diagnostic(value: Value) -> Option<ParsedDiagnostic> {
    if value.get("reason").and_then(Value::as_str) == Some("compiler-message") {
        let message_val = value.get("message")?.clone();
        let raw: RawDiagnostic = serde_json::from_value(message_val).ok()?;
        let package = value
            .get("package_id")
            .and_then(Value::as_str)
            .map(simplify_package_id);
        let target = value
            .get("target")
            .and_then(|t| t.get("name"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        return Some(ParsedDiagnostic {
            raw,
            package,
            target,
        });
    }

    let is_raw_rustc = value.get("$message_type").and_then(Value::as_str) == Some("diagnostic")
        || (value.get("level").is_some()
            && value.get("message").is_some()
            && value.get("spans").is_some());

    if is_raw_rustc {
        let raw: RawDiagnostic = serde_json::from_value(value).ok()?;
        return Some(ParsedDiagnostic {
            raw,
            package: None,
            target: None,
        });
    }

    None
}

fn should_keep(raw: &RawDiagnostic, include_warnings: bool) -> bool {
    let level_ok = match raw.level.as_str() {
        "error" => true,
        "warning" => include_warnings,
        _ => false,
    };
    if !level_ok {
        return false;
    }

    // Filter out non-actionable compiler summary lines, while strictly preserving
    // code-less diagnostics (e.g. `future cannot be sent between threads safely`).
    if raw.spans.is_empty()
        && (raw.message.starts_with("aborting due to")
            || raw.message.starts_with("could not compile")
            || raw.message.starts_with("for more information about"))
    {
        return false;
    }

    true
}

fn dedup_key(raw: &RawDiagnostic) -> (String, String, String, usize, usize) {
    let code = raw.code_str().unwrap_or("").to_owned();
    let (file, line, col) = raw
        .primary_span()
        .map(|s| (s.file_name.replace('\\', "/"), s.line_start, s.column_start))
        .unwrap_or_default();
    (code, raw.message.clone(), file, line, col)
}

fn simplify_package_id(pkg_id: &str) -> String {
    // Cargo 1.77+ format: path+file:///.../foo#0.1.0 or registry+...#foo@0.1.0
    if let Some((_, frag)) = pkg_id.rsplit_once('#') {
        if let Some((name, _)) = frag.split_once('@') {
            return name.to_owned();
        }
        if let Some(dir) = pkg_id
            .split('#')
            .next()
            .and_then(|base| base.rsplit('/').next())
        {
            return format!("{dir} {frag}");
        }
        return frag.to_owned();
    }
    pkg_id
        .split_whitespace()
        .next()
        .unwrap_or(pkg_id)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cargo_envelope_and_raw_rustc_json() {
        let input = r#"
Compiling demo v0.1.0
{"reason":"compiler-artifact","package_id":"path+file:///demo#0.1.0"}
{"reason":"compiler-message","package_id":"path+file:///demo#0.1.0","target":{"name":"demo"},"message":{"$message_type":"diagnostic","message":"the trait bound `A: Clone` is not satisfied","code":{"code":"E0277"},"level":"error","spans":[{"file_name":"src/lib.rs","line_start":10,"line_end":10,"column_start":5,"column_end":6,"is_primary":true,"text":[],"label":"missing Clone"}],"children":[]}}
{"$message_type":"diagnostic","message":"future cannot be sent between threads safely","code":null,"level":"error","spans":[{"file_name":"src/lib.rs","line_start":20,"line_end":25,"column_start":5,"column_end":6,"is_primary":true,"text":[],"label":"future created by async block is not `Send`"}],"children":[]}
{"$message_type":"diagnostic","message":"aborting due to 2 previous errors","code":null,"level":"error","spans":[],"children":[]}
{"$message_type":"diagnostic","message":"For more information about this error, try `rustc --explain E0277`.","code":null,"level":"failure-note","spans":[],"children":[]}
"#;
        let diags = parse_diagnostic_stream(input, false);
        assert_eq!(diags.len(), 2);
        assert_eq!(diags[0].raw.code_str(), Some("E0277"));
        assert_eq!(diags[0].target.as_deref(), Some("demo"));
        assert_eq!(diags[1].raw.code_str(), None);
        assert!(diags[1].raw.message.contains("future cannot be sent"));
    }

    #[test]
    fn deduplicates_overlapping_target_diagnostics() {
        let line = r#"{"reason":"compiler-message","package_id":"p#0.1.0","target":{"name":"lib"},"message":{"message":"cannot borrow `*v` as mutable","code":{"code":"E0502"},"level":"error","spans":[{"file_name":"src/lib.rs","line_start":4,"line_end":4,"column_start":5,"column_end":10,"is_primary":true}],"children":[]}}"#;
        let input = format!("{line}\n{line}\n");
        let diags = parse_diagnostic_stream(&input, false);
        assert_eq!(diags.len(), 1);
    }

    #[test]
    fn respects_include_warnings_flag() {
        let input = r#"{"message":"unused variable","code":{"code":"unused_variables"},"level":"warning","spans":[{"file_name":"src/lib.rs","line_start":2,"line_end":2,"column_start":9,"column_end":10,"is_primary":true}],"children":[]}"#;
        assert!(parse_diagnostic_stream(input, false).is_empty());
        assert_eq!(parse_diagnostic_stream(input, true).len(), 1);
    }
}
