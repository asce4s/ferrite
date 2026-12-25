use crate::auth::{AuthError, Login, LoginEvent, LoginRequest};
use crate::power::Power;
use crate::state::FerriteState;
use crate::util::Session;
use crate::widgets::{select::SelectField, text::TextField};
use tui_input::Input;

const PASSWORD_LABEL: &str = "Password";

#[derive(Debug)]
pub enum AuthState {
    None,
    Authenticating,
    /// The system asked something, and the password field is taking the answer.
    Prompt {
        question: String,
    },
    /// Esc was pressed, and greetd has not finished yet.
    Cancelling,
    Failed(AuthError),
}

#[derive(Debug)]
pub struct AppState {
    pub username: SelectField<String, fn(&String) -> String>,
    pub password: TextField,
    pub session: SelectField<Session, fn(&Session) -> String>,
    pub focus_index: u8,
    pub max_focus_index: u8,
    pub auth_state: AuthState,
    pub hostname: String,
    /// What the system said during the current or last login.
    pub messages: Vec<String>,
    login: Option<Login>,
    /// A problem to show in the footer that is not about a login.
    pub notice: Option<String>,
    pub power: Power,
}

impl AppState {
    pub fn new(
        sessions: Vec<Session>,
        users: Vec<String>,
        hostname: String,
        state: FerriteState,
    ) -> Self {
        let last_session = state
            .last_session
            .as_deref()
            .and_then(|name| sessions.iter().position(|s| s.name == name));

        let last_user = state
            .last_user
            .as_deref()
            .and_then(|user| users.iter().position(|u| u == user));

        let focus_index = (last_session.is_some() && last_user.is_some()) as u8 * 2;

        Self {
            auth_state: AuthState::None,
            focus_index,
            session: SelectField {
                selected_idx: last_session.unwrap_or(0),
                label: String::from("Session"),
                index: 0,
                items: sessions,
                transform: |s: &Session| s.name.clone(),
                placeholder: String::from("No sessions found"),
            },
            username: SelectField {
                index: 1,
                label: String::from("Username"),
                items: users,
                transform: |s: &String| s.clone(),
                placeholder: String::from("No users found"),
                selected_idx: last_user.unwrap_or(0),
            },
            password: TextField {
                index: 2,
                label: String::from(PASSWORD_LABEL),
                input: Input::default(),
                mask: Some(String::from("*")),
            },
            max_focus_index: 2,
            hostname,
            messages: Vec::new(),
            login: None,
            notice: None,
            power: Power::default(),
        }
    }

    /// Whether a login is running. Until it ends, only its own question takes keys.
    pub fn is_busy(&self) -> bool {
        self.login.is_some()
    }

    /// Enter: start a login, or answer the question of the one that is running.
    pub fn submit(&mut self) {
        match self.auth_state {
            AuthState::Prompt { .. } => {
                let answer = self.password.get_value();
                if let Some(login) = &self.login {
                    login.answer(answer);
                }
                self.reset_password_field();
                self.auth_state = AuthState::Authenticating;
            }
            AuthState::Authenticating | AuthState::Cancelling => {}
            AuthState::None | AuthState::Failed(_) => {
                let (Some(username), Some(session)) =
                    (self.username.selected().cloned(), self.session.selected())
                else {
                    self.auth_state = AuthState::Failed(AuthError::InvalidSession(
                        "there is no user or no session to log in to".into(),
                    ));
                    return;
                };
                let request = LoginRequest {
                    username,
                    password: self.password.get_value(),
                    cmd: session.command(),
                    env: session.environment(),
                };
                self.follow(Login::start(request));
            }
        }
    }

    /// Show a login that has just started.
    pub fn follow(&mut self, login: Login) {
        self.reset_password_field();
        self.messages.clear();
        self.notice = None;
        self.login = Some(login);
        self.auth_state = AuthState::Authenticating;
    }

    /// Esc: stop the running login, or clear the password and any message.
    pub fn cancel(&mut self) {
        self.reset_password_field();
        self.messages.clear();
        if let Some(login) = &self.login {
            login.cancel();
            self.auth_state = AuthState::Cancelling;
        } else {
            self.notice = None;
            self.auth_state = AuthState::None;
        }
    }

