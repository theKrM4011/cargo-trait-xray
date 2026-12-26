use crate::model::{
    AstContext, CompilerSuggestion, Confidence, DiagnosticCategory, FixStrategy, FrameworkInsight,
    ObligationTree, RawDiagnostic,
};

pub fn extract_compiler_suggestions(raw: &RawDiagnostic) -> Vec<CompilerSuggestion> {
    let mut out = Vec::new();
    collect_suggestions(raw, &mut out);
    out
}

fn collect_suggestions(diag: &RawDiagnostic, out: &mut Vec<CompilerSuggestion>) {
    for sp in &diag.spans {
        if let Some(repl) = &sp.suggested_replacement {
            out.push(CompilerSuggestion {
                message: diag.message.clone(),
                file: sp.file_name.clone(),
                line_start: sp.line_start,
                line_end: sp.line_end,
                replacement: repl.clone(),
                applicability: sp.suggestion_applicability.clone(),
            });
        }
    }
    for ch in &diag.children {
        collect_suggestions(ch, out);
    }
}

pub fn generate_fix_strategies(
    raw: &RawDiagnostic,
    category: DiagnosticCategory,
    tree: Option<&ObligationTree>,
    ast: Option<&AstContext>,
    framework: Option<&FrameworkInsight>,
    suggestions: &[CompilerSuggestion],
) -> Vec<FixStrategy> {
    let code = raw.code_str().unwrap_or("");
    let mut fixes = Vec::new();

    match category {
        DiagnosticCategory::AsyncSend => {
            let binding = tree
                .and_then(|t| t.await_binding.as_deref())
                .unwrap_or("guard");
            let ty = tree.and_then(|t| t.leaf_type.as_deref()).unwrap_or("");

            fixes.push(FixStrategy {
                rank: 1,
                title: "Drop or scope-narrow `!Send` value before `.await`".to_owned(),
                idiomatic_level: "idiomatic · zero-cost".to_owned(),
                summary: format!(
                    "Ensure `{binding}` is dropped before the `.await` suspension point by wrapping its use in a tight `{{ ... }}` block or calling `drop({binding});`."
                ),
                trade_off: "Zero runtime overhead; only works if the value is not needed after `.await`.".to_owned(),
                code_hint: Some(format!(
                    "{{\n    let {binding} = ...;\n    // use {binding} synchronously\n}}\nwork().await;"
                )),
                confidence: Confidence::Exact,
                from_compiler: false,
            });

            let replacement = if ty.contains("Rc<") {
                "Replace `std::rc::Rc` with `std::sync::Arc`."
            } else if ty.contains("RefCell<") {
                "Replace `std::cell::RefCell` with `std::sync::Mutex` / `RwLock` (or `tokio::sync::Mutex` if locked across `.await`)."
            } else if ty.contains("MutexGuard") {
                "Switch from `std::sync::Mutex` to `tokio::sync::Mutex` if the lock must be held across `.await`."
            } else {
                "Replace the `!Send` type with a `Send` equivalent (e.g. `Arc<T>` / `tokio::sync::Mutex<T>`)."
            };

            fixes.push(FixStrategy {
                rank: 2,
                title: "Use a `Send`-compatible concurrency primitive".to_owned(),
                idiomatic_level: "design".to_owned(),
                summary: replacement.to_owned(),
                trade_off: "Small atomic/locking overhead; required if the value truly must cross `.await`.".to_owned(),
                code_hint: None,
                confidence: Confidence::Exact,
                from_compiler: false,
            });
        }

        DiagnosticCategory::TraitBound => {
            // Non-clone compiler MachineApplicable suggestions come first
            for s in suggestions {
                if !is_clone_suggestion(&s.replacement) {
                    fixes.push(FixStrategy {
                        rank: 1,
                        title: format!("Compiler fix: {}", compact_msg(&s.message)),
                        idiomatic_level: "compiler-verified".to_owned(),
                        summary: format!(
                            "Apply `{}` at `{}:{}`.",
                            s.replacement.trim(),
                            s.file.replace('\\', "/"),
                            s.line_start
                        ),
                        trade_off: "Directly suggested by `rustc`.".to_owned(),
                        code_hint: Some(s.replacement.clone()),
                        confidence: Confidence::Exact,
                        from_compiler: true,
                    });
                }
            }

            let leaf_ty = tree.and_then(|t| t.leaf_type.as_deref()).unwrap_or("");
            let leaf_tr = tree.and_then(|t| t.leaf_trait.as_deref()).unwrap_or("");
            let enclosing = tree.and_then(|t| t.enclosing_type.as_deref());

            if matches!(leaf_tr, "Send" | "Sync") {
                let hint = if leaf_ty.contains("Rc<") {
                    "Rc<T> -> Arc<T>".to_owned()
                } else if leaf_ty.contains("RefCell<") {
                    "RefCell<T> -> Mutex<T> / RwLock<T>".to_owned()
                } else if leaf_ty.contains("Cell<") {
                    "Cell<T> -> Atomic* / Mutex<T>".to_owned()
                } else {
                    format!("Replace `{leaf_ty}` with a `{leaf_tr}` type")
                };
                fixes.push(FixStrategy {
                    rank: if fixes.is_empty() { 1 } else { 2 },
                    title: format!("Replace `{leaf_ty}` with a `{leaf_tr}`-safe type"),
                    idiomatic_level: "idiomatic".to_owned(),
                    summary: match enclosing {
                        Some(enc) => format!(
                            "`{enc}` fails `{leaf_tr}` because it contains `{leaf_ty}`. Changing that field unblocks the entire trait chain."
                        ),
                        None => format!("`{leaf_ty}` prevents `{leaf_tr}` propagation across the bound chain."),
                    },
                    trade_off: "Atomic/synchronization cost is usually negligible for shared state.".to_owned(),
                    code_hint: Some(hint),
                    confidence: Confidence::Exact,
                    from_compiler: false,
                });
            } else if !leaf_ty.is_empty() && !leaf_tr.is_empty() {
                let derive_hint = ast.filter(|a| !a.existing_derives.is_empty()).map(|a| {
                    let mut d = a.existing_derives.clone();
                    if !d.iter().any(|x| x == leaf_tr) {
                        d.push(leaf_tr.to_owned());
                    }
                    format!("#[derive({})]", d.join(", "))
                });

                if fixes.is_empty() {
                    fixes.push(FixStrategy {
                        rank: 1,
                        title: format!("Implement or derive `{leaf_tr}` for `{leaf_ty}`"),
                        idiomatic_level: "idiomatic".to_owned(),
                        summary: format!(
                            "Satisfying `{leaf_ty}: {leaf_tr}` resolves the leaf obligation for the whole chain."
                        ),
                        trade_off: "Check that all fields of local types also satisfy the trait.".to_owned(),
                        code_hint: derive_hint,
                        confidence: Confidence::Heuristic,
                        from_compiler: false,
                    });
                }

                fixes.push(FixStrategy {
                    rank: 3,
                    title: "Wrap non-clone / foreign type in `Arc<T>` or newtype".to_owned(),
                    idiomatic_level: "fallback".to_owned(),
                    summary: format!(
                        "If `{leaf_ty}` comes from a dependency or holds expensive state, wrap it in `Arc<{leaf_ty}>` or a local newtype."
                    ),
                    trade_off: "Adds indirection / atomic refcounting (cheap to clone for app state).".to_owned(),
                    code_hint: Some(format!("struct Shared(std::sync::Arc<{leaf_ty}>);")),
                    confidence: Confidence::Heuristic,
                    from_compiler: false,
                });
            }
        }

        DiagnosticCategory::BorrowConflict => {
            if code == "E0499" {
                fixes.push(FixStrategy {
                    rank: 1,
                    title: "Split mutable borrows cleanly".to_owned(),
                    idiomatic_level: "idiomatic · zero-cost".to_owned(),
                    summary: "Use `.split_at_mut(idx)` for slices/`Vec`, or borrow disjoint struct fields directly instead of borrowing the whole container twice.".to_owned(),
                    trade_off: "Zero allocation; preserves strict aliasing guarantees.".to_owned(),
                    code_hint: Some("let (left, right) = v.split_at_mut(idx);".to_owned()),
                    confidence: Confidence::Exact,
                    from_compiler: false,
                });
            } else {
                fixes.push(FixStrategy {
                    rank: 1,
                    title: "End the earlier borrow before mutating".to_owned(),
                    idiomatic_level: "idiomatic · zero-cost".to_owned(),
                    summary: "Reorder the read/use of the immutable borrow to finish before the mutable borrow begins (NLL automatically releases it after last use).".to_owned(),
                    trade_off: "Zero runtime cost; clearest ownership flow.".to_owned(),
                    code_hint: None,
                    confidence: Confidence::Exact,
                    from_compiler: false,
                });
            }

            fixes.push(FixStrategy {
                rank: 2,
                title: "Store an index or key across the mutation".to_owned(),
                idiomatic_level: "zero-cost".to_owned(),
                summary: "Record the `usize` index or map key before mutating, then re-fetch the reference afterward.".to_owned(),
                trade_off: "One extra lookup/bounds check; safe against reallocation.".to_owned(),
                code_hint: None,
                confidence: Confidence::Heuristic,
                from_compiler: false,
            });

            fixes.push(FixStrategy {
                rank: 3,
                title: "Copy/clone only the needed value before mutating".to_owned(),
                idiomatic_level: "fallback".to_owned(),
                summary: "If the borrowed item is small (e.g. `Copy` or short `String`), copy/clone it out before calling the mutating method.".to_owned(),
                trade_off: "May allocate on the heap for non-Copy types.".to_owned(),
                code_hint: Some("let first = v[0].clone();".to_owned()),
                confidence: Confidence::Heuristic,
                from_compiler: false,
            });
        }

        DiagnosticCategory::OwnershipMove => {
            if code == "E0505" {
                fixes.push(FixStrategy {
                    rank: 1,
                    title: "Finish using the borrow before moving".to_owned(),
                    idiomatic_level: "idiomatic · zero-cost".to_owned(),
                    summary: "Reorder the statement that reads the borrowed reference to run before the move occurs.".to_owned(),
                    trade_off: "Zero allocation or overhead.".to_owned(),
                    code_hint: None,
                    confidence: Confidence::Exact,
                    from_compiler: false,
                });
            } else {
                fixes.push(FixStrategy {
                    rank: 1,
                    title: "Borrow (`&T` / `&mut T`) instead of moving".to_owned(),
                    idiomatic_level: "idiomatic · zero-cost".to_owned(),
                    summary: "If the consumer only reads or mutates the value without needing ownership, pass a reference or use `std::mem::take` / `replace` when moving out of `&mut`.".to_owned(),
                    trade_off: "Zero allocation; avoids copying heap buffers.".to_owned(),
                    code_hint: None,
                    confidence: Confidence::Exact,
                    from_compiler: false,
                });
            }

            fixes.push(FixStrategy {
                rank: 2,
                title: "Share read-only ownership with `Arc<T>` / `Rc<T>`".to_owned(),
                idiomatic_level: "design".to_owned(),
                summary: "When multiple owners genuinely need the same immutable value without copying, wrap it in `Arc<T>` (thread-safe) or `Rc<T>` (single-threaded).".to_owned(),
                trade_off: "One heap allocation + cheap pointer clone.".to_owned(),
                code_hint: None,
                confidence: Confidence::Heuristic,
                from_compiler: false,
            });

            let has_compiler_clone = suggestions
                .iter()
                .any(|s| is_clone_suggestion(&s.replacement));
            fixes.push(FixStrategy {
                rank: 3,
                title: "Targeted `.clone()` (last resort)".to_owned(),
                idiomatic_level: "fallback".to_owned(),
                summary: "Clone the value before the move if it is small or cold-path and borrowing complicates the API.".to_owned(),
                trade_off: "Deep-copies owned data (avoid in hot loops or large buffers).".to_owned(),
                code_hint: Some(".clone()".to_owned()),
                confidence: if has_compiler_clone {
                    Confidence::Exact
                } else {
                    Confidence::Heuristic
                },
                from_compiler: has_compiler_clone,
            });
        }

        DiagnosticCategory::Lifetime => match code {
            "E0515" => {
                fixes.push(FixStrategy {
                        rank: 1,
                        title: "Return an owned type instead of a local reference".to_owned(),
                        idiomatic_level: "idiomatic".to_owned(),
                        summary: "Return `String` / `Vec<T>` / `T` (or `Cow<'static, str>`) instead of borrowing a variable owned by this function.".to_owned(),
                        trade_off: "Transfers ownership cleanly with zero lifetime gymnastics.".to_owned(),
                        code_hint: None,
                        confidence: Confidence::Exact,
                        from_compiler: false,
                    });
                fixes.push(FixStrategy {
                        rank: 2,
                        title: "Accept a caller-owned buffer (`&mut String`)".to_owned(),
                        idiomatic_level: "zero-cost".to_owned(),
                        summary: "Write into a mutable reference provided by the caller so the data outlives the function.".to_owned(),
                        trade_off: "Slightly more verbose call site; allows buffer reuse.".to_owned(),
                        code_hint: None,
                        confidence: Confidence::Heuristic,
                        from_compiler: false,
                    });
            }
            "E0521" => {
                fixes.push(FixStrategy {
                        rank: 1,
                        title: "Move owned data or use `std::thread::scope`".to_owned(),
                        idiomatic_level: "idiomatic".to_owned(),
                        summary: "Clone/convert to owned (`s.to_owned()` or `Arc::clone(&x)`) before moving into `'static` spawns, or use `std::thread::scope` for bounded threads.".to_owned(),
                        trade_off: "`thread::scope` is zero-copy; `to_owned()` / `Arc` works for detached tasks.".to_owned(),
                        code_hint: Some("let owned = s.to_owned();\nstd::thread::spawn(move || { ... });".to_owned()),
                        confidence: Confidence::Exact,
                        from_compiler: false,
                    });
            }
            "E0597" => {
                fixes.push(FixStrategy {
                        rank: 1,
                        title: "Hoist the owned binding to an outer scope".to_owned(),
                        idiomatic_level: "idiomatic · zero-cost".to_owned(),
                        summary: "Declare the owned value before the inner block/reference so it lives at least as long as the borrow.".to_owned(),
                        trade_off: "Zero runtime overhead; keeps memory live slightly longer.".to_owned(),
                        code_hint: None,
                        confidence: Confidence::Exact,
                        from_compiler: false,
                    });
                fixes.push(FixStrategy {
                    rank: 2,
                    title: "Convert to an owned value before the block ends".to_owned(),
                    idiomatic_level: "fallback".to_owned(),
                    summary: "Materialize an owned `String`/`Vec<T>` before the local drops."
                        .to_owned(),
                    trade_off: "Allocates once to decouple lifetime.".to_owned(),
                    code_hint: None,
                    confidence: Confidence::Heuristic,
                    from_compiler: false,
                });
            }
            _ => {
                fixes.push(FixStrategy {
                        rank: 1,
                        title: "Align explicit lifetime parameters or return owned data".to_owned(),
                        idiomatic_level: "idiomatic".to_owned(),
                        summary: "Tie the output reference lifetime `'a` explicitly to the input parameter that owns the data, or return an owned value.".to_owned(),
                        trade_off: "Makes borrowing contracts explicit in the signature.".to_owned(),
                        code_hint: Some("fn foo<'a>(input: &'a str) -> &'a str".to_owned()),
                        confidence: Confidence::Heuristic,
                        from_compiler: false,
                    });
            }
        },

        DiagnosticCategory::Other => {
            for s in suggestions {
                fixes.push(FixStrategy {
                    rank: 1,
                    title: format!("Compiler fix: {}", compact_msg(&s.message)),
                    idiomatic_level: "compiler-verified".to_owned(),
                    summary: format!(
                        "Apply `{}` at `{}:{}`.",
                        s.replacement.trim(),
                        s.file.replace('\\', "/"),
                        s.line_start
                    ),
                    trade_off: "Directly suggested by `rustc`.".to_owned(),
                    code_hint: Some(s.replacement.clone()),
                    confidence: Confidence::Exact,
                    from_compiler: true,
                });
            }
            if fixes.is_empty() {
                fixes.push(FixStrategy {
                    rank: 1,
                    title: "Inspect primary diagnostic evidence".to_owned(),
                    idiomatic_level: "evidence".to_owned(),
                    summary: "This error is outside trait/borrow/lifetime categories; inspect the raw `rustc` tab for full compiler context.".to_owned(),
                    trade_off: "No heuristic guess emitted.".to_owned(),
                    code_hint: None,
                    confidence: Confidence::Exact,
                    from_compiler: false,
                });
            }
        }
    }

    if let Some(ins) = framework {
        for f in &mut fixes {
            if f.rank == 1 && !f.from_compiler {
                f.rank = 2;
            }
        }
        fixes.insert(
            0,
            FixStrategy {
                rank: 1,
                title: format!(
                    "{} diagnosis ({})",
                    ins.framework,
                    ins.pattern.replace('_', " ")
                ),
                idiomatic_level: format!("{} · idiomatic", ins.framework),
                summary: ins.diagnosis.clone(),
                trade_off:
                    "Framework-aware root-cause pattern matched directly from compiler proof."
                        .to_owned(),
                code_hint: ins.hint.clone(),
                confidence: Confidence::Exact,
                from_compiler: false,
            },
        );
    }

    fixes.sort_by_key(|f| f.rank);
    fixes
}

