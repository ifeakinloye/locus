//! Creating, opening, importing and deleting projects, and adding papers to them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::PoisonError;
use std::time::Duration;

use gpui::{
    ClipboardItem, Context, IntoElement, ParentElement, PathPromptOptions,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use locus_core::{Criterion, CriterionKind, LocusStore, Paper, Project};
use locus_pdf::PdfDocument;

use crate::app::{LocusApp, NoticeAction};
use crate::drag::DropZone;
use crate::library_folder::{
    apply_project_config_to_store, copy_pdf_into_project_folder, default_library_folder,
    detect_missing_and_restored_in_library, detect_vanished_project_folders, ensure_project_folder,
    normalize_path, pdf_exists_or_icloud, read_project_config, safe_folder_name,
    scan_library_changes, write_project_config,
};
use crate::modals::{ActiveModal, ModalKind, ResetScope, SettingsPage};
use crate::pdf_trash;
use crate::session::{PROJECT_ORDER, apply_project_order, import_reviewlens};
use crate::sidebar::{PinMotion, SETTLED_PAGE};
use crate::theme::Palette;
use crate::ui::{ButtonKind, button};
use crate::workspace::{
    HistoryStep, ListFilter, ListSort, PaperEntry, PdfState, SettledFilter, Workspace,
};

/// How long a pinned row stays lifted while it travels.
const PIN_MOTION: Duration = Duration::from_millis(700);

/// How often project folders are checked for new PDFs.
const FOLDER_POLL: Duration = Duration::from_secs(2);
const IGNORED_PDFS: &str = "ignored_folder_pdfs";
const IGNORED_FOLDERS: &str = "ignored_project_folders";
const DEFERRED_TRASH_NOTICE_PREF: &str = "deferred_trash_notice_v1";

impl LocusApp {
    /// Create a project and open it. Returns whether that worked.
    pub fn create_project(&mut self, name: &str, protocol: &str, cx: &mut Context<Self>) -> bool {
        let result = self.store.create_project(name, protocol);
        let Some(mut project) = self.saved(result, cx) else {
            return false;
        };
        self.give_folder(&mut project, cx);
        self.projects.push(project.clone());
        let result = Workspace::load(&self.store, project, None);
        let Some(workspace) = self.saved(result, cx) else {
            return false;
        };
        self.show_workspace(Some(workspace), cx);
        true
    }

    /// Cycle to the next (`+1`) or previous (`-1`) project with wrap-around.
    pub fn cycle_project(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.projects.len();
        if len < 2 {
            return;
        }
        let open_id = self
            .settings
            .last_project_id
            .as_deref()
            .or_else(|| self.workspace.as_ref().map(|ws| ws.project.id.as_str()));
        let current = open_id
            .and_then(|id| self.projects.iter().position(|p| p.id == id))
            .unwrap_or(0);
        let next_idx = (current as isize + delta).rem_euclid(len as isize) as usize;
        let next_id = self.projects[next_idx].id.clone();
        self.open_project(&next_id, cx);
    }

    /// Move a project to `to_index`, which sets the order of the switcher, its dots, swiping
    /// and cycling.
    pub fn reorder_project(&mut self, project_id: &str, to_index: usize, cx: &mut Context<Self>) {
        let Some(from) = self.projects.iter().position(|p| p.id == project_id) else {
            return;
        };
        let to = to_index.min(self.projects.len() - 1);
        if from == to {
            return;
        }
        let project = self.projects.remove(from);
        self.projects.insert(to, project);
        let ids: Vec<&str> = self.projects.iter().map(|p| p.id.as_str()).collect();
        let result = self
            .store
            .set_pref(PROJECT_ORDER, &serde_json::json!(ids).to_string());
        self.saved(result, cx);
        // The open project may have new neighbors.
        self.warm_neighbors(cx);
        cx.notify();
    }

    pub fn open_project(&mut self, id: &str, cx: &mut Context<Self>) {
        let open = self.workspace.as_ref().map(|ws| ws.project.id.as_str());
        if open == Some(id) {
            return;
        }
        let Some(project) = self.projects.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        // Remember the choice now, so a second click before this one loads wins.
        self.update_settings(|s| s.last_project_id = Some(project.id.clone()), cx);
        let store = self.store.clone();
        let last = self.last_papers.get(id).cloned();
        cx.spawn(async move |this, cx| {
            let wanted = project.id.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move { Workspace::load(&store, project, last.as_deref()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.settings.last_project_id.as_ref() != Some(&wanted) {
                    return;
                }
                match loaded {
                    Ok(workspace) => this.show_workspace(Some(workspace), cx),
                    Err(e) => {
                        // The choice goes back to the project still on screen.
                        let open = this.workspace.as_ref().map(|ws| ws.project.id.clone());
                        this.update_settings(|s| s.last_project_id = open, cx);
                        this.release_swipe_without_switching();
                        this.notice(format!("Couldn't open the project. {e}"), cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn show_workspace(&mut self, workspace: Option<Workspace>, cx: &mut Context<Self>) {
        self.commit_note(cx);
        let place = |ws: Option<&Workspace>| {
            let id = &ws?.project.id;
            self.projects.iter().position(|p| p.id == *id)
        };
        let mut switched = false;
        if let (Some(from), Some(to)) = (place(self.workspace.as_ref()), place(workspace.as_ref()))
            && from != to
        {
            self.project_switch_dir = if to > from { 1 } else { -1 };
            self.project_switch_gen += 1;
            switched = true;
        }
        // Before anything is replaced, so a swipe can keep the outgoing project in view.
        self.hand_over_swipe(workspace.as_ref().map(|ws| ws.project.id.as_str()));
        // A swiped project's rail is already in view.
        if switched && !self.swiped_in {
            let side = f32::from(self.project_switch_dir);
            self.enter_rail(side * 22.0, 260.0, 0.7);
        }
        self.row_flash = None;
        self.glide.from.clear();
        self.settle_undo_guard = None;
        self.history_pos = self.history_pos.wrapping_add(1);
        let leaving_tutorial = self
            .workspace
            .as_ref()
            .is_some_and(|ws| self.is_tutorial(&ws.project.id))
            && workspace
                .as_ref()
                .is_none_or(|ws| !self.is_tutorial(&ws.project.id));
        if let Some(ws) = &self.workspace
            && let Some(entry) = ws.current()
        {
            self.last_papers
                .insert(ws.project.id.clone(), entry.paper.id.clone());
        }
        self.workspace = workspace;
        if leaving_tutorial {
            self.cleanup_tutorial_on_leave(cx);
        }
        let jobs = self.screening.jobs();
        for entry in self.workspace.iter_mut().flat_map(|ws| &mut ws.papers) {
            entry.job = jobs.get(&entry.paper.id).cloned();
        }
        self.list_filter = ListFilter::All;
        self.list_menu = None;
        self.settled_open = false;
        self.settled_filter = SettledFilter::All;
        self.settled_limit = SETTLED_PAGE;
        self.paper_drag = None;
        self.pin_motion = None;
        self.list_rows.clear();
        self.list_state.reset(0);
        self.project_menu_open = false;
        let project_id = self.workspace.as_ref().map(|ws| ws.project.id.clone());
        let paper_id = self.current().map(|e| e.paper.id.clone());
        self.update_settings(
            |s| {
                s.last_project_id = project_id;
                s.last_paper_id = paper_id;
            },
            cx,
        );
        self.use_warm_pdf(cx);
        self.reset_paper_view(cx);
        self.warm_neighbors(cx);
        self.sync_library_folders_now(cx);
    }

    /// Rename the open project or change its protocol. A blank name is not saved.
    pub fn edit_project(&mut self, name: &str, protocol: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        let Some(ws) = &self.workspace else {
            return;
        };
        let same = ws.project.name == name && ws.project.protocol_text == protocol;
        if name.is_empty() || same {
            return;
        }
        let id = ws.project.id.clone();
        let result = self.store.update_project(&id, name, protocol);
        if self.saved(result, cx).is_none() {
            return;
        }
        let listed = self.projects.iter_mut().find(|p| p.id == id);
        for project in listed
            .into_iter()
            .chain(self.workspace.as_mut().map(|ws| &mut ws.project))
        {
            project.name = name.to_string();
            project.protocol_text = protocol.to_string();
        }
        self.rename_managed_project_folder(&id, name, cx);
        self.sync_project_config(&id);
        cx.notify();
    }

    fn count_project_folder_refs(&self, folder: &Path) -> usize {
        let norm = normalize_path(folder);
        self.projects
            .iter()
            .filter(|p| {
                p.folder_path
                    .as_deref()
                    .is_some_and(|f| normalize_path(Path::new(f)) == norm)
            })
            .count()
    }

    /// True when deleting the open project will also move its managed folder to system Trash.
    pub fn open_project_folder_moves_to_trash(&self) -> bool {
        if !pdf_trash::system_trash_supported() {
            return false;
        }
        let Some(folder) = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.project.folder_path.as_deref())
        else {
            return false;
        };
        let folder = Path::new(folder);
        pdf_trash::is_managed_project_folder(
            folder,
            self.library_root().as_deref(),
            self.count_project_folder_refs(folder),
        )
    }

    /// Keep a managed project's folder name in sync when the project is renamed, updating all
    /// stored paper paths inside that folder atomically (or rolling back on failure).
    fn rename_managed_project_folder(
        &mut self,
        project_id: &str,
        new_name: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.library_root() else {
            return;
        };
        let Some(old_str) = self
            .projects
            .iter()
            .find(|p| p.id == project_id)
            .and_then(|p| p.folder_path.clone())
        else {
            return;
        };
        let old_folder = PathBuf::from(&old_str);
        let shared = self.count_project_folder_refs(&old_folder);
        if !pdf_trash::is_managed_project_folder(&old_folder, Some(&root), shared) {
            return;
        }
        let desired = root.join(safe_folder_name(new_name));
        if old_folder.file_name() == desired.file_name() {
            return;
        }
        let old_norm = normalize_path(&old_folder);
        if desired.exists() && normalize_path(&desired) != old_norm {
            return;
        }
        if std::fs::rename(&old_folder, &desired).is_err() {
            return;
        }
        let new_str = desired.display().to_string();
        let papers = self.store.list_papers(project_id).unwrap_or_default();
        let mut rewritten: Vec<(String, String, String)> = Vec::new();
        for paper in papers {
            if paper.file_path.is_empty() {
                continue;
            }
            let p = Path::new(&paper.file_path);
            let rel = p
                .strip_prefix(&old_folder)
                .ok()
                .or_else(|| p.strip_prefix(&old_norm).ok());
            if let Some(rel) = rel {
                let updated = desired.join(rel).display().to_string();
                rewritten.push((paper.id, paper.file_path, updated));
            }
        }
        let mut db_ok = self
            .store
            .set_project_folder_path(project_id, Some(&new_str))
            .is_ok();
        let mut applied = 0usize;
        if db_ok {
            for (paper_id, _, updated) in &rewritten {
                if self.store.update_paper_file_path(paper_id, updated).is_ok() {
                    applied += 1;
                } else {
                    db_ok = false;
                    break;
                }
            }
        }
        if !db_ok {
            for (paper_id, original, _) in rewritten.iter().take(applied) {
                let _ = self.store.update_paper_file_path(paper_id, original);
            }
            let _ = self.store.set_project_folder_path(project_id, Some(&old_str));
            let _ = std::fs::rename(&desired, &old_folder);
            return;
        }
        if let Some(project) = self.projects.iter_mut().find(|p| p.id == project_id) {
            project.folder_path = Some(new_str.clone());
        }
        if let Some(ws) = self
            .workspace
            .as_mut()
            .filter(|ws| ws.project.id == project_id)
        {
            ws.project.folder_path = Some(new_str);
            let by_id: HashMap<&str, &str> = rewritten
                .iter()
                .map(|(pid, _, updated)| (pid.as_str(), updated.as_str()))
                .collect();
            for entry in &mut ws.papers {
                if let Some(updated) = by_id.get(entry.paper.id.as_str()) {
                    entry.paper.file_path = (*updated).to_string();
                }
            }
        }
        if self.ignored_project_folders.remove(&normalize_path(&desired)) {
            self.save_ignored_folder_items(cx);
        }
    }

    pub fn delete_open_project(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            return;
        };
        for entry in self.workspace.iter().flat_map(|ws| &ws.papers) {
            self.screening.forget(&entry.paper.id);
        }
        let folder = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.project.folder_path.clone());
        let root = self.library_root();
        let shared = folder
            .as_deref()
            .map(|f| self.count_project_folder_refs(Path::new(f)))
            .unwrap_or(0);
        let result = self.store.delete_project(&id);
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(folder) = folder {
            let folder_path = Path::new(&folder);
            let trashed = if pdf_trash::system_trash_supported() && !cfg!(test) {
                pdf_trash::trash_managed_project_folder(
                    folder_path,
                    root.as_deref(),
                    shared,
                    pdf_trash::move_to_system_trash,
                )
                .unwrap_or(false)
            } else {
                false
            };
            let norm = normalize_path(folder_path);
            if trashed {
                if self.ignored_project_folders.remove(&norm) {
                    self.save_ignored_folder_items(cx);
                }
            } else {
                self.ignored_project_folders.insert(norm);
                self.save_ignored_folder_items(cx);
            }
        }
        self.projects.retain(|p| p.id != id);
        self.note_editor = None;
        let next = self
            .projects
            .first()
            .cloned()
            .map(|p| Workspace::load(&self.store, p, None))
            .transpose();
        let next = self.saved(next, cx).flatten();
        self.show_workspace(next, cx);
        self.notice("Project deleted", cx);
    }

    pub fn import_reviewlens_library(&mut self, cx: &mut Context<Self>) {
        // Taken at once, so a second click can't import everything twice.
        let Some(path) = self.reviewlens_file.take() else {
            return;
        };
        self.project_menu_open = false;
        cx.notify();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let source = path.clone();
            let imported = cx
                .background_executor()
                .spawn(async move {
                    let count = import_reviewlens(&store, &source)?;
                    let mut projects = store.list_projects()?;
                    let first = projects.iter().rev().take(count).last().cloned();
                    apply_project_order(&store, &mut projects);
                    let workspace = first
                        .map(|p| Workspace::load(&store, p, None))
                        .transpose()?;
                    locus_core::Result::Ok((count, projects, workspace))
                })
                .await;
            let _ = this.update(cx, |this, cx| match imported {
                Ok((count, projects, workspace)) => {
                    this.projects = projects;
                    if workspace.is_some() {
                        this.show_workspace(workspace, cx);
                    }
                    let noun = if count == 1 { "project" } else { "projects" };
                    this.notice(format!("Imported {count} {noun}"), cx);
                }
                Err(e) => {
                    this.reviewlens_file = Some(path);
                    this.notice(format!("Couldn't import from ReviewLens. {e}"), cx);
                }
            });
        })
        .detach();
    }

    // --- Project folders --------------------------------------------------------------------

    fn library_root(&self) -> Option<PathBuf> {
        if self.scripted_chat {
            return None;
        }
        self.settings.library_folder.as_ref().map(PathBuf::from)
    }

    fn project_folders(&self) -> Vec<PathBuf> {
        self.projects
            .iter()
            .filter_map(|p| p.folder_path.as_ref().map(PathBuf::from))
            .collect()
    }

    /// Give a new project its folder in the library, if there is a library.
    fn give_folder(&mut self, project: &mut Project, cx: &mut Context<Self>) {
        let Some(root) = self.library_root() else {
            return;
        };
        let folder = match ensure_project_folder(&root, &project.name, &self.project_folders()) {
            Ok(folder) => folder,
            Err(e) => {
                self.notice(format!("Couldn't create the project folder. {e}"), cx);
                return;
            }
        };
        let path = folder.display().to_string();
        let result = self.store.set_project_folder_path(&project.id, Some(&path));
        if self.saved(result, cx).is_none() {
            return;
        }
        project.folder_path = Some(path);
        let _ = write_project_config(&self.store, &project.id, &folder);
        if self
            .ignored_project_folders
            .remove(&normalize_path(&folder))
        {
            self.save_ignored_folder_items(cx);
        }
    }

    /// Persist `locus-project.json` inside the project's folder when one is linked.
    pub fn sync_project_config(&self, project_id: &str) {
        if self.scripted_chat {
            return;
        }
        let folder = self
            .workspace
            .as_ref()
            .filter(|ws| ws.project.id == project_id)
            .and_then(|ws| ws.project.folder_path.as_deref())
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|p| p.id == project_id)
                    .and_then(|p| p.folder_path.as_deref())
            });
        if let Some(folder) = folder {
            let _ = write_project_config(&self.store, project_id, Path::new(folder));
        }
    }

    pub fn load_ignored_folder_items(&mut self) {
        let load = |key| -> HashSet<PathBuf> {
            self.store
                .get_pref(key)
                .ok()
                .flatten()
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default()
        };
        let (pdfs, folders) = (load(IGNORED_PDFS), load(IGNORED_FOLDERS));
        self.ignored_folder_pdfs = pdfs;
        self.ignored_project_folders = folders;
    }

    /// Kept across restarts, or removed papers and deleted projects would come back.
    fn save_ignored_folder_items(&mut self, cx: &mut Context<Self>) {
        let json = |paths: &HashSet<PathBuf>| {
            let paths: Vec<_> = paths.iter().filter_map(|p| p.to_str()).collect();
            serde_json::json!(paths).to_string()
        };
        let result = self
            .store
            .set_pref(IGNORED_PDFS, &json(&self.ignored_folder_pdfs))
            .and_then(|()| {
                self.store
                    .set_pref(IGNORED_FOLDERS, &json(&self.ignored_project_folders))
            });
        self.saved(result, cx);
    }

    pub fn set_library_folder(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        std::fs::create_dir_all(&path).map_err(|e| format!("Couldn't use that folder. {e}"))?;
        self.update_settings(|s| s.library_folder = Some(path.display().to_string()), cx);
        // Ensure existing projects without a folder get a synced folder inside the library root.
        let mut used = self.project_folders();
        let unlinked: Vec<(String, String)> = self
            .projects
            .iter()
            .filter(|p| p.folder_path.is_none() && !self.is_tutorial(&p.id))
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        for (id, name) in unlinked {
            if let Ok(dir) = ensure_project_folder(&path, &name, &used) {
                let dir_str = dir.display().to_string();
                if self.store.set_project_folder_path(&id, Some(&dir_str)).is_ok() {
                    let _ = write_project_config(&self.store, &id, &dir);
                    used.push(dir);
                    if let Some(p) = self.projects.iter_mut().find(|p| p.id == id) {
                        p.folder_path = Some(dir_str.clone());
                    }
                    if let Some(ws) = self
                        .workspace
                        .as_mut()
                        .filter(|ws| ws.project.id == id)
                    {
                        ws.project.folder_path = Some(dir_str);
                    }
                }
            }
        }
        self.start_folder_watcher(cx);
        self.sync_library_folders_now(cx);
        Ok(())
    }

    pub fn choose_library_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Locus folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    if let Err(e) = this.set_library_folder(path, cx) {
                        this.notice(e, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub fn open_library_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.settings.library_folder.clone() {
            let folder = PathBuf::from(&path);
            if folder.is_dir() {
                self.open_folder_in_file_manager(&folder, cx);
                return;
            }
        }
        let default = default_library_folder();
        if default.is_dir() {
            self.open_folder_in_file_manager(&default, cx);
        } else {
            self.open_settings_page(SettingsPage::General, window, cx);
        }
    }

    pub fn open_folder_in_file_manager(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !path.is_dir() {
            self.notice("Folder not found on disk", cx);
            return;
        }
        let program = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(target_os = "windows") {
            "explorer"
        } else {
            "xdg-open"
        };
        if let Err(e) = Command::new(program).arg(path).spawn() {
            self.notice(format!("Couldn't open the folder. {e}"), cx);
        }
    }

    pub fn start_folder_watcher(&mut self, cx: &mut Context<Self>) {
        if self._folder_watcher.is_some() || self.bench.enabled || self.scripted_chat {
            return;
        }
        self._folder_watcher = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FOLDER_POLL).await;
                let alive = this.update(cx, |this, cx| this.sync_library_folders_now(cx));
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Add what has appeared in project folders and the library folder, and detect missing or
    /// restored PDFs in reachable project folders.
    pub fn sync_library_folders_now(&mut self, cx: &mut Context<Self>) {
        self.surface_deferred_trash_notice(cx);
        if self.scripted_chat || self.folder_sync_in_flight {
            return;
        }
        let root = self.library_root();
        if root.is_none() && self.projects.iter().all(|p| p.folder_path.is_none()) {
            return;
        }
        let pruned_pdfs = pdf_trash::prune_missing_ignored_paths(&mut self.ignored_folder_pdfs);
        let pruned_folders =
            pdf_trash::prune_missing_ignored_paths(&mut self.ignored_project_folders);
        if pruned_pdfs || pruned_folders {
            self.save_ignored_folder_items(cx);
        }
        self.folder_sync_in_flight = true;
        let store = self.store.clone();
        let lock = self.folder_lock.clone();
        let ignored_pdfs = self.ignored_folder_pdfs.clone();
        let ignored_folders = self.ignored_project_folders.clone();
        let currently_missing: HashSet<String> = self
            .workspace
            .iter()
            .flat_map(|ws| &ws.papers)
            .filter(|e| matches!(e.pdf, PdfState::Missing))
            .map(|e| e.paper.id.clone())
            .collect();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
                    add_from_folders(
                        &store,
                        root.as_deref(),
                        &ignored_pdfs,
                        &ignored_folders,
                        &currently_missing,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.folder_sync_in_flight = false;
                this.show_folder_additions(found, cx);
            });
        })
        .detach();
    }

    fn show_folder_additions(&mut self, report: FolderSyncReport, cx: &mut Context<Self>) {
        let FolderSyncReport {
            mut added_papers,
            mut linked_papers,
            mut added_projects,
            missing_paper_ids,
            restored_paper_ids,
            removed_project_ids,
        } = report;
        if !removed_project_ids.is_empty() {
            let removed_set: HashSet<&str> =
                removed_project_ids.iter().map(String::as_str).collect();
            self.projects
                .retain(|p| !removed_set.contains(p.id.as_str()));
            let open_removed = self
                .workspace
                .as_ref()
                .is_some_and(|ws| removed_set.contains(ws.project.id.as_str()));
            if open_removed {
                self.note_editor = None;
                let next = self
                    .projects
                    .first()
                    .cloned()
                    .map(|p| Workspace::load(&self.store, p, None))
                    .transpose();
                let next = self.saved(next, cx).flatten();
                self.show_workspace(next, cx);
            } else {
                cx.notify();
            }
        }
        let mut changed_pdf_state = false;
        let mut reload_needed = false;
        if let Some(ws) = &mut self.workspace {
            let missing_set: HashSet<&str> = missing_paper_ids.iter().map(String::as_str).collect();
            let restored_set: HashSet<&str> =
                restored_paper_ids.iter().map(String::as_str).collect();
            for entry in &mut ws.papers {
                if missing_set.contains(entry.paper.id.as_str())
                    && !entry.paper.file_path.is_empty()
                    && !matches!(entry.pdf, PdfState::Missing | PdfState::Opening)
                {
                    entry.pdf = PdfState::Missing;
                    changed_pdf_state = true;
                } else if restored_set.contains(entry.paper.id.as_str())
                    && matches!(entry.pdf, PdfState::Missing)
                {
                    entry.pdf = PdfState::Unloaded;
                    changed_pdf_state = true;
                    reload_needed = true;
                }
            }
        }
        if reload_needed {
            self.load_papers(cx);
        }
        if changed_pdf_state {
            cx.notify();
        }

        // Something removed or deleted while the scan ran must stay gone.
        added_projects.retain(|project| {
            let gone = project.folder_path.as_ref().is_some_and(|f| {
                self.ignored_project_folders
                    .contains(&normalize_path(Path::new(f)))
            });
            if gone {
                let result = self.store.delete_project(&project.id);
                self.saved(result, cx);
            }
            !gone
        });
        added_papers.retain(|paper| {
            let path = Path::new(&paper.file_path);
            let ignored = self.ignored_folder_pdfs.contains(&normalize_path(path));
            let vanished = !paper.file_path.is_empty() && !pdf_exists_or_icloud(path);
            if ignored || vanished {
                let result = self.store.delete_paper(&paper.id);
                self.saved(result, cx);
            }
            !(ignored || vanished)
        });
        linked_papers.retain(|paper| {
            let path = Path::new(&paper.file_path);
            !self.ignored_folder_pdfs.contains(&normalize_path(path))
        });
        if added_papers.is_empty() && linked_papers.is_empty() && added_projects.is_empty() {
            return;
        }

        let mut auto_format_ids = Vec::new();
        let mut linked_count = 0usize;
        if let Some(ws) = &mut self.workspace {
            for linked in linked_papers
                .into_iter()
                .filter(|p| p.project_id == ws.project.id)
            {
                if let Some(entry) = ws.papers.iter_mut().find(|e| e.paper.id == linked.id) {
                    auto_format_ids.push(linked.id.clone());
                    entry.paper = linked;
                    entry.pdf = PdfState::Unloaded;
                    linked_count += 1;
                }
            }
            let new: Vec<Paper> = added_papers
                .into_iter()
                .filter(|p| p.project_id == ws.project.id && ws.paper(&p.id).is_none())
                .collect();
            let added_count = new.len();
            auto_format_ids.extend(new.iter().map(|p| p.id.clone()));
            let was_empty = ws.papers.is_empty();
            ws.papers.extend(new.into_iter().map(PaperEntry::new));
            if added_count > 0 || linked_count > 0 {
                if was_empty && added_count > 0 {
                    self.select_paper(0, cx);
                } else {
                    self.load_papers(cx);
                }
                if linked_count > 0 {
                    self.notice(
                        describe_import_with_links(linked_count, added_count, 0),
                        cx,
                    );
                } else {
                    let noun = if added_count == 1 { "paper" } else { "papers" };
                    self.notice(format!("Added {added_count} {noun} from project folder"), cx);
                }
            }
        }
        if !auto_format_ids.is_empty()
            && self.settings.auto_format_pdfs != locus_core::AutoFormatMode::Off
        {
            self.enqueue_auto_format(auto_format_ids, cx);
        }

        added_projects.retain(|p| self.projects.iter().all(|known| known.id != p.id));
        if !added_projects.is_empty() {
            let text = match added_projects.len() {
                1 => "Added project from Locus folder".to_string(),
                n => format!("Added {n} projects from Locus folder"),
            };
            let first = added_projects[0].clone();
            self.projects.extend(added_projects);
            if self.workspace.is_none() {
                let loaded = Workspace::load(&self.store, first, None);
                if let Some(workspace) = self.saved(loaded, cx) {
                    self.show_workspace(Some(workspace), cx);
                }
            }
            self.notice(text, cx);
        }
        self.warm_neighbors(cx);
        cx.notify();
    }

    // --- Papers -----------------------------------------------------------------------------

    pub fn choose_pdfs(&mut self, cx: &mut Context<Self>) {
        if self.workspace.is_none() {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import PDFs".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                let _ = this.update(cx, |this, cx| this.import_pdfs(paths, cx));
            }
        })
        .detach();
    }

    /// Add PDFs to the open project. Unique matches against existing unlinked records attach to
    /// those records (preserving their metadata and notes) instead of creating duplicates.
    /// Files are copied into the project's folder if it has one, and otherwise stay where they are.
    pub fn import_pdfs(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let project_id = ws.project.id.clone();
        let folder = ws.project.folder_path.clone().map(PathBuf::from);
        let mut known: HashSet<PathBuf> = ws
            .papers
            .iter()
            .filter(|e| !e.paper.file_path.trim().is_empty())
            .map(|e| PathBuf::from(&e.paper.file_path))
            .flat_map(|p| [normalize_path(&p), p])
            .collect();
        let pdfs: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")))
            .collect();
        if pdfs.is_empty() {
            self.notice("Only PDFs can be imported", cx);
            return;
        }
        let chosen = pdfs.len();
        let new: Vec<PathBuf> = pdfs
            .into_iter()
            .filter(|p| !known.contains(&normalize_path(p)) && known.insert(p.clone()))
            .collect();
        if new.is_empty() {
            self.notice(already_imported(chosen), cx);
            return;
        }

        let store = self.store.clone();
        let lock = self.folder_lock.clone();
        cx.spawn(async move |this, cx| {
            let project = project_id.clone();
            let (outcome, unreadable, copy_error) = cx
                .background_executor()
                .spawn(async move {
                    let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
                    let mut unreadable = 0;
                    let mut copy_error = None;
                    let existing = match store.list_papers(&project) {
                        Ok(papers) => papers,
                        Err(e) => return (Err(e), 0, None),
                    };
                    let mut saved: HashSet<PathBuf> = existing
                        .iter()
                        .filter(|p| !p.file_path.trim().is_empty())
                        .map(|p| normalize_path(Path::new(&p.file_path)))
                        .collect();
                    let unlinked: Vec<Paper> = existing
                        .into_iter()
                        .filter(|p| p.file_path.trim().is_empty())
                        .collect();

                    // Validate PDFs once up front so broken files are neither copied nor matched.
                    let mut readable_pdfs: Vec<(PathBuf, u32)> = Vec::new();
                    for path in new {
                        let Ok(pdf) = PdfDocument::open(&path) else {
                            unreadable += 1;
                            continue;
                        };
                        readable_pdfs.push((path, pdf.page_count() as u32));
                    }

                    let readable_paths: Vec<PathBuf> =
                        readable_pdfs.iter().map(|(p, _)| p.clone()).collect();
                    let matches: HashMap<PathBuf, String> =
                        locus_core::match_pdfs_to_unlinked_papers(&readable_paths, &unlinked)
                            .into_iter()
                            .collect();

                    let mut added: Vec<Paper> = Vec::new();
                    let mut linked: Vec<Paper> = Vec::new();
                    for (path, page_count) in readable_pdfs {
                        let matched_id = matches.get(&path).cloned();
                        let kept = match &folder {
                            Some(folder) => match copy_pdf_into_project_folder(&path, folder) {
                                Ok(kept) => kept,
                                Err(e) => {
                                    copy_error = Some(e);
                                    continue;
                                }
                            },
                            None => path,
                        };
                        let norm = normalize_path(&kept);
                        if !saved.insert(norm) {
                            continue;
                        }
                        if let Some(paper_id) = matched_id {
                            let file_path = kept.display().to_string();
                            if let Err(e) = store.relink_paper_pdf(&paper_id, &file_path, None) {
                                return (Err(e), unreadable, copy_error);
                            }
                            if let Err(e) =
                                store.update_paper_metadata(&paper_id, None, Some(page_count))
                            {
                                return (Err(e), unreadable, copy_error);
                            }
                            if let Ok(Some(updated)) = store.get_paper(&paper_id) {
                                linked.push(updated);
                            }
                        } else {
                            match store.add_paper(
                                &project,
                                &paper_title(&kept),
                                &kept.display().to_string(),
                                page_count,
                            ) {
                                Ok(paper) => added.push(paper),
                                Err(e) => return (Err(e), unreadable, copy_error),
                            }
                        }
                    }
                    (Ok((linked, added)), unreadable, copy_error)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some((linked, added)) = this.saved(outcome, cx) else {
                    return;
                };
                // Importing a file again brings back one that was removed.
                let mut unignored = false;
                for paper in linked.iter().chain(added.iter()) {
                    let path = normalize_path(Path::new(&paper.file_path));
                    unignored |= this.ignored_folder_pdfs.remove(&path);
                }
                if unignored {
                    this.save_ignored_folder_items(cx);
                }
                let linked_count = linked.len();
                let added_count = added.len();
                let Some(ws) = this
                    .workspace
                    .as_mut()
                    .filter(|ws| ws.project.id == project_id)
                else {
                    return;
                };
                let mut format_ids = Vec::new();
                let mut first_linked_idx = None;
                for paper in linked {
                    if let Some(pos) = ws.papers.iter().position(|e| e.paper.id == paper.id) {
                        first_linked_idx.get_or_insert(pos);
                        format_ids.push(paper.id.clone());
                        ws.papers[pos].paper = paper;
                        ws.papers[pos].pdf = PdfState::Unloaded;
                    }
                }
                let first_new = ws.papers.len();
                let new: Vec<Paper> = added
                    .into_iter()
                    .filter(|p| ws.paper(&p.id).is_none())
                    .collect();
                format_ids.extend(new.iter().map(|p| p.id.clone()));
                ws.papers.extend(new.into_iter().map(PaperEntry::new));
                if ws.papers.len() > first_new {
                    this.select_paper(first_new, cx);
                } else if let Some(idx) = first_linked_idx {
                    this.select_paper(idx, cx);
                }
                if linked_count > 0 {
                    this.load_papers(cx);
                }
                if !format_ids.is_empty()
                    && this.settings.auto_format_pdfs != locus_core::AutoFormatMode::Off
                {
                    this.enqueue_auto_format(format_ids, cx);
                }
                if let Some(e) = copy_error {
                    this.notice(format!("Couldn't copy into the project folder. {e}"), cx);
                } else if linked_count == 0 && added_count == 0 && unreadable == 0 {
                    this.notice(already_imported(chosen), cx);
                } else {
                    this.notice(
                        describe_import_with_links(linked_count, added_count, unreadable),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Every `.pdf` directly inside a chosen folder.
    pub fn choose_folder(&mut self, cx: &mut Context<Self>) {
        if self.workspace.is_none() {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Import folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = chosen.await else {
                return;
            };
            let paths = cx
                .background_executor()
                .spawn(async move {
                    let mut paths: Vec<PathBuf> = folders
                        .iter()
                        .flat_map(std::fs::read_dir)
                        .flatten()
                        .flatten()
                        .map(|file| file.path())
                        .collect();
                    paths.sort();
                    paths
                })
                .await;
            let _ = this.update(cx, |this, cx| this.import_pdfs(paths, cx));
        })
        .detach();
    }

    // --- One paper --------------------------------------------------------------------------

    fn paper(&self, id: &str) -> Option<&PaperEntry> {
        self.workspace.as_ref()?.paper(id)
    }

    /// Stop any AI work for a paper and discard what it has not delivered yet.
    fn stop_ai_for(&mut self, id: &str) {
        self.screening.forget(id);
        self.drop_reply(id);
        if let Some(entry) = self.paper_mut(id) {
            entry.job = None;
        }
    }

    pub fn set_settled(&mut self, id: &str, settled: bool, cx: &mut Context<Self>) -> bool {
        let result = self.store.set_paper_settled(id, settled);
        if self.saved(result, cx).is_none() {
            return false;
        }
        if let Some(entry) = self.paper_mut(id) {
            entry.paper.settled = settled;
        }
        cx.notify();
        true
    }

    pub fn toggle_settle_paper(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(settled) = self.paper(id).map(|e| !e.paper.settled) else {
            return;
        };
        if self.change_settled(id, settled, cx) {
            if settled {
                self.notice_settle_undo("Settled", id.to_string(), false, cx);
            } else {
                self.notice("Reopened", cx);
            }
        }
    }

    pub fn toggle_pin_paper(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(pinned) = self.paper(id).map(|e| !e.paper.pinned) else {
            return;
        };
        let from = self.active_slot(id);
        let result = self.store.set_paper_pinned(id, pinned);
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(entry) = self.paper_mut(id) {
            entry.paper.pinned = pinned;
        }
        // The row is about to leave from under the pointer.
        self.hovered_paper = None;
        self.pin_motion = None;
        if let (Some(from), Some(to)) = (from, self.active_slot(id)) {
            self.move_row(id, pinned, (from, to), cx);
        }
        cx.notify();
    }

    /// Let the reviewer watch a paper travel to where pinning or unpinning put it.
    fn move_row(
        &mut self,
        id: &str,
        pinned: bool,
        (from_slot, to_slot): (usize, usize),
        cx: &mut Context<Self>,
    ) {
        self.pin_serial += 1;
        let serial = self.pin_serial;
        self.pin_motion = Some(PinMotion {
            paper_id: id.to_string(),
            pinned,
            from_slot,
            to_slot,
            reach: f32::from(self.list_state.viewport_bounds().size.height),
            serial,
        });
        self.list_state.scroll_to_reveal_item(to_slot);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PIN_MOTION).await;
            let _ = this.update(cx, |this, cx| {
                if this.pin_motion.as_ref().is_some_and(|m| m.serial == serial) {
                    this.pin_motion = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Drop a dragged paper into a section, beside a neighbor there if it has one.
    pub fn move_to_zone(
        &mut self,
        id: &str,
        zone: DropZone,
        from: DropZone,
        beside: Option<(String, bool)>,
        cx: &mut Context<Self>,
    ) {
        if zone == DropZone::Settled {
            if from != zone && self.change_settled(id, true, cx) {
                // It drops from just above Settled, where it was let go.
                if let Some(flash) = &mut self.row_flash {
                    flash.slot = Some(usize::MAX);
                }
                self.notice_settle_undo("Settled", id.to_string(), false, cx);
            }
            return;
        }
        if from == DropZone::Settled {
            if !self.change_settled(id, false, cx) {
                return;
            }
            // It was dropped into place, so it does not rise into it as well.
            self.row_flash = None;
        }
        let pinned = zone == DropZone::Pinned;
        if self.paper(id).is_some_and(|e| e.paper.pinned != pinned) {
            let result = self.store.set_paper_pinned(id, pinned);
            if self.saved(result, cx).is_none() {
                return;
            }
            if let Some(entry) = self.paper_mut(id) {
                entry.paper.pinned = pinned;
            }
        }
        if let Some((neighbor, below)) = beside {
            self.place_beside(id, &neighbor, below, cx);
        }
        self.pin_motion = None;
        cx.notify();
    }

    /// Save the manual order with `id` next to `neighbor`.
    fn place_beside(&mut self, id: &str, neighbor: &str, below: bool, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let at = |id: &str| ws.papers.iter().position(|e| e.paper.id == id);
        let (Some(dragged), Some(neighbor)) = (at(id), at(neighbor)) else {
            return;
        };
        let Some(order) = ws.arranged(self.list_sort, dragged, neighbor, below) else {
            return;
        };
        let ids: Vec<String> = order
            .iter()
            .map(|&i| ws.papers[i].paper.id.clone())
            .collect();
        let result = self.store.reorder_papers(&ws.project.id, &ids);
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(ws) = &mut self.workspace {
            ws.apply_order(&order);
        }
        self.list_sort = ListSort::Default;
    }

    /// Take a paper out of the open list, moving the selection to a neighbor. Returns where it
    /// was. The store has already been updated.
    fn drop_from_list(&mut self, id: &str, cx: &mut Context<Self>) -> Option<usize> {
        let shown = self.visible_papers();
        let ws = self.workspace.as_ref()?;
        let idx = ws.papers.iter().position(|e| e.paper.id == id)?;
        let was_selected = ws.selected == idx;
        let neighbor = |list: &[usize]| {
            let at = list.iter().position(|&i| i == idx)?;
            list.get(at + 1).or(list[..at].last()).copied()
        };
        let select = if was_selected {
            neighbor(&shown)
                .or_else(|| neighbor(&ws.ordered(self.list_sort)))
                .unwrap_or(0)
        } else {
            ws.selected
        };
        if was_selected {
            self.note_editor = None;
        }
        let ws = self.workspace.as_mut()?;
        ws.history.forget(id);
        self.history_pos = self.history_pos.wrapping_add(1);
        ws.papers.remove(idx);
        ws.selected = if select > idx { select - 1 } else { select };
        if was_selected {
            let next = self.current().map(|e| e.paper.id.clone());
            self.update_settings(|s| s.last_paper_id = next, cx);
            self.reset_paper_view(cx);
        }
        cx.notify();
        Some(idx)
    }

    pub fn move_paper_to_project(
        &mut self,
        id: &str,
        target_project_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let target = self.projects.iter().find(|p| p.id == target_project_id);
        let Some(name) = target.map(|p| p.name.clone()) else {
            return;
        };
        if self
            .paper(id)
            .is_none_or(|e| e.paper.project_id == target_project_id)
        {
            return;
        }
        self.commit_note(cx);
        self.stop_ai_for(id);
        let result = self.store.move_paper_to_project(id, target_project_id);
        if self.saved(result, cx).is_none() {
            return;
        }
        self.drop_from_list(id, cx);
        self.notice(format!("Moved to {name}"), cx);
    }

    /// Read a paper's saved record again, keeping its PDF and what was found in it.
    fn reload_entry(&mut self, id: &str, cx: &mut Context<Self>) {
        let fresh = self.store.get_paper(id).and_then(|paper| {
            paper
                .map(|paper| PaperEntry::load(&self.store, paper))
                .transpose()
        });
        let Some(Some(fresh)) = self.saved(fresh, cx) else {
            return;
        };
        if let Some(entry) = self.paper_mut(id) {
            entry.paper = fresh.paper;
            entry.assessments = fresh.assessments;
            entry.primary_run = fresh.primary_run;
            entry.secondary_run = fresh.secondary_run;
            entry.chat = fresh.chat;
        }
        if self.is_current(id) {
            self.active_highlight = None;
            self.expanded_criteria.clear();
        }
        cx.notify();
    }

    /// Forget what the AI concluded. The reviewer's decision, note and chat stay.
    pub fn reset_paper_analysis(&mut self, id: &str, cx: &mut Context<Self>) {
        self.stop_ai_for(id);
        let result = self.store.reset_paper_analysis(id);
        if self.saved(result, cx).is_none() {
            return;
        }
        self.reload_entry(id, cx);
        self.notice("Analysis reset", cx);
    }

    /// Start a paper over, as if it had just been imported.
    pub fn reset_paper_screening(&mut self, id: &str, cx: &mut Context<Self>) {
        self.stop_ai_for(id);
        if self.is_current(id) {
            self.note_editor = None;
        }
        let result = self.store.reset_paper_screening(id);
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(ws) = &mut self.workspace {
            ws.history.forget(id);
            self.history_pos = self.history_pos.wrapping_add(1);
        }
        self.reload_entry(id, cx);
        self.notice("Screening reset", cx);
    }

    /// Ask before removing a paper.
    pub fn request_remove_paper(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(title) = self.paper(id).map(|e| e.display_title().to_string()) else {
            return;
        };
        self.commit_note(cx);
        self.paper_menu = None;
        self.modal = ActiveModal::ConfirmRemove {
            paper_id: id.to_string(),
            title,
        };
        cx.notify();
    }

    pub fn request_reset(&mut self, id: &str, scope: ResetScope, cx: &mut Context<Self>) {
        let Some(title) = self.paper(id).map(|e| e.display_title().to_string()) else {
            return;
        };
        self.commit_note(cx);
        self.paper_menu = None;
        self.modal = ActiveModal::ConfirmReset {
            paper_id: id.to_string(),
            title,
            scope,
        };
        cx.notify();
    }

    /// Whether removing `paper_id` will park its managed-folder PDF for Trash (Undo restores it).
    pub fn paper_pdf_moves_to_trash(&self, paper_id: &str) -> bool {
        let Some(entry) = self.paper(paper_id) else {
            return false;
        };
        if entry.paper.file_path.is_empty() {
            return false;
        }
        let folder = self
            .workspace
            .as_ref()
            .filter(|ws| ws.project.id == entry.paper.project_id)
            .and_then(|ws| ws.project.folder_path.as_deref())
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|p| p.id == entry.paper.project_id)
                    .and_then(|p| p.folder_path.as_deref())
            })
            .map(Path::new);
        let file_path = Path::new(&entry.paper.file_path);
        let refs = count_paper_path_refs(&self.store, file_path);
        pdf_trash::is_managed_removable_pdf(file_path, folder, refs)
    }

    /// Flush any journaled parked PDFs left over from a previous launch (or superseded Undo).
    pub fn sweep_pdf_trash_on_launch(&self) -> pdf_trash::SweepReport {
        let report = pdf_trash::sweep_journal(&self.store, None, pdf_trash::move_to_system_trash);
        if report.deferred > 0 {
            let _ = self
                .store
                .set_pref(DEFERRED_TRASH_NOTICE_PREF, &report.deferred.to_string());
        }
        report
    }

    fn surface_deferred_trash_notice(&mut self, cx: &mut Context<Self>) {
        let Ok(Some(raw)) = self.store.get_pref(DEFERRED_TRASH_NOTICE_PREF) else {
            return;
        };
        let _ = self.store.set_pref(DEFERRED_TRASH_NOTICE_PREF, "");
        if let Ok(count) = raw.trim().parse::<usize>()
            && count > 0
        {
            self.notice(describe_deferred_trash(count), cx);
        }
    }

    fn flush_superseded_removed_trash(&mut self, cx: &mut Context<Self>) {
        let Some((backup, _)) = &self.removed_paper else {
            return;
        };
        if let Some(entry) = pdf_trash::find_entry_for_paper(&self.store, &backup.paper.id) {
            let report = pdf_trash::sweep_journal(
                &self.store,
                Some(&entry.id),
                pdf_trash::move_to_system_trash,
            );
            if report.deferred > 0 {
                self.notice(describe_deferred_trash(report.deferred), cx);
            }
        }
    }

    /// Remove a paper with its decision, results and chat, keeping them to hand for an undo.
    /// Regular files directly inside a managed project folder and unreferenced by other papers are
    /// journaled into `.locus-trash/` first, then moved to Trash when Undo is superseded or at
    /// next launch. Unmanaged files stay untouched on disk.
    pub fn confirm_remove_paper(&mut self, id: &str, cx: &mut Context<Self>) {
        self.flush_superseded_removed_trash(cx);
        self.stop_ai_for(id);

        let project_folder = self.paper(id).and_then(|entry| {
            let folder = self
                .workspace
                .as_ref()
                .filter(|ws| ws.project.id == entry.paper.project_id)
                .and_then(|ws| ws.project.folder_path.clone())
                .or_else(|| {
                    self.projects
                        .iter()
                        .find(|p| p.id == entry.paper.project_id)
                        .and_then(|p| p.folder_path.clone())
                })?;
            Some((entry.paper.file_path.clone(), PathBuf::from(folder)))
        });

        let parked = if let Some((ref file_path, ref folder)) = project_folder
            && !file_path.is_empty()
            && pdf_trash::is_managed_removable_pdf(
                Path::new(file_path),
                Some(folder),
                count_paper_path_refs(&self.store, Path::new(file_path)),
            ) {
            match pdf_trash::park_pdf(&self.store, id, Path::new(file_path), folder) {
                Ok(entry) => Some(entry),
                Err(e) => {
                    self.notice(format!("Couldn't remove the PDF. {e}"), cx);
                    return;
                }
            }
        } else {
            None
        };

        let result = self.store.remove_paper_with_backup(id);
        let Some(backup) = self.saved(result, cx) else {
            if let Some(entry) = parked {
                let _ = pdf_trash::rollback_park(&self.store, &entry);
            }
            return;
        };

        if parked.is_none() && !backup.paper.file_path.is_empty() {
            self.ignored_folder_pdfs
                .insert(normalize_path(Path::new(&backup.paper.file_path)));
            self.save_ignored_folder_items(cx);
        }
        let Some(idx) = self.drop_from_list(id, cx) else {
            return;
        };
        self.removed_paper = Some((backup, idx));
        self.notice_with("Removed from project", NoticeAction::UndoRemove, cx);
    }

    pub fn undo_remove(&mut self, cx: &mut Context<Self>) {
        let Some((backup, idx)) = self.removed_paper.take() else {
            return;
        };
        let result = self.store.restore_removed_paper(&backup);
        if self.saved(result, cx).is_none() {
            self.removed_paper = Some((backup, idx));
            return;
        }
        if let Some(entry) = pdf_trash::find_entry_for_paper(&self.store, &backup.paper.id) {
            match pdf_trash::restore_parked_pdf(&self.store, &entry) {
                Ok(Some(restored_path)) if restored_path != entry.original_path => {
                    let result = self
                        .store
                        .update_paper_file_path(&backup.paper.id, &restored_path.display().to_string());
                    self.saved(result, cx);
                }
                Ok(_) => {}
                Err(e) => {
                    self.notice(format!("Restored paper, but couldn't restore the PDF. {e}"), cx);
                }
            }
        }
        let path = normalize_path(Path::new(&backup.paper.file_path));
        if self.ignored_folder_pdfs.remove(&path) {
            self.save_ignored_folder_items(cx);
        }
        let id = &backup.paper.id;
        let here = self
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.project.id == backup.paper.project_id && ws.paper(id).is_none());
        if here {
            let restored = self.store.get_paper(id).and_then(|paper| {
                paper
                    .map(|paper| PaperEntry::load(&self.store, paper))
                    .transpose()
            });
            if let Some(Some(entry)) = self.saved(restored, cx)
                && let Some(ws) = &mut self.workspace
            {
                let at = idx.min(ws.papers.len());
                ws.papers.insert(at, entry);
                self.select_paper(at, cx);
            }
        }
        self.notice("Paper restored", cx);
    }

    pub fn undo_settle(&mut self, history_pos: usize, cx: &mut Context<Self>) {
        let Some(guard) = self.settle_undo_guard.take() else {
            return;
        };
        let valid = self.history_pos == history_pos
            && guard.history_pos == history_pos
            && self.workspace.as_ref().is_some_and(|ws| {
                ws.project.id == guard.project_id
                    && ws.history.peek(HistoryStep::Undo).is_some_and(|entry| {
                        entry.paper_id == guard.expected_paper_id
                            && entry.settled == guard.expected_settled_before
                    })
            });
        if valid {
            self.step_history(HistoryStep::Undo, cx);
        }
    }

    pub fn run_notice_action(
        &mut self,
        action: NoticeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            NoticeAction::OpenSettings => self.open_modal(ModalKind::Settings, window, cx),
            NoticeAction::EditProtocol => self.open_modal(ModalKind::Protocol, window, cx),
            NoticeAction::UndoRemove => self.undo_remove(cx),
            NoticeAction::UndoSettle { history_pos } => self.undo_settle(history_pos, cx),
            NoticeAction::UndoSettingsReset => self.undo_settings_reset(window, cx),
        }
    }

    pub fn show_paper_in_finder(&mut self, id: &str, cx: &mut Context<Self>) {
        let path = self.paper(id).map(|e| PathBuf::from(&e.paper.file_path));
        let Some(path) = path.filter(|p| p.is_file()) else {
            self.notice("PDF file not found on disk", cx);
            return;
        };
        let folder = path.parent().unwrap_or(Path::new("."));
        let opened = if cfg!(target_os = "macos") {
            Command::new("open").arg("-R").arg(&path).spawn()
        } else if cfg!(target_os = "windows") {
            Command::new("explorer")
                .arg(format!("/select,{}", path.display()))
                .spawn()
        } else {
            Command::new("xdg-open").arg(folder).spawn()
        };
        if let Err(e) = opened {
            self.notice(format!("Couldn't open the folder. {e}"), cx);
        }
    }

    pub fn copy_paper_citation(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(citation) = self.paper(id).map(PaperEntry::citation_text) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(citation));
        self.notice("Citation copied", cx);
    }

    // --- Linking a PDF ----------------------------------------------------------------------

    pub fn choose_pdf_to_link(&mut self, id: String, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Link PDF".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.link_pdf(&id, path, cx));
            }
        })
        .detach();
    }

    /// Link or relink a paper to a readable PDF. Allows both unlinked and missing-file papers.
    /// If another untouched auto-imported paper already references that path, it is merged away;
    /// if another paper with screening work owns it, the relink is refused.
    pub fn link_pdf(&mut self, id: &str, path: PathBuf, cx: &mut Context<Self>) {
        let Some(entry) = self.paper(id) else {
            return;
        };
        let old_page_count = entry.paper.page_count;
        let was_analyzed = entry.paper.last_analyzed_at.is_some();
        let Ok(pdf) = PdfDocument::open(&path) else {
            self.notice("That file isn't a readable PDF", cx);
            return;
        };
        let new_page_count = pdf.page_count() as u32;
        let target_norm = normalize_path(&path);
        let file_path = path.display().to_string();

        let duplicate = find_paper_by_path(&self.store, &target_norm, id);
        let merge_dup_id = match duplicate {
            Some(dup_id) => match self.store.paper_has_screening_work(&dup_id) {
                Ok(true) => {
                    self.notice(
                        "Couldn't link it. Another paper with screening work already uses that PDF.",
                        cx,
                    );
                    return;
                }
                Ok(false) => Some(dup_id),
                Err(e) => {
                    self.notice(format!("Couldn't link it. {e}"), cx);
                    return;
                }
            },
            None => None,
        };

        let result = self
            .store
            .relink_paper_pdf(id, &file_path, merge_dup_id.as_deref());
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(dup_id) = merge_dup_id {
            if let Some(ws) = &mut self.workspace
                && let Some(pos) = ws.papers.iter().position(|e| e.paper.id == dup_id)
            {
                let was_before_selected = pos < ws.selected;
                ws.papers.remove(pos);
                if was_before_selected {
                    ws.selected = ws.selected.saturating_sub(1);
                }
            }
        }
        if self.ignored_folder_pdfs.remove(&target_norm) {
            self.save_ignored_folder_items(cx);
        }
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        if let Some(entry) = self.paper_mut(id) {
            entry.paper.file_path = file_path;
            entry.paper.original_file_name = file_name;
            entry.paper.page_count = new_page_count;
            entry.pdf = PdfState::Unloaded;
        }
        self.load_papers(cx);
        let notice = if was_analyzed && old_page_count > 0 && new_page_count != old_page_count {
            "PDF relinked. Page count changed — consider re-analyzing."
        } else {
            "PDF linked"
        };
        self.notice(notice, cx);
        cx.notify();
    }

    // --- Criteria and flags -----------------------------------------------------------------

    /// Add a criterion to a project, which may no longer be the open one.
    pub fn add_criterion(
        &mut self,
        project_id: &str,
        title: &str,
        description: &str,
        kind: CriterionKind,
        approved: bool,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .store
            .add_criterion(project_id, title, description, kind, approved);
        if let Some(criterion) = self.saved(result, cx)
            && let Some(ws) = &mut self.workspace
            && ws.project.id == project_id
        {
            ws.criteria.push(criterion);
        }
        self.sync_project_config(project_id);
        cx.notify();
    }

    pub fn save_criterion(&mut self, criterion: Criterion, cx: &mut Context<Self>) {
        let project_id = criterion.project_id.clone();
        let result = self.store.update_criterion(&criterion);
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(shown) = self
            .workspace
            .as_mut()
            .and_then(|ws| ws.criteria.iter_mut().find(|c| c.id == criterion.id))
        {
            *shown = criterion;
        }
        self.refresh_criterion_times();
        self.sync_project_config(&project_id);
        cx.notify();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn delete_criterion(&mut self, id: &str, cx: &mut Context<Self>) {
        self.delete_criterion_with_reassignment(id, None, cx);
    }

    pub fn delete_criterion_with_reassignment(
        &mut self,
        id: &str,
        replacement_criterion_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let project_id = self.workspace.as_ref().map(|ws| ws.project.id.clone());
        let result = self
            .store
            .delete_criterion_with_reassignment(id, replacement_criterion_id);
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(ws) = &mut self.workspace {
            ws.criteria.retain(|c| c.id != id);
            for entry in &mut ws.papers {
                entry.assessments.retain(|a| a.criterion_id != id);
                if entry.paper.user_exclusion_criterion_id.as_deref() == Some(id) {
                    if entry.paper.user_decision == Some(locus_core::Decision::Exclude) {
                        entry.paper.user_exclusion_criterion_id =
                            replacement_criterion_id.map(String::from);
                        entry.paper.exclusion_reason_cleared =
                            replacement_criterion_id.is_none();
                    } else {
                        entry.paper.user_exclusion_criterion_id = None;
                    }
                }
            }
        }
        if let Some(project_id) = project_id {
            self.sync_project_config(&project_id);
        }
        cx.notify();
    }

    pub fn set_hide_ai_until_decided(&mut self, hide: bool, cx: &mut Context<Self>) {
        let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            return;
        };
        let result = self.store.set_project_hide_ai_until_decided(&project_id, hide);
        if self.saved(result, cx).is_none() {
            return;
        }
        for project in self
            .projects
            .iter_mut()
            .filter(|p| p.id == project_id)
            .chain(
                self.workspace
                    .as_mut()
                    .filter(|ws| ws.project.id == project_id)
                    .map(|ws| &mut ws.project),
            )
        {
            project.hide_ai_until_decided = hide;
        }
        self.sync_project_config(&project_id);
        cx.notify();
    }

    /// Move a criterion up (`-1`) or down (`1`). Order decides which failure is the reason
    /// given for an exclusion.
    pub fn move_criterion(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let Some(from) = ws.criteria.iter().position(|c| c.id == id) else {
            return;
        };
        let Some(to) = from
            .checked_add_signed(delta)
            .filter(|to| *to < ws.criteria.len())
        else {
            return;
        };
        let mut criteria = ws.criteria.clone();
        criteria.swap(from, to);
        for (position, c) in criteria.iter_mut().enumerate() {
            c.position = position as i32;
        }
        let ids: Vec<String> = criteria.iter().map(|c| c.id.clone()).collect();
        let project_id = ws.project.id.clone();
        let result = self.store.reorder_criteria(&project_id, &ids);
        if self.saved(result, cx).is_some()
            && let Some(ws) = &mut self.workspace
        {
            ws.criteria = criteria;
            self.sync_project_config(&project_id);
        }
        cx.notify();
    }

    pub fn delete_flag(&mut self, id: &str, cx: &mut Context<Self>) {
        let project_id = self.workspace.as_ref().map(|ws| ws.project.id.clone());
        let result = self.store.delete_flag(id);
        if self.saved(result, cx).is_none() {
            return;
        }
        if let Some(ws) = &mut self.workspace {
            ws.flags.retain(|f| f.id != id);
        }
        if let Some(project_id) = project_id {
            self.sync_project_config(&project_id);
        }
        self.rescan_flags(cx);
        cx.notify();
    }

    // --- First launch -----------------------------------------------------------------------

    pub fn render_welcome(&self, t: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .bg(t.window_solid)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .children(
                (t.grain_opacity > 0.001)
                    .then(|| crate::theme::grain_layer(self.grain_image.clone(), t.grain_opacity)),
            )
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Screen papers against your protocol"),
            )
            .child(
                div()
                    .text_size(px(13.5))
                    .text_color(t.text_secondary)
                    .child("Every AI suggestion links to the sentence behind it."),
            )
            .child(
                div()
                    .pt(px(18.))
                    .flex()
                    .gap(px(8.))
                    .child(
                        button("welcome-create", "Create project", ButtonKind::Primary, t)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(ModalKind::NewProject, window, cx);
                            })),
                    )
                    .children(self.reviewlens_file.is_some().then(|| {
                        button(
                            "welcome-import",
                            "Import from ReviewLens",
                            ButtonKind::Secondary,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.import_reviewlens_library(cx);
                        }))
                    }))
                    .child(
                        button(
                            "welcome-tutorial",
                            "Try tutorial project",
                            ButtonKind::Secondary,
                            t,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_tutorial_project(window, cx);
                        })),
                    ),
            )
    }
}

