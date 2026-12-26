use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::analyze::CategoryFilter;

#[derive(Debug, Parser)]
#[command(
    name = "cargo-trait-xray",
    bin_name = "cargo trait-xray",
    version,
    about = "Deterministic Rust trait-bound root-cause compressor, borrow/lifetime visual timeline analyzer, TUI, and MCP server"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    #[command(flatten)]
    pub run: RunArgs,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Run the stdio JSON-RPC 2.0 MCP server for AI coding agents
    Mcp {
        /// Optional default Cargo.toml path for workspace analysis calls
        #[arg(long)]
        manifest_path: Option<PathBuf>,
    },
    /// Generate shell completion scripts (bash, zsh, fish, powershell, elvish)
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum CheckCmd {
    #[default]
    Check,
    Test,
    Clippy,
}

#[derive(Debug, Clone, Args)]
pub struct RunArgs {
    /// Read cargo/rustc JSON diagnostic lines from stdin instead of invoking cargo check
    #[arg(long, conflicts_with = "from_json")]
    pub stdin: bool,

    /// Read cargo/rustc JSON diagnostic lines from a file instead of invoking cargo check
    #[arg(long)]
    pub from_json: Option<PathBuf>,

    /// Force interactive ratatui TUI mode
    #[arg(long, conflicts_with = "cli")]
    pub tui: bool,

    /// Force non-interactive CLI output mode
    #[arg(long)]
    pub cli: bool,

    /// Output format (setting this implies --cli unless --tui is passed)
    #[arg(long, value_enum)]
    pub format: Option<OutputFormat>,

    /// Disable ANSI colors (also respects NO_COLOR)
    #[arg(long)]
    pub no_color: bool,

    /// Filter diagnostics by category
    #[arg(long, value_enum, default_value = "all")]
    pub filter: FilterArg,

    /// Disable root-cause grouping of related trait/Send/Sync errors
    #[arg(long)]
    pub no_group: bool,

    /// Include compiler warnings in addition to errors
    #[arg(long)]
    pub warnings: bool,

    /// Exit with code 1 when one or more errors are found (useful for CI)
    #[arg(long)]
    pub fail_on_error: bool,

    /// Watch .rs and Cargo.toml files and re-run analysis automatically
    #[arg(long)]
    pub watch: bool,

    /// Cargo command to invoke when collecting JSON diagnostics
    #[arg(long, value_enum, default_value = "check")]
    pub check_cmd: CheckCmd,

    /// Path to Cargo.toml
    #[arg(long)]
    pub manifest_path: Option<PathBuf>,

    /// Package(s) to check
    #[arg(short = 'p', long = "package")]
    pub package: Vec<String>,

    /// Check all packages in the workspace
    #[arg(long)]
    pub workspace: bool,

    /// Check all targets (lib, bins, tests, benches, examples)
    #[arg(long)]
    pub all_targets: bool,

    /// Check all tests
    #[arg(long)]
    pub tests: bool,

    /// Space or comma separated list of features to activate
    #[arg(long)]
    pub features: Option<String>,

    /// Activate all available features
    #[arg(long)]
    pub all_features: bool,

    /// Do not activate the `default` feature
    #[arg(long)]
    pub no_default_features: bool,

    /// Check for the target triple
    #[arg(long)]
    pub target: Option<String>,

    /// Extra arguments passed directly to `cargo check`
    #[arg(last = true)]
    pub cargo_args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Pretty,
    Compact,
    Json,
    Markdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FilterArg {
    All,
    Trait,
    Send,
    Borrow,
    Move,
    Lifetime,
    Other,
}

impl From<FilterArg> for CategoryFilter {
    fn from(value: FilterArg) -> Self {
        match value {
            FilterArg::All => CategoryFilter::All,
            FilterArg::Trait => CategoryFilter::Trait,
            FilterArg::Send => CategoryFilter::Send,
            FilterArg::Borrow => CategoryFilter::Borrow,
            FilterArg::Move => CategoryFilter::Move,
            FilterArg::Lifetime => CategoryFilter::Lifetime,
            FilterArg::Other => CategoryFilter::Other,
        }
    }
}

pub fn normalize_argv(args: Vec<String>) -> Vec<String> {
    if args.get(1).is_some_and(|a| a == "trait-xray") {
        let mut out = Vec::with_capacity(args.len() - 1);
        out.push(args[0].clone());
        out.extend(args.into_iter().skip(2));
        out
    } else {
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_cargo_subcommand_name() {
        let norm = normalize_argv(vec![
            "cargo-trait-xray".to_owned(),
            "trait-xray".to_owned(),
            "--cli".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
        ]);
        assert_eq!(norm, vec!["cargo-trait-xray", "--cli", "--format", "json"]);
    }

    #[test]
    fn keeps_regular_invocation_intact() {
        let norm = normalize_argv(vec!["cargo-trait-xray".to_owned(), "mcp".to_owned()]);
        assert_eq!(norm, vec!["cargo-trait-xray", "mcp"]);
    }
}
