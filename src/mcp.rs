use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::analyze::{AnalyzeOptions, CategoryFilter, analyze_json_str};
use crate::model::XrayReport;
use crate::render::cli::render_compact;
use crate::runner::{CargoCheckOptions, run_cargo_check};

pub fn run_mcp_stdio(default_manifest_path: Option<PathBuf>) -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_request(&req, default_manifest_path.as_deref()),
            Err(err) => Some(json_rpc_error(
                Value::Null,
                -32700,
                &format!("Parse error: {err}"),
            )),
        };

        if let Some(resp) = response {
            let encoded = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_owned());
            writeln!(stdout, "{encoded}")?;
            stdout.flush()?;
        }
    }

    Ok(())
}

fn handle_request(req: &Value, default_manifest: Option<&std::path::Path>) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").unwrap_or(&Value::Null);

    // Notifications without an `id` never emit a JSON-RPC response.
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }

    let req_id = id?;

    let resp = match method {
        "initialize" => {
            let client_ver = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            let version = match client_ver {
                "2025-03-26" | "2024-11-05" => client_ver,
                _ => "2024-11-05",
            };
            json_rpc_ok(
                req_id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "cargo-trait-xray",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            )
        }
        "ping" => json_rpc_ok(req_id, json!({})),
        "tools/list" => json_rpc_ok(req_id, json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").unwrap_or(&Value::Null);
            let result = dispatch_tool(name, args, default_manifest);
            json_rpc_ok(req_id, result)
        }
        _ => json_rpc_error(req_id, -32601, &format!("Method not found: {method}")),
    };

    Some(resp)
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "analyze_workspace",
            "description": "Run `cargo check --message-format=json` on a Rust workspace and return compressed trait-bound root causes, borrow/lifetime timelines, and ranked idiomatic fix strategies.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Directory or Cargo.toml path (default: current directory)" },
                    "check_cmd": { "type": "string", "enum": ["check", "test", "clippy"], "description": "Cargo command to run (default: check)" },
                    "package": { "type": "string", "description": "Optional package name (-p)" },
                    "all_targets": { "type": "boolean", "description": "Check all targets" },
                    "tests": { "type": "boolean", "description": "Check tests" },
                    "features": { "type": "string", "description": "Comma/space separated features" },
                    "filter": { "type": "string", "enum": ["all", "trait", "send", "borrow", "move", "lifetime", "other"] },
                    "group": { "type": "boolean", "description": "Group related root causes (default: true)" },
                    "include_warnings": { "type": "boolean", "description": "Include compiler warnings (default: false)" }
                }
            }
        },
        {
            "name": "analyze_rustc_json",
            "description": "Analyze raw `cargo check --message-format=json` or `rustc --error-format=json` NDJSON lines offline without invoking Cargo.",
            "inputSchema": {
                "type": "object",
                "required": ["json_lines"],
                "properties": {
                    "json_lines": { "type": "string", "description": "NDJSON output from cargo check or rustc" },
                    "workspace_root": { "type": "string", "description": "Optional workspace root for AST/source lookup" },
                    "filter": { "type": "string", "enum": ["all", "trait", "send", "borrow", "move", "lifetime", "other"] },
                    "group": { "type": "boolean", "description": "Group related root causes (default: true)" },
                    "include_warnings": { "type": "boolean" }
                }
            }
        },
        {
            "name": "explain_diagnostic",
            "description": "Return the full obligation tree, borrow/lifetime visual timeline, AST context, fixes, and raw rustc evidence for a specific diagnostic_id (e.g. D001).",
            "inputSchema": {
                "type": "object",
                "required": ["diagnostic_id"],
                "properties": {
                    "diagnostic_id": { "type": "string", "description": "Diagnostic ID returned by analyze_workspace or analyze_rustc_json (e.g. D001)" },
                    "json_lines": { "type": "string", "description": "Optional raw NDJSON input" },
                    "path": { "type": "string", "description": "Optional Cargo.toml or workspace directory path" }
                }
            }
        },
        {
            "name": "get_fix_strategies",
            "description": "Return ranked idiomatic fix strategies (zero-cost/borrowing before .clone()) and compiler suggestions for a specific diagnostic_id.",
            "inputSchema": {
                "type": "object",
                "required": ["diagnostic_id"],
                "properties": {
                    "diagnostic_id": { "type": "string", "description": "Diagnostic ID (e.g. D001)" },
                    "json_lines": { "type": "string", "description": "Optional raw NDJSON input" },
                    "path": { "type": "string", "description": "Optional Cargo.toml or workspace directory path" }
                }
            }
        }
    ])
}

fn dispatch_tool(name: &str, args: &Value, default_manifest: Option<&std::path::Path>) -> Value {
    let outcome = match name {
        "analyze_workspace" => call_analyze_workspace(args, default_manifest),
        "analyze_rustc_json" => call_analyze_rustc_json(args),
        "explain_diagnostic" => call_explain_diagnostic(args, default_manifest),
        "get_fix_strategies" => call_get_fix_strategies(args, default_manifest),
        other => Err(format!("unknown tool: {other}")),
    };

    match outcome {
        Ok((text, structured)) => json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": structured,
            "isError": false
        }),
        Err(msg) => json!({
            "content": [{ "type": "text", "text": msg }],
            "isError": true
        }),
    }
}

