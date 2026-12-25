use crate::app::{AppState, AuthState};
use crate::auth::AuthError;
use crate::widgets::widget::InputField;
use ratatui::widgets::Padding;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{Block, BorderType, Paragraph, TitlePosition, Widget, Wrap},
};

/// Enough for PAM's longer messages without squeezing the login box.
const MAX_FOOTER_LINES: u16 = 5;

pub fn render(frame: &mut Frame, app_state: &mut AppState) {
    let fg_color = Color::White;
    let bg_color = Color::Black;

    let (footer_color, footer_text) = footer(app_state);
    // Two for the border, two for the margin and four for the padding.
    let footer_width = frame.area().width.saturating_sub(8);
    let footer_lines = wrapped_height(&footer_text, footer_width).clamp(1, MAX_FOOTER_LINES);

    let [header_area, content_area, footer_area] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(footer_lines + 2),
    ])
    .margin(1)
    .areas(frame.area());

    frame.render_widget(
        Block::default().style(Style::default().bg(bg_color)),
        frame.area(),
    );

    Block::bordered()
        .border_type(BorderType::Plain)
        .fg(fg_color)
        .render(content_area, frame.buffer_mut());

    Paragraph::new("F1 - Shutdown | F2 - Reboot")
        .block(
            Block::bordered()
                .border_type(BorderType::Plain)
                .padding(Padding::symmetric(2, 0))
                .fg(fg_color),
        )
        .render(header_area, frame.buffer_mut());

    Paragraph::new(footer_text)
        .wrap(Wrap { trim: true })
        .block(
            Block::bordered()
                .border_type(BorderType::Plain)
                .padding(Padding::symmetric(2, 0))
                .fg(footer_color),
        )
        .render(footer_area, frame.buffer_mut());

    let main_block = centered_rect(55, 13, content_area);

    let [session_area, username_area, password_area] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Length(3),
    ])
    .margin(2)
    .areas(main_block);

    Block::bordered()
        .border_type(BorderType::Double)
        .fg(fg_color)
        .title(title(&app_state.auth_state))
        .title_position(TitlePosition::Top)
        .title_alignment(Alignment::Center)
        .render(main_block, frame.buffer_mut());

    app_state
        .username
        .render(frame, &app_state.focus_index, username_area);
    if let Some(name) = app_state.typed_user() {
        // Border, arrow, then the text.
        let name = Line::raw(name.as_str()).width();
        let end = 3 + "Other user: ".len() + name;
        let end = u16::try_from(end).unwrap_or(u16::MAX);
        let last = username_area.width.saturating_sub(4);
        frame.set_cursor_position((username_area.x + end.min(last), username_area.y + 1));
    }
    app_state
        .password
        .render(frame, &app_state.focus_index, password_area);
    app_state
        .session
        .render(frame, &app_state.focus_index, session_area);
}

fn title(auth_state: &AuthState) -> &'static str {
    match auth_state {
        AuthState::None | AuthState::Prompt { .. } => "Authenticate",
        AuthState::Authenticating => "Authenticating (Esc to cancel)",
        AuthState::Cancelling => "Cancelling",
        AuthState::Failed(AuthError::AuthFailed(_)) => "Authentication Failed",
        AuthState::Failed(_) => "Login Failed",
    }
}

/// The footer shows the host name unless there is something to tell.
fn footer(app_state: &AppState) -> (Color, String) {
    if let Some(question) = app_state.power.question() {
        return (Color::Yellow, question);
    }

    let mut lines = app_state.messages.clone();
    let mut color = Color::Yellow;

    match &app_state.auth_state {
        AuthState::Failed(error) => {
            color = Color::Red;
            // "Wrong password" would be misleading under "The account is locked".
            if lines.is_empty() || !error.is_wrong_password() {
                lines.push(error.to_string());
            }
        }
        // The password field has the question as its title, where a long one is cut off.
        AuthState::Prompt { question } if question.chars().count() > 40 => {
            lines.push(question.clone());
        }
        AuthState::Cancelling => {
            lines.push("Waiting for the system to stop this login.".to_string());
        }
        AuthState::None | AuthState::Authenticating | AuthState::Prompt { .. } => {}
    }
    if let Some(notice) = &app_state.notice {
        color = Color::Red;
        lines.push(notice.clone());
    }

    if lines.is_empty() {
        (Color::White, app_state.hostname.clone())
    } else {
        (color, lines.join("\n"))
    }
}