fn paper_title(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().replace('_', " "))
        .unwrap_or_else(|| "Untitled".into())
}

fn already_imported(chosen: usize) -> &'static str {
    if chosen == 1 {
        "That PDF is already in this project"
    } else {
        "Those PDFs are already in this project"
    }
}

/// A PDF that opens, with its page count. One still being written fails here and is picked up
/// by a later scan.
fn readable(path: PathBuf) -> Option<(PathBuf, u32)> {
    let pages = PdfDocument::open(&path).ok()?.page_count() as u32;
    Some((path, pages))
}

fn count_paper_path_refs(store: &LocusStore, target: &Path) -> usize {
    let target_norm = normalize_path(target);
    let Ok(projects) = store.list_projects() else {
        return 1;
    };
    let mut count = 0usize;
    for project in projects {
        if let Ok(papers) = store.list_papers(&project.id) {
            for paper in papers {
                if !paper.file_path.is_empty()
                    && normalize_path(Path::new(&paper.file_path)) == target_norm
                {
                    count += 1;
                }
            }
        }
    }
    count
}

fn find_paper_by_path(store: &LocusStore, target_norm: &Path, exclude_id: &str) -> Option<String> {
    let projects = store.list_projects().ok()?;
    for project in projects {
        let Ok(papers) = store.list_papers(&project.id) else {
            continue;
        };
        for paper in papers {
            if paper.id != exclude_id
                && !paper.file_path.is_empty()
                && normalize_path(Path::new(&paper.file_path)) == target_norm
            {
                return Some(paper.id);
            }
        }
    }
    None
}

