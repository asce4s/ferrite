use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct FerriteState {
    pub version: u8,
    pub last_user: Option<String>,
    pub last_session: Option<String>,
    /// Names can repeat or change, so the file is what counts when it is known.
    pub last_session_file: Option<PathBuf>,
}

pub fn state_path() -> PathBuf {
    PathBuf::from("/var/lib/ferrite/state.json")
}

pub fn load_state(path: PathBuf) -> FerriteState {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_state(state: &FerriteState, path: PathBuf) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?
    }

    let json = serde_json::to_string(state)?;

    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("the path has no parent directory"))?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(json.as_bytes())?;
    tmp.flush()?;
    tmp.persist(path)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_save_and_load_state() {
        let dir = tempdir().unwrap();
        let state_file = dir.path().join("state.json");

        let state = FerriteState {
            version: 2,
            last_user: Some("alice".to_string()),
            last_session: Some("gnome".to_string()),
            last_session_file: Some("/s/gnome.desktop".into()),
        };

        save_state(&state, state_file.clone()).unwrap();

        let loaded = load_state(state_file);

        assert_eq!(loaded.version, 2);
        assert_eq!(loaded.last_user, Some("alice".to_string()));
        assert_eq!(loaded.last_session, Some("gnome".to_string()));
    }

    #[test]
    fn test_load_nonexistent_state() {
        let dir = tempdir().unwrap();
        let state_file = dir.path().join("nonexistent.json");

        let loaded = load_state(state_file);

        assert_eq!(loaded.version, 0);
        assert_eq!(loaded.last_user, None);
        assert_eq!(loaded.last_session, None);
    }

    #[test]
    fn a_state_file_from_an_older_version_still_loads() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        let old = r#"{"version":1,"last_user":"alice","last_session":"Sway"}"#;
        fs::write(&path, old).unwrap();

        let state = load_state(path);
        assert_eq!(state.last_user.as_deref(), Some("alice"));
        assert_eq!(state.last_session.as_deref(), Some("Sway"));
        assert_eq!(state.last_session_file, None);
    }
}
