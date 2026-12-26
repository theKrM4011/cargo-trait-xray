use crate::model::{DiagnosticCategory, RawDiagnostic};

pub fn classify_diagnostic(raw: &RawDiagnostic) -> DiagnosticCategory {
    let code = raw.code_str().unwrap_or("");
    let msg = raw.message.as_str();
    let msg_lower = msg.to_ascii_lowercase();

    let children_lower: String = raw
        .children
        .iter()
        .map(|c| c.message.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("\n");

    let labels_lower: String = raw
        .spans
        .iter()
        .filter_map(|s| s.label.as_deref())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("\n");

    // 1. Async Send/Sync (code-less `future cannot be sent...` OR E0277 with await/future evidence)
    let is_future_not_send = msg_lower.contains("future cannot be sent between threads safely")
        || msg_lower.contains("future is not `send`")
        || children_lower.contains("used across an await");
    let mentions_send_sync = msg_lower.contains("cannot be sent between threads safely")
        || msg_lower.contains("cannot be shared between threads safely")
        || msg_lower.contains("the trait `send` is not implemented")
        || msg_lower.contains("the trait `sync` is not implemented")
        || children_lower.contains("the trait `send` is not implemented")
        || children_lower.contains("the trait `sync` is not implemented");
    let has_async_context = msg_lower.contains("async")
        || msg_lower.contains("future")
        || children_lower.contains("async block")
        || children_lower.contains("async fn")
        || labels_lower.contains("future created by async")
        || labels_lower.contains("await occurs here");

    if is_future_not_send || (mentions_send_sync && has_async_context) {
        return DiagnosticCategory::AsyncSend;
    }

    // 2. Error code classification
    match code {
        "E0277" | "E0283" | "E0284" | "E0271" | "E0275" => DiagnosticCategory::TraitBound,
        "E0599" => {
            if children_lower.contains("trait")
                || children_lower.contains("restrict type parameter")
                || children_lower.contains("bounded by the trait")
                || msg_lower.contains("type parameter")
            {
                DiagnosticCategory::TraitBound
            } else {
                DiagnosticCategory::Other
            }
        }
        "E0502" | "E0499" | "E0503" | "E0506" | "E0596" => DiagnosticCategory::BorrowConflict,
        "E0382" | "E0505" | "E0507" | "E0508" | "E0509" => DiagnosticCategory::OwnershipMove,
        "E0597" | "E0515" | "E0521" | "E0106" | "E0495" | "E0621" | "E0623" | "E0716" | "E0759" => {
            DiagnosticCategory::Lifetime
        }
        _ => {
            if msg_lower.contains("higher-ranked lifetime error")
                || msg_lower.contains("lifetime may not live long enough")
                || msg_lower.contains("does not live long enough")
            {
                DiagnosticCategory::Lifetime
            } else if msg_lower.contains("trait bound") && msg_lower.contains("is not satisfied") {
                DiagnosticCategory::TraitBound
            } else {
                DiagnosticCategory::Other
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RawDiagnosticCode, RawSpan};

    fn diag(code: Option<&str>, message: &str, child_msgs: &[&str]) -> RawDiagnostic {
        RawDiagnostic {
            message: message.to_owned(),
            code: code.map(|c| RawDiagnosticCode {
                code: c.to_owned(),
                explanation: None,
            }),
            level: "error".to_owned(),
            spans: vec![RawSpan {
                file_name: "src/lib.rs".to_owned(),
                line_start: 1,
                is_primary: true,
                ..Default::default()
            }],
            children: child_msgs
                .iter()
                .map(|m| RawDiagnostic {
                    message: (*m).to_owned(),
                    level: "note".to_owned(),
                    ..Default::default()
                })
                .collect(),
            rendered: None,
        }
    }

    #[test]
    fn classifies_all_major_categories() {
        assert_eq!(
            classify_diagnostic(&diag(
                None,
                "future cannot be sent between threads safely",
                &["future is not `Send` as this value is used across an await"]
            )),
            DiagnosticCategory::AsyncSend
        );
        assert_eq!(
            classify_diagnostic(&diag(
                Some("E0277"),
                "the trait bound `NoClone: Clone` is not satisfied",
                &[]
            )),
            DiagnosticCategory::TraitBound
        );
        assert_eq!(
            classify_diagnostic(&diag(
                Some("E0599"),
                "no method named `clone` found for type parameter `T` in the current scope",
                &[
                    "the following trait defines an item `clone`, perhaps you need to restrict type parameter `T` with it:"
                ]
            )),
            DiagnosticCategory::TraitBound
        );
        assert_eq!(
            classify_diagnostic(&diag(Some("E0502"), "cannot borrow `*v` as mutable", &[])),
            DiagnosticCategory::BorrowConflict
        );
        assert_eq!(
            classify_diagnostic(&diag(
                Some("E0499"),
                "cannot borrow `*v` as mutable more than once",
                &[]
            )),
            DiagnosticCategory::BorrowConflict
        );
        assert_eq!(
            classify_diagnostic(&diag(Some("E0382"), "borrow of moved value: `s`", &[])),
            DiagnosticCategory::OwnershipMove
        );
        assert_eq!(
            classify_diagnostic(&diag(Some("E0505"), "cannot move out of `s`", &[])),
            DiagnosticCategory::OwnershipMove
        );
        assert_eq!(
            classify_diagnostic(&diag(Some("E0507"), "cannot move out of `h.name`", &[])),
            DiagnosticCategory::OwnershipMove
        );
        assert_eq!(
            classify_diagnostic(&diag(Some("E0597"), "`x` does not live long enough", &[])),
            DiagnosticCategory::Lifetime
        );
        assert_eq!(
            classify_diagnostic(&diag(
                Some("E0515"),
                "cannot return value referencing local variable",
                &[]
            )),
            DiagnosticCategory::Lifetime
        );
        assert_eq!(
            classify_diagnostic(&diag(
                Some("E0521"),
                "borrowed data escapes outside of function",
                &[]
            )),
            DiagnosticCategory::Lifetime
        );
        assert_eq!(
            classify_diagnostic(&diag(None, "higher-ranked lifetime error", &[])),
            DiagnosticCategory::Lifetime
        );
        assert_eq!(
            classify_diagnostic(&diag(
                Some("E0425"),
                "cannot find value `foo` in this scope",
                &[]
            )),
            DiagnosticCategory::Other
        );
    }
}
