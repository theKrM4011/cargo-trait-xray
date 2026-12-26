use std::fs;
use std::path::Path;

use syn::visit::{self, Visit};
use syn::{Attribute, ExprAwait, ItemEnum, ItemFn, ItemImpl, ItemStruct, Local, Meta, Pat};

use crate::model::{AstContext, SourceLocation};

pub fn extract_ast_context(
    location: &SourceLocation,
    target_type: Option<&str>,
    workspace_root: Option<&Path>,
) -> Option<AstContext> {
    extract_ast_context_with_binding(location, target_type, None, workspace_root)
}

pub fn extract_ast_context_with_binding(
    location: &SourceLocation,
    target_type: Option<&str>,
    binding_name: Option<&str>,
    workspace_root: Option<&Path>,
) -> Option<AstContext> {
    if location.file.is_empty() || location.file == "<anon>" {
        return None;
    }

    let path = Path::new(&location.file);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(root) = workspace_root {
        root.join(path)
    } else {
        path.to_path_buf()
    };

    let source = fs::read_to_string(&resolved).ok()?;
    let all_lines: Vec<&str> = source.lines().collect();
    if all_lines.is_empty() {
        return None;
    }

    let snippet_start_line = location.line_start.saturating_sub(3).max(1);
    let snippet_end_line = (location.line_end + 3).min(all_lines.len());
    let snippet_lines = if snippet_start_line <= snippet_end_line {
        all_lines[snippet_start_line - 1..snippet_end_line]
            .iter()
            .map(|l| (*l).to_owned())
            .collect()
    } else {
        Vec::new()
    };

    // Never fail if the file has syntax errors — gracefully fall back to raw snippet.
    let Ok(parsed) = syn::parse_file(&source) else {
        return Some(AstContext {
            enclosing_item: None,
            is_async: false,
            existing_derives: Vec::new(),
            target_struct_fields: Vec::new(),
            await_lines: Vec::new(),
            binding_origin: None,
            snippet_start_line,
            snippet_lines,
        });
    };

    let simple_target = target_type.map(simplify_type_name);

    let mut visitor = ContextVisitor {
        target_line: location.line_start,
        target_type_name: simple_target,
        binding_name: binding_name.map(ToOwned::to_owned),
        source_lines: &all_lines,
        enclosing_item: None,
        is_async: false,
        in_enclosing_fn: false,
        existing_derives: Vec::new(),
        target_struct_fields: Vec::new(),
        await_lines: Vec::new(),
        binding_origin: None,
    };
    visitor.visit_file(&parsed);

    Some(AstContext {
        enclosing_item: visitor.enclosing_item,
        is_async: visitor.is_async,
        existing_derives: visitor.existing_derives,
        target_struct_fields: visitor.target_struct_fields,
        await_lines: visitor.await_lines,
        binding_origin: visitor.binding_origin,
        snippet_start_line,
        snippet_lines,
    })
}

fn simplify_type_name(ty: &str) -> String {
    let base = ty.split('<').next().unwrap_or(ty);
    base.rsplit("::").next().unwrap_or(base).trim().to_owned()
}

struct ContextVisitor<'a> {
    target_line: usize,
    target_type_name: Option<String>,
    binding_name: Option<String>,
    source_lines: &'a [&'a str],
    enclosing_item: Option<String>,
    is_async: bool,
    in_enclosing_fn: bool,
    existing_derives: Vec<String>,
    target_struct_fields: Vec<String>,
    await_lines: Vec<usize>,
    binding_origin: Option<String>,
}

