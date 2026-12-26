use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error("failed to execute cargo check: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("failed to resolve workspace metadata: {0}")]
    Metadata(#[from] cargo_metadata::Error),
    #[error("cargo check failed without JSON diagnostics: {0}")]
    CargoFailed(String),
}

use crate::cli::CheckCmd;

#[derive(Debug, Clone, Default)]
pub struct CargoCheckOptions {
    pub check_cmd: CheckCmd,
    pub manifest_path: Option<PathBuf>,
    pub packages: Vec<String>,
    pub workspace: bool,
    pub all_targets: bool,
    pub tests: bool,
    pub features: Option<String>,
    pub all_features: bool,
    pub no_default_features: bool,
    pub target: Option<String>,
    pub extra_args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CargoCheckOutput {
    pub workspace_root: PathBuf,
    pub stdout_json: String,
    pub stderr: String,
    pub success: bool,
}

pub fn resolve_workspace_root(manifest_path: Option<&Path>) -> Result<PathBuf, RunnerError> {
    let mut cmd = cargo_metadata::MetadataCommand::new();
    cmd.no_deps();
    if let Some(mp) = manifest_path {
        cmd.manifest_path(mp);
    }
    let metadata = cmd.exec()?;
    Ok(metadata.workspace_root.into_std_path_buf())
}

pub fn run_cargo_check(opts: &CargoCheckOptions) -> Result<CargoCheckOutput, RunnerError> {
    let workspace_root = match resolve_workspace_root(opts.manifest_path.as_deref()) {
        Ok(root) => root,
        Err(_) => opts
            .manifest_path
            .as_deref()
            .and_then(|p| p.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))),
    };

    let mut cmd = Command::new("cargo");
    match opts.check_cmd {
        CheckCmd::Check => {
            cmd.arg("check").arg("--message-format=json");
        }
        CheckCmd::Test => {
            cmd.arg("test").arg("--no-run").arg("--message-format=json");
        }
        CheckCmd::Clippy => {
            cmd.arg("clippy").arg("--message-format=json");
        }
    }

    if let Some(mp) = &opts.manifest_path {
        cmd.arg("--manifest-path").arg(mp);
    }
    for pkg in &opts.packages {
        cmd.arg("-p").arg(pkg);
    }
    if opts.workspace {
        cmd.arg("--workspace");
    }
    if opts.all_targets {
        cmd.arg("--all-targets");
    }
    if opts.tests {
        cmd.arg("--tests");
    }
    if let Some(features) = &opts.features {
        cmd.arg("--features").arg(features);
    }
    if opts.all_features {
        cmd.arg("--all-features");
    }
    if opts.no_default_features {
        cmd.arg("--no-default-features");
    }
    if let Some(target) = &opts.target {
        cmd.arg("--target").arg(target);
    }
    if !opts.extra_args.is_empty() {
        cmd.args(&opts.extra_args);
    }

    let output = cmd.output()?;
    let stdout_json = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    // If cargo failed before emitting any JSON compiler-messages (e.g. missing Cargo.toml),
    // surface the error directly instead of silently claiming "0 errors".
    if !output.status.success() && !stdout_json.contains("\"compiler-message\"") {
        return Err(RunnerError::CargoFailed(stderr.trim().to_owned()));
    }

    Ok(CargoCheckOutput {
        workspace_root,
        stdout_json,
        stderr,
        success: output.status.success(),
    })
}

pub fn snapshot_watch_mtimes(root: &Path) -> BTreeMap<PathBuf, SystemTime> {
    let mut map = BTreeMap::new();
    collect_mtimes(root, &mut map);
    map
}

fn collect_mtimes(dir: &Path, out: &mut BTreeMap<PathBuf, SystemTime>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if path.is_dir() {
            if matches!(name_str.as_ref(), "target" | ".git" | "node_modules") {
                continue;
            }
            collect_mtimes(&path, out);
        } else {
            let is_rs = path.extension().is_some_and(|e| e == "rs");
            let is_toml = name_str == "Cargo.toml" || name_str == "Cargo.lock";
            if (is_rs || is_toml)
                && let Ok(meta) = entry.metadata()
                && let Ok(modified) = meta.modified()
            {
                out.insert(path, modified);
            }
        }
    }
}

pub fn wait_for_change(
    root: &Path,
    prev: &BTreeMap<PathBuf, SystemTime>,
) -> BTreeMap<PathBuf, SystemTime> {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let current = snapshot_watch_mtimes(root);
        if current != *prev {
            return current;
        }
    }
}
