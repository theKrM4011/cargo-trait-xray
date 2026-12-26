use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[test]
fn mcp_stdio_protocol_and_tools_work_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_cargo-trait-xray");
    let mut child = Command::new(bin)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("mcp server should start");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let mut send = |val: Value| -> Option<Value> {
        let has_id = val.get("id").is_some();
        writeln!(stdin, "{}", serde_json::to_string(&val).unwrap()).unwrap();
        stdin.flush().unwrap();
        if !has_id {
            return None;
        }
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        assert!(!line.is_empty(), "expected JSON-RPC response line");
        Some(serde_json::from_str(&line).expect("stdout must be valid JSON-RPC"))
    };

    // 1. initialize
    let init = send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2024-11-05" }
    }))
    .unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "cargo-trait-xray");
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");

    // 2. notification (no response)
    assert!(
        send(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .is_none()
    );

    // 3. ping
    let ping = send(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).unwrap();
    assert_eq!(ping["id"], 2);
    assert!(ping.get("error").is_none());

    // 4. tools/list
    let tools = send(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" })).unwrap();
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"analyze_workspace"));
    assert!(names.contains(&"analyze_rustc_json"));
    assert!(names.contains(&"explain_diagnostic"));
    assert!(names.contains(&"get_fix_strategies"));

    // 5. tools/call -> analyze_rustc_json
    let sample_json = r#"{"$message_type":"diagnostic","message":"future cannot be sent between threads safely","code":null,"level":"error","spans":[{"file_name":"src/main.rs","line_start":6,"line_end":10,"column_start":5,"column_end":7,"is_primary":true,"text":[],"label":"future created by async block is not `Send`"}],"children":[{"message":"future is not `Send` as this value is used across an await","level":"note","spans":[{"file_name":"src/main.rs","line_start":8,"line_end":8,"column_start":9,"column_end":21,"is_primary":true,"label":"await occurs here, with `rc` maybe used later"},{"file_name":"src/main.rs","line_start":7,"line_end":7,"column_start":13,"column_end":15,"is_primary":false,"label":"has type `Rc<i32>` which is not `Send`"}],"children":[]}]}"#;

    let analyze = send(json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "analyze_rustc_json",
            "arguments": { "json_lines": sample_json }
        }
    }))
    .unwrap();
    assert_eq!(analyze["result"]["isError"], false);
    assert_eq!(analyze["result"]["structuredContent"]["total_errors"], 1);
    assert_eq!(
        analyze["result"]["structuredContent"]["diagnostics"][0]["category"],
        "async_send"
    );

    // 6. tools/call -> explain_diagnostic
    let explain = send(json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": {
            "name": "explain_diagnostic",
            "arguments": { "json_lines": sample_json, "diagnostic_id": "D001" }
        }
    }))
    .unwrap();
    assert_eq!(explain["result"]["isError"], false);
    assert!(explain["result"]["structuredContent"]["obligation_tree"].is_object());

    // 7. tools/call -> get_fix_strategies
    let fixes = send(json!({
        "jsonrpc": "2.0",
        "id": 6,
        "method": "tools/call",
        "params": {
            "name": "get_fix_strategies",
            "arguments": { "json_lines": sample_json, "diagnostic_id": "D001" }
        }
    }))
    .unwrap();
    assert_eq!(fixes["result"]["isError"], false);
    assert_eq!(fixes["result"]["structuredContent"]["fixes"][0]["rank"], 1);

    // 8. unknown method -> -32601
    let err = send(json!({ "jsonrpc": "2.0", "id": 7, "method": "nope/unknown" })).unwrap();
    assert_eq!(err["error"]["code"], -32601);

    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
}
