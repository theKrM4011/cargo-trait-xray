use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};

use crate::model::AnalyzedDiagnostic;

pub fn format_diagnostic_for_clipboard(diag: &AnalyzedDiagnostic) -> String {
    let mut out = String::new();
    let code = diag.code.as_deref().unwrap_or("ERR");
    let loc = diag
        .primary_location
        .as_ref()
        .map(|l| l.display_short())
        .unwrap_or_else(|| "<unknown>".to_owned());

    let _ = writeln!(
        out,
        "### [{}] {} (`{}`)",
        diag.category.short_badge(),
        code,
        loc
    );
    let _ = writeln!(out, "**Root cause:** {}", diag.root_cause);

    if let Some(ins) = &diag.framework_insight {
        let _ = writeln!(
            out,
            "**Framework insight ({} · {}):** {}",
            ins.framework, ins.pattern, ins.diagnosis
        );
    }

    if let Some(tree) = &diag.obligation_tree {
        let _ = writeln!(out, "\n**Obligation chain:**");
        for f in &tree.frames {
            let _ = writeln!(out, "- `[{}]` {}", f.kind.label(), f.summary);
        }
    }

    if let Some(tl) = &diag.borrow_timeline {
        let _ = writeln!(out, "\n**Timeline:** {}", tl.window_summary);
        let _ = writeln!(out, "```text");
        for row in &tl.rows {
            let _ = writeln!(out, "L{:>3} {}{}", row.line, row.gutter, row.source);
            if let Some(caret) = &row.caret_line {
                let _ = writeln!(
                    out,
                    "     {}{}",
                    " ".repeat(row.gutter.chars().count()),
                    caret
                );
            }
        }
        let _ = writeln!(out, "```");
    }

    if !diag.fixes.is_empty() {
        let _ = writeln!(out, "\n**Ranked fixes:**");
        for f in &diag.fixes {
            let _ = writeln!(
                out,
                "{}. **{}** (`{}`) — {}",
                f.rank, f.title, f.idiomatic_level, f.summary
            );
        }
    }

    out
}

pub fn copy_to_clipboard(text: &str) -> Result<&'static str, String> {
    #[cfg(target_os = "macos")]
    {
        if try_pipe_command("pbcopy", &[], text) {
            return Ok("pbcopy");
        }
    }

    #[cfg(target_os = "windows")]
    {
        if try_pipe_command("clip", &[], text) {
            return Ok("clip");
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if try_pipe_command("wl-copy", &[], text) {
            return Ok("wl-copy");
        }
        if try_pipe_command("xclip", &["-selection", "clipboard"], text) {
            return Ok("xclip");
        }
        if try_pipe_command("xsel", &["--clipboard", "--input"], text) {
            return Ok("xsel");
        }
    }

    // Fallback: OSC 52 terminal clipboard escape sequence
    let encoded = base64_encode(text.as_bytes());
    let mut stdout = std::io::stdout().lock();
    write!(stdout, "\x1b]52;c;{encoded}\x07")
        .and_then(|_| stdout.flush())
        .map_err(|e| format!("OSC 52 fallback failed: {e}"))?;
    Ok("OSC 52")
}

fn try_pipe_command(program: &str, args: &[&str], text: &str) -> bool {
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };

    if let Some(mut stdin) = child.stdin.take()
        && stdin.write_all(text.as_bytes()).is_err()
    {
        return false;
    }

    child.wait().is_ok_and(|s| s.success())
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64_rfc4648() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }
}
