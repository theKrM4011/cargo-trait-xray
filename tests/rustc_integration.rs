use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

use cargo_trait_xray::analyze::{AnalyzeOptions, analyze_json_str};
use cargo_trait_xray::model::DiagnosticCategory;
use tempfile::TempDir;

fn run_rustc_json(source: &str) -> String {
    let mut child = Command::new("rustc")
        .args([
            "--edition=2024",
            "--crate-type=lib",
            "--error-format=json",
            "-",
            "-o",
        ])
        .arg(if cfg!(windows) { "NUL" } else { "/dev/null" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("rustc should be available");

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn real_rustc_axum_style_e0277_chain() {
    let json = run_rustc_json(
        r#"
trait Handler<T> {}
trait Extractor {}
struct State<T>(T);
impl<T: Clone> Extractor for State<T> {}
impl<E: Extractor> Handler<E> for fn(E) {}
struct NoClone;
fn route<T, H: Handler<T>>(_: H) {}
fn handle(_: State<NoClone>) {}
pub fn app() { route(handle as fn(State<NoClone>)); }
"#,
    );

    let report = analyze_json_str(&json, &AnalyzeOptions::default());
    assert_eq!(report.total_errors, 1);
    let d = &report.diagnostics[0];
    assert_eq!(d.category, DiagnosticCategory::TraitBound);
    assert_eq!(d.code.as_deref(), Some("E0277"));
    let tree = d
        .obligation_tree
        .as_ref()
        .expect("obligation tree expected");
    assert_eq!(tree.leaf_type.as_deref(), Some("NoClone"));
    assert_eq!(tree.leaf_trait.as_deref(), Some("Clone"));
    assert!(tree.frames.len() >= 2);
    assert!(report.token_stats.reduction_percent > 0.0);
}

#[test]
fn real_rustc_tokio_style_future_not_send() {
    let json = run_rustc_json(
        r#"
use std::rc::Rc;
fn spawn<F: std::future::Future + Send>(_: F) {}
async fn work() {}
pub fn bad_send() {
    spawn(async {
        let rc = Rc::new(1);
        work().await;
        drop(rc);
    });
}
"#,
    );

    let report = analyze_json_str(&json, &AnalyzeOptions::default());
    assert_eq!(report.total_errors, 1);
    let d = &report.diagnostics[0];
    assert_eq!(d.category, DiagnosticCategory::AsyncSend);
    assert!(d.root_cause.contains("rc"));
    assert!(d.root_cause.contains("Rc<i32>"));
    assert!(d.borrow_timeline.is_some());
    assert_eq!(d.fixes[0].rank, 1);
    assert!(d.fixes[0].summary.contains(".await"));
    assert_eq!(
        d.framework_insight.as_ref().map(|i| i.framework.as_str()),
        Some("tokio")
    );
}

#[test]
fn real_rustc_nested_send_sync_groups_into_single_root_cause() {
    let json = run_rustc_json(
        r#"
trait Service {}
struct SvcA<T>(T);
struct Wrapper<S>(S);
impl<T: Send + Sync + Clone> Service for SvcA<T> {}
impl<S: Service> Service for Wrapper<S> {}
fn serve<S: Service>(_: S) {}
struct BadState(std::rc::Rc<i32>);
pub fn run() { serve(Wrapper(SvcA(BadState(std::rc::Rc::new(1))))); }
"#,
    );

    let report = analyze_json_str(&json, &AnalyzeOptions::default());
    assert_eq!(report.total_errors, 3);
    // BadState: Clone + (BadState/Rc<i32>: Send + Sync merged) => 2 groups!
    assert_eq!(report.group_count, 2);
    assert!(report.groups.iter().any(|g| g.count == 2));
}

#[test]
fn real_rustc_borrow_move_and_lifetime_timelines() {
    let cases = [
        (
            r#"pub fn bad(v: &mut Vec<i32>) { let f = &v[0]; v.push(1); let _ = f; }"#,
            DiagnosticCategory::BorrowConflict,
            "E0502",
        ),
        (
            r#"pub fn bad(v: &mut Vec<i32>) { let a = &mut v[0]; let b = &mut v[1]; *a += *b; }"#,
            DiagnosticCategory::BorrowConflict,
            "E0499",
        ),
        (
            r#"pub fn bad(s: String) { let t = s; println!("{} {}", t, s); }"#,
            DiagnosticCategory::OwnershipMove,
            "E0382",
        ),
        (
            r#"pub fn bad() -> usize { let r; { let x = String::from("hi"); r = x.as_str(); } r.len() }"#,
            DiagnosticCategory::Lifetime,
            "E0597",
        ),
        (
            r#"pub fn bad() -> &'static str { let s = String::from("local"); s.as_str() }"#,
            DiagnosticCategory::Lifetime,
            "E0515",
        ),
        (
            r#"pub fn bad(s: &str) { std::thread::spawn(move || { println!("{}", s); }); }"#,
            DiagnosticCategory::Lifetime,
            "E0521",
        ),
        (
            r#"pub fn bad<T>(x: T) { x.clone(); }"#,
            DiagnosticCategory::TraitBound,
            "E0599",
        ),
    ];

    for (src, expected_cat, expected_code) in cases {
        let json = run_rustc_json(src);
        let report = analyze_json_str(&json, &AnalyzeOptions::default());
        assert!(
            report.total_errors >= 1,
            "expected error for {expected_code}, got 0"
        );
        let d = &report.diagnostics[0];
        assert_eq!(
            d.category, expected_cat,
            "category mismatch for {expected_code}"
        );
        assert_eq!(d.code.as_deref(), Some(expected_code));
        assert!(!d.fixes.is_empty());
        if matches!(
            expected_cat,
            DiagnosticCategory::BorrowConflict
                | DiagnosticCategory::OwnershipMove
                | DiagnosticCategory::Lifetime
        ) {
            assert!(
                d.borrow_timeline.is_some(),
                "expected timeline for {expected_code}"
            );
        }
    }
}

#[test]
fn cli_end_to_end_on_real_cargo_projects() {
    let bin = env!("CARGO_BIN_EXE_cargo-trait-xray");
    let tmp = TempDir::new().unwrap();

    // 1. Clean crate
    let clean_dir = tmp.path().join("clean_app");
    fs::create_dir_all(clean_dir.join("src")).unwrap();
    fs::write(
        clean_dir.join("Cargo.toml"),
        "[package]\nname = \"clean_app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(clean_dir.join("src/lib.rs"), "pub fn ok() -> i32 { 42 }\n").unwrap();

    let clean_out = Command::new(bin)
        .args(["trait-xray", "--cli", "--fail-on-error", "--manifest-path"])
        .arg(clean_dir.join("Cargo.toml"))
        .output()
        .unwrap();
    assert!(clean_out.status.success());
    let stdout = String::from_utf8_lossy(&clean_out.stdout);
    assert!(stdout.contains("0 errors"));

    // 2. Broken crate
    let broken_dir = tmp.path().join("broken_app");
    fs::create_dir_all(broken_dir.join("src")).unwrap();
    fs::write(
        broken_dir.join("Cargo.toml"),
        "[package]\nname = \"broken_app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(
        broken_dir.join("src/lib.rs"),
        "pub fn bad(v: &mut Vec<i32>) {\n    let first = &v[0];\n    v.push(1);\n    let _ = first;\n}\n",
    )
    .unwrap();

    // --fail-on-error exits non-zero and --format json emits valid schema
    let json_out = Command::new(bin)
        .args([
            "--cli",
            "--format",
            "json",
            "--fail-on-error",
            "--manifest-path",
        ])
        .arg(broken_dir.join("Cargo.toml"))
        .output()
        .unwrap();
    assert!(!json_out.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
    assert_eq!(parsed["schema_version"], "0.2.0");
    assert_eq!(parsed["total_errors"], 1);
    assert_eq!(parsed["diagnostics"][0]["code"], "E0502");

    // --format compact & markdown
    let compact_out = Command::new(bin)
        .args(["--format", "compact", "--manifest-path"])
        .arg(broken_dir.join("Cargo.toml"))
        .output()
        .unwrap();
    assert!(compact_out.status.success());
    assert!(String::from_utf8_lossy(&compact_out.stdout).contains("[BORROW]"));

    let md_out = Command::new(bin)
        .args(["--format", "markdown", "--manifest-path"])
        .arg(broken_dir.join("Cargo.toml"))
        .output()
        .unwrap();
    assert!(md_out.status.success());
    assert!(String::from_utf8_lossy(&md_out.stdout).contains("## cargo-trait-xray Report"));

    // --from-json & --stdin
    let json_file = tmp.path().join("err.json");
    let raw_json =
        run_rustc_json(r#"pub fn bad(s: String) { let t = s; println!("{} {}", t, s); }"#);
    fs::write(&json_file, &raw_json).unwrap();

    let from_file = Command::new(bin)
        .args(["--from-json"])
        .arg(&json_file)
        .args(["--format", "compact"])
        .output()
        .unwrap();
    assert!(from_file.status.success());
    assert!(String::from_utf8_lossy(&from_file.stdout).contains("[MOVE]"));

    let mut stdin_child = Command::new(bin)
        .args(["--stdin", "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    stdin_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(raw_json.as_bytes())
        .unwrap();
    let stdin_out = stdin_child.wait_with_output().unwrap();
    assert!(stdin_out.status.success());
    let stdin_val: serde_json::Value = serde_json::from_slice(&stdin_out.stdout).unwrap();
    assert_eq!(stdin_val["diagnostics"][0]["code"], "E0382");
}
