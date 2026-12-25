use color_eyre::Result;
use std::{
    env,
    fs::{self, File},
    io::{self, BufRead},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    #[default]
    Wayland,
    X11,
}

#[derive(Debug, Default, Clone)]
pub struct Session {
    pub name: String,
    pub exec: Vec<String>,
    pub kind: SessionKind,
    /// The .desktop file's name without its extension, such as "gnome-xorg".
    pub id: String,
    /// `DesktopNames`, such as ["ubuntu", "GNOME"].
    pub desktop_names: Vec<String>,
}

impl Session {
    /// The command for greetd, which runs it through a shell.
    pub fn command(&self) -> Vec<String> {
        match self.kind {
            SessionKind::Wayland => self.exec.clone(),
            // Nothing else starts an X server. `env` makes startx take the
            // command as a program to run, even when it is not a full path.
            SessionKind::X11 if !self.exec.is_empty() => ["startx", "/usr/bin/env"]
                .into_iter()
                .map(String::from)
                .chain(self.exec.iter().cloned())
                .collect(),
            SessionKind::X11 => Vec::new(),
        }
    }

    /// What systemd and the desktop need to know about the session.
    pub fn environment(&self) -> Vec<String> {
        let kind = match self.kind {
            SessionKind::Wayland => "wayland",
            SessionKind::X11 => "x11",
        };
        let mut env = vec![format!("XDG_SESSION_TYPE={kind}")];
        if !self.id.is_empty() {
            env.push(format!("XDG_SESSION_DESKTOP={}", self.id));
        }
        if !self.desktop_names.is_empty() {
            env.push(format!(
                "XDG_CURRENT_DESKTOP={}",
                self.desktop_names.join(":")
            ));
        }
        env
    }
}

fn read_sessions_in_dir(dir: &str, kind: SessionKind) -> Result<Vec<Session>> {
    let mut sessions = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(sessions),
    };

    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => return Ok(sessions),
        };

        let path = entry.path();

        if path.extension().and_then(|v| v.to_str()) != Some("desktop") {
            continue;
        }

        let id = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default();
        let file = match File::open(&path) {
            Ok(e) => e,
            Err(_) => continue,
        };

        let reader = io::BufReader::new(file);
        let mut session = Session {
            kind,
            id,
            ..Session::default()
        };
        for line in reader.lines().map_while(Result::ok) {
            if let Some((key, value)) = line.split_once("=") {
                match key.trim() {
                    "Name" => session.name = value.to_string(),
                    "Exec" => session.exec = value.split_whitespace().map(String::from).collect(),
                    "DesktopNames" => {
                        session.desktop_names = value
                            .split(';')
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(String::from)
                            .collect();
                    }
                    _ => {}
                }
            }
        }

        if !session.name.is_empty() && !session.exec.is_empty() {
            sessions.push(session);
        }
    }

    Ok(sessions)
}