fn call_analyze_workspace(
    args: &Value,
    default_manifest: Option<&std::path::Path>,
) -> Result<(String, Value), String> {
    let report = run_workspace_report(args, default_manifest)?;
    let summary = render_compact(&report);
    let structured = serde_json::to_value(&report).map_err(|e| e.to_string())?;
    Ok((summary, structured))
}

fn call_analyze_rustc_json(args: &Value) -> Result<(String, Value), String> {
    let json_lines = args
        .get("json_lines")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing required string argument `json_lines`".to_owned())?;
    let opts = parse_analyze_options(args, args.get("workspace_root").and_then(Value::as_str));
    let report = analyze_json_str(json_lines, &opts);
    let summary = render_compact(&report);
    let structured = serde_json::to_value(&report).map_err(|e| e.to_string())?;
    Ok((summary, structured))
}

fn call_explain_diagnostic(
    args: &Value,
    default_manifest: Option<&std::path::Path>,
) -> Result<(String, Value), String> {
    let diag_id = args
        .get("diagnostic_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing required string argument `diagnostic_id`".to_owned())?;

    let report = load_report_from_args(args, default_manifest)?;
    let diag = report
        .diagnostics
        .iter()
        .find(|d| d.id.eq_ignore_ascii_case(diag_id))
        .ok_or_else(|| format!("diagnostic `{diag_id}` not found"))?;

    let structured = serde_json::to_value(diag).map_err(|e| e.to_string())?;
    let text = format!(
        "{} [{}] {}\nRoot cause: {}",
        diag.id,
        diag.category.short_badge(),
        diag.code.as_deref().unwrap_or("ERR"),
        diag.root_cause
    );
    Ok((text, structured))
}

fn call_get_fix_strategies(
    args: &Value,
    default_manifest: Option<&std::path::Path>,
) -> Result<(String, Value), String> {
    let diag_id = args
        .get("diagnostic_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing required string argument `diagnostic_id`".to_owned())?;

    let report = load_report_from_args(args, default_manifest)?;
    let diag = report
        .diagnostics
        .iter()
        .find(|d| d.id.eq_ignore_ascii_case(diag_id))
        .ok_or_else(|| format!("diagnostic `{diag_id}` not found"))?;

    let structured = json!({
        "diagnostic_id": diag.id,
        "category": diag.category.as_str(),
        "root_cause": diag.root_cause,
        "fixes": diag.fixes,
        "compiler_suggestions": diag.compiler_suggestions
    });
    let lines: Vec<String> = diag
        .fixes
        .iter()
        .map(|f| {
            format!(
                "Rank {} ({}): {} — {}",
                f.rank, f.idiomatic_level, f.title, f.summary
            )
        })
        .collect();
    Ok((lines.join("\n"), structured))
}

fn load_report_from_args(
    args: &Value,
    default_manifest: Option<&std::path::Path>,
) -> Result<XrayReport, String> {
    if let Some(json_lines) = args.get("json_lines").and_then(Value::as_str) {
        let opts = parse_analyze_options(args, args.get("workspace_root").and_then(Value::as_str));
        return Ok(analyze_json_str(json_lines, &opts));
    }
    run_workspace_report(args, default_manifest)
}

fn run_workspace_report(
    args: &Value,
    default_manifest: Option<&std::path::Path>,
) -> Result<XrayReport, String> {
    let manifest_path = match args.get("path").and_then(Value::as_str) {
        Some(p) => {
            let pb = PathBuf::from(p);
            if pb.is_dir() {
                Some(pb.join("Cargo.toml"))
            } else {
                Some(pb)
            }
        }
        None => default_manifest.map(PathBuf::from),
    };

    let check_cmd = match args
        .get("check_cmd")
        .and_then(Value::as_str)
        .unwrap_or("check")
    {
        "test" => crate::cli::CheckCmd::Test,
        "clippy" => crate::cli::CheckCmd::Clippy,
        _ => crate::cli::CheckCmd::Check,
    };

    let mut check_opts = CargoCheckOptions {
        check_cmd,
        manifest_path,
        all_targets: args
            .get("all_targets")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        tests: args.get("tests").and_then(Value::as_bool).unwrap_or(false),
        features: args
            .get("features")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        ..Default::default()
    };
    if let Some(pkg) = args.get("package").and_then(Value::as_str) {
        check_opts.packages.push(pkg.to_owned());
    }

    let output = run_cargo_check(&check_opts).map_err(|e| e.to_string())?;
    let mut opts = parse_analyze_options(args, None);
    opts.workspace_root = Some(output.workspace_root);
    Ok(analyze_json_str(&output.stdout_json, &opts))
}

fn parse_analyze_options(args: &Value, workspace_root: Option<&str>) -> AnalyzeOptions {
    let filter = match args.get("filter").and_then(Value::as_str).unwrap_or("all") {
        "trait" => CategoryFilter::Trait,
        "send" => CategoryFilter::Send,
        "borrow" => CategoryFilter::Borrow,
        "move" => CategoryFilter::Move,
        "lifetime" => CategoryFilter::Lifetime,
        "other" => CategoryFilter::Other,
        _ => CategoryFilter::All,
    };
    let group_by_root_cause = args.get("group").and_then(Value::as_bool).unwrap_or(true);
    let include_warnings = args
        .get("include_warnings")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    AnalyzeOptions {
        workspace_root: workspace_root.map(PathBuf::from),
        include_warnings,
        filter,
        group_by_root_cause,
    }
}

fn json_rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn json_rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}
