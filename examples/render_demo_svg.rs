use std::fmt::Write;
use std::fs;

use cargo_trait_xray::analyze::{AnalyzeOptions, CategoryFilter, analyze_json_str};
use cargo_trait_xray::tui::state::TuiState;
use cargo_trait_xray::tui::ui::draw;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::{Color, Modifier};

fn main() {
    let ndjson = [
        r#"{"$message_type":"diagnostic","message":"the trait bound `Json<Payload>: FromRequestParts<AppState>` is not satisfied","code":{"code":"E0277"},"level":"error","spans":[{"file_name":"src/routes.rs","line_start":14,"line_end":14,"column_start":12,"column_end":26,"is_primary":true,"text":[{"text":"    .route(\"/items\", post(create_item))"}],"label":"the trait `FromRequestParts<AppState>` is not implemented for `Json<Payload>`"}],"children":[{"message":"required for `fn(Json<Payload>, State<AppState>)` to implement `axum::handler::Handler<_, _>`","level":"note","spans":[{"file_name":"src/routes.rs","line_start":8,"line_end":8,"column_start":1,"column_end":38,"is_primary":true,"text":[{"text":"async fn create_item(Json(p): Json<Payload>, State(s): State<AppState>)"}],"label":"unsatisfied trait bound introduced here"}],"children":[]},{"message":"2 redundant requirements hidden","level":"note","spans":[],"children":[]}],"rendered":"error[E0277]: the trait bound `Json<Payload>: FromRequestParts<AppState>` is not satisfied\n  --> src/routes.rs:14:12\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n"}"#,
        r#"{"$message_type":"diagnostic","message":"cannot borrow `*v` as mutable because it is also borrowed as immutable","code":{"code":"E0502"},"level":"error","spans":[{"file_name":"src/vec.rs","line_start":3,"line_end":3,"column_start":17,"column_end":22,"is_primary":false,"text":[{"text":"    let first = &v[0];"}],"label":"immutable borrow occurs here"},{"file_name":"src/vec.rs","line_start":4,"line_end":4,"column_start":5,"column_end":15,"is_primary":true,"text":[{"text":"    v.push(42);"}],"label":"mutable borrow occurs here"},{"file_name":"src/vec.rs","line_start":5,"line_end":5,"column_start":13,"column_end":18,"is_primary":false,"text":[{"text":"    let _ = first;"}],"label":"immutable borrow later used here"}],"children":[],"rendered":"error[E0502]: cannot borrow `*v` as mutable\n  --> src/vec.rs:4:5\n\n\n\n\n\n\n\n\n"}"#,
        r#"{"$message_type":"diagnostic","message":"future cannot be sent between threads safely","code":null,"level":"error","spans":[{"file_name":"src/worker.rs","line_start":9,"line_end":14,"column_start":5,"column_end":7,"is_primary":true,"text":[{"text":"    tokio::spawn(async move {"}],"label":"future created by async block is not `Send`"}],"children":[{"message":"within `{async block}`, the trait `Send` is not implemented for `std::sync::MutexGuard<'_, State>`","level":"help","spans":[],"children":[]},{"message":"future is not `Send` as this value is used across an await","level":"note","spans":[{"file_name":"src/worker.rs","line_start":11,"line_end":11,"column_start":9,"column_end":22,"is_primary":true,"text":[{"text":"        flush().await;"}],"label":"await occurs here, with `guard` maybe used later"},{"file_name":"src/worker.rs","line_start":10,"line_end":10,"column_start":13,"column_end":18,"is_primary":false,"text":[{"text":"        let guard = state.lock().unwrap();"}],"label":"has type `std::sync::MutexGuard<'_, State>` which is not `Send`"}],"children":[]}],"rendered":"error: future cannot be sent between threads safely\n  --> src/worker.rs:9:5\n\n\n\n\n\n\n\n\n\n\n\n\n"}"#,
    ]
    .join("\n");

    let report = analyze_json_str(&ndjson, &AnalyzeOptions::default());
    let mut state = TuiState::new(report, CategoryFilter::All, true);
    state.watch_enabled = true;
    // Focus the E0502 borrow timeline so viewers immediately see rails + carets + Axum list item
    state.selected_index = 1;

    let width: u16 = 118;
    let height: u16 = 28;
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw(f, &state)).unwrap();

    let svg = buffer_to_svg(terminal.backend().buffer(), width, height);
    fs::create_dir_all("assets").unwrap();
    fs::write("assets/tui-demo.svg", svg).unwrap();
    println!("Wrote assets/tui-demo.svg ({width}x{height})");
}