#[derive(Default)]
struct FolderSyncReport {
    added_papers: Vec<Paper>,
    linked_papers: Vec<Paper>,
    added_projects: Vec<Project>,
    missing_paper_ids: Vec<String>,
    restored_paper_ids: Vec<String>,
    removed_project_ids: Vec<String>,
}

/// Save what the folders hold that the library does not, report missing/restored papers in
/// reachable project folders, prune untouched empty projects whose managed folder was deleted
/// in Finder, and return everything. Anything that fails is left for the next scan.
fn add_from_folders(
    store: &LocusStore,
    root: Option<&Path>,
    ignored_pdfs: &HashSet<PathBuf>,
    ignored_folders: &HashSet<PathBuf>,
    currently_missing: &HashSet<String>,
) -> FolderSyncReport {
    let mut report = FolderSyncReport::default();
    let Ok(projects) = store.list_projects() else {
        return report;
    };
    // A file belonging to any project is known to all of them, so moving a paper to another
    // project does not import it again where it was.
    let mut known = HashSet::new();
    let mut tracked_papers: Vec<(String, String, String)> = Vec::new();
    let mut paper_counts: HashMap<String, usize> = HashMap::new();
    let mut unlinked_by_project: HashMap<String, Vec<Paper>> = HashMap::new();
    for project in &projects {
        let Ok(papers) = store.list_papers(&project.id) else {
            return report;
        };
        paper_counts.insert(project.id.clone(), papers.len());
        for p in &papers {
            if !p.file_path.is_empty() {
                known.insert(normalize_path(Path::new(&p.file_path)));
                tracked_papers.push((project.id.clone(), p.id.clone(), p.file_path.clone()));
            } else {
                unlinked_by_project
                    .entry(project.id.clone())
                    .or_default()
                    .push(p.clone());
            }
        }
    }
    let known: HashMap<String, HashSet<PathBuf>> = projects
        .iter()
        .map(|p| (p.id.clone(), known.clone()))
        .collect();
    let folders: Vec<(String, Option<PathBuf>)> = projects
        .iter()
        .map(|p| (p.id.clone(), p.folder_path.as_ref().map(PathBuf::from)))
        .collect();
    let found = scan_library_changes(root, &folders, &known, ignored_pdfs, ignored_folders);
    let (missing, restored) =
        detect_missing_and_restored_in_library(root, &folders, &tracked_papers, currently_missing);
    report.missing_paper_ids = missing;
    report.restored_paper_ids = restored;

    // If a managed project folder directly inside a reachable library root was deleted in Finder,
    // remove the DB project only when it is completely untouched (no papers, protocol, criteria,
    // or flags). Projects with any work stay intact with their papers flagged missing.
    for project_id in detect_vanished_project_folders(root, &folders) {
        let Some(project) = projects.iter().find(|p| p.id == project_id) else {
            continue;
        };
        let has_papers = paper_counts.get(&project_id).copied().unwrap_or(0) > 0;
        let has_protocol = !project.protocol_text.trim().is_empty();
        let has_criteria = store
            .list_criteria(&project_id)
            .map(|c| !c.is_empty())
            .unwrap_or(true);
        let has_flags = store
            .list_flags(&project_id)
            .map(|f| !f.is_empty())
            .unwrap_or(true);
        if !has_papers && !has_protocol && !has_criteria && !has_flags {
            if store.delete_project(&project_id).is_ok() {
                report.removed_project_ids.push(project_id);
            }
        }
    }

    let add = |project_id: &str, (path, pages): (PathBuf, u32)| {
        // Discard files that disappeared mid-scan before inserting a row.
        if !pdf_exists_or_icloud(&path) {
            return None;
        }
        let file_path = path.display().to_string();
        store
            .add_paper(project_id, &paper_title(&path), &file_path, pages)
            .ok()
    };
    for (project_id, pdfs) in found.new_pdfs_by_project {
        let readable_pdfs: Vec<(PathBuf, u32)> = pdfs.into_iter().filter_map(readable).collect();
        let unlinked = unlinked_by_project.remove(&project_id).unwrap_or_default();
        let readable_paths: Vec<PathBuf> =
            readable_pdfs.iter().map(|(p, _)| p.clone()).collect();
        let matches: HashMap<PathBuf, String> =
            locus_core::match_pdfs_to_unlinked_papers(&readable_paths, &unlinked)
                .into_iter()
                .collect();
        for (path, pages) in readable_pdfs {
            if !pdf_exists_or_icloud(&path) {
                continue;
            }
            if let Some(paper_id) = matches.get(&path) {
                let file_path = path.display().to_string();
                if store.relink_paper_pdf(paper_id, &file_path, None).is_ok() {
                    let _ = store.update_paper_metadata(paper_id, None, Some(pages));
                    if let Ok(Some(updated)) = store.get_paper(paper_id) {
                        report.linked_papers.push(updated);
                    }
                    continue;
                }
            }
            if let Some(paper) = add(&project_id, (path, pages)) {
                report.added_papers.push(paper);
            }
        }
    }
    for (name, folder, pdfs) in found.new_project_folders {
        let config = read_project_config(&folder);
        let pdfs: Vec<_> = pdfs.into_iter().filter_map(readable).collect();
        if pdfs.is_empty() && config.is_none() {
            continue;
        }
        let project_name = config
            .as_ref()
            .map(|c| c.name.trim())
            .filter(|n| !n.is_empty())
            .unwrap_or(&name);
        let protocol = config
            .as_ref()
            .map(|c| c.protocol.as_str())
            .unwrap_or_default();
        let Ok(mut project) = store.create_project(project_name, protocol) else {
            continue;
        };
        let path = folder.display().to_string();
        if store
            .set_project_folder_path(&project.id, Some(&path))
            .is_err()
        {
            // Without its folder it would be created again on every scan.
            let _ = store.delete_project(&project.id);
            continue;
        }
        project.folder_path = Some(path);
        if let Some(config) = &config {
            let _ = apply_project_config_to_store(store, &project.id, config);
            if let Ok(Some(reloaded)) = store.get_project(&project.id) {
                project = reloaded;
            }
        } else {
            let _ = write_project_config(store, &project.id, &folder);
        }
        for pdf in pdfs {
            add(&project.id, pdf);
        }
        report.added_projects.push(project);
    }
    report
}

