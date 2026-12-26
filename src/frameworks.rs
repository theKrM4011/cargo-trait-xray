use crate::model::{
    AstContext, DiagnosticCategory, FrameworkInsight, ObligationTree, RawDiagnostic,
};

pub fn detect_framework_insight(
    raw: &RawDiagnostic,
    category: DiagnosticCategory,
    tree: Option<&ObligationTree>,
    ast: Option<&AstContext>,
) -> Option<FrameworkInsight> {
    let mut haystack = String::new();
    haystack.push_str(&raw.message);
    haystack.push('\n');
    for sp in &raw.spans {
        if let Some(l) = &sp.label {
            haystack.push_str(l);
            haystack.push('\n');
        }
    }
    for ch in &raw.children {
        haystack.push_str(&ch.message);
        haystack.push('\n');
        for sp in &ch.spans {
            if let Some(l) = &sp.label {
                haystack.push_str(l);
                haystack.push('\n');
            }
        }
    }
    if let Some(t) = tree {
        if let Some(ty) = &t.leaf_type {
            haystack.push_str(ty);
            haystack.push('\n');
        }
        if let Some(tr) = &t.leaf_trait {
            haystack.push_str(tr);
            haystack.push('\n');
        }
    }
    let lower = haystack.to_ascii_lowercase();

    // 1. Axum
    let is_axum = lower.contains("axum::")
        || lower.contains("handler<")
        || lower.contains("fromrequestparts")
        || lower.contains("fromrequest<")
        || lower.contains("intoresponse");
    if is_axum {
        let is_body_extractor = lower.contains("json<")
            || lower.contains("form<")
            || lower.contains("bytes")
            || lower.contains("axum::extract::request");
        if lower.contains("fromrequestparts") && is_body_extractor {
            return Some(FrameworkInsight {
                framework: "axum".to_owned(),
                pattern: "extractor_order".to_owned(),
                diagnosis: "Body-consuming extractors (Json/Form/String/Bytes) implement FromRequest, not FromRequestParts, and MUST be the last parameter of an Axum handler.".to_owned(),
                hint: Some("Move the body extractor to the end: async fn handler(State(s): State<S>, Json(body): Json<T>)".to_owned()),
            });
        }
        if lower.contains("state<") && (lower.contains("clone") || lower.contains("fromref")) {
            return Some(FrameworkInsight {
                framework: "axum".to_owned(),
                pattern: "state_clone_or_from_ref".to_owned(),
                diagnosis: "Axum State<S> requires S: Clone (or FromRef<OuterState>) so each request can cheaply clone state.".to_owned(),
                hint: Some("Derive #[derive(Clone)] on your state struct or wrap it in Arc<AppState>.".to_owned()),
            });
        }
        if lower.contains("intoresponse") {
            return Some(FrameworkInsight {
                framework: "axum".to_owned(),
                pattern: "into_response".to_owned(),
                diagnosis: "Axum handler return type must implement IntoResponse (for Result<T, E>, both T and E must implement IntoResponse).".to_owned(),
                hint: Some("Map the error type into an Axum response or implement IntoResponse for your error enum.".to_owned()),
            });
        }
        if category == DiagnosticCategory::AsyncSend
            || lower.contains("cannot be sent between threads")
            || lower.contains("trait `send` is not implemented")
        {
            let origin = ast
                .and_then(|a| a.binding_origin.as_deref())
                .map(|o| format!(" Origin: {o}"))
                .unwrap_or_default();
            return Some(FrameworkInsight {
                framework: "axum".to_owned(),
                pattern: "handler_not_send".to_owned(),
                diagnosis: format!(
                    "Axum requires handler futures to be Send. A !Send value is held across an .await point inside the handler.{origin}"
                ),
                hint: Some("Drop the !Send value before `.await` or switch to a Send primitive (Arc/tokio::sync::Mutex).".to_owned()),
            });
        }
        return Some(FrameworkInsight {
            framework: "axum".to_owned(),
            pattern: "handler_signature".to_owned(),
            diagnosis: "Handler signature does not satisfy axum::handler::Handler (check async fn, extractor order, State<S> type match, and IntoResponse return type).".to_owned(),
            hint: Some("You can also inspect with `#[axum::debug_handler]` for Axum's built-in signature diagnostics.".to_owned()),
        });
    }

    // 2. Tokio / async Send
    let is_tokio_or_async_send = category == DiagnosticCategory::AsyncSend
        || lower.contains("tokio::spawn")
        || (lower.contains("mutexguard") && lower.contains("await"));
    if is_tokio_or_async_send {
        let origin = ast
            .and_then(|a| a.binding_origin.as_deref())
            .map(|o| format!(" Origin: {o}"))
            .unwrap_or_default();
        if lower.contains("mutexguard") {
            return Some(FrameworkInsight {
                framework: "tokio".to_owned(),
                pattern: "std_mutex_across_await".to_owned(),
                diagnosis: format!(
                    "A std::sync::MutexGuard is held across an .await point, making the future !Send (and risking executor deadlock).{origin}"
                ),
                hint: Some("Drop the guard in a tight { ... } block before .await, or switch to tokio::sync::Mutex if locking across .await is unavoidable.".to_owned()),
            });
        }
        return Some(FrameworkInsight {
            framework: "tokio".to_owned(),
            pattern: "non_send_across_await".to_owned(),
            diagnosis: format!(
                "A !Send local value is alive across an .await suspension point in a spawned/Send async task.{origin}"
            ),
            hint: Some("Drop or scope-narrow the binding before `.await`, or replace Rc/RefCell with Arc/Mutex.".to_owned()),
        });
    }

    // 3. Diesel
    let is_diesel = lower.contains("diesel::")
        || lower.contains("queryable")
        || lower.contains("selectable")
        || lower.contains("fromsqlrow")
        || lower.contains("compatibletype")
        || lower.contains("asexpression");
    if is_diesel {
        if lower.contains("nullable<") {
            return Some(FrameworkInsight {
                framework: "diesel".to_owned(),
                pattern: "nullable_mismatch".to_owned(),
                diagnosis: "Diesel SQL column is Nullable<...>, so the Rust struct field must be Option<T> (or the column must be NOT NULL).".to_owned(),
                hint: Some("Change the corresponding field type from `T` to `Option<T>`.".to_owned()),
            });
        }
        return Some(FrameworkInsight {
            framework: "diesel".to_owned(),
            pattern: "queryable_mismatch".to_owned(),
            diagnosis: "Struct field types or field order do not match the SQL query/table schema columns.".to_owned(),
            hint: Some("Prefer #[derive(Selectable)] with #[diesel(check_for_backend(...))] to get per-field column diagnostics.".to_owned()),
        });
    }

    // 4. Bevy
    let is_bevy = lower.contains("bevy_ecs")
        || lower.contains("intosystem")
        || lower.contains("systemparam")
        || lower.contains("res<")
        || lower.contains("resmut<")
        || lower.contains("query<");
    if is_bevy {
        let diagnosis = if lower.contains("trait `resource` is not implemented")
            || lower.contains(": resource` is not satisfied")
        {
            "Type used in Res<T>/ResMut<T> must derive #[derive(Resource)]."
        } else if lower.contains("trait `component` is not implemented")
            || lower.contains(": component` is not satisfied")
        {
            "Type used in Query<T> must derive #[derive(Component)]."
        } else {
            "System function parameters must all implement SystemParam (and stay within Bevy's tuple arity or be grouped into a #[derive(SystemParam)] struct)."
        };
        return Some(FrameworkInsight {
            framework: "bevy".to_owned(),
            pattern: "resource_or_component_bound".to_owned(),
            diagnosis: diagnosis.to_owned(),
            hint: None,
        });
    }

    // 5. Tower
    if lower.contains("tower::")
        || lower.contains("tower_service::service")
        || (lower.contains("layer<") && lower.contains("service"))
    {
        return Some(FrameworkInsight {
            framework: "tower".to_owned(),
            pattern: "service_bound".to_owned(),
            diagnosis: "Tower Service/Layer composition failed because an inner service or state does not satisfy required trait bounds (often Clone, Send, Sync, or matching Error type).".to_owned(),
            hint: Some("Verify inner service implements Clone/Send/Sync and check Layer error conversion.".to_owned()),
        });
    }

    // 6. Serde
    if lower.contains("serde::")
        || lower.contains("deserializeowned")
        || lower.contains("serialize` is not implemented")
        || lower.contains("deserialize` is not implemented")
        || lower.contains(": serialize` is not satisfied")
        || lower.contains(": deserialize` is not satisfied")
    {
        if lower.contains("deserializeowned") || lower.contains("for<'de> deserialize<'de>") {
            return Some(FrameworkInsight {
                framework: "serde".to_owned(),
                pattern: "deserialize_owned".to_owned(),
                diagnosis: "Generic/extractor deserialization requires DeserializeOwned (cannot borrow `&'a str` from a temporary buffer); use owned `String` or `Cow<'static, str>` fields.".to_owned(),
                hint: Some("Replace `&'a str` / `&'a [u8]` fields with `String` / `Vec<u8>` (or `Cow<'static, str>`).".to_owned()),
            });
        }
        return Some(FrameworkInsight {
            framework: "serde".to_owned(),
            pattern: "missing_serde_derive".to_owned(),
            diagnosis: "Add #[derive(Serialize, Deserialize)] (with serde's `derive` feature enabled) on the leaf type and its fields.".to_owned(),
            hint: Some("#[derive(serde::Serialize, serde::Deserialize)]".to_owned()),
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RawDiagnosticCode;

    fn mk_raw(msg: &str, children: &[&str]) -> RawDiagnostic {
        RawDiagnostic {
            message: msg.to_owned(),
            code: Some(RawDiagnosticCode {
                code: "E0277".to_owned(),
                explanation: None,
            }),
            level: "error".to_owned(),
            spans: vec![],
            children: children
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
    fn detects_axum_extractor_order() {
        let raw = mk_raw(
            "the trait bound `Json<Payload>: FromRequestParts<AppState>` is not satisfied",
            &["required for `fn(Json<Payload>, State<AppState>)` to implement `Handler<_, _>`"],
        );
        let ins = detect_framework_insight(&raw, DiagnosticCategory::TraitBound, None, None)
            .expect("expected axum insight");
        assert_eq!(ins.framework, "axum");
        assert_eq!(ins.pattern, "extractor_order");
    }

    #[test]
    fn detects_diesel_nullable_mismatch() {
        let raw = mk_raw(
            "the trait bound `i32: FromSql<Nullable<Integer>, Pg>` is not satisfied",
            &["required for `User` to implement `Queryable<_, Pg>`"],
        );
        let ins = detect_framework_insight(&raw, DiagnosticCategory::TraitBound, None, None)
            .expect("expected diesel insight");
        assert_eq!(ins.framework, "diesel");
        assert_eq!(ins.pattern, "nullable_mismatch");
    }

    #[test]
    fn detects_serde_deserialize_owned() {
        let raw = mk_raw(
            "the trait bound `Req<'_>: DeserializeOwned` is not satisfied",
            &["required for `for<'de> Deserialize<'de>`"],
        );
        let ins = detect_framework_insight(&raw, DiagnosticCategory::TraitBound, None, None)
            .expect("expected serde insight");
        assert_eq!(ins.framework, "serde");
        assert_eq!(ins.pattern, "deserialize_owned");
    }
}
