// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The discovery files of running editors (`naves_core::editor_discovery`): the editor writes one while its MCP
//! server runs and removes it when the server stops; `naves mcp --attach` reads them all. The folder is private
//! to the user. Nothing here logs a token or an endpoint name.

use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use naves_core::editor_discovery::{EditorFile, MAX_FILE, MAX_FILES, parse};

/// The file of this editor; the file is removed when this is dropped.
pub struct Registration {
    path: PathBuf,
}

impl Registration {
    /// Writes the file of an editor with `project` open into the discovery folder.
    ///
    /// # Errors
    ///
    /// There is no folder for the files, or it or the file cannot be made.
    pub fn create(project: &Path, endpoint: &str, token: &str) -> io::Result<Self> {
        let folder = naves_core::editor_discovery::folder()
            .ok_or_else(|| io::Error::other("there is no folder for the discovery files"))?;
        Self::create_in(&folder, project, endpoint, token)
    }

    /// [`Registration::create`] in a given folder.
    ///
    /// # Errors
    ///
    /// The folder or the file cannot be made, or the folder is not private to the user.
    pub fn create_in(
        folder: &Path,
        project: &Path,
        endpoint: &str,
        token: &str,
    ) -> io::Result<Self> {
        make_private_folder(folder)?;
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let file = EditorFile {
            // the editor and the clients compare canonical paths
            project: project
                .canonicalize()
                .unwrap_or_else(|_| project.to_path_buf()),
            endpoint: endpoint.to_string(),
            token: token.to_string(),
            started,
        };
        let random = naves_core::mcp_token::Token::generate()
            .map_err(|e| io::Error::other(e.to_string()))?
            .to_hex();
        let name: String = random.chars().take(16).collect();
        let path = folder.join(format!("{name}.json"));

        // a temporary file in the same folder, private before it gets its name
        let mut tmp = tempfile::Builder::new()
            .prefix(".naves-")
            .tempfile_in(folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            tmp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        tmp.write_all(file.to_json().as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(&path).map_err(|e| e.error)?;
        Ok(Self { path })
    }

    /// Where the file is, for tests.
    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path)
            && e.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!("a discovery file could not be removed: {}", e.kind());
        }
    }
}

/// The folder exists, is a real folder (not a link) and is not open to anyone else.
#[cfg(unix)]
fn make_private_folder(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let meta = std::fs::symlink_metadata(folder)?;
    if !meta.is_dir() {
        return Err(io::Error::other("the discovery folder is not a folder"));
    }
    // Only we can write into a folder that is ours and closed to others; a folder somebody else made first
    // (in the shared temporary folder) is refused.
    if meta.permissions().mode().trailing_zeros() < 6 {
        return Err(io::Error::other(
            "the discovery folder is open to other users",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn make_private_folder(folder: &Path) -> io::Result<()> {
    // %LOCALAPPDATA% is private to the user by its default ACL.
    std::fs::create_dir_all(folder)
}

/// Whether a client may trust the files of the folder.
#[cfg(unix)]
fn folder_is_private(folder: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::symlink_metadata(folder)
        .is_ok_and(|m| m.is_dir() && m.permissions().mode().trailing_zeros() >= 6)
}

#[cfg(windows)]
fn folder_is_private(folder: &Path) -> bool {
    folder.is_dir()
}

/// The valid discovery files of a folder: at most [`MAX_FILES`] files with the extension `json`, each at most
/// [`MAX_FILE`] bytes. Others are skipped with a `debug` line that names no secret.
#[must_use]
pub fn read_folder(folder: &Path) -> Vec<EditorFile> {
    if !folder_is_private(folder) {
        tracing::debug!("no private discovery folder");
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        // `file_type` does not follow a link
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .take(MAX_FILES)
        .filter_map(|e| read_one(&e.path()))
        .collect()
}

fn read_one(path: &Path) -> Option<EditorFile> {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| {
        // one byte more than allowed, so that a longer file is seen as one
        f.take(
            u64::try_from(MAX_FILE)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
        )
        .read_to_end(&mut bytes)
    });
    if let Err(e) = read {
        tracing::debug!("skipped a discovery file: {}", e.kind());
        return None;
    }
    match parse(&bytes) {
        Ok(file) => Some(file),
        Err(e) => {
            tracing::debug!("skipped a discovery file: {e}");
            None
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    const TOKEN: &str = "abababababababababababababababababababababababababababababababab";

    #[test]
    fn a_file_is_private_and_goes_with_its_registration() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("editors");
        let reg = Registration::create_in(&folder, dir.path(), "sock", TOKEN).unwrap();
        assert_eq!(
            std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(reg.path()).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let files = read_folder(&folder);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].endpoint, "sock");
        let path = reg.path().to_path_buf();
        drop(reg);
        assert!(!path.exists());
        assert_eq!(read_folder(&folder).len(), 0);
    }

    #[test]
    fn a_folder_open_to_others_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("editors");
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Registration::create_in(&folder, dir.path(), "sock", TOKEN).is_err());
        assert_eq!(read_folder(&folder).len(), 0);
    }

    #[test]
    fn at_most_64_files_are_read_and_links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("editors");
        let first = Registration::create_in(&folder, dir.path(), "sock", TOKEN).unwrap();
        let text = std::fs::read_to_string(first.path()).unwrap();
        for i in 0..100 {
            std::fs::write(folder.join(format!("{i:016x}.json")), &text).unwrap();
        }
        assert_eq!(read_folder(&folder).len(), MAX_FILES);

        let other = tempfile::tempdir().unwrap();
        let target = other.path().join("t.json");
        std::fs::write(&target, &text).unwrap();
        let folder2 = dir.path().join("editors2");
        make_private_folder(&folder2).unwrap();
        std::os::unix::fs::symlink(&target, folder2.join("link.json")).unwrap();
        assert_eq!(read_folder(&folder2).len(), 0);
    }
}