fn describe_deferred_trash(count: usize) -> String {
    if count == 1 {
        "1 deleted PDF remains in .locus-trash until Trash is available".into()
    } else {
        format!("{count} deleted PDFs remain in .locus-trash until Trash is available")
    }
}

fn describe_import(added: usize, unreadable: usize) -> String {
    let pdfs = |n: usize| {
        if n == 1 {
            "1 PDF".into()
        } else {
            format!("{n} PDFs")
        }
    };
    match (added, unreadable) {
        (n, 0) => format!("Imported {}", pdfs(n)),
        (0, bad) => format!("{} couldn't be opened", pdfs(bad)),
        (n, bad) => format!("Imported {}. {} couldn't be opened.", pdfs(n), pdfs(bad)),
    }
}

fn describe_import_with_links(linked: usize, added: usize, unreadable: usize) -> String {
    let pdfs = |n: usize| {
        if n == 1 {
            "1 PDF".into()
        } else {
            format!("{n} PDFs")
        }
    };
    let records = |n: usize| -> &'static str {
        if n == 1 {
            "existing record"
        } else {
            "existing records"
        }
    };
    let new_papers = |n: usize| {
        if n == 1 {
            "1 new paper".into()
        } else {
            format!("{n} new papers")
        }
    };
    if linked == 0 {
        return describe_import(added, unreadable);
    }
    let mut msg = match added {
        0 => format!("Linked {} to {}", pdfs(linked), records(linked)),
        m => format!(
            "Linked {} to {}, added {}",
            pdfs(linked),
            records(linked),
            new_papers(m)
        ),
    };
    if unreadable > 0 {
        msg.push_str(&format!(". {} couldn't be opened.", pdfs(unreadable)));
    }
    msg
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use locus_core::{LocusStore, load_demo_workspace};

    use super::{
        add_from_folders, describe_deferred_trash, describe_import, describe_import_with_links,
    };

    #[test]
    fn folders_add_each_readable_pdf_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Locus");
        let pdf = load_demo_workspace().papers[0].paper.file_path.clone();
        std::fs::create_dir_all(root.join("Sleep")).unwrap();
        std::fs::copy(&pdf, root.join("Sleep/a_study.pdf")).unwrap();
        std::fs::write(root.join("Sleep/partial.pdf"), "still being written").unwrap();
        let store = LocusStore::open_in_memory().unwrap();
        let sync = || {
            add_from_folders(
                &store,
                Some(&root),
                &HashSet::new(),
                &HashSet::new(),
                &HashSet::new(),
            )
        };

        let first = sync();
        assert_eq!(first.added_projects.len(), 1);
        assert_eq!(first.added_projects[0].name, "Sleep");
        let papers = store.list_papers(&first.added_projects[0].id).unwrap();
        assert_eq!(papers.len(), 1);
        assert_eq!(papers[0].title, "a study");

        // A moved paper keeps its file, which must not be imported where it was.
        let other = store.create_project("Other", "").unwrap();
        store
            .move_paper_to_project(&papers[0].id, &other.id)
            .unwrap();
        let second = sync();
        assert!(second.added_papers.is_empty() && second.added_projects.is_empty());

        std::fs::copy(&pdf, root.join("Sleep/partial.pdf")).unwrap();
        let third = sync();
        assert_eq!(third.added_papers.len(), 1);
        assert_eq!(third.added_papers[0].project_id, first.added_projects[0].id);
    }

    #[test]
    fn import_notices_name_what_failed() {
        assert_eq!(describe_import(1, 0), "Imported 1 PDF");
        assert_eq!(describe_import(3, 0), "Imported 3 PDFs");
        assert_eq!(describe_import(0, 1), "1 PDF couldn't be opened");
        assert_eq!(
            describe_import(3, 1),
            "Imported 3 PDFs. 1 PDF couldn't be opened."
        );
        assert_eq!(
            describe_import_with_links(2, 3, 0),
            "Linked 2 PDFs to existing records, added 3 new papers"
        );
        assert_eq!(
            describe_import_with_links(1, 0, 0),
            "Linked 1 PDF to existing record"
        );
        assert_eq!(
            describe_deferred_trash(2),
            "2 deleted PDFs remain in .locus-trash until Trash is available"
        );
    }

    #[test]
    fn folder_scan_links_matching_pdf_to_unlinked_record() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Locus");
        let proj_dir = root.join("Trial");
        std::fs::create_dir_all(&proj_dir).unwrap();
        let pdf = load_demo_workspace().papers[0].paper.file_path.clone();
        std::fs::copy(&pdf, proj_dir.join("Smith_2021_Sleep.pdf")).unwrap();

        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Trial", "").unwrap();
        store
            .set_project_folder_path(&project.id, Some(&proj_dir.display().to_string()))
            .unwrap();
        let records = locus_core::parse_covidence_csv(
            "Title,Authors,Year,Covidence #\nSleep Trial,Smith A,2021,#42\n",
        )
        .unwrap();
        store.import_covidence_records(&project.id, &records).unwrap();

        let report = add_from_folders(
            &store,
            Some(&root),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(report.linked_papers.len(), 1);
        assert!(report.added_papers.is_empty());
        let papers = store.list_papers(&project.id).unwrap();
        assert_eq!(papers.len(), 1);
        assert_eq!(papers[0].covidence_id.as_deref(), Some("42"));
        assert!(!papers[0].file_path.is_empty());
    }
}
