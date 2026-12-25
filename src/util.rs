use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::ops::RangeInclusive;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    pub path: PathBuf,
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

/// The value of each key in the `[Desktop Entry]` part of a .desktop file. Other
/// parts, such as `[Desktop Action ...]`, have a Name and an Exec of their own.
fn desktop_entry(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

/// `None` when the file is not a session to offer.
fn parse_session(path: &Path, kind: SessionKind) -> Option<Session> {
    let bytes = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let entry = desktop_entry(&text);
    let is_true = |key| entry.get(key) == Some(&"true");

    if is_true("Hidden") || is_true("NoDisplay") {
        return None;
    }
    if let Some(program) = entry.get("TryExec")
        && !is_installed(program)
    {
        return None;
    }

    let name = entry.get("Name").filter(|name| !name.is_empty())?;
    let exec: Vec<String> = entry
        .get("Exec")?
        .split_whitespace()
        // Placeholders for files to open, such as %U. A session gets none.
        .filter(|word| !(word.len() == 2 && word.starts_with('%') && *word != "%%"))
        .map(String::from)
        .collect();
    if exec.is_empty() {
        return None;
    }

    Some(Session {
        name: name.to_string(),
        exec,
        kind,
        id: path.file_stem()?.to_string_lossy().to_string(),
        desktop_names: entry
            .get("DesktopNames")
            .into_iter()
            .flat_map(|names| names.split(';'))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(String::from)
            .collect(),
        path: path.to_path_buf(),
    })
}

fn is_installed(program: &str) -> bool {
    let is_program = |path: &Path| {
        fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        return is_program(Path::new(program));
    }
    let dirs = env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    env::split_paths(&dirs).any(|dir| is_program(&dir.join(program)))
}

pub fn read_sessions() -> Vec<Session> {
    let mut search_paths: Vec<(PathBuf, SessionKind)> = Vec::new();
    let mut add = |dir: &str| {
        let dir = Path::new(dir);
        search_paths.push((dir.join("wayland-sessions"), SessionKind::Wayland));
        search_paths.push((dir.join("xsessions"), SessionKind::X11));
    };
    if let Ok(home) = env::var("HOME") {
        add(&format!("{home}/.local/share"));
    }
    add("/usr/local/share");
    add("/usr/share");
    search_paths.push(("/etc/X11/Sessions".into(), SessionKind::X11));

    read_sessions_in(&search_paths)
}

/// Sessions sorted by name. When two directories have a file of the same name and
/// kind, the first one counts, so a local file can replace or hide a packaged one.
fn read_sessions_in(search_paths: &[(PathBuf, SessionKind)]) -> Vec<Session> {
    let mut seen = HashSet::new();
    let mut sessions = Vec::new();

    for (dir, kind) in search_paths {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.extension().is_some_and(|ext| ext == "desktop")
                && seen.insert((*kind, path.file_name().map(OsString::from)))
            {
                sessions.extend(parse_session(&path, *kind));
            }
        }
    }

    sessions.sort_by_cached_key(|s| (s.name.to_lowercase(), s.kind, s.id.clone()));
    tell_apart(&mut sessions, |s| match s.kind {
        SessionKind::Wayland => None,
        SessionKind::X11 => Some("X11".to_string()),
    });
    tell_apart(&mut sessions, |s| Some(s.id.clone()));
    sessions
}

/// Add a word to the names that more than one session has.
fn tell_apart(sessions: &mut [Session], word: impl Fn(&Session) -> Option<String>) {
    let mut count: HashMap<String, usize> = HashMap::new();
    for session in sessions.iter() {
        *count.entry(session.name.clone()).or_default() += 1;
    }
    for session in sessions {
        if count[&session.name] > 1
            && let Some(word) = word(session)
        {
            session.name = format!("{} ({word})", session.name);
        }
    }
}

/// The user IDs that belong to people, from /etc/login.defs.
fn people_ids(login_defs: &str) -> RangeInclusive<u32> {
    let value = |wanted: &str| {
        login_defs.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(wanted))
                .then(|| words.next()?.parse().ok())
                .flatten()
        })
    };
    value("UID_MIN").unwrap_or(1000)..=value("UID_MAX").unwrap_or(60000)
}

