pub mod state;
pub mod ui;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

use crate::analyze::CategoryFilter;
use crate::clipboard::{copy_to_clipboard, format_diagnostic_for_clipboard};
use crate::editor::open_in_editor;
use crate::model::XrayReport;
use crate::runner::snapshot_watch_mtimes;
use crate::tui::state::{KeyAction, TuiState};

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen);
    }
}

enum BgMessage {
    FileChanged,
    RefreshDone(Result<XrayReport, String>),
}

pub fn run_tui<F>(
    initial_report: XrayReport,
    initial_filter: CategoryFilter,
    grouped: bool,
    workspace_root: Option<PathBuf>,
    watch_root: Option<PathBuf>,
    mut rerun_fn: F,
) -> io::Result<()>
where
    F: FnMut() -> Result<XrayReport, String> + Send + 'static,
{
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen);
        prev_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let _guard = TerminalGuard;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    let mut state = TuiState::new(initial_report, initial_filter, grouped);
    if workspace_root.is_some() {
        state.workspace_root = workspace_root;
    }
    state.watch_enabled = watch_root.is_some();

    let (tx, rx) = mpsc::channel::<BgMessage>();
    let (refresh_req_tx, refresh_req_rx) = mpsc::channel::<()>();

    // Background refresh worker so cargo check never freezes keyboard navigation.
    let worker_tx = tx.clone();
    thread::spawn(move || {
        while refresh_req_rx.recv().is_ok() {
            // Coalesce bursty events
            while refresh_req_rx.try_recv().is_ok() {}
            let result = rerun_fn();
            if worker_tx.send(BgMessage::RefreshDone(result)).is_err() {
                break;
            }
        }
    });

    // Optional live file watcher thread for --watch in TUI mode.
    if let Some(root) = watch_root {
        let watch_tx = tx;
        thread::spawn(move || {
            let mut prev = snapshot_watch_mtimes(&root);
            loop {
                thread::sleep(Duration::from_millis(500));
                let current = snapshot_watch_mtimes(&root);
                if current != prev {
                    prev = current;
                    if watch_tx.send(BgMessage::FileChanged).is_err() {
                        break;
                    }
                }
            }
        });
    }

    loop {
        while let Ok(msg) = rx.try_recv() {
            match msg {
                BgMessage::FileChanged => {
                    if !state.is_refreshing {
                        state.is_refreshing = true;
                        state.status_message =
                            Some("File change detected — re-checking...".to_owned());
                        let _ = refresh_req_tx.send(());
                    }
                }
                BgMessage::RefreshDone(Ok(new_report)) => {
                    state.is_refreshing = false;
                    let count = new_report.total_errors;
                    state.replace_report(new_report);
                    state.status_message = Some(format!("Refreshed: {count} error(s)"));
                }
                BgMessage::RefreshDone(Err(err)) => {
                    state.is_refreshing = false;
                    state.status_message = Some(format!("Rerun failed: {err}"));
                }
            }
        }

        terminal.draw(|frame| ui::draw(frame, &state))?;

        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            match state.handle_key_event(key) {
                KeyAction::Quit => break,
                KeyAction::Rerun => {
                    if !state.is_refreshing {
                        state.is_refreshing = true;
                        state.status_message = Some("Re-running cargo...".to_owned());
                        let _ = refresh_req_tx.send(());
                    }
                }
                KeyAction::CopySummary => {
                    if let Some(diag) = state.selected_diagnostic() {
                        let md = format_diagnostic_for_clipboard(diag);
                        match copy_to_clipboard(&md) {
                            Ok(backend_name) => {
                                state.status_message =
                                    Some(format!("Copied summary via {backend_name}"));
                            }
                            Err(err) => {
                                state.status_message = Some(format!("Copy failed: {err}"));
                            }
                        }
                    }
                }
                KeyAction::OpenEditor => {
                    if let Some((loc, _)) = state.active_source_target() {
                        let path = resolve_editor_path(&loc.file, state.workspace_root.as_deref());
                        let _ = disable_raw_mode();
                        let _ = execute!(io::stdout(), LeaveAlternateScreen);
                        let result = open_in_editor(&path, loc.line_start, loc.column_start);
                        let _ = execute!(io::stdout(), EnterAlternateScreen);
                        let _ = enable_raw_mode();
                        let _ = terminal.clear();
                        state.status_message = Some(match result {
                            Ok(msg) => msg,
                            Err(err) => err,
                        });
                    }
                }
                KeyAction::None => {}
            }
        }
    }

    Ok(())
}

fn resolve_editor_path(file: &str, workspace_root: Option<&Path>) -> PathBuf {
    let p = Path::new(file);
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(root) = workspace_root {
        root.join(p)
    } else {
        p.to_path_buf()
    }
}