fn is_clone_suggestion(repl: &str) -> bool {
    repl.trim() == ".clone()" || repl.trim() == ".to_owned()"
}

fn compact_msg(msg: &str) -> String {
    let trimmed = msg.trim();
    if trimmed.chars().count() <= 64 {
        trimmed.to_owned()
    } else {
        let mut s: String = trimmed.chars().take(61).collect();
        s.push_str("...");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ObligationTree, RawDiagnosticCode};

    #[test]
    fn clone_is_demoted_below_borrowing_for_e0382() {
        let raw = RawDiagnostic {
            message: "borrow of moved value: `s`".to_owned(),
            code: Some(RawDiagnosticCode {
                code: "E0382".to_owned(),
                explanation: None,
            }),
            level: "error".to_owned(),
            spans: vec![],
            children: vec![],
            rendered: None,
        };
        let suggestions = vec![CompilerSuggestion {
            message: "consider cloning the value".to_owned(),
            file: "src/lib.rs".to_owned(),
            line_start: 3,
            line_end: 3,
            replacement: ".clone()".to_owned(),
            applicability: Some("MaybeIncorrect".to_owned()),
        }];

        let fixes = generate_fix_strategies(
            &raw,
            DiagnosticCategory::OwnershipMove,
            None,
            None,
            None,
            &suggestions,
        );
        assert_eq!(fixes[0].rank, 1);
        assert!(!fixes[0].title.to_ascii_lowercase().contains("clone"));
        let clone_fix = fixes.iter().find(|f| f.title.contains(".clone()")).unwrap();
        assert_eq!(clone_fix.rank, 3);
        assert!(clone_fix.from_compiler);
    }

    #[test]
    fn async_send_ranks_drop_before_await_first() {
        let raw = RawDiagnostic {
            message: "future cannot be sent between threads safely".to_owned(),
            code: None,
            level: "error".to_owned(),
            spans: vec![],
            children: vec![],
            rendered: None,
        };
        let tree = ObligationTree {
            leaf_type: Some("Rc<i32>".to_owned()),
            leaf_trait: Some("Send".to_owned()),
            leaf_reason: "`rc` (`Rc<i32>`) is `!Send` across `.await`".to_owned(),
            enclosing_type: None,
            await_binding: Some("rc".to_owned()),
            call_site: None,
            frames: vec![],
            hidden_redundant_count: 0,
        };

        let fixes = generate_fix_strategies(
            &raw,
            DiagnosticCategory::AsyncSend,
            Some(&tree),
            None,
            None,
            &[],
        );
        assert_eq!(fixes[0].rank, 1);
        assert!(fixes[0].summary.contains("`rc`"));
        assert!(fixes[1].summary.contains("Arc"));
    }
}