pub fn get_login_users(passwd: &Path, login_defs: &Path) -> io::Result<Vec<String>> {
    // Read bytes, not UTF-8: one old Latin-1 name must not lock everyone out.
    let passwd = fs::read(passwd)?;
    let login_defs = fs::read(login_defs).unwrap_or_default();
    let people = people_ids(&String::from_utf8_lossy(&login_defs));

    let mut users = Vec::new();
    let mut root = None;

    for line in String::from_utf8_lossy(&passwd).lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 7 {
            continue; // skip malformed lines
        }
        let Ok(uid) = fields[2].parse::<u32>() else {
            continue;
        };
        let shell = fields[6].rsplit('/').next().unwrap_or_default();
        if matches!(shell, "nologin" | "false") {
            continue;
        }

        if uid == 0 {
            root.get_or_insert(fields[0].to_string());
        } else if people.contains(&uid) {
            users.push(fields[0].to_string());
        }
    }

    // Last, so that nobody lands on root just by pressing Enter.
    users.extend(root);
    Ok(users)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// Write `files` into a new directory and read them back as sessions.
    fn sessions_from(files: &[(&str, SessionKind, &str)]) -> Vec<Session> {
        let root = tempdir().unwrap();
        let mut search_paths = Vec::new();
        for (name, kind, text) in files {
            let path = root.path().join(name);
            let dir = path.parent().unwrap().to_path_buf();
            fs::create_dir_all(&dir).unwrap();
            fs::write(&path, text).unwrap();
            if !search_paths.contains(&(dir.clone(), *kind)) {
                search_paths.push((dir, *kind));
            }
        }
        read_sessions_in(&search_paths)
    }

    fn names(sessions: &[Session]) -> Vec<&str> {
        sessions.iter().map(|s| s.name.as_str()).collect()
    }

    use SessionKind::{Wayland, X11};

    #[test]
    fn a_session_file_is_read() {
        let sessions = sessions_from(&[(
            "w/test.desktop",
            Wayland,
            "# comment\n[Desktop Entry]\nName=TestSession\nExec=test-session --arg %U\nDesktopNames=Test;GNOME;\n",
        )]);
        assert_eq!(names(&sessions), ["TestSession"]);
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
    fn only_the_main_part_of_the_file_counts() {
        let sessions = sessions_from(&[(
            "w/a.desktop",
            Wayland,
            "[Desktop Entry]\nName=Main\nExec=main\n[Desktop Action other]\nName=Other\nExec=other\n",
        )]);
        assert_eq!(names(&sessions), ["Main"]);
        assert_eq!(sessions[0].exec, ["main"]);
    }

    #[test]
    fn sessions_that_should_not_be_offered_are_left_out() {
        let entry = |extra: &str| format!("[Desktop Entry]\nName=S\nExec=s\n{extra}\n");
        for extra in [
            "Hidden=true",
            "NoDisplay=true",
            "TryExec=/does/not/exist",
            "TryExec=no-such-program-for-ferrite",
        ] {
            let sessions = sessions_from(&[("w/s.desktop", Wayland, &entry(extra))]);
            assert!(sessions.is_empty(), "{extra} was ignored");
        }
        for extra in ["Hidden=false", "TryExec=/bin/sh", "TryExec=sh"] {
            let sessions = sessions_from(&[("w/s.desktop", Wayland, &entry(extra))]);
            assert_eq!(names(&sessions), ["S"], "{extra}");
        }
    }

    #[test]
    fn sessions_are_sorted_and_equal_names_can_be_told_apart() {
        let sessions = sessions_from(&[
            (
                "x/plasma.desktop",
                X11,
                "[Desktop Entry]\nName=Plasma\nExec=px",
            ),
            (
                "w/sway.desktop",
                Wayland,
                "[Desktop Entry]\nName=sway\nExec=s",
            ),
            (
                "w/plasma.desktop",
                Wayland,
                "[Desktop Entry]\nName=Plasma\nExec=pw",
            ),
            (
                "w/gnome.desktop",
                Wayland,
                "[Desktop Entry]\nName=GNOME\nExec=g",
            ),
            (
                "w/gnome-2.desktop",
                Wayland,
                "[Desktop Entry]\nName=GNOME\nExec=g2",
            ),
        ]);
        assert_eq!(
            names(&sessions),
            [
                "GNOME (gnome)",
                "GNOME (gnome-2)",
                "Plasma",
                "Plasma (X11)",
                "sway"
            ]
        );
    }

    #[test]
    fn a_local_file_replaces_or_hides_the_packaged_one() {
        let sessions = sessions_from(&[
            (
                "local/a.desktop",
                Wayland,
                "[Desktop Entry]\nName=Mine\nExec=a",
            ),
            ("local/b.desktop", Wayland, "[Desktop Entry]\nHidden=true"),
            (
                "usr/a.desktop",
                Wayland,
                "[Desktop Entry]\nName=Theirs\nExec=a",
            ),
            ("usr/b.desktop", Wayland, "[Desktop Entry]\nName=B\nExec=b"),
        ]);
        assert_eq!(names(&sessions), ["Mine"]);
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

    fn users_from(passwd: &[u8], login_defs: &str) -> Vec<String> {
        let dir = tempdir().unwrap();
        let (passwd_path, defs_path) = (dir.path().join("passwd"), dir.path().join("defs"));
        fs::write(&passwd_path, passwd).unwrap();
        fs::write(&defs_path, login_defs).unwrap();
        get_login_users(&passwd_path, &defs_path).unwrap()
    }

    #[test]
    fn a_line_that_is_not_utf8_does_not_hide_the_other_users() {
        let users = users_from(
            b"zoe:x:1000:1000:Zo\xeb:/home/zoe:/bin/bash\nbob:x:1001:1001:Bob:/home/bob:/bin/bash\n",
            "",
        );
        assert_eq!(users, ["zoe", "bob"]);
    }

    #[test]
    fn people_are_listed_and_root_comes_last() {
        let passwd = b"root:x:0:0:root:/root:/bin/bash
alice:x:1000:1000:Alice:/home/alice:/bin/bash
daemon:x:2:2:daemon:/:/bin/sh
guest:x:1002:1002:Guest:/home/guest:/sbin/nologin
false:x:1003:1003::/:/usr/bin/false
nobody:x:65534:65534:nobody:/:/bin/sh
broken line
bob:x:1001:1001:Bob:/home/bob:/usr/bin/zsh
";
        assert_eq!(users_from(passwd, ""), ["alice", "bob", "root"]);
    }

    #[test]
    fn the_id_range_comes_from_login_defs() {
        let passwd = b"old:x:500:500::/home/old:/bin/bash\nnew:x:1000:1000::/home/new:/bin/bash\n";
        let defs = "# UID_MIN 1\nUID_MIN\t\t 500\nUID_MAX 999\nSYS_UID_MIN 100\n";
        assert_eq!(users_from(passwd, defs), ["old"]);
    }
}
