//! Project folder registry and opaque project keys.
//!
//! The webview never sees or passes filesystem paths: every folder saved in
//! `desktop_settings.json` is addressed by its 16-character hex `project_key`.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::app_state::AppState;
use crate::command_error::CommandError;
use crate::desktop_settings::{MAX_ASK_CONFIRMED_PROJECTS, MAX_PROJECT_FOLDERS};

/// Stable 16-character lowercase hex identifier for a project folder.
#[must_use]
pub fn project_key_for(path: &Path) -> String {
    let normalized = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let digest = Sha256::digest(normalized.to_string_lossy().as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Registers an existing directory in `desktop_settings.json`, enforcing the
/// [`MAX_PROJECT_FOLDERS`] cap by dropping the oldest entry when full.
pub fn register_folder(state: &AppState, path: &Path) -> Result<(String, PathBuf), CommandError> {
    if !path.is_dir() {
        return Err(CommandError::new(
            "project_folder_missing",
            "That project folder does not exist.",
        ));
    }
    let stored_path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let key = project_key_for(&stored_path);
    state
        .update_settings(|settings| {
            if let Some(existing) = settings
                .project_folders
                .iter()
                .find(|folder| project_key_for(folder) == key)
            {
                let _ = existing;
                return;
            }
            settings.project_folders.push(stored_path.clone());
            while settings.project_folders.len() > MAX_PROJECT_FOLDERS {
                settings.project_folders.remove(0);
            }
        })
        .map_err(|error| {
            CommandError::new(
                "settings_save_failed",
                format!("Could not save project settings: {error}"),
            )
        })?;
    Ok((key, stored_path))
}

/// Removes a registered project folder by key. Succeeds even when the folder
/// has already been deleted from disk.
pub fn forget_folder(state: &AppState, project_key: &str) -> Result<(), CommandError> {
    let mut removed = false;
    state
        .update_settings(|settings| {
            let before = settings.project_folders.len();
            settings
                .project_folders
                .retain(|folder| project_key_for(folder) != project_key);
            removed = settings.project_folders.len() < before;
        })
        .map_err(|error| {
            CommandError::new(
                "settings_save_failed",
                format!("Could not save project settings: {error}"),
            )
        })?;
    if !removed {
        return Err(CommandError::new(
            "project_not_found",
            "That project is not in the saved list.",
        ));
    }
    Ok(())
}

/// Resolves a saved `project_key` to its path, failing if the key is unknown
/// or the directory no longer exists on disk.
pub fn resolve_folder(state: &AppState, project_key: &str) -> Result<PathBuf, CommandError> {
    let folder = find_saved_folder(state, project_key)?;
    if !folder.is_dir() {
        return Err(CommandError::new(
            "project_folder_missing",
            "This project folder no longer exists on disk.",
        ));
    }
    Ok(folder)
}

/// Finds a saved folder by `project_key` without requiring it to exist on disk.
pub fn find_saved_folder(state: &AppState, project_key: &str) -> Result<PathBuf, CommandError> {
    state
        .settings()
        .project_folders
        .into_iter()
        .find(|folder| project_key_for(folder) == project_key)
        .ok_or_else(|| {
            CommandError::new(
                "project_not_found",
                "That project is not in the saved list.",
            )
        })
}

/// Returns whether the operator already confirmed paid Ask inference for `folder`.
#[must_use]
pub fn is_ask_confirmed(state: &AppState, folder: &Path) -> bool {
    let key = project_key_for(folder);
    state
        .settings()
        .ask_confirmed_projects
        .iter()
        .any(|confirmed| project_key_for(confirmed) == key)
}

/// Records once-per-folder Ask consent in `desktop_settings.json`.
pub fn confirm_ask(state: &AppState, folder: &Path) -> Result<(), CommandError> {
    let stored_path = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let key = project_key_for(&stored_path);
    state
        .update_settings(|settings| {
            if settings
                .ask_confirmed_projects
                .iter()
                .any(|confirmed| project_key_for(confirmed) == key)
            {
                return;
            }
            settings.ask_confirmed_projects.push(stored_path.clone());
            while settings.ask_confirmed_projects.len() > MAX_ASK_CONFIRMED_PROJECTS {
                settings.ask_confirmed_projects.remove(0);
            }
        })
        .map_err(|error| {
            CommandError::new(
                "settings_save_failed",
                format!("Could not save Ask confirmation: {error}"),
            )
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::event_sink::RecordingEventSink;
    use crate::project_status;

    fn test_state(temp: &Path) -> AppState {
        AppState::new(
            temp.join("desktop_settings.json"),
            Arc::new(RecordingEventSink::default()),
        )
    }

    #[test]
    fn project_key_is_stable_and_16_hex() {
        let temp = tempfile::tempdir().expect("tempdir");
        let folder = temp.path().join("workspace");
        std::fs::create_dir_all(&folder).expect("create folder");
        let first = project_key_for(&folder);
        let second = project_key_for(&folder);
        assert_eq!(first, second);
        assert_eq!(first.len(), 16);
        assert!(
            first
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        );
    }

    #[test]
    fn a_deleted_folder_is_listed_as_missing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = test_state(temp.path());
        let folder = temp.path().join("deleted_project");
        std::fs::create_dir_all(&folder).expect("create folder");

        let (key, _) = register_folder(&state, &folder).expect("register");
        std::fs::remove_dir_all(&folder).expect("delete folder");

        let rows = project_status::projects_list(&state);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].project_key, key);
        assert!(rows[0].missing);

        let select_err = project_status::project_select(&state, &key).expect_err("missing folder");
        assert_eq!(select_err.code, "project_folder_missing");

        project_status::project_forget(&state, &key).expect("forget deleted folder");
        assert!(project_status::projects_list(&state).is_empty());
    }

    #[test]
    fn the_list_keeps_at_most_16_folders() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = test_state(temp.path());
        let mut keys = Vec::new();
        for index in 0..17 {
            let folder = temp.path().join(format!("project_{index}"));
            std::fs::create_dir_all(&folder).expect("create folder");
            let (key, _) = register_folder(&state, &folder).expect("register");
            keys.push(key);
        }

        let stored = state.settings().project_folders;
        assert_eq!(stored.len(), MAX_PROJECT_FOLDERS);
        let stored_keys: Vec<String> = stored.iter().map(|path| project_key_for(path)).collect();
        assert!(!stored_keys.contains(&keys[0]), "oldest folder was dropped");
        assert!(
            stored_keys.contains(&keys[16]),
            "newest folder was retained"
        );
    }
}
