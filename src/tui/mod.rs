pub mod state;
pub mod ui;

use std::io;
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

use crate::analyze::CategoryFilter;
use crate::model::XrayReport;
use crate::tui::state::{KeyAction, TuiState};

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen);
    }
}

pub fn run_tui<F>(
    initial_report: XrayReport,
    initial_filter: CategoryFilter,
    grouped: bool,
    mut rerun_fn: F,
) -> io::Result<()>
where
    F: FnMut() -> Result<XrayReport, String>,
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

    loop {
        terminal.draw(|frame| ui::draw(frame, &state))?;

        if event::poll(Duration::from_millis(200))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            match state.handle_key_event(key) {
                KeyAction::Quit => break,
                KeyAction::Rerun => {
                    state.status_message = Some("Re-running cargo check...".to_owned());
                    terminal.draw(|frame| ui::draw(frame, &state))?;
                    match rerun_fn() {
                        Ok(new_report) => {
                            let count = new_report.total_errors;
                            state.replace_report(new_report);
                            state.status_message = Some(format!("Refreshed: {count} error(s)"));
                        }
                        Err(err) => {
                            state.status_message = Some(format!("Rerun failed: {err}"));
                        }
                    }
                }
                KeyAction::None => {}
            }
        }
    }

    Ok(())
}
