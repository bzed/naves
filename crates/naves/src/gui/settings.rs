// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editable project settings: validated on every change and saved to `naves.toml` when valid.

use std::path::{Path, PathBuf};

use naves_core::project::{Project, ProjectError};

/// The project being edited.
pub struct SettingsForm {
    dir: PathBuf,
    /// The values shown in the form; may be invalid while the user is typing.
    pub project: Project,
    /// Why the current values were not saved, in the user's words.
    pub error: Option<String>,
    /// What the file held when the form last read or wrote it.
    on_file: Project,
}

impl SettingsForm {
    /// Loads `<dir>/naves.toml`.
    ///
    /// # Errors
    ///
    /// Whatever [`Project::load`] reports.
    pub fn load(dir: &Path) -> Result<Self, ProjectError> {
        let project = Project::load(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            on_file: project.clone(),
            project,
            error: None,
        })
    }

    /// The project folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Call after a widget changed a value: saves the project if it is valid, otherwise keeps the file as
    /// it is and records the reason in [`SettingsForm::error`]. Returns whether the file was written.
    ///
    /// A fetch lists what it downloads while the form is open: the lists of sources and the real weather that the
    /// form did not change itself are taken from the file first.
    pub fn commit(&mut self) -> bool {
        // a file that cannot be read has nothing to keep; the save replaces it, as it always did
        if let Ok(saved) = Project::load(&self.dir) {
            keep_fetched(&mut self.project, &mut self.on_file, saved);
        }
        match self.project.save(&self.dir) {
            Ok(()) => {
                self.on_file = self.project.clone();
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }
}

/// Puts into `form` what a fetch writes (the lists of sources, the real weather) as `saved` has it, wherever
/// `form` still holds what `on_file` held. What is taken goes into `on_file` too: the save may be refused, and the
/// form still has not changed it.
fn keep_fetched(form: &mut Project, on_file: &mut Project, saved: Project) {
    macro_rules! keep {
        ($($list:ident),*) => {$(
            if form.sources.$list == on_file.sources.$list {
                on_file.sources.$list.clone_from(&saved.sources.$list);
                form.sources.$list = saved.sources.$list;
            }
        )*};
    }
    let real = |project: &Project| project.weather.as_ref().and_then(|w| w.real.clone());
    let fetched = real(&saved);
    keep!(dem, land_cover, osm, imagery, tree_cover);
    if real(form) == real(on_file) && real(form) != fetched {
        on_file
            .weather
            .get_or_insert_default()
            .real
            .clone_from(&fetched);
        form.weather.get_or_insert_default().real = fetched;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> (tempfile::TempDir, SettingsForm) {
        let dir = tempfile::tempdir().unwrap();
        Project::new("T", 47.5, 12.9, 2000.0)
            .save(dir.path())
            .unwrap();
        let form = SettingsForm::load(dir.path()).unwrap();
        (dir, form)
    }

    #[test]
    fn a_valid_edit_is_saved() {
        let (dir, mut form) = form();
        form.project.scale.height = 0.75;
        assert!(form.commit());
        assert!(form.error.is_none());
        assert!((Project::load(dir.path()).unwrap().scale.height - 0.75).abs() < 1e-9);
    }

    #[test]
    fn an_invalid_edit_keeps_the_file_and_explains() {
        let (dir, mut form) = form();
        let before = std::fs::read(dir.path().join("naves.toml")).unwrap();
        form.project.scale.horizontal = 3.0;
        assert!(!form.commit());
        assert!(form.error.as_deref().unwrap().contains("horizontal"));
        assert_eq!(
            std::fs::read(dir.path().join("naves.toml")).unwrap(),
            before
        );
        // fixing the value clears the message and saves
        form.project.scale.horizontal = 0.5;
        assert!(form.commit() && form.error.is_none());
    }

    #[test]
    fn a_change_keeps_the_sources_a_fetch_listed_meanwhile() {
        let (dir, mut form) = form();
        // a fetch of the missing data saves while the form shows what the file held before
        let mut fetched = Project::load(dir.path()).unwrap();
        fetched.sources.dem = vec!["dem/a.tif".into()];
        fetched.sources.land_cover = vec!["landcover/a.tif".into()];
        fetched.sources.osm = vec!["osm/a.osm.pbf".into()];
        fetched.save(dir.path()).unwrap();
        form.project.scale.height = 0.75;
        assert!(form.commit());
        let saved = Project::load(dir.path()).unwrap();
        assert_eq!(saved.sources, fetched.sources);
        assert!((saved.scale.height - 0.75).abs() < 1e-9);
        assert_eq!(form.project.sources, fetched.sources, "the form shows them");

        // a list the form itself changed is the form's
        form.project.sources.dem.clear();
        assert!(form.commit());
        assert_eq!(
            Project::load(dir.path()).unwrap().sources.dem,
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn a_second_fetch_is_not_lost_after_a_refused_change() {
        let (dir, mut form) = form();
        let list = |name: &str| {
            let mut fetched = Project::load(dir.path()).unwrap();
            fetched.sources.dem = vec![name.into()];
            fetched.save(dir.path()).unwrap();
        };
        list("dem/a.tif");
        form.project.scale.horizontal = 3.0;
        assert!(!form.commit());
        list("dem/b.tif");
        form.project.scale.horizontal = 0.5;
        assert!(form.commit());
        assert_eq!(
            Project::load(dir.path()).unwrap().sources.dem,
            vec![PathBuf::from("dem/b.tif")]
        );
    }

    #[test]
    fn loading_a_missing_project_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(SettingsForm::load(dir.path()).is_err());
    }
}
