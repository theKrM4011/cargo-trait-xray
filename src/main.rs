#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser};

use cargo_trait_xray::analyze::{AnalyzeOptions, CategoryFilter, analyze_json_str};
use cargo_trait_xray::cli::{Cli, Commands, OutputFormat, RunArgs, normalize_argv};
use cargo_trait_xray::mcp::run_mcp_stdio;
use cargo_trait_xray::model::XrayReport;
use cargo_trait_xray::render::render_report;
use cargo_trait_xray::runner::{
    CargoCheckOptions, resolve_workspace_root, run_cargo_check, snapshot_watch_mtimes,
    wait_for_change,
};
use cargo_trait_xray::tui::run_tui;

fn main() -> ExitCode {
    let args = normalize_argv(std::env::args().collect());
    let cli = Cli::parse_from(args);

    if let Some(cmd) = cli.command {
        match cmd {
            Commands::Mcp { manifest_path } => {
                if let Err(err) = run_mcp_stdio(manifest_path) {
                    eprintln!("cargo-trait-xray mcp error: {err}");
                    return ExitCode::FAILURE;
                }
                return ExitCode::SUCCESS;
            }
            Commands::Completions { shell } => {
                let mut command = Cli::command();
                clap_complete::generate(shell, &mut command, "cargo-trait-xray", &mut io::stdout());
                return ExitCode::SUCCESS;
            }
        }
    }

    match run_main(cli.run) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("cargo-trait-xray error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_main(args: RunArgs) -> Result<ExitCode, String> {
    let filter: CategoryFilter = args.filter.into();
    let grouped = !args.no_group;
    let use_color =
        !args.no_color && std::env::var_os("NO_COLOR").is_none() && io::stdout().is_terminal();

    let is_offline_input = args.stdin || args.from_json.is_some();
    let use_cli = args.cli
        || args.format.is_some()
        || (is_offline_input && !args.tui)
        || (!args.tui && !io::stdout().is_terminal());

    if args.watch && use_cli {
        return run_watch(&args, filter, grouped, use_color);
    }

    let report = collect_report(&args, filter, grouped)?;
    let has_errors = report.total_errors > 0;

    if !use_cli {
        if report.diagnostics.is_empty() && !args.tui && !args.watch {
            let rendered = render_report(&report, OutputFormat::Pretty, use_color);
            print!("{rendered}");
            return Ok(ExitCode::SUCCESS);
        }

        let check_opts = build_cargo_opts(&args);
        let include_warnings = args.warnings;
        let workspace_root = report.workspace_root.as_ref().map(PathBuf::from);
        let watch_root = if args.watch {
            workspace_root
                .clone()
                .or_else(|| resolve_workspace_root(args.manifest_path.as_deref()).ok())
        } else {
            None
        };
        run_tui(
            report,
            filter,
            grouped,
            workspace_root,
            watch_root,
            move || {
                let out = run_cargo_check(&check_opts).map_err(|e| e.to_string())?;
                Ok(analyze_json_str(
                    &out.stdout_json,
                    &AnalyzeOptions {
                        workspace_root: Some(out.workspace_root),
                        include_warnings,
                        filter: CategoryFilter::All,
                        group_by_root_cause: true,
                    },
                ))
            },
        )
        .map_err(|e| e.to_string())?;
        return Ok(if args.fail_on_error && has_errors {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }

    let format = args.format.unwrap_or(OutputFormat::Pretty);
    let rendered = render_report(&report, format, use_color);
    print!("{rendered}");
    if !rendered.ends_with('\n') {
        println!();
    }

    if args.fail_on_error && has_errors {
        Ok(ExitCode::FAILURE)
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn run_watch(
    args: &RunArgs,
    filter: CategoryFilter,
    grouped: bool,
    use_color: bool,
) -> Result<ExitCode, String> {
    let root = resolve_workspace_root(args.manifest_path.as_deref())
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let format = args.format.unwrap_or(OutputFormat::Pretty);
    let mut snapshot = snapshot_watch_mtimes(&root);

    loop {
        if use_color {
            print!("\x1b[2J\x1b[H");
        }
        match collect_report(args, filter, grouped) {
            Ok(report) => {
                let rendered = render_report(&report, format, use_color);
                print!("{rendered}");
                if !rendered.ends_with('\n') {
                    println!();
                }
            }
            Err(err) => {
                eprintln!("watch error: {err}");
            }
        }
        eprintln!(
            "Watching {} for .rs / Cargo.toml changes (Ctrl+C to stop)...",
            root.display()
        );
        snapshot = wait_for_change(&root, &snapshot);
    }
}

fn collect_report(
    args: &RunArgs,
    filter: CategoryFilter,
    grouped: bool,
) -> Result<XrayReport, String> {
    if args.stdin {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("failed to read stdin: {e}"))?;
        let opts = AnalyzeOptions {
            workspace_root: std::env::current_dir().ok(),
            include_warnings: args.warnings,
            filter,
            group_by_root_cause: grouped,
        };
        return Ok(analyze_json_str(&buf, &opts));
    }

    if let Some(path) = &args.from_json {
        let buf = fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let opts = AnalyzeOptions {
            workspace_root: path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from),
            include_warnings: args.warnings,
            filter,
            group_by_root_cause: grouped,
        };
        return Ok(analyze_json_str(&buf, &opts));
    }

    let check_opts = build_cargo_opts(args);
    let out = run_cargo_check(&check_opts).map_err(|e| e.to_string())?;
    let opts = AnalyzeOptions {
        workspace_root: Some(out.workspace_root),
        include_warnings: args.warnings,
        filter,
        group_by_root_cause: grouped,
    };
    Ok(analyze_json_str(&out.stdout_json, &opts))
}

fn build_cargo_opts(args: &RunArgs) -> CargoCheckOptions {
    CargoCheckOptions {
        check_cmd: args.check_cmd,
        manifest_path: args.manifest_path.clone(),
        packages: args.package.clone(),
        workspace: args.workspace,
        all_targets: args.all_targets,
        tests: args.tests,
        features: args.features.clone(),
        all_features: args.all_features,
        no_default_features: args.no_default_features,
        target: args.target.clone(),
        extra_args: args.cargo_args.clone(),
    }
}
