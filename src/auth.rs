use core::fmt;
use std::{
    env,
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use greetd_ipc::codec::SyncCodec;
use greetd_ipc::{AuthMessageType, ErrorType, Request, Response};
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    /// The system refused the login.
    AuthFailed(String),
    Connection(String),
    Protocol(String),
    InvalidSession(String),
    /// The person pressed Esc.
    Cancelled,
}

impl AuthError {
    pub fn is_wrong_password(&self) -> bool {
        matches!(self, AuthError::AuthFailed(msg)
            if msg.ends_with("AUTH_ERR") || msg.ends_with("USER_UNKNOWN"))
    }
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            _ if self.is_wrong_password() => write!(f, "Wrong user name or password"),
            // greetd passes on PAM's name for the reason, as in "pam_acct_mgmt: ACCT_EXPIRED".
            AuthError::AuthFailed(msg) => match msg.rsplit(' ').next() {
                Some("NEW_AUTHTOK_REQD") => {
                    write!(f, "The password has expired. Change it on another console.")
                }
                Some("ACCT_EXPIRED") => write!(f, "This account has expired"),
                Some("MAXTRIES") => write!(f, "Too many attempts"),
                Some("PERM_DENIED") => write!(f, "This account may not log in here"),
                _ => write!(f, "Login refused: {msg}"),
            },
            AuthError::Connection(msg) => write!(f, "Cannot reach greetd: {msg}"),
            AuthError::Protocol(msg) => write!(f, "greetd error: {msg}"),
            AuthError::InvalidSession(msg) => write!(f, "Cannot start the session: {msg}"),
            AuthError::Cancelled => write!(f, "Login cancelled"),
        }
    }
}

/// Everything needed to log one person in.
pub struct LoginRequest {
    pub username: String,
    /// Used for the first secret question only. When it is empty, that question
    /// is put to the person like any other.
    pub password: Zeroizing<String>,
    pub cmd: Vec<String>,
    pub env: Vec<String>,
}

/// What a running login tells the screen.
#[derive(Debug, PartialEq, Eq)]
pub enum LoginEvent {
    /// The system wants an answer, such as a one-time code.
    Question { text: String, secret: bool },
    /// Something to read, such as "Place your finger on the reader".
    Message(String),
    /// The login is over. After `Ok`, Ferrite must exit so greetd can start the session.
    Finished(Result<(), AuthError>),
}

/// A login running on its own thread, so a slow one never freezes the screen.
#[derive(Debug)]
pub struct Login {
    events: Receiver<LoginEvent>,
    answers: Sender<Zeroizing<String>>,
    cancelled: Arc<AtomicBool>,
}

impl Login {
    pub fn start(request: LoginRequest) -> Self {
        let socket_path =
            env::var("GREETD_SOCK").unwrap_or_else(|_| "/run/greetd.sock".to_string());
        Self::spawn(request, move || UnixStream::connect(socket_path))
    }

    fn spawn<S: Read + Write>(
        request: LoginRequest,
        connect: impl FnOnce() -> std::io::Result<S> + Send + 'static,
    ) -> Self {
        let (event_tx, events) = channel();
        let (answers, answer_rx) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));

        let conversation = Conversation {
            events: event_tx.clone(),
            answers: answer_rx,
            cancelled: cancelled.clone(),
        };
        thread::spawn(move || {
            let result = connect()
                .map_err(|e| AuthError::Connection(e.to_string()))
                .and_then(|mut stream| conversation.run(&mut stream, request));
            // The screen is gone only when the whole program is ending.
            let _ = event_tx.send(LoginEvent::Finished(result));
        });

        Self {
            events,
            answers,
            cancelled,
        }
    }

    /// The next thing that happened, without waiting.
    pub fn next_event(&self) -> Option<LoginEvent> {
        use std::sync::mpsc::TryRecvError;
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(LoginEvent::Finished(Err(
                AuthError::Protocol("the login stopped unexpectedly".into()),
            ))),
        }
    }

    pub fn answer(&self, answer: Zeroizing<String>) {
        // A login that has already ended reports that through `next_event`.
        let _ = self.answers.send(answer);
    }

    /// Ask the login to stop. greetd handles one request at a time, so while PAM
    /// is busy the login only ends once PAM returns.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        // Wake the thread if it is waiting for an answer. It checks the flag first.
        let _ = self.answers.send(Zeroizing::default());
    }
}

/// The greetd side of a login, on the login's own thread.
struct Conversation {
    events: Sender<LoginEvent>,
    answers: Receiver<Zeroizing<String>>,
    cancelled: Arc<AtomicBool>,
}