pub fn read_sessions() -> Vec<Session> {
    let mut sessions = Vec::new();

    let mut search_paths: Vec<(String, SessionKind)> = vec![
        ("/usr/share/wayland-sessions".into(), SessionKind::Wayland),
        ("/usr/share/xsessions".into(), SessionKind::X11),
        (
            "/usr/local/share/wayland-sessions".into(),
            SessionKind::Wayland,
        ),
        ("/usr/local/share/xsessions".into(), SessionKind::X11),
        ("/etc/X11/Sessions".into(), SessionKind::X11),
    ];
    if let Ok(home) = env::var("HOME") {
        search_paths.push((
            format!("{home}/.local/share/wayland-sessions"),
            SessionKind::Wayland,
        ));
        search_paths.push((format!("{home}/.local/share/xsessions"), SessionKind::X11));
    }

    for (path, kind) in search_paths {
        if let Ok(mut found) = read_sessions_in_dir(&path, kind) {
            sessions.append(&mut found);
        }
    }

    sessions
}
pub fn get_login_users(path: &str) -> Result<Vec<String>> {
    let file = File::open(path)?;
    let reader = io::BufReader::new(file);

    let mut users = Vec::new();

    // Read bytes, not UTF-8: one old Latin-1 name must not lock everyone out.
    for line in reader.split(b'\n') {
        let line = line?;
        let line = String::from_utf8_lossy(&line);
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 7 {
            continue; // skip malformed lines
        }

        let username = fields[0];
        let uid: u32 = match fields[2].parse() {
            Ok(uid) => uid,
            Err(_) => continue,
        };
        let shell = fields[6];

        if (uid == 0 || uid >= 1000) && !shell.ends_with("nologin") && shell != "/bin/false" {
            users.push(username.to_string());
        }
    }

    Ok(users)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn test_read_sessions_in_dir() {
        let dir = tempdir().unwrap();
        let session_file_path = dir.path().join("test.desktop");
        let mut file = File::create(session_file_path).unwrap();
        writeln!(file, "[Desktop Entry]").unwrap();
        writeln!(file, "Name=TestSession").unwrap();
        writeln!(file, "Exec=test-session --arg").unwrap();
        writeln!(file, "DesktopNames=Test;GNOME;").unwrap();

        let sessions =
            read_sessions_in_dir(dir.path().to_str().unwrap(), SessionKind::Wayland).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].name, "TestSession");
        assert_eq!(sessions[0].exec, vec!["test-session", "--arg"]);
        assert_eq!(sessions[0].command(), ["test-session", "--arg"]);
        assert_eq!(
            sessions[0].environment(),
            [
                "XDG_SESSION_TYPE=wayland",
                "XDG_SESSION_DESKTOP=test",
                "XDG_CURRENT_DESKTOP=Test:GNOME",
            ]
        );
    }

    #[test]
    fn an_x11_session_gets_an_x_server() {
        let session = Session {
            name: "i3".to_string(),
            exec: vec!["i3".to_string()],
            kind: SessionKind::X11,
            id: "i3".to_string(),
            ..Session::default()
        };
        assert_eq!(session.command(), ["startx", "/usr/bin/env", "i3"]);
        assert_eq!(
            session.environment(),
            ["XDG_SESSION_TYPE=x11", "XDG_SESSION_DESKTOP=i3"]
        );
    }

    #[test]
    fn a_line_that_is_not_utf8_does_not_hide_the_other_users() {
        let dir = tempdir().unwrap();
        let passwd_path = dir.path().join("passwd");
        fs::write(
            &passwd_path,
            b"zoe:x:1000:1000:Zo\xeb:/home/zoe:/bin/bash\nbob:x:1001:1001:Bob:/home/bob:/bin/bash\n",
        )
        .unwrap();

        let users = get_login_users(passwd_path.to_str().unwrap()).unwrap();
        assert_eq!(users, ["zoe", "bob"]);
    }

    #[test]
    fn test_get_login_users() {
        let dir = tempdir().unwrap();
        let passwd_path = dir.path().join("passwd");
        let mut file = File::create(&passwd_path).unwrap();
        writeln!(file, "root:x:0:0:root:/root:/bin/bash").unwrap();
        writeln!(file, "alice:x:1000:1000:Alice:/home/alice:/bin/bash").unwrap();
        writeln!(file, "bob:x:1001:1001:Bob:/home/bob:/usr/bin/zsh").unwrap();
        writeln!(file, "guest:x:1002:1002:Guest:/home/guest:/sbin/nologin").unwrap();
        writeln!(file, "nobody:x:65534:65534:nobody:/:/bin/false").unwrap();

        let users = get_login_users(passwd_path.to_str().unwrap()).unwrap();
        assert_eq!(users.len(), 3);
        assert!(users.contains(&"root".to_string()));
        assert!(users.contains(&"alice".to_string()));
        assert!(users.contains(&"bob".to_string()));
        assert!(!users.contains(&"guest".to_string()));
        assert!(!users.contains(&"nobody".to_string()));
    }
}
