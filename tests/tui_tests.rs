use cargo_trait_xray::analyze::{AnalyzeOptions, CategoryFilter, analyze_json_str};
use cargo_trait_xray::tui::state::{ActivePane, DetailTab, KeyAction, TuiState};
use cargo_trait_xray::tui::ui::draw;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn sample_report() -> cargo_trait_xray::model::XrayReport {
    let ndjson = [
        r#"{"$message_type":"diagnostic","message":"the trait bound `NoClone: Clone` is not satisfied","code":{"code":"E0277"},"level":"error","spans":[{"file_name":"src/app.rs","line_start":12,"line_end":12,"column_start":5,"column_end":18,"is_primary":true,"text":[{"text":"route(handler)"}],"label":"the trait `Clone` is not implemented for `NoClone`"}],"children":[{"message":"required for `State<NoClone>` to implement `Extractor`","level":"note","spans":[{"file_name":"src/app.rs","line_start":4,"line_end":4,"column_start":1,"column_end":10,"is_primary":true,"label":"unsatisfied trait bound introduced here"}],"children":[]}],"rendered":"error[E0277]: the trait bound `NoClone: Clone` is not satisfied\n  --> src/app.rs:12:5\n"}"#,
        r#"{"$message_type":"diagnostic","message":"cannot borrow `*v` as mutable because it is also borrowed as immutable","code":{"code":"E0502"},"level":"error","spans":[{"file_name":"src/vec.rs","line_start":4,"line_end":4,"column_start":5,"column_end":15,"is_primary":true,"text":[{"text":"    v.push(42);"}],"label":"mutable borrow occurs here"},{"file_name":"src/vec.rs","line_start":3,"line_end":3,"column_start":18,"column_end":19,"is_primary":false,"text":[{"text":"    let first = &v[0];"}],"label":"immutable borrow occurs here"},{"file_name":"src/vec.rs","line_start":5,"line_end":5,"column_start":13,"column_end":18,"is_primary":false,"text":[{"text":"    let _ = first;"}],"label":"immutable borrow later used here"}],"children":[],"rendered":"error[E0502]: cannot borrow `*v` as mutable\n  --> src/vec.rs:4:5\n"}"#,
    ]
    .join("\n");

    analyze_json_str(&ndjson, &AnalyzeOptions::default())
}

fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn tui_renders_wide_and_narrow_layouts_and_handles_keys() {
    let report = sample_report();
    let mut state = TuiState::new(report, CategoryFilter::All, true);

    let mut wide = Terminal::new(TestBackend::new(120, 40)).unwrap();
    wide.draw(|f| draw(f, &state)).unwrap();
    let screen = buffer_text(&wide);
    assert!(screen.contains("cargo-trait-xray v0.2.0"));
    assert!(screen.contains("Errors: 2"));
    assert!(screen.contains("Root & Fixes"));

    // Switch to Obligation Tree tab and verify content
    state.handle_key_event(key(KeyCode::Char('2')));
    assert_eq!(state.detail_tab, DetailTab::ObligationTree);
    wide.draw(|f| draw(f, &state)).unwrap();
    let tree_screen = buffer_text(&wide);
    assert!(tree_screen.contains("Extractor"));

    // Frame jumping via [ / ] inside Obligation Tree
    state.handle_key_event(key(KeyCode::Char(']')));
    assert!(state.selected_frame_index <= 1);
    state.handle_key_event(key(KeyCode::Char('[')));
    assert_eq!(state.selected_frame_index, 0);

    // Editor & clipboard key actions
    assert_eq!(
        state.handle_key_event(key(KeyCode::Char('o'))),
        KeyAction::OpenEditor
    );
    assert_eq!(
        state.handle_key_event(key(KeyCode::Char('y'))),
        KeyAction::CopySummary
    );

    // Collapse tree node via Space
    state.handle_key_event(key(KeyCode::Char(' ')));
    wide.draw(|f| draw(f, &state)).unwrap();
    assert!(buffer_text(&wide).contains("collapsed"));

    // Move to second diagnostic (E0502) and verify borrow timeline
    state.handle_key_event(key(KeyCode::Char('j')));
    state.handle_key_event(key(KeyCode::Char('1')));
    wide.draw(|f| draw(f, &state)).unwrap();
    let borrow_screen = buffer_text(&wide);
    assert!(borrow_screen.contains("v.push(42)"));

    // Raw rustc tab
    state.handle_key_event(key(KeyCode::Char('3')));
    wide.draw(|f| draw(f, &state)).unwrap();
    assert!(buffer_text(&wide).contains("error[E0502]"));

    // Help modal toggle
    state.handle_key_event(key(KeyCode::Char('?')));
    assert!(state.show_help);
    wide.draw(|f| draw(f, &state)).unwrap();
    assert!(buffer_text(&wide).contains("Keybindings"));
    state.handle_key_event(key(KeyCode::Esc));
    assert!(!state.show_help);

    // Search mode filtering
    state.handle_key_event(key(KeyCode::Char('/')));
    for ch in "noclone".chars() {
        state.handle_key_event(key(KeyCode::Char(ch)));
    }
    state.handle_key_event(key(KeyCode::Enter));
    assert_eq!(state.visible_count(), 1);
    state.handle_key_event(key(KeyCode::Esc));
    assert_eq!(state.visible_count(), 2);

    // Pane cycle and narrow layout (80x24)
    state.handle_key_event(key(KeyCode::Tab));
    assert_eq!(state.active_pane, ActivePane::Source);
    let mut narrow = Terminal::new(TestBackend::new(80, 24)).unwrap();
    narrow.draw(|f| draw(f, &state)).unwrap();
    assert!(buffer_text(&narrow).contains("cargo-trait-xray"));

    // Quit action
    assert_eq!(
        state.handle_key_event(key(KeyCode::Char('q'))),
        KeyAction::Quit
    );
}