impl Conversation {
    fn run<S: Read + Write>(&self, stream: &mut S, request: LoginRequest) -> Result<(), AuthError> {
        if request.cmd.is_empty() {
            return Err(AuthError::InvalidSession(
                "no session command provided".into(),
            ));
        }

        let mut password = Some(request.password).filter(|p| !p.is_empty());
        let mut response = ask(
            stream,
            Request::CreateSession {
                username: request.username,
            },
        )?;

        loop {
            let (kind, text) = match response {
                Response::Success => break,
                Response::Error {
                    error_type,
                    description,
                } => {
                    cancel_session(stream);
                    return Err(match error_type {
                        _ if self.is_cancelled() => AuthError::Cancelled,
                        ErrorType::AuthError => AuthError::AuthFailed(description),
                        ErrorType::Error => AuthError::Protocol(description),
                    });
                }
                Response::AuthMessage {
                    auth_message_type,
                    auth_message,
                } => (auth_message_type, auth_message),
            };

            let answer = match kind {
                _ if self.is_cancelled() => return self.stop(stream),
                AuthMessageType::Info | AuthMessageType::Error => {
                    let _ = self.events.send(LoginEvent::Message(text));
                    None
                }
                AuthMessageType::Secret if password.is_some() => password.take(),
                AuthMessageType::Secret | AuthMessageType::Visible => {
                    let secret = matches!(kind, AuthMessageType::Secret);
                    let _ = self.events.send(LoginEvent::Question { text, secret });
                    match self.answers.recv() {
                        Ok(answer) if !self.is_cancelled() => Some(answer),
                        _ => return self.stop(stream),
                    }
                }
            };
            response = ask(
                stream,
                Request::PostAuthMessageResponse {
                    response: answer.map(|mut answer| std::mem::take(&mut *answer)),
                },
            )?;
        }

        if self.is_cancelled() {
            return self.stop(stream);
        }

        match ask(
            stream,
            Request::StartSession {
                cmd: request.cmd,
                env: request.env,
            },
        )? {
            Response::Success => Ok(()),
            Response::AuthMessage { .. } => {
                cancel_session(stream);
                Err(AuthError::Protocol(
                    "unexpected question after the login".into(),
                ))
            }
            Response::Error { description, .. } => {
                cancel_session(stream);
                Err(AuthError::InvalidSession(description))
            }
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn stop<S: Read + Write>(&self, stream: &mut S) -> Result<(), AuthError> {
        cancel_session(stream);
        Err(AuthError::Cancelled)
    }
}

/// Send one request and wait for greetd's reply to it.
fn ask<S: Read + Write>(stream: &mut S, mut request: Request) -> Result<Response, AuthError> {
    let sent = send(stream, &request);
    if let Request::PostAuthMessageResponse {
        response: Some(answer),
    } = &mut request
    {
        answer.zeroize();
    }
    sent.and_then(|()| Response::read_from(stream).map_err(|e| e.to_string()))
        .map_err(AuthError::Protocol)
}

/// greetd's format: the length as a native 32-bit number, then JSON. The library's
/// own writer would leave the password behind in memory it has freed.
fn send<S: Write>(stream: &mut S, request: &Request) -> Result<(), String> {
    // Room for the longest answer, with every byte escaped.
    let mut json = Zeroizing::new(Vec::with_capacity(4096));
    serde_json::to_writer(&mut *json, request).map_err(|e| e.to_string())?;
    let length = u32::try_from(json.len()).map_err(|e| e.to_string())?;

    stream
        .write_all(&length.to_ne_bytes())
        .and_then(|()| stream.write_all(&json))
        .and_then(|()| stream.flush())
        .map_err(|e| e.to_string())
}

/// Drop the half-made session. Waiting for the reply matters: until greetd has
/// handled this, it refuses the next login.
fn cancel_session<S: Read + Write>(stream: &mut S) {
    let _ = ask(stream, Request::CancelSession);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn question(kind: AuthMessageType, text: &str) -> Response {
        Response::AuthMessage {
            auth_message_type: kind,
            auth_message: text.to_string(),
        }
    }

    fn refused(error_type: ErrorType, description: &str) -> Response {
        Response::Error {
            error_type,
            description: description.to_string(),
        }
    }

    /// A stand-in for greetd that gives fixed replies and records the requests.
    fn login(password: &str, replies: Vec<Response>) -> (Login, thread::JoinHandle<Vec<Request>>) {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let greetd = thread::spawn(move || {
            let mut requests = Vec::new();
            let mut replies = replies.into_iter();
            while let Ok(request) = Request::read_from(&mut theirs) {
                let reply = match request {
                    Request::CancelSession => Response::Success,
                    _ => replies.next().expect("a request the test did not expect"),
                };
                requests.push(request);
                reply.write_to(&mut theirs).unwrap();
            }
            requests
        });
        let request = LoginRequest {
            username: "alice".into(),
            password: Zeroizing::new(password.into()),
            cmd: vec!["sway".into()],
            env: vec!["XDG_SESSION_TYPE=wayland".into()],
        };
        (Login::spawn(request, move || Ok(ours)), greetd)
    }

    fn next(login: &Login) -> LoginEvent {
        login
            .events
            .recv_timeout(Duration::from_secs(5))
            .expect("the login went quiet")
    }

    fn answers(requests: &[Request]) -> Vec<Option<&str>> {
        requests
            .iter()
            .filter_map(|r| match r {
                Request::PostAuthMessageResponse { response } => Some(response.as_deref()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_plain_password_login_starts_the_session() {
        let (login, greetd) = login(
            "hunter2",
            vec![
                question(AuthMessageType::Secret, "Password: "),
                Response::Success,
                Response::Success,
            ],
        );

        assert_eq!(next(&login), LoginEvent::Finished(Ok(())));
        let requests = greetd.join().unwrap();
        assert_eq!(answers(&requests), [Some("hunter2")]);
        assert!(matches!(
            requests.last(),
            Some(Request::StartSession { cmd, env })
                if cmd == &["sway"] && env == &["XDG_SESSION_TYPE=wayland"]
        ));
    }

    #[test]
    fn a_second_question_is_asked_and_never_gets_the_password() {
        let (login, greetd) = login(
            "hunter2",
            vec![
                question(AuthMessageType::Secret, "Password: "),
                question(AuthMessageType::Visible, "Verification code: "),
                Response::Success,
                Response::Success,
            ],
        );

        assert_eq!(
            next(&login),
            LoginEvent::Question {
                text: "Verification code: ".into(),
                secret: false
            }
        );
        login.answer(Zeroizing::new("123456".into()));
        assert_eq!(next(&login), LoginEvent::Finished(Ok(())));
        assert_eq!(
            answers(&greetd.join().unwrap()),
            [Some("hunter2"), Some("123456")]
        );
    }

    #[test]
    fn an_empty_password_is_asked_for_instead_of_sent() {
        let (login, greetd) = login("", vec![question(AuthMessageType::Secret, "Password: ")]);

        assert!(matches!(
            next(&login),
            LoginEvent::Question { secret: true, .. }
        ));
        login.cancel();
        assert_eq!(
            next(&login),
            LoginEvent::Finished(Err(AuthError::Cancelled))
        );
        assert!(answers(&greetd.join().unwrap()).is_empty());
    }

    #[test]
    fn messages_and_the_reason_for_a_refusal_reach_the_screen() {
        let (login, greetd) = login(
            "hunter2",
            vec![
                question(AuthMessageType::Error, "The account is locked"),
                refused(ErrorType::AuthError, "pam_authenticate: PERM_DENIED"),
            ],
        );

        assert_eq!(
            next(&login),
            LoginEvent::Message("The account is locked".into())
        );
        assert_eq!(
            next(&login),
            LoginEvent::Finished(Err(AuthError::AuthFailed(
                "pam_authenticate: PERM_DENIED".into()
            )))
        );
        let requests = greetd.join().unwrap();
        assert_eq!(answers(&requests), [None]);
        assert!(matches!(requests.last(), Some(Request::CancelSession)));
    }

    #[test]
    fn known_reasons_are_put_into_words() {
        let text = |msg: &str| AuthError::AuthFailed(msg.to_string()).to_string();
        assert_eq!(
            text("pam_authenticate: AUTH_ERR"),
            "Wrong user name or password"
        );
        assert_eq!(
            text("pam_acct_mgmt: ACCT_EXPIRED"),
            "This account has expired"
        );
        assert_eq!(text("pam_x: NEW_THING"), "Login refused: pam_x: NEW_THING");
    }

    #[test]
    fn a_system_error_is_not_called_a_wrong_password() {
        let (login, _greetd) = login("x", vec![refused(ErrorType::Error, "i/o error: EOF")]);
        assert_eq!(
            next(&login),
            LoginEvent::Finished(Err(AuthError::Protocol("i/o error: EOF".into())))
        );
    }

    #[test]
    fn a_login_that_hangs_can_be_cancelled_and_leaves_nothing_behind() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let request = LoginRequest {
            username: "alice".into(),
            password: Zeroizing::default(),
            cmd: vec!["sway".into()],
            env: Vec::new(),
        };
        let login = Login::spawn(request, move || Ok(ours));
        Request::read_from(&mut theirs).unwrap();

        // PAM is waiting for a finger. The screen stays free, and Esc is remembered.
        assert_eq!(login.next_event(), None);
        login.cancel();
        assert_eq!(login.next_event(), None);

        question(AuthMessageType::Secret, "Password: ")
            .write_to(&mut theirs)
            .unwrap();
        assert!(matches!(
            Request::read_from(&mut theirs).unwrap(),
            Request::CancelSession
        ));
        Response::Success.write_to(&mut theirs).unwrap();
        assert_eq!(
            next(&login),
            LoginEvent::Finished(Err(AuthError::Cancelled))
        );
    }

    #[test]
    fn a_session_without_a_command_never_starts_a_login() {
        let (login, greetd) = {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let request = LoginRequest {
                username: "alice".into(),
                password: Zeroizing::new("x".into()),
                cmd: Vec::new(),
                env: Vec::new(),
            };
            (Login::spawn(request, move || Ok(ours)), theirs)
        };
        assert!(matches!(
            next(&login),
            LoginEvent::Finished(Err(AuthError::InvalidSession(_)))
        ));
        assert!(Request::read_from(&mut { greetd }).is_err());
    }
}