    /// Take in what happened in the background. Returns true once the person is
    /// logged in and Ferrite should make way for their session.
    pub fn poll(&mut self) -> bool {
        if let Some(problem) = self.power.poll() {
            self.notice = Some(problem);
        }
        self.poll_login()
    }

    /// Take in what the running login has reported. Returns true once
    /// it has succeeded.
    pub fn poll_login(&mut self) -> bool {
        while let Some(event) = self.login.as_ref().and_then(Login::next_event) {
            match event {
                LoginEvent::Message(text) => self.messages.push(text),
                // Esc won the race, so the login is about to end anyway.
                LoginEvent::Question { .. } if matches!(self.auth_state, AuthState::Cancelling) => {
                }
                LoginEvent::Question { text, secret } => {
                    self.reset_password_field();
                    let question = text.trim().trim_end_matches(':').to_string();
                    if !secret {
                        self.password.mask = None;
                    }
                    if !question.is_empty() {
                        self.password.label = question.clone();
                    }
                    self.focus_index = self.password.index;
                    self.auth_state = AuthState::Prompt { question };
                }
                LoginEvent::Finished(result) => {
                    self.login = None;
                    self.reset_password_field();
                    self.focus_index = self.password.index;
                    self.auth_state = match result {
                        Ok(()) => return true,
                        Err(AuthError::Cancelled) => AuthState::None,
                        Err(e) => AuthState::Failed(e),
                    };
                }
            }
        }
        false
    }

    fn reset_password_field(&mut self) {
        self.password.input = Input::default();
        self.password.label = String::from(PASSWORD_LABEL);
        self.password.mask = Some(String::from("*"));
    }

    pub fn on_last_field(&self) -> bool {
        self.focus_index == self.max_focus_index
    }

    pub fn focus_next(&mut self) {
        let next_idx = self.focus_index + 1;
        if next_idx <= self.max_focus_index {
            self.focus_index = next_idx;
        }
    }

    pub fn focus_prev(&mut self) {
        self.focus_index = self.focus_index.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_state_new() {
        let sessions = vec![
            Session {
                name: "Wayland".to_string(),
                exec: vec!["wayland".to_string()],
                ..Session::default()
            },
            Session {
                name: "X11".to_string(),
                exec: vec!["x11".to_string()],
                ..Session::default()
            },
        ];
        let users = vec!["alice".to_string(), "bob".to_string()];
        let hostname = "ferrite-host".to_string();
        let state = FerriteState {
            version: 1,
            last_user: Some("bob".to_string()),
            last_session: Some("X11".to_string()),
        };

        let app_state = AppState::new(sessions, users, hostname, state);

        assert_eq!(app_state.hostname, "ferrite-host");
        assert_eq!(app_state.username.selected_idx, 1); // bob
        assert_eq!(app_state.session.selected_idx, 1); // X11
        assert_eq!(app_state.focus_index, 2); // password field
    }

    #[test]
    fn test_app_state_focus_navigation() {
        let sessions = vec![Session {
            name: "Wayland".to_string(),
            exec: vec!["wayland".to_string()],
            ..Session::default()
        }];
        let users = vec!["alice".to_string()];
        let hostname = "ferrite-host".to_string();
        let state = FerriteState::default();

        let mut app_state = AppState::new(sessions, users, hostname, state);

        assert_eq!(app_state.focus_index, 0);

        app_state.focus_next();
        assert_eq!(app_state.focus_index, 1);

        app_state.focus_next();
        assert_eq!(app_state.focus_index, 2);

        // Boundary
        app_state.focus_next();
        assert_eq!(app_state.focus_index, 2);

        app_state.focus_prev();
        assert_eq!(app_state.focus_index, 1);

        app_state.focus_prev();
        assert_eq!(app_state.focus_index, 0);

        // Boundary
        app_state.focus_prev();
        assert_eq!(app_state.focus_index, 0);
    }
}
