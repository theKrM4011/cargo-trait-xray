# Contributing to `cargo-trait-xray`

Thank you for contributing!

## Development Setup

```sh
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo fmt --all -- --check
```

## Guidelines

- Keep the analyzer **deterministic** and **read-only** (no external APIs, LLMs, or automatic source mutations).
- Prefer `#![forbid(unsafe_code)]` compliance across all crates/modules.
- When fixing diagnostic parsing or classification bugs, add a real `rustc --error-format=json` regression test in `tests/rustc_integration.rs` or a focused unit test in the corresponding `src/` module.
- Avoid swallowing errors or fabricating heuristic claims — surface compiler evidence clearly whenever certainty is limited.

## Reporting Bugs

Please open an issue with:
- Your `rustc --version` output
- The minimal failing snippet or anonymized JSON output from `cargo check --message-format=json`
- Expected vs actual `cargo trait-xray` output
