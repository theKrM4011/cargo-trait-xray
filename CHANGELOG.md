# Changelog

All notable changes to `cargo-trait-xray` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-26

### Added
- Deterministic Cargo (`compiler-message`) and raw `rustc` NDJSON diagnostic parser with deduplication and code-less error support (e.g. `future cannot be sent between threads safely`).
- Classifier covering `AsyncSend`, `TraitBound` (`E0277`, `E0599`, `E0283`, etc.), `BorrowConflict` (`E0502`, `E0499`, `E0503`, `E0506`), `OwnershipMove` (`E0382`, `E0505`, `E0507`), `Lifetime` (`E0597`, `E0515`, `E0521`, `E0106`, `E0621`, `E0759`), and `Other`.
- Trait-obligation tree builder with leaf root-cause extraction, redundant requirement collapsing, and `Send`/`Sync` multi-error root-cause grouping.
- Visual borrow and lifetime timeline generator with gutter rails (`┌─`, `│`, `└─`, `✖│`).
- Read-only `syn` AST context enricher (existing derives, struct fields, async `.await` lines) with graceful fallback on syntax errors.
- Ranked idiomatic fix engine (zero-cost/borrowing/scope-narrowing ranked ahead of `.clone()`), preserving compiler suggestions.
- CLI with `pretty`, `compact`, `json`, and `markdown` outputs, `--stdin`, `--from-json`, `--filter`, `--no-group`, `--warnings`, `--fail-on-error`, `--watch`, and Cargo flag forwarding.
- Responsive 3-panel `ratatui` TUI with live search, category filtering, grouping toggle, collapsible obligation tree, live `cargo check` rerun, and panic-safe terminal guard.
- Built-in stdio JSON-RPC 2.0 MCP server (`cargo trait-xray mcp`) exposing `analyze_workspace`, `analyze_rustc_json`, `explain_diagnostic`, and `get_fix_strategies`.
- Cross-platform CI and `v*` GitHub Release workflows, `cargo-binstall` metadata, and SHA256-verified `install.sh`.
