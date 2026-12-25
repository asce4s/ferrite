mod app;
mod auth;
mod event;
mod power;
mod state;
mod ui;
mod util;
mod widgets;

use crate::app::AppState;
use crate::event::{Action, handle_event};
use crate::state::{FerriteState, load_state, save_state, state_path};
use crate::ui::render;
use crate::util::{get_login_users, read_sessions};
use color_eyre::Result;
use ratatui::crossterm::event as term_event;
use ratatui::{DefaultTerminal, Terminal, backend::Backend};
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use std::io::{Write, stdout};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::time::{Duration, Instant};

fn main() -> Result<()> {
    color_eyre::install()?;

    // The password passes through this process. Keep it out of crash dumps, and
    // keep other programs of the same user from reading it.
    let _ = set_dumpable_behavior(DumpableBehavior::NotDumpable);

    let sessions = read_sessions();
    // From here on, a problem is shown on the login screen. Exiting would only
    // make greetd restart the greeter until systemd gives up on it.
    let (users, notice) =
        match get_login_users(Path::new("/etc/passwd"), Path::new("/etc/login.defs")) {
            Ok(users) => (users, None),
            Err(e) => (Vec::new(), Some(format!("Cannot read the user list: {e}"))),
        };
    let state = load_state(state_path());
    let hostname = hostname::get()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut app_state = AppState::new(sessions, users, hostname, state);
    app_state.notice = notice;

    // Full VT reset before ratatui takes over, clearing any boot/service output.
    print!("\x1bc");
    let _ = stdout().flush();

    let terminal = ratatui::init();
    let result = run(terminal, &mut app_state);

    ratatui::restore();
    result
}

// systemd, the kernel and others can write straight to the console, over the
// login screen, and ratatui cannot see that. So the whole screen is written again
// every so often: quickly while the computer starts, then once a second.
const BOOT_WINDOW: Duration = Duration::from_secs(30);
const BOOT_REPAINT_INTERVAL: Duration = Duration::from_millis(250);
const REPAINT_INTERVAL: Duration = Duration::from_secs(1);

// How often to look for news from a running login.
const LOGIN_POLL_INTERVAL: Duration = Duration::from_millis(50);

fn run(mut terminal: DefaultTerminal, app_state: &mut AppState) -> Result<()> {
    let started = Instant::now();
    let mut last_repaint = started;

    loop {
        if app_state.poll() {
            remember_login(app_state);
            return Ok(());
        }

        let interval = if started.elapsed() < BOOT_WINDOW {
            BOOT_REPAINT_INTERVAL
        } else {
            REPAINT_INTERVAL
        };
        if last_repaint.elapsed() >= interval {
            write_every_cell_next(&mut terminal);
            last_repaint = Instant::now();
        }
        terminal.draw(|f| render(f, app_state))?;

        let mut wait = interval.saturating_sub(last_repaint.elapsed());
        if app_state.is_busy() {
            wait = wait.min(LOGIN_POLL_INTERVAL);
        }
        if !term_event::poll(wait)? {
            continue;
        }

        match handle_event(&term_event::read()?, app_state)? {
            Action::Quit => return Ok(()),
            Action::Continue => {}
        }
    }
}

/// Make the next draw write the whole screen, not only what changed.
///
/// `Terminal::clear` would do it too, but it blanks the screen first, which
/// flickers. This only makes ratatui forget what it drew last. Every cell of the
/// login screen has a background colour, so every cell is written again.
fn write_every_cell_next<B: Backend>(terminal: &mut Terminal<B>) {
    terminal.swap_buffers();
}

fn remember_login(app_state: &AppState) {
    let state = FerriteState {
        last_user: app_state.selected_user(),
        last_session: app_state.session.selected().map(|s| s.name.clone()),
        last_session_file: app_state.session.selected().map(|s| s.path.clone()),
        version: 1,
    };
    if let Err(e) = save_state(&state, state_path()) {
        log_warning(&format!(
            "cannot remember this login in {}: {e}",
            state_path().display()
        ));
    }
}

/// Write to the system log. The terminal belongs to the login screen, so nobody
/// would see a message there.
fn log_warning(message: &str) {
    // 36 is "warning" from a system service. Without a system log there is
    // nowhere left to report to.
    let _ = UnixDatagram::unbound()
        .and_then(|log| log.send_to(format!("<36>ferrite: {message}").as_bytes(), "/dev/log"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Cell;

    #[test]
    fn a_repaint_removes_text_that_something_else_wrote() {
        let mut app_state = AppState::new(vec![], vec![], "host".into(), FerriteState::default());
        let mut terminal = Terminal::new(TestBackend::new(80, 25)).unwrap();
        terminal.draw(|f| render(f, &mut app_state)).unwrap();
        let clean = terminal.backend().buffer().clone();

        let junk = Cell::new("X");
        let cells = (0..25).flat_map(|y| (0..80).map(move |x| (x, y)));
        terminal
            .backend_mut()
            .draw(cells.map(|(x, y)| (x, y, &junk)))
            .unwrap();

        // An ordinary draw cannot tell that the screen has changed.
        terminal.draw(|f| render(f, &mut app_state)).unwrap();
        assert_ne!(terminal.backend().buffer(), &clean);

        write_every_cell_next(&mut terminal);
        terminal.draw(|f| render(f, &mut app_state)).unwrap();
        terminal.backend().assert_buffer(&clean);
    }
}
