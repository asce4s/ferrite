use crate::app::{AppState, AuthState};
use crate::power::PowerAction;
use crate::widgets::widget::InputField;
use ratatui::crossterm::event::{Event, KeyCode, KeyModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Continue,
    /// Only a debug build ever asks for this.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    Quit,
}
pub fn handle_event(event: &Event, app_state: &mut AppState) -> Result<Action, color_eyre::Report> {
    if let Event::Key(key) = event {
        if !matches!(key.code, KeyCode::F(1 | 2)) {
            app_state.power.forget_question();
        }
        match key.code {
            // Leaving the greeter would make greetd stop, so there is no quit key
            // on a real login screen, only when running `cargo run` by hand.
            #[cfg(debug_assertions)]
            KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(Action::Quit);
            }
            KeyCode::Esc => app_state.cancel(),
            KeyCode::F(1) => app_state.power.press(PowerAction::Shutdown),
            KeyCode::F(2) => app_state.power.press(PowerAction::Reboot),
            // Keys pressed while the system is checking are dropped, so an extra
            // Enter cannot start a second attempt.
            _ if app_state.is_busy()
                && !matches!(app_state.auth_state, AuthState::Prompt { .. }) => {}
            // Only the password field logs in, so Enter on the way there never
            // counts as a failed attempt.
            KeyCode::Enter if !app_state.is_busy() && !app_state.on_last_field() => {
                app_state.focus_next();
            }
            KeyCode::Enter => app_state.submit(),
            _ if app_state.is_busy() => {
                app_state
                    .password
                    .handle_event(app_state.focus_index, event);
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && app_state.typed_user().is_some() =>
            {
                if let Some(name) = app_state.typed_user() {
                    name.push(c);
                }
            }
            KeyCode::Backspace if app_state.typed_user().is_some() => {
                if let Some(name) = app_state.typed_user() {
                    name.pop();
                }
            }
            KeyCode::Down => app_state.focus_next(),
            KeyCode::Up => app_state.focus_prev(),

            _ => {
                app_state
                    .username
                    .handle_event(app_state.focus_index, event);

                app_state
                    .password
                    .handle_event(app_state.focus_index, event);

                app_state.session.handle_event(app_state.focus_index, event);
            }
        }
    }
    Ok(Action::Continue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthError;
    use crate::state::FerriteState;
    use crate::util::Session;
    use ratatui::crossterm::event::KeyEvent;

    fn app() -> AppState {
        let sessions = vec![Session {
            name: "Sway".to_string(),
            exec: vec!["sway".to_string()],
            ..Session::default()
        }];
        AppState::new(
            sessions,
            vec!["alice".to_string()],
            "host".to_string(),
            FerriteState::default(),
        )
    }

    fn press(app_state: &mut AppState, code: KeyCode) -> Action {
        handle_event(&Event::Key(KeyEvent::from(code)), app_state).unwrap()
    }

    #[test]
    fn esc_clears_the_password_and_error_but_never_quits() {
        let mut app_state = app();
        app_state.focus_index = 2;
        press(&mut app_state, KeyCode::Char('x'));
        app_state.auth_state = AuthState::Failed(AuthError::Connection("gone".into()));

        assert_eq!(press(&mut app_state, KeyCode::Esc), Action::Continue);
        assert_eq!(app_state.password.get_value(), "");
        assert!(matches!(app_state.auth_state, AuthState::None));
        assert_eq!(press(&mut app_state, KeyCode::Esc), Action::Continue);
    }

    #[test]
    fn enter_walks_to_the_password_before_it_logs_in() {
        let mut app_state = app();
        for expected in [1, 2] {
            press(&mut app_state, KeyCode::Enter);
            assert_eq!(app_state.focus_index, expected);
            assert!(!app_state.is_busy());
        }
        press(&mut app_state, KeyCode::Enter);
        assert!(app_state.is_busy());

        // More Enters while the system is checking do nothing.
        press(&mut app_state, KeyCode::Enter);
        press(&mut app_state, KeyCode::Char('x'));
        assert_eq!(app_state.password.get_value(), "");
    }

    #[test]
    fn logging_in_with_nothing_to_choose_shows_an_error() {
        let mut app_state = AppState::new(
            Vec::new(),
            Vec::new(),
            "host".to_string(),
            FerriteState::default(),
        );
        app_state.focus_index = 2;
        press(&mut app_state, KeyCode::Left);
        press(&mut app_state, KeyCode::Enter);
        assert!(matches!(
            app_state.auth_state,
            AuthState::Failed(AuthError::InvalidSession(_))
        ));
    }

    #[test]
    fn one_press_of_f1_only_asks() {
        let mut app_state = app();
        press(&mut app_state, KeyCode::F(1));
        assert!(app_state.power.question().is_some());
        press(&mut app_state, KeyCode::Down);
        assert!(app_state.power.question().is_none());
    }

    #[test]
    fn a_name_that_is_not_listed_can_be_typed() {
        let mut app_state = app();
        app_state.focus_index = 1;
        press(&mut app_state, KeyCode::Left); // wraps to the last entry
        assert_eq!(app_state.selected_user(), None);
        for c in "carolx".chars() {
            press(&mut app_state, KeyCode::Char(c));
        }
        press(&mut app_state, KeyCode::Backspace);
        assert_eq!(app_state.selected_user().as_deref(), Some("carol"));
    }
}
