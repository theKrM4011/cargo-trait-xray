use cargo_trait_xray::analyze::{AnalyzeOptions, analyze_json_str};
use cargo_trait_xray::model::DiagnosticCategory;

fn diag_json(
    code: Option<&str>,
    msg: &str,
    file: &str,
    line: usize,
    label: &str,
    children: &[&str],
) -> String {
    let children_json: Vec<String> = children
        .iter()
        .map(|c| {
            let escaped = serde_json::to_string(c).unwrap();
            format!(r#"{{"message":{escaped},"level":"note","spans":[],"children":[]}}"#)
        })
        .collect();
    let code_json = match code {
        Some(c) => format!(r#"{{"code":"{c}"}}"#),
        None => "null".to_owned(),
    };
    let msg_esc = serde_json::to_string(msg).unwrap();
    let label_esc = serde_json::to_string(label).unwrap();
    format!(
        r#"{{"$message_type":"diagnostic","message":{msg_esc},"code":{code_json},"level":"error","spans":[{{"file_name":"{file}","line_start":{line},"line_end":{line},"column_start":5,"column_end":20,"is_primary":true,"text":[{{"text":"    let x = expr;"}}],"label":{label_esc}}}],"children":[{}]}}"#,
        children_json.join(",")
    )
}

#[test]
fn real_world_22_fixture_corpus() {
    struct Fixture<'a> {
        name: &'a str,
        json: String,
        expected_cat: DiagnosticCategory,
        expected_framework: Option<&'a str>,
        expected_pattern: Option<&'a str>,
    }

    let fixtures = vec![
        // Axum (4)
        Fixture {
            name: "axum_extractor_order",
            json: diag_json(
                Some("E0277"),
                "the trait bound `Json<Payload>: FromRequestParts<AppState>` is not satisfied",
                "src/routes.rs",
                14,
                "the trait `FromRequestParts<AppState>` is not implemented for `Json<Payload>`",
                &[
                    "required for `fn(Json<Payload>, State<AppState>)` to implement `axum::handler::Handler<_, _>`",
                ],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("axum"),
            expected_pattern: Some("extractor_order"),
        },
        Fixture {
            name: "axum_state_not_clone",
            json: diag_json(
                Some("E0277"),
                "the trait bound `AppState: Clone` is not satisfied",
                "src/routes.rs",
                22,
                "the trait `Clone` is not implemented for `AppState`",
                &["required for `State<AppState>` to implement `FromRequestParts<AppState>`"],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("axum"),
            expected_pattern: Some("state_clone_or_from_ref"),
        },
        Fixture {
            name: "axum_into_response",
            json: diag_json(
                Some("E0277"),
                "the trait bound `MyError: IntoResponse` is not satisfied",
                "src/routes.rs",
                30,
                "missing IntoResponse",
                &[
                    "required for `Result<String, MyError>` to implement `axum::response::IntoResponse`",
                ],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("axum"),
            expected_pattern: Some("into_response"),
        },
        Fixture {
            name: "axum_handler_not_send",
            json: diag_json(
                None,
                "future cannot be sent between threads safely",
                "src/routes.rs",
                45,
                "future created by async block is not `Send`",
                &[
                    "required by a bound in `axum::handler::Handler`",
                    "future is not `Send` as this value is used across an await",
                ],
            ),
            expected_cat: DiagnosticCategory::AsyncSend,
            expected_framework: Some("axum"),
            expected_pattern: Some("handler_not_send"),
        },
        // Tokio (2)
        Fixture {
            name: "tokio_mutex_guard_across_await",
            json: diag_json(
                None,
                "future cannot be sent between threads safely",
                "src/worker.rs",
                18,
                "future created by async block is not `Send`",
                &[
                    "within `{async block}`, the trait `Send` is not implemented for `std::sync::MutexGuard<'_, State>`",
                    "future is not `Send` as this value is used across an await",
                ],
            ),
            expected_cat: DiagnosticCategory::AsyncSend,
            expected_framework: Some("tokio"),
            expected_pattern: Some("std_mutex_across_await"),
        },
        Fixture {
            name: "tokio_rc_across_await",
            json: diag_json(
                None,
                "future cannot be sent between threads safely",
                "src/worker.rs",
                29,
                "future created by async block is not `Send`",
                &[
                    "within `{async block}`, the trait `Send` is not implemented for `Rc<i32>`",
                    "future is not `Send` as this value is used across an await",
                ],
            ),
            expected_cat: DiagnosticCategory::AsyncSend,
            expected_framework: Some("tokio"),
            expected_pattern: Some("non_send_across_await"),
        },
        // Diesel (2)
        Fixture {
            name: "diesel_nullable_mismatch",
            json: diag_json(
                Some("E0277"),
                "the trait bound `i32: FromSql<Nullable<Integer>, Pg>` is not satisfied",
                "src/db.rs",
                12,
                "missing FromSql",
                &["required for `User` to implement `Queryable<_, Pg>`"],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("diesel"),
            expected_pattern: Some("nullable_mismatch"),
        },
        Fixture {
            name: "diesel_queryable_mismatch",
            json: diag_json(
                Some("E0277"),
                "the trait bound `(i32, String): CompatibleType<User, Pg>` is not satisfied",
                "src/db.rs",
                26,
                "missing CompatibleType",
                &["required by a bound in `diesel::RunQueryDsl::load`"],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("diesel"),
            expected_pattern: Some("queryable_mismatch"),
        },
        // Bevy (2)
        Fixture {
            name: "bevy_missing_resource",
            json: diag_json(
                Some("E0277"),
                "the trait bound `Score: Resource` is not satisfied",
                "src/game.rs",
                9,
                "the trait `Resource` is not implemented for `Score`",
                &["required by a bound in `bevy_ecs::system::Res`"],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("bevy"),
            expected_pattern: Some("resource_or_component_bound"),
        },
        Fixture {
            name: "bevy_missing_component",
            json: diag_json(
                Some("E0277"),
                "the trait bound `Velocity: Component` is not satisfied",
                "src/game.rs",
                15,
                "the trait `Component` is not implemented for `Velocity`",
                &["required by a bound in `Query<Velocity>`"],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("bevy"),
            expected_pattern: Some("resource_or_component_bound"),
        },
        // Tower (1)
        Fixture {
            name: "tower_service_bound",
            json: diag_json(
                Some("E0277"),
                "the trait bound `MySvc: Service<Request>` is not satisfied",
                "src/mw.rs",
                11,
                "missing Service",
                &[
                    "required for `tower::limit::ConcurrencyLimit<MySvc>` to implement `tower_service::Service<Request>`",
                ],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("tower"),
            expected_pattern: Some("service_bound"),
        },
        // Serde (2)
        Fixture {
            name: "serde_deserialize_owned",
            json: diag_json(
                Some("E0277"),
                "the trait bound `for<'de> Borrowed<'de>: Deserialize<'de>` is not satisfied",
                "src/api.rs",
                8,
                "missing DeserializeOwned",
                &["required by a bound in `DeserializeOwned`"],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("serde"),
            expected_pattern: Some("deserialize_owned"),
        },
        Fixture {
            name: "serde_missing_serialize",
            json: diag_json(
                Some("E0277"),
                "the trait bound `MyDto: Serialize` is not satisfied",
                "src/api.rs",
                20,
                "the trait `Serialize` is not implemented for `MyDto`",
                &["required by a bound in `serde::ser`"],
            ),
            expected_cat: DiagnosticCategory::TraitBound,
            expected_framework: Some("serde"),
            expected_pattern: Some("missing_serde_derive"),
        },
        // Borrow / Move / Lifetime / Trait (9)
        Fixture {
            name: "borrow_e0502",
            json: diag_json(
                Some("E0502"),
                "cannot borrow `*v` as mutable because it is also borrowed as immutable",
                "src/lib.rs",
                4,
                "mutable borrow occurs here",
                &[],
            ),
            expected_cat: DiagnosticCategory::BorrowConflict,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "borrow_e0499",
            json: diag_json(
                Some("E0499"),
                "cannot borrow `*v` as mutable more than once at a time",
                "src/lib.rs",
                6,
                "second mutable borrow occurs here",
                &[],
            ),
            expected_cat: DiagnosticCategory::BorrowConflict,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "borrow_e0503",
            json: diag_json(
                Some("E0503"),
                "cannot use `x` because it was mutably borrowed",
                "src/lib.rs",
                8,
                "use of borrowed `x`",
                &[],
            ),
            expected_cat: DiagnosticCategory::BorrowConflict,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "borrow_e0506",
            json: diag_json(
                Some("E0506"),
                "cannot assign to `x` because it is borrowed",
                "src/lib.rs",
                10,
                "assignment to borrowed `x` occurs here",
                &[],
            ),
            expected_cat: DiagnosticCategory::BorrowConflict,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "move_e0382",
            json: diag_json(
                Some("E0382"),
                "borrow of moved value: `s`",
                "src/lib.rs",
                12,
                "value borrowed here after move",
                &[],
            ),
            expected_cat: DiagnosticCategory::OwnershipMove,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "move_e0505",
            json: diag_json(
                Some("E0505"),
                "cannot move out of `s` because it is borrowed",
                "src/lib.rs",
                14,
                "move out of `s` occurs here",
                &[],
            ),
            expected_cat: DiagnosticCategory::OwnershipMove,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "move_e0507",
            json: diag_json(
                Some("E0507"),
                "cannot move out of `h.name` which is behind a shared reference",
                "src/lib.rs",
                16,
                "move occurs because `h.name` has type `String`",
                &[],
            ),
            expected_cat: DiagnosticCategory::OwnershipMove,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "lifetime_e0597",
            json: diag_json(
                Some("E0597"),
                "`tmp` does not live long enough",
                "src/lib.rs",
                18,
                "borrowed value does not live long enough",
                &[],
            ),
            expected_cat: DiagnosticCategory::Lifetime,
            expected_framework: None,
            expected_pattern: None,
        },
        Fixture {
            name: "lifetime_hrtb",
            json: diag_json(
                None,
                "higher-ranked lifetime error",
                "src/lib.rs",
                20,
                "could not prove lifetime bound",
                &[],
            ),
            expected_cat: DiagnosticCategory::Lifetime,
            expected_framework: None,
            expected_pattern: None,
        },
    ];

    assert_eq!(fixtures.len(), 22);

    for fx in fixtures {
        let report = analyze_json_str(&fx.json, &AnalyzeOptions::default());
        assert_eq!(
            report.total_errors, 1,
            "fixture {} failed to parse",
            fx.name
        );
        let d = &report.diagnostics[0];
        assert_eq!(
            d.category, fx.expected_cat,
            "category mismatch for {}",
            fx.name
        );
        assert!(!d.fixes.is_empty(), "missing fixes for {}", fx.name);
        if let (Some(fw), Some(pat)) = (fx.expected_framework, fx.expected_pattern) {
            let ins = d
                .framework_insight
                .as_ref()
                .unwrap_or_else(|| panic!("expected framework insight for {}", fx.name));
            assert_eq!(ins.framework, fw, "framework mismatch for {}", fx.name);
            assert_eq!(ins.pattern, pat, "pattern mismatch for {}", fx.name);
            assert_eq!(d.fixes[0].rank, 1);
            assert!(
                d.fixes[0].idiomatic_level.contains(fw),
                "expected rank-1 fix to surface framework {fw} for {}",
                fx.name
            );
        }
    }
}