impl<'ast, 'a> Visit<'ast> for ContextVisitor<'a> {
    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        let start = node.sig.ident.span().start().line;
        let end = node.block.brace_token.span.close().end().line;
        let prev = self.in_enclosing_fn;
        if self.target_line >= start && self.target_line <= end {
            self.enclosing_item = Some(format!("fn {}", node.sig.ident));
            self.is_async = node.sig.asyncness.is_some();
            self.in_enclosing_fn = true;
        }
        visit::visit_item_fn(self, node);
        self.in_enclosing_fn = prev;
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        let start = node.impl_token.span.start().line;
        let end = node.brace_token.span.close().end().line;
        if self.target_line >= start && self.target_line <= end && self.enclosing_item.is_none() {
            let self_ty = quote_simple_type(&node.self_ty);
            self.enclosing_item = Some(format!("impl {self_ty}"));
        }
        visit::visit_item_impl(self, node);
    }

    fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
        let name = node.ident.to_string();
        let matches_name = self.target_type_name.as_deref() == Some(name.as_str());
        let matches_line = self.target_line == node.ident.span().start().line;
        if matches_name || matches_line {
            self.existing_derives = extract_derives(&node.attrs);
            self.target_struct_fields = node
                .fields
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let ty = quote_simple_type(&f.ty);
                    match &f.ident {
                        Some(id) => format!("{id}: {ty}"),
                        None => format!(".{i}: {ty}"),
                    }
                })
                .collect();
        }
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
        let name = node.ident.to_string();
        let matches_name = self.target_type_name.as_deref() == Some(name.as_str());
        let matches_line = self.target_line == node.ident.span().start().line;
        if matches_name || matches_line {
            self.existing_derives = extract_derives(&node.attrs);
        }
        visit::visit_item_enum(self, node);
    }

    fn visit_expr_await(&mut self, node: &'ast ExprAwait) {
        if self.in_enclosing_fn {
            self.await_lines.push(node.await_token.span.start().line);
        }
        visit::visit_expr_await(self, node);
    }

    fn visit_local(&mut self, node: &'ast Local) {
        if self.in_enclosing_fn
            && self.binding_origin.is_none()
            && let Some(target_binding) = self.binding_name.as_deref()
            && pat_matches_ident(&node.pat, target_binding)
        {
            let line_no = node.let_token.span.start().line;
            if let Some(src) = self.source_lines.get(line_no.saturating_sub(1)) {
                self.binding_origin = Some(format!("L{line_no}: {}", src.trim()));
            }
        }
        visit::visit_local(self, node);
    }
}

fn pat_matches_ident(pat: &Pat, name: &str) -> bool {
    match pat {
        Pat::Ident(pi) => pi.ident == name,
        Pat::Type(pt) => pat_matches_ident(&pt.pat, name),
        Pat::Reference(pr) => pat_matches_ident(&pr.pat, name),
        _ => false,
    }
}

fn extract_derives(attrs: &[Attribute]) -> Vec<String> {
    let mut out = Vec::new();
    for attr in attrs {
        if !attr.path().is_ident("derive") {
            continue;
        }
        if let Meta::List(list) = &attr.meta {
            let tokens = list.tokens.to_string();
            for part in tokens.split(',') {
                let name = part.trim();
                if !name.is_empty() && !out.iter().any(|x| x == name) {
                    out.push(name.to_owned());
                }
            }
        }
    }
    out
}

fn quote_simple_type(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(p) => p
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::"),
        syn::Type::Reference(r) => {
            let mutability = if r.mutability.is_some() { "mut " } else { "" };
            format!("&{mutability}{}", quote_simple_type(&r.elem))
        }
        _ => "...".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn extracts_struct_derives_and_async_awaits() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(
            f,
            r#"
#[derive(Debug, Default)]
struct AppState {{
    count: u64,
}}

async fn handle(state: AppState) {{
    let _ = state.count;
    do_io().await;
}}
"#
        )
        .unwrap();

        let loc = SourceLocation {
            file: f.path().to_string_lossy().into_owned(),
            line_start: 8,
            line_end: 8,
            column_start: 5,
            column_end: 10,
        };
        let ctx = extract_ast_context(&loc, Some("AppState"), None).unwrap();
        assert_eq!(ctx.enclosing_item.as_deref(), Some("fn handle"));
        assert!(ctx.is_async);
        assert_eq!(ctx.existing_derives, vec!["Debug", "Default"]);
        assert_eq!(ctx.target_struct_fields, vec!["count: u64"]);
        assert_eq!(ctx.await_lines, vec![9]);
    }

    #[test]
    fn traces_binding_origin_in_async_fn() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(
            f,
            r#"
async fn run(m: std::sync::Mutex<i32>) {{
    let guard = m.lock().unwrap();
    do_io().await;
    drop(guard);
}}
"#
        )
        .unwrap();

        let loc = SourceLocation {
            file: f.path().to_string_lossy().into_owned(),
            line_start: 4,
            line_end: 4,
            column_start: 5,
            column_end: 18,
        };
        let ctx = extract_ast_context_with_binding(&loc, None, Some("guard"), None).unwrap();
        assert_eq!(
            ctx.binding_origin.as_deref(),
            Some("L3: let guard = m.lock().unwrap();")
        );
    }

    #[test]
    fn gracefully_handles_broken_syntax() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(f, "fn broken( {{{{ let x = 1;").unwrap();
        let loc = SourceLocation {
            file: f.path().to_string_lossy().into_owned(),
            line_start: 1,
            line_end: 1,
            column_start: 1,
            column_end: 5,
        };
        let ctx = extract_ast_context(&loc, None, None).unwrap();
        assert!(ctx.enclosing_item.is_none());
        assert!(!ctx.snippet_lines.is_empty());
    }
}
