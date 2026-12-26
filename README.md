# `cargo-trait-xray`

[![CI](https://github.com/theKrM4011/cargo-trait-xray/actions/workflows/ci.yml/badge.svg)](https://github.com/theKrM4011/cargo-trait-xray/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/theKrM4011/cargo-trait-xray)](https://github.com/theKrM4011/cargo-trait-xray/releases)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

![cargo-trait-xray TUI demo](assets/tui-demo.svg)

Deterministic, read-only Rust diagnostic analyzer that turns walls of nested `E0277` trait bounds, `!Send` async futures, and borrow/lifetime errors into **compressed root-cause trees**, **multi-lane visual borrow timelines**, **framework-aware diagnoses** (Axum, Tokio, Diesel, Bevy, Tower, Serde), and **ranked idiomatic fix strategies** — in your terminal (`ratatui` TUI / CLI) or directly inside AI coding agents via built-in **MCP**.

- **Zero code mutation risk:** purely read-only diagnostic + AST analysis.
- **Zero external APIs / LLMs / GPUs:** 100% deterministic local `cargo` / `rustc --message-format=json` + `syn`.
- **Huge signal-to-noise boost:** collapses multi-error `Send`/`Sync` cascades and redundant `rustc` requirements into a single root cause.

---

## Before vs After

### Raw `rustc` (nested `Service`/`Wrapper`/`BadState(Rc<i32>)`)
```text
error[E0277]: `Rc<i32>` cannot be sent between threads safely
error[E0277]: `Rc<i32>` cannot be shared between threads safely
error[E0277]: the trait bound `BadState: Clone` is not satisfied
  = help: within `BadState`, the trait `Send` is not implemented for `Rc<i32>`
  = help: the trait `Service` is conditionally implemented for `Wrapper<S>`
  = note: unsatisfied requirement introduced here: `SvcA<BadState>: Service` (x3)
  = note: required because it appears within the type `BadState`
  = note: required for `SvcA<BadState>` to implement `Service`
  = note: 1 redundant requirement hidden
  = note: required for `Wrapper<SvcA<BadState>>` to implement `Service`
  = note: required by a bound in `serve`
  ... (3x repeated walls of output)
```

### `cargo trait-xray`
```text
cargo-trait-xray v0.1.0 — 3 error(s), 2 group(s) | 113→9 lines (90.9% smaller, ~1162→107 tokens)

[TRAIT] `Rc<i32>` inside `BadState` does not implement `Send + Sync` (2 errors merged) (<anon>:8:22 · 2 diag)
  Obligation chain:
    ├─ [root] `Rc<i32>` does not implement `Send` (inside `BadState`)
    ├─ [wrapper] the trait `Service` is conditionally implemented for `Wrapper<S>` (<anon>:5)
    ├─ [field] appears inside `BadState` (<anon>:7)
    ├─ [impl] required for `SvcA<BadState>` to implement `Service` (<anon>:4)
    ├─ [impl] required for `Wrapper<SvcA<BadState>>` to implement `Service`
    ├─ [bound] required by a bound in `serve` (<anon>:6)
    └─ (1 redundant rustc requirement(s) hidden)
  Fixes:
    [Rank 1 · idiomatic] Replace `Rc<i32>` with a `Send`-safe type
      `BadState` fails `Send` because it contains `Rc<i32>`. Changing that field unblocks the entire trait chain.
```

### Visual Borrow & Lifetime Timeline
```text
[BORROW] cannot borrow `*v` as mutable because it is also borrowed as immutable
  Timeline: Borrow of `*v` spans L3..L5; conflict at L4
    L  2     pub fn bad_borrow(v: &mut Vec<i32>) {
    L  3 ┌─      let first = &v[0];
         ↳ immutable borrow occurs here
    L  4 ✖│      v.push(42);
         ↳ ✖ mutable borrow conflicts here
    L  5 └─      let _ = first;
         ↳ immutable borrow last used here
  Fixes:
    [Rank 1 · idiomatic · zero-cost] End the earlier borrow before mutating
    [Rank 2 · zero-cost] Store an index or key across the mutation
    [Rank 3 · fallback] Copy/clone only the needed value before mutating
```

---

## Installation

### One-line installer (Linux & macOS, SHA256 verified)
```sh
curl -fsSL https://raw.githubusercontent.com/theKrM4011/cargo-trait-xray/main/install.sh | sh
```

### Via `cargo-binstall`
```sh
cargo binstall cargo-trait-xray
```

### From source (GitHub)
```sh
cargo install --git https://github.com/theKrM4011/cargo-trait-xray
```

### Pre-built binaries
Download Linux (`x86_64`), macOS (`arm64` / `x86_64`), or Windows (`x86_64`) archives from [GitHub Releases](https://github.com/theKrM4011/cargo-trait-xray/releases).

### Homebrew Formula
A formula template is provided at [`packaging/homebrew/cargo-trait-xray.rb`](packaging/homebrew/cargo-trait-xray.rb) (update the `sha256` fields from the release `.sha256` assets when publishing to a tap).

### Shell Completions
```sh
cargo trait-xray completions zsh > ~/.zfunc/_cargo-trait-xray
cargo trait-xray completions bash > ~/.local/share/bash-completion/completions/cargo-trait-xray
cargo trait-xray completions fish > ~/.config/fish/completions/cargo-trait-xray.fish
```

---

## Usage

### Smart Default (TUI on errors, quiet summary on clean build)
```sh
cargo trait-xray
```
- In an interactive terminal with errors: opens the 3-panel `ratatui` TUI.
- In an interactive terminal with 0 errors: prints `✓ cargo-trait-xray: 0 errors` and exits cleanly.
- When piped or in CI (non-TTY): automatically outputs clean CLI text.

### Common CLI Flags
```sh
cargo trait-xray --cli                      # force CLI output
cargo trait-xray --format compact           # ultra-dense summary (great for prompts)
cargo trait-xray --format json              # deterministic JSON report
cargo trait-xray --format markdown          # GitHub-flavored Markdown report
cargo trait-xray --filter send              # all|trait|send|borrow|move|lifetime|other
cargo trait-xray --no-group                 # disable root-cause grouping
cargo trait-xray --warnings                 # include compiler warnings
cargo trait-xray --watch                    # live TUI watch (or CLI watch with --cli)
cargo trait-xray --check-cmd test           # check | test | clippy
cargo trait-xray --fail-on-error            # exit 1 on errors (CI)
cargo trait-xray --all-targets --workspace  # forwarded to `cargo check`
cargo trait-xray --from-json errors.json    # offline analysis of saved JSON lines
cargo check --message-format=json | cargo trait-xray --stdin
```

### TUI Keybindings
| Key | Action |
|---|---|
| `j` / `k` or `↑` / `↓` | Move selection / scroll active pane / jump frame |
| `[` / `]` | Step through Obligation Tree frames & jump source |
| `Tab` | Switch active pane (`List` → `Source` → `Detail`) |
| `1` / `2` / `3` | Switch detail tab (`Root & Fixes` / `Obligation Tree` / `Raw rustc`) |
| `Space` / `Enter` | Collapse / expand obligation tree |
| `o` | Open active `file:line:col` in `$VISUAL` / `$EDITOR` |
| `y` | Copy Markdown diagnostic summary to clipboard |
| `f` | Cycle category filter |
| `g` | Toggle root-cause grouping |
| `/` | Live search |
| `r` | Re-run `cargo check`/`test`/`clippy` live |
| `?` | Toggle help overlay |
| `q` / `Esc` | Quit (or clear search) |

---

## AI Coding Agents (Built-in MCP Server)

`cargo-trait-xray` includes a lightweight, zero-overhead stdio JSON-RPC 2.0 MCP server so AI agents don't burn context/quota reading 200-line `rustc` error walls.

### Exposed MCP Tools
- `analyze_workspace` — runs `cargo check --message-format=json` and returns compressed root causes, timelines, and fixes.
- `analyze_rustc_json` — analyzes raw `cargo`/`rustc` JSON lines offline.
- `explain_diagnostic` — full obligation tree, borrow timeline, AST context, and raw `rustc` evidence for a given `diagnostic_id`.
- `get_fix_strategies` — ranked idiomatic fixes (zero-cost/borrowing before `.clone()`) and compiler suggestions.

### Configuration Examples (Claude Code, Antigravity, Cursor, Codex)
```json
{
  "mcpServers": {
    "cargo-trait-xray": {
      "command": "cargo-trait-xray",
      "args": ["mcp"]
    }
  }
}
```

---

## License

Dual-licensed under either of:
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
