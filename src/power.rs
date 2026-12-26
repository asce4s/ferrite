use std::io;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

/// How long the question "press again?" stands.
const CONFIRM_WINDOW: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Reboot,
    Shutdown,
}

impl PowerAction {
    fn systemctl_verb(self) -> &'static str {
        match self {
            PowerAction::Reboot => "reboot",
            PowerAction::Shutdown => "poweroff",
        }
    }

    fn key(self) -> &'static str {
        match self {
            PowerAction::Reboot => "F2",
            PowerAction::Shutdown => "F1",
        }
    }

    fn name(self) -> &'static str {
        match self {
            PowerAction::Reboot => "reboot",
            PowerAction::Shutdown => "shut down",
        }
    }
}

/// Shutting down takes two presses of the same key, so a slip does not do it.
#[derive(Debug, Default)]
pub struct Power {
    asked: Option<(PowerAction, Instant)>,
    running: Option<(PowerAction, Receiver<Result<(), String>>)>,
}

impl Power {
    /// A power key was pressed. Runs the action on the second press.
    pub fn press(&mut self, action: PowerAction) {
        self.press_with(action, systemctl);
    }

    fn press_with(&mut self, action: PowerAction, run: fn(PowerAction) -> Result<(), String>) {
        if self.running.is_some() {
            return;
        }
        if self.question_for() != Some(action) {
            self.asked = Some((action, Instant::now()));
            return;
        }
        self.asked = None;
        let (tx, rx) = channel();
        thread::spawn(move || {
            // Nobody listens any more once Ferrite has exited.
            let _ = tx.send(run(action));
        });
        self.running = Some((action, rx));
    }

    /// Any other key was pressed.
    pub fn forget_question(&mut self) {
        self.asked = None;
    }

    fn question_for(&self) -> Option<PowerAction> {
        self.asked
            .filter(|(_, since)| since.elapsed() < CONFIRM_WINDOW)
            .map(|(action, _)| action)
    }

    pub fn question(&self) -> Option<String> {
        self.question_for().map(|action| {
            format!(
                "Press {} again to {}, or any other key to go back.",
                action.key(),
                action.name()
            )
        })
    }

    /// The reason, if an action has just failed.
    pub fn poll(&mut self) -> Option<String> {
        let (action, result) = self.running.as_ref()?;
        let action = *action;
        let result = result.try_recv().ok()?;
        self.running = None;
        let reason = result.err()?;
        Some(format!("Could not {}: {reason}", action.name()))
    }
}

fn systemctl(action: PowerAction) -> Result<(), String> {
    // Without a terminal and with --no-ask-password, systemctl reports a missing
    // permission instead of asking for a password on top of the login screen.
    let output = Command::new("systemctl")
        .args(["--no-ask-password", action.systemctl_verb()])
        .stdin(Stdio::null())
        .output();
    describe(output.map(|o| (o.status.success(), o.stderr)))
}

fn describe(output: io::Result<(bool, Vec<u8>)>) -> Result<(), String> {
    match output {
        Ok((true, _)) => Ok(()),
        Ok((false, stderr)) => Err(String::from_utf8_lossy(&stderr)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("systemctl gave no reason")
            .to_string()),
        Err(e) => Err(format!("cannot run systemctl: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refuse(_: PowerAction) -> Result<(), String> {
        Err("Access denied".to_string())
    }

    fn wait(power: &mut Power) -> String {
        for _ in 0..200 {
            if let Some(reason) = power.poll() {
                return reason;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the action never ended");
    }

    #[test]
    fn it_takes_the_same_key_twice() {
        let mut power = Power::default();
        power.press_with(PowerAction::Shutdown, refuse);
        assert!(power.question().unwrap().contains("F1 again to shut down"));

        // The other key asks its own question.
        power.press_with(PowerAction::Reboot, refuse);
        assert!(power.question().unwrap().contains("F2 again to reboot"));
        assert!(power.running.is_none());

        // Any other key in between starts over.
        power.forget_question();
        power.press_with(PowerAction::Reboot, refuse);
        assert!(power.running.is_none());

        power.press_with(PowerAction::Reboot, refuse);
        assert!(power.question().is_none());
        assert_eq!(wait(&mut power), "Could not reboot: Access denied");
    }

    #[test]
    fn an_old_question_no_longer_counts() {
        let long_ago = Instant::now().checked_sub(CONFIRM_WINDOW * 2);
        let mut power = Power {
            asked: long_ago.map(|t| (PowerAction::Shutdown, t)),
            running: None,
        };
        assert!(power.question().is_none());
        power.press_with(PowerAction::Shutdown, refuse);
        assert!(power.running.is_none());
    }

    #[test]
    fn the_first_line_of_the_error_is_kept() {
        let failed = (false, b"\nCall failed: Access denied\nSee logs\n".to_vec());
        assert_eq!(
            describe(Ok(failed)),
            Err("Call failed: Access denied".to_string())
        );
        assert_eq!(describe(Ok((true, Vec::new()))), Ok(()));
    }
}