/// How many rows `text` takes when words are wrapped at `width`.
fn wrapped_height(text: &str, width: u16) -> u16 {
    let width = usize::from(width.max(1));
    let rows: usize = text
        .lines()
        .map(|line| {
            let (mut rows, mut used) = (1, 0);
            for word in line.split_whitespace() {
                let word = Line::raw(word).width();
                if used > 0 && used + 1 + word > width {
                    rows += 1;
                    used = 0;
                }
                used += word + usize::from(used > 0);
                rows += used.saturating_sub(1) / width;
                used = if used > width {
                    (used - 1) % width + 1
                } else {
                    used
                };
            }
            rows
        })
        .sum();
    rows.try_into().unwrap_or(u16::MAX)
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    // Calculate vertical centering
    let vertical_margin = area.height.saturating_sub(height) / 2;
    let vertical_layout = Layout::vertical([
        Constraint::Length(vertical_margin),
        Constraint::Length(height),
        Constraint::Length(vertical_margin),
    ])
    .split(area);

    // Calculate horizontal centering
    let horizontal_margin = area.width.saturating_sub(width) / 2;
    let horizontal_layout = Layout::horizontal([
        Constraint::Length(horizontal_margin),
        Constraint::Length(width),
        Constraint::Length(horizontal_margin),
    ])
    .split(vertical_layout[1]);

    horizontal_layout[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::FerriteState;
    use crate::util::Session;
    use ratatui::{Terminal, backend::TestBackend};

    fn app() -> AppState {
        AppState::new(
            vec![Session {
                name: "Sway".to_string(),
                exec: vec!["sway".to_string()],
                ..Session::default()
            }],
            vec!["alice".to_string()],
            "myhost".to_string(),
            FerriteState::default(),
        )
    }

    fn screen(app_state: &mut AppState, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| render(f, app_state)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn the_login_form_and_host_name_are_shown() {
        let screen = screen(&mut app(), 80, 25);
        for text in ["Sway", "alice", "Password", "myhost"] {
            assert!(screen.contains(text), "{text} is missing:\n{screen}");
        }
    }

    #[test]
    fn a_long_refusal_is_wrapped_and_not_cut_off() {
        let mut app_state = app();
        app_state.messages = vec![
            "The account is locked due to 3 failed logins.".to_string(),
            "Your administrator can unlock it, or you can wait ten minutes and then try once more."
                .to_string(),
        ];
        app_state.auth_state =
            AuthState::Failed(AuthError::AuthFailed("pam_authenticate: AUTH_ERR".into()));
        let screen = screen(&mut app_state, 80, 25);
        for text in ["Authentication Failed", "3 failed logins", "once more."] {
            assert!(screen.contains(text), "{text} is missing:\n{screen}");
        }
        assert!(!screen.contains("Wrong user name"));
    }

    #[test]
    fn a_tiny_screen_does_not_crash() {
        for (width, height) in [(1, 1), (10, 5), (20, 10), (40, 12)] {
            screen(&mut app(), width, height);
        }
    }

    #[test]
    fn wrapped_height_counts_rows() {
        assert_eq!(wrapped_height("one two", 10), 1);
        assert_eq!(wrapped_height("one two", 6), 2);
        assert_eq!(wrapped_height("one\ntwo", 10), 2);
        assert_eq!(wrapped_height("abcdefghij", 5), 2);
    }
}