fn color_hex(c: Color, default: &str) -> &'static str {
    match c {
        Color::Black => "#0d1117",
        Color::Red => "#ff7b72",
        Color::LightRed => "#ffa198",
        Color::Green => "#7ee787",
        Color::Yellow => "#e3b341",
        Color::Blue => "#79c0ff",
        Color::Magenta => "#d2a8ff",
        Color::Cyan => "#56d4dd",
        Color::Gray => "#c9d1d9",
        Color::DarkGray => "#6e7681",
        Color::White => "#f0f6fc",
        _ => match default {
            "#0d1117" => "#0d1117",
            _ => "#e6edf3",
        },
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn buffer_to_svg(buf: &ratatui::buffer::Buffer, width: u16, height: u16) -> String {
    let char_w = 8.4_f32;
    let line_h = 18.0_f32;
    let pad_x = 16.0_f32;
    let title_h = 34.0_f32;
    let pad_y = 14.0_f32;

    let svg_w = (width as f32 * char_w + pad_x * 2.0).ceil() as u32;
    let svg_h = (height as f32 * line_h + title_h + pad_y * 2.0).ceil() as u32;

    let mut out = String::new();
    let _ = writeln!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{svg_w}" height="{svg_h}" viewBox="0 0 {svg_w} {svg_h}">"##
    );
    let _ = writeln!(
        out,
        r##"<rect x="0" y="0" width="{svg_w}" height="{svg_h}" rx="10" fill="#0d1117" stroke="#30363d" stroke-width="1"/>"##
    );
    // Window chrome
    let _ = writeln!(
        out,
        r##"<rect x="0" y="0" width="{svg_w}" height="32" rx="10" fill="#161b22"/>"##
    );
    let _ = writeln!(
        out,
        r##"<rect x="0" y="20" width="{svg_w}" height="12" fill="#161b22"/>"##
    );
    let _ = writeln!(out, r##"<circle cx="18" cy="16" r="5.5" fill="#ff5f56"/>"##);
    let _ = writeln!(out, r##"<circle cx="36" cy="16" r="5.5" fill="#ffbd2e"/>"##);
    let _ = writeln!(out, r##"<circle cx="54" cy="16" r="5.5" fill="#27c93f"/>"##);
    let _ = writeln!(
        out,
        r##"<text x="{}" y="20" text-anchor="middle" font-family="ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace" font-size="12" fill="#8b949e">cargo trait-xray --watch</text>"##,
        svg_w / 2
    );

    let _ = writeln!(
        out,
        r##"<g font-family="ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace" font-size="13.5" xml:space="preserve">"##
    );

    // Background highlights
    for y in 0..height {
        let mut x = 0u16;
        while x < width {
            let cell = &buf[(x, y)];
            if cell.bg != Color::Reset {
                let bg = color_hex(cell.bg, "#0d1117");
                let mut end = x + 1;
                while end < width && buf[(end, y)].bg == cell.bg {
                    end += 1;
                }
                let rx = pad_x + x as f32 * char_w;
                let ry = title_h + y as f32 * line_h;
                let rw = (end - x) as f32 * char_w;
                let _ = writeln!(
                    out,
                    r##"<rect x="{rx:.1}" y="{ry:.1}" width="{rw:.1}" height="{line_h:.1}" fill="{bg}"/>"##
                );
                x = end;
            } else {
                x += 1;
            }
        }
    }

    // Text runs
    for y in 0..height {
        let mut x = 0u16;
        let ty = title_h + y as f32 * line_h + 13.5;
        while x < width {
            let cell = &buf[(x, y)];
            let fg = color_hex(cell.fg, "#e6edf3");
            let bold = cell.modifier.contains(Modifier::BOLD);
            let mut text = String::new();
            let start_x = x;
            while x < width {
                let c = &buf[(x, y)];
                let c_fg = color_hex(c.fg, "#e6edf3");
                let c_bold = c.modifier.contains(Modifier::BOLD);
                if c_fg != fg || c_bold != bold {
                    break;
                }
                text.push_str(c.symbol());
                x += 1;
            }
            if !text.trim().is_empty() {
                let tx = pad_x + start_x as f32 * char_w;
                let weight = if bold { r#" font-weight="700""# } else { "" };
                let _ = writeln!(
                    out,
                    r##"<text x="{tx:.1}" y="{ty:.1}" fill="{fg}"{weight}>{}</text>"##,
                    escape_xml(&text)
                );
            }
        }
    }

    let _ = writeln!(out, "</g>");
    let _ = writeln!(out, "</svg>");
    out
}
