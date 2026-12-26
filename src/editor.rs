use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorCommand {
    pub program: String,
    pub args: Vec<String>,
}

pub fn build_editor_command(
    editor_env: &str,
    file: &Path,
    line: usize,
    col: usize,
) -> Option<EditorCommand> {
    let mut parts = editor_env.split_whitespace();
    let program = parts.next()?.to_owned();
    let mut args: Vec<String> = parts.map(ToOwned::to_owned).collect();

    let bin_name = Path::new(&program)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&program)
        .to_ascii_lowercase();
    let file_str = file.to_string_lossy().into_owned();
    let line = line.max(1);
    let col = col.max(1);

    match bin_name.as_str() {
        "code" | "code.cmd" | "code-insiders" | "cursor" => {
            args.push("--goto".to_owned());
            args.push(format!("{file_str}:{line}:{col}"));
        }
        "nvim" | "vim" | "vi" => {
            args.push(format!("+call cursor({line},{col})"));
            args.push(file_str);
        }
        "hx" | "helix" | "zed" => {
            args.push(format!("{file_str}:{line}:{col}"));
        }
        "nano" => {
            args.push(format!("+{line},{col}"));
            args.push(file_str);
        }
        "emacs" | "emacsclient" => {
            args.push(format!("+{line}:{col}"));
            args.push(file_str);
        }
        _ => {
            args.push(file_str);
        }
    }

    Some(EditorCommand { program, args })
}

pub fn open_in_editor(file: &Path, line: usize, col: usize) -> Result<String, String> {
    let editor_env = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .map_err(|_| "Neither $VISUAL nor $EDITOR is set".to_owned())?;

    let cmd = build_editor_command(&editor_env, file, line, col)
        .ok_or_else(|| "Editor environment variable is empty".to_owned())?;

    let status = Command::new(&cmd.program)
        .args(&cmd.args)
        .status()
        .map_err(|e| format!("Failed to launch `{}`: {e}", cmd.program))?;

    if status.success() {
        Ok(format!(
            "Opened {}:{line}:{col} in {}",
            file.display(),
            cmd.program
        ))
    } else {
        Err(format!("Editor `{}` exited with {status}", cmd.program))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_commands_for_popular_editors() {
        let path = Path::new("src/main.rs");

        let code = build_editor_command("code --wait", path, 12, 5).unwrap();
        assert_eq!(code.program, "code");
        assert_eq!(code.args, vec!["--wait", "--goto", "src/main.rs:12:5"]);

        let nvim = build_editor_command("nvim", path, 4, 9).unwrap();
        assert_eq!(nvim.program, "nvim");
        assert_eq!(nvim.args, vec!["+call cursor(4,9)", "src/main.rs"]);

        let hx = build_editor_command("hx", path, 7, 2).unwrap();
        assert_eq!(hx.args, vec!["src/main.rs:7:2"]);

        let nano = build_editor_command("nano", path, 3, 1).unwrap();
        assert_eq!(nano.args, vec!["+3,1", "src/main.rs"]);

        let fallback = build_editor_command("myedit", path, 8, 4).unwrap();
        assert_eq!(fallback.args, vec!["src/main.rs"]);

        assert!(build_editor_command("   ", path, 1, 1).is_none());
    }
}
