//! App-level controller and state for built-in local models.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, Task, Window};
use locus_ai::builtin::download::{StartDownloadError, start_download};
use locus_ai::builtin::engine::find_llama_server_binary;
use locus_ai::builtin::store::{delete_model_files, models_dir, scan_installed};
use locus_ai::builtin::{
    BuiltInCardView, BuiltInEngine, CardInputs, DownloadHandle, EngineFailure, EngineState,
    HardwareProfile, InstallState, MemoryUse, ModelId, PowerNote, card_view, catalog,
    context_tokens, find_model, recommended,
};
use locus_ai::{LocalServerState, ModelInfo, ProviderKind};
use locus_core::{LocalEndpointConfig, ScreenerSlot};
#[cfg(not(test))]
use locus_core::LocusStore;

use crate::ai_bridge::{PROVIDERS, use_model};
use crate::app::LocusApp;
use crate::modals::{ActiveModal, ProvidersSubpage, SettingsPage};
use crate::onboarding::OnboardingStep;
use crate::provider_card::ProviderCardHost;

const MEMORY_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

struct ActiveDownload {
    model: ModelId,
    generation: u64,
    handle: Option<DownloadHandle>,
    _activity: crate::mac::ActivityGuard,
}

pub struct BuiltInLocal {
    pub selected_model: Option<ModelId>,
    pub viewing_external: bool,
    pub chooser_open: bool,
    pub terms_model: Option<ModelId>,
    pub confirming_discard: bool,
    pub install_states: BTreeMap<ModelId, InstallState>,
    pub engine: Arc<BuiltInEngine>,
    pub hardware: Option<HardwareProfile>,
    pub free_disk_bytes: Option<u64>,
    pub power_note: Option<PowerNote>,
    pub adopt_local_when_ready: bool,
    /// Debug-only hook populated from `LOCUS_SIMULATE_LOCAL` for deterministic screenshots.
    #[allow(dead_code)]
    pub simulated: Option<String>,
    active_download: Option<ActiveDownload>,
    download_gen: u64,
    resident_bytes_cache: Option<u64>,
    mem_timer_task: Option<Task<()>>,
    #[cfg(test)]
    models_base_dir_override: Option<PathBuf>,
}

impl BuiltInLocal {
    pub fn new() -> Self {
        #[cfg(debug_assertions)]
        let simulated = std::env::var("LOCUS_SIMULATE_LOCAL")
            .ok()
            .filter(|v| !v.trim().is_empty());
        #[cfg(not(debug_assertions))]
        let simulated = None;

        let hardware = crate::mac::hardware_profile();
        let engine = locus_ai::builtin::engine::shared_builtin_engine();
        if let Some(hw) = hardware {
            engine.set_hardware(hw);
        }

        #[cfg(debug_assertions)]
        let power_note = simulated
            .as_deref()
            .and_then(parse_simulated_power_note)
            .or_else(crate::mac::power_note);
        #[cfg(not(debug_assertions))]
        let power_note = crate::mac::power_note();

        Self {
            selected_model: None,
            viewing_external: false,
            chooser_open: false,
            terms_model: None,
            confirming_discard: false,
            install_states: BTreeMap::new(),
            engine,
            hardware,
            free_disk_bytes: None,
            power_note,
            adopt_local_when_ready: false,
            simulated,
            active_download: None,
            download_gen: 0,
            resident_bytes_cache: None,
            mem_timer_task: None,
            #[cfg(test)]
            models_base_dir_override: None,
        }
    }
}

impl Default for BuiltInLocal {
    fn default() -> Self {
        Self::new()
    }
}

impl LocusApp {
    /// Directory containing `models/<id>/<revision>/` (next to `locus.db`).
    pub fn models_base_dir(&self) -> PathBuf {
        #[cfg(test)]
        if let Some(dir) = &self.builtin.models_base_dir_override {
            return dir.clone();
        }
        if let Some(backup_dir) = self.store.backup_dir()
            && let Some(parent) = backup_dir.parent()
        {
            return parent.to_path_buf();
        }
        #[cfg(test)]
        {
            return std::env::temp_dir().join("locus-test-isolated-models");
        }
        #[cfg(not(test))]
        LocusStore::default_db_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn builtin_view(&self, _host: ProviderCardHost) -> BuiltInCardView {
        #[cfg(debug_assertions)]
        if let Some(spec) = &self.builtin.simulated
            && let Some(view) = simulate_card_view(spec)
        {
            return view;
        }

        let (memory, out_of_memory) = match self.builtin.engine.state() {
            EngineState::Unloaded | EngineState::Stopping { .. } => (MemoryUse::Idle, None),
            EngineState::Starting { .. } => (MemoryUse::Loading, None),
            EngineState::Ready { .. } => {
                let bytes = self
                    .builtin
                    .engine
                    .server_pid()
                    .and_then(crate::mac::pid_resident_bytes)
                    .or(self.builtin.resident_bytes_cache)
                    .unwrap_or(0);
                (
                    MemoryUse::InUse {
                        bytes,
                        busy: !self.screening.is_idle(),
                    },
                    None,
                )
            }
            EngineState::Failed {
                model,
                why: EngineFailure::OutOfMemory,
            } => (MemoryUse::Idle, Some(model)),
            EngineState::Failed { .. } => (MemoryUse::Idle, None),
        };

        let inputs = CardInputs {
            hardware: self.builtin.hardware.as_ref(),
            selected_model: self.builtin.selected_model,
            chooser_open: self.builtin.chooser_open,
            terms_model: self.builtin.terms_model,
            confirming_discard: self.builtin.confirming_discard,
            install_states: &self.builtin.install_states,
            free_disk_bytes: self.builtin.free_disk_bytes,
            memory,
            on_battery: self.builtin.power_note == Some(PowerNote::OnBattery),
            engine_available: find_llama_server_binary().is_some(),
            out_of_memory,
        };
        card_view(&inputs)
    }

    pub fn download_model(&mut self, id: ModelId, cx: &mut Context<Self>) {
        let Some(model) = find_model(id) else {
            return;
        };
        if self.builtin.active_download.is_some() {
            return;
        }
        self.builtin
            .engine
            .set_idle_minutes(self.settings.local_idle_minutes);

        if let Some(terms) = model.terms {
            let accepted = self
                .settings
                .accepted_model_terms
                .get(terms.id)
                .map(String::as_str)
                == Some(terms.version);
            if !accepted {
                self.builtin.terms_model = Some(id);
                cx.notify();
                return;
            }
        }

        let base_dir = self.models_base_dir();
        let mdir = models_dir(&base_dir);
        let _ = std::fs::create_dir_all(&mdir);
        crate::mac::exclude_from_backup(&mdir);

        self.builtin.free_disk_bytes = crate::mac::available_disk_bytes(&base_dir);
        self.builtin.selected_model = Some(id);
        self.builtin.chooser_open = false;
        self.builtin.terms_model = None;
        self.builtin.confirming_discard = false;

        let activity = crate::mac::ActivityGuard::begin("Downloading local model");
        let start_res = {
            let _in_rt = self.runtime.enter();
            start_download(base_dir, model, self.builtin.free_disk_bytes)
        };
        let handle = match start_res {
            Ok(handle) => handle,
            Err(StartDownloadError::Failed(err)) => {
                self.builtin
                    .install_states
                    .insert(id, InstallState::Failed(err));
                cx.notify();
                return;
            }
            Err(StartDownloadError::Unimplemented) => {
                self.builtin
                    .install_states
                    .insert(id, InstallState::Failed(locus_ai::DownloadError::Io));
                cx.notify();
                return;
            }
        };

        self.builtin.download_gen = self.builtin.download_gen.wrapping_add(1);
        let generation = self.builtin.download_gen;
        let mut progress = handle.progress.clone();
        let initial_state = progress.borrow().state;
        self.builtin.install_states.insert(id, initial_state);
        self.builtin.active_download = Some(ActiveDownload {
            model: id,
            generation,
            handle: Some(handle),
            _activity: activity,
        });
        cx.notify();

        cx.spawn(async move |this, cx| {
            loop {
                let current = progress.borrow().state;
                let done = matches!(
                    current,
                    InstallState::Installed | InstallState::Paused { .. } | InstallState::Failed(_)
                );
                let keep = this
                    .update(cx, |this, cx| {
                        if this
                            .builtin
                            .active_download
                            .as_ref()
                            .map(|d| d.generation)
                            != Some(generation)
                        {
                            return false;
                        }
                        this.builtin.install_states.insert(id, current);
                        if done {
                            this.builtin.active_download = None;
                            if current == InstallState::Installed {
                                this.on_model_installed(id, cx);
                            } else {
                                this.refresh_builtin_models(cx);
                            }
                        }
                        cx.notify();
                        !done
                    })
                    .unwrap_or(false);
                if !keep || done {
                    break;
                }
                if progress.changed().await.is_err() {
                    let _ = this.update(cx, |this, cx| {
                        if this
                            .builtin
                            .active_download
                            .as_ref()
                            .map(|d| d.generation)
                            == Some(generation)
                        {
                            this.builtin.active_download = None;
                            this.refresh_builtin_models(cx);
                            cx.notify();
                        }
                    });
                    break;
                }
            }
        })
        .detach();
    }

    fn on_model_installed(&mut self, id: ModelId, cx: &mut Context<Self>) {
        self.refresh_builtin_models(cx);
        if let Some(model) = find_model(id) {
            self.notice(format!("{} is ready", model.name), cx);
        }
        if self.builtin.adopt_local_when_ready {
            self.builtin.adopt_local_when_ready = false;
            let other_connected = PROVIDERS
                .into_iter()
                .any(|k| k != ProviderKind::Local && self.accounts.is_connected(k));
            let is_replay = self.onboarding.as_ref().is_some_and(|st| st.is_replay);
            if !other_connected && !is_replay {
                self.mark_provider_chosen();
                self.update_settings(
                    |s| {
                        s.primary_provider = "local".to_string();
                        s.primary_model = Some(id.to_string());
                    },
                    cx,
                );
            }
        }
    }

    pub fn pause_download(&mut self, cx: &mut Context<Self>) {
        let Some(mut active) = self.builtin.active_download.take() else {
            return;
        };
        let id = active.model;
        if let Some(InstallState::Downloading { done, total, .. }) =
            self.builtin.install_states.get(&id).copied()
        {
            self.builtin
                .install_states
                .insert(id, InstallState::Paused { done, total });
        }
        if let Some(handle) = active.handle.take() {
            handle.cancel();
        }
        cx.notify();
    }

    pub fn resume_download(&mut self, cx: &mut Context<Self>) {
        if self.builtin.active_download.is_some() {
            return;
        }
        let target = self
            .builtin
            .selected_model
            .filter(|id| {
                matches!(
                    self.builtin.install_states.get(id),
                    Some(InstallState::Paused { .. })
                )
            })
            .or_else(|| {
                self.builtin
                    .install_states
                    .iter()
                    .find_map(|(&id, state)| {
                        matches!(state, InstallState::Paused { .. }).then_some(id)
                    })
            });
        if let Some(id) = target {
            self.download_model(id, cx);
        }
    }

    pub fn discard_download(&mut self, id: ModelId, cx: &mut Context<Self>) {
        if self
            .builtin
            .active_download
            .as_ref()
            .is_some_and(|d| d.model == id)
            && let Some(mut active) = self.builtin.active_download.take()
            && let Some(handle) = active.handle.take()
        {
            handle.cancel();
        }
        self.builtin.confirming_discard = false;
        if let Some(model) = find_model(id) {
            let _ = delete_model_files(&self.models_base_dir(), model);
        }
        self.builtin.install_states.remove(id);
        self.refresh_builtin_models(cx);
        cx.notify();
    }

    pub fn delete_model(&mut self, id: ModelId, cx: &mut Context<Self>) {
        if !self.screening.is_idle() {
            self.notice("Finishes the current paper first", cx);
            return;
        }
        let loaded_this = matches!(
            self.builtin.engine.state(),
            EngineState::Starting { model } | EngineState::Ready { model, .. } if model == id
        );
        if loaded_this {
            self.builtin.engine.unload();
            self.builtin.resident_bytes_cache = None;
            self.builtin.mem_timer_task = None;
        }
        if let Some(model) = find_model(id) {
            let _ = delete_model_files(&self.models_base_dir(), model);
        }
        self.builtin.install_states.remove(id);

        let replacement = catalog().iter().find_map(|m| {
            (m.id != id
                && matches!(
                    self.builtin.install_states.get(m.id),
                    Some(InstallState::Installed)
                ))
            .then_some(m.id)
        });

        if self.builtin.selected_model == Some(id) {
            self.builtin.selected_model = replacement
                .or_else(|| self.builtin.hardware.as_ref().map(|hw| recommended(hw).id));
        }

        if self.settings.local_endpoint == LocalEndpointConfig::BuiltIn {
            let clear_primary = self.settings.primary_provider == "local"
                && self.settings.primary_model.as_deref() == Some(id);
            let clear_secondary = self.settings.secondary_provider.as_deref() == Some("local")
                && self.settings.secondary_model.as_deref() == Some(id);
            if clear_primary || clear_secondary {
                self.update_settings(
                    |s| {
                        if clear_primary {
                            s.primary_model = replacement.map(str::to_string);
                        }
                        if clear_secondary {
                            s.secondary_model = replacement.map(str::to_string);
                        }
                    },
                    cx,
                );
            }
        }

        self.refresh_builtin_models(cx);
        cx.notify();
    }

    pub fn delete_all_models(&mut self, cx: &mut Context<Self>) {
        if !self.screening.is_idle() {
            self.notice("Finishes the current paper first", cx);
            return;
        }
        if let Some(mut active) = self.builtin.active_download.take()
            && let Some(handle) = active.handle.take()
        {
            handle.cancel();
        }
        self.builtin.engine.unload();
        self.builtin.resident_bytes_cache = None;
        self.builtin.mem_timer_task = None;
        let dir = locus_ai::builtin::models_dir(&self.models_base_dir());
        let _ = std::fs::remove_dir_all(&dir);
        self.builtin.install_states.clear();
        self.builtin.selected_model = self.builtin.hardware.as_ref().map(|hw| recommended(hw).id);
        if self.settings.local_endpoint == LocalEndpointConfig::BuiltIn {
            let clear_primary = self.settings.primary_provider == "local";
            let clear_secondary = self.settings.secondary_provider.as_deref() == Some("local");
            if clear_primary || clear_secondary {
                self.update_settings(
                    |s| {
                        if clear_primary {
                            s.primary_model = None;
                        }
                        if clear_secondary {
                            s.secondary_model = None;
                        }
                    },
                    cx,
                );
            }
        }
        self.refresh_builtin_models(cx);
        self.notice("Removed all local models", cx);
        cx.notify();
    }

    pub fn select_model(&mut self, id: ModelId, cx: &mut Context<Self>) {
        self.builtin.selected_model = Some(id);
        self.builtin.chooser_open = false;
        self.builtin
            .engine
            .set_idle_minutes(self.settings.local_idle_minutes);
        let installed = matches!(
            self.builtin.install_states.get(id),
            Some(InstallState::Installed)
        );
        if installed
            && self.settings.local_endpoint == LocalEndpointConfig::BuiltIn
            && self.settings.primary_provider == "local"
        {
            self.update_settings(
                |s| {
                    use_model(s, ScreenerSlot::Primary, ProviderKind::Local, Some(id));
                },
                cx,
            );
        }
        self.refresh_builtin_models(cx);
        cx.notify();
    }

    pub fn unload_model(&mut self, cx: &mut Context<Self>) {
        if !self.screening.is_idle() {
            return;
        }
        self.builtin.engine.unload();
        self.builtin.resident_bytes_cache = None;
        self.builtin.mem_timer_task = None;
        cx.notify();
    }

    pub fn accept_terms(&mut self, id: ModelId, cx: &mut Context<Self>) {
        if let Some(model) = find_model(id)
            && let Some(terms) = model.terms
        {
            let terms_id = terms.id.to_string();
            let version = terms.version.to_string();
            self.update_settings(
                |s| {
                    s.accepted_model_terms.insert(terms_id, version);
                },
                cx,
            );
        }
        self.builtin.terms_model = None;
        self.download_model(id, cx);
    }

    pub fn power_note(&self) -> Option<PowerNote> {
        self.builtin.power_note
    }

    pub fn open_local_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_page(SettingsPage::Providers, window, cx);
        if let ActiveModal::Settings(form) = &mut self.modal {
            form.providers_subpage = ProvidersSubpage::Models;
        }
        self.refresh_builtin_models(cx);
        cx.notify();
    }

    /// Synchronously scans the local models folder (zero network, never flashes `Checking`),
    /// refreshes disk/power probes, and mirrors installed models into `accounts.local` when
    /// `LocalEndpointConfig::BuiltIn` is active.
    pub fn refresh_builtin_models(&mut self, cx: &mut Context<Self>) {
        self.builtin
            .engine
            .set_idle_minutes(self.settings.local_idle_minutes);
        if let Some(hw) = self.builtin.hardware {
            self.builtin.engine.set_hardware(hw);
        }

        let base_dir = self.models_base_dir();
        let scanned = scan_installed(&base_dir);
        let active_model = self.builtin.active_download.as_ref().map(|d| d.model);

        let mut next_states: BTreeMap<ModelId, InstallState> = BTreeMap::new();
        for (&id, &state) in &self.builtin.install_states {
            if active_model == Some(id)
                || matches!(
                    state,
                    InstallState::Downloading { .. }
                        | InstallState::Verifying
                        | InstallState::Failed(_)
                )
            {
                next_states.insert(id, state);
            }
        }
        for (id, state) in scanned {
            if active_model == Some(id) {
                continue;
            }
            next_states.insert(id, state);
        }
        self.builtin.install_states = next_states;

        self.builtin.free_disk_bytes = crate::mac::available_disk_bytes(&base_dir);
        #[cfg(debug_assertions)]
        {
            self.builtin.power_note = self
                .builtin
                .simulated
                .as_deref()
                .and_then(parse_simulated_power_note)
                .or_else(crate::mac::power_note);
        }
        #[cfg(not(debug_assertions))]
        {
            self.builtin.power_note = crate::mac::power_note();
        }

        if self.builtin.selected_model.is_none() {
            let primary_installed = (self.settings.primary_provider == "local")
                .then_some(self.settings.primary_model.as_deref())
                .flatten()
                .and_then(find_model)
                .filter(|m| {
                    matches!(
                        self.builtin.install_states.get(m.id),
                        Some(InstallState::Installed)
                    )
                })
                .map(|m| m.id);
            let first_installed = catalog().iter().find_map(|m| {
                matches!(
                    self.builtin.install_states.get(m.id),
                    Some(InstallState::Installed)
                )
                .then_some(m.id)
            });
            self.builtin.selected_model = primary_installed
                .or(first_installed)
                .or_else(|| self.builtin.hardware.as_ref().map(|hw| recommended(hw).id));
        }

        if self.settings.local_endpoint == LocalEndpointConfig::BuiltIn {
            let ctx = self
                .builtin
                .hardware
                .as_ref()
                .map(context_tokens)
                .unwrap_or(16_384);
            let installed_entries: Vec<_> = catalog()
                .iter()
                .filter(|m| {
                    matches!(
                        self.builtin.install_states.get(m.id),
                        Some(InstallState::Installed)
                    )
                })
                .collect();
            let rec_id = self.builtin.hardware.as_ref().map(|hw| recommended(hw).id);
            let default_id = self
                .builtin
                .selected_model
                .filter(|id| installed_entries.iter().any(|m| m.id == *id))
                .or_else(|| rec_id.filter(|id| installed_entries.iter().any(|m| m.id == *id)))
                .or_else(|| installed_entries.first().map(|m| m.id));

            let models: Vec<ModelInfo> = installed_entries
                .into_iter()
                .map(|m| ModelInfo {
                    id: m.id.to_string(),
                    label: m.name.to_string(),
                    efforts: Vec::new(),
                    is_default: Some(m.id) == default_id,
                    older: false,
                    context_tokens: Some(ctx),
                    price: None,
                    supports_vision: false,
                })
                .collect();

            self.accounts.models.local = models.clone();
            self.accounts.local = if models.is_empty() {
                LocalServerState::NoModels
            } else {
                LocalServerState::Ready { models }
            };
        }

        self.maybe_auto_adopt_provider(cx);
        self.ensure_memory_timer(cx);
        cx.notify();
    }

    fn is_memory_surface_open(&self) -> bool {
        if self.model_menu_open() {
            return true;
        }
        if matches!(&self.modal, ActiveModal::Settings(form) if form.page == SettingsPage::Providers)
        {
            return true;
        }
        self.onboarding
            .as_ref()
            .is_some_and(|st| st.step == OnboardingStep::Providers)
    }

    fn ensure_memory_timer(&mut self, cx: &mut Context<Self>) {
        let loaded = matches!(self.builtin.engine.state(), EngineState::Ready { .. });
        if !loaded || !self.is_memory_surface_open() {
            self.builtin.mem_timer_task = None;
            return;
        }
        if self.builtin.mem_timer_task.is_some() {
            return;
        }
        self.builtin.mem_timer_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(MEMORY_REFRESH_INTERVAL).await;
                let keep = this
                    .update(cx, |this, cx| {
                        this.builtin
                            .engine
                            .set_idle_minutes(this.settings.local_idle_minutes);
                        let is_ready =
                            matches!(this.builtin.engine.state(), EngineState::Ready { .. });
                        if !is_ready || !this.is_memory_surface_open() {
                            this.builtin.mem_timer_task = None;
                            return false;
                        }
                        this.builtin.resident_bytes_cache = this
                            .builtin
                            .engine
                            .server_pid()
                            .and_then(crate::mac::pid_resident_bytes);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    pub fn shutdown_builtin_engine(&mut self) {
        self.builtin.mem_timer_task = None;
        self.builtin.active_download = None;
        self.builtin.engine.shutdown();
    }
}

#[cfg(debug_assertions)]
fn simulated_hardware(gb: u64) -> HardwareProfile {
    const GIB: u64 = 1024 * 1024 * 1024;
    let metal_gb = match gb {
        0..=10 => 6,
        11..=20 => 12,
        21..=28 => 18,
        29..=40 => 28,
        _ => (gb * 80) / 100,
    };
    HardwareProfile {
        memory_bytes: gb * GIB,
        metal_working_set_bytes: metal_gb * 1_000_000_000,
    }
}

#[cfg(debug_assertions)]
fn parse_simulated_power_note(spec: &str) -> Option<PowerNote> {
    for raw in spec.split(',') {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lowpower" | "low_power" | "low-power" => return Some(PowerNote::LowPowerMode),
            "battery" | "on_battery" => return Some(PowerNote::OnBattery),
            _ => {}
        }
    }
    None
}

#[cfg(debug_assertions)]
fn simulate_card_view(spec: &str) -> Option<BuiltInCardView> {
    use locus_ai::builtin::{ChoiceReason, DownloadError, chooser, view::DISK_MARGIN_BYTES};

    let mut state: Option<String> = None;
    let mut mem_gb: u64 = 16;
    let mut on_battery = false;

    for raw in spec.split(',') {
        let token = raw.trim().to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        match token.as_str() {
            "battery" | "on_battery" => on_battery = true,
            "lowpower" | "low_power" | "low-power" => {}
            other => {
                let digits = other.strip_suffix("gb").unwrap_or(other);
                if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(gb) = digits.parse::<u64>() {
                        mem_gb = gb.max(8);
                    }
                } else if state.is_none() {
                    state = Some(other.to_string());
                }
            }
        }
    }

    let state = state?;
    let hw = simulated_hardware(mem_gb);
    let rec = recommended(&hw);
    let total = rec.total_bytes();
    let has_alternatives = chooser(&hw).len() > 1;
    let smaller_id = (rec.id != "qwen3.5-4b").then_some("qwen3.5-4b");

    Some(match state.as_str() {
        "offer" => BuiltInCardView::Offer {
            model: rec.id,
            reason: ChoiceReason::Recommended,
            resident: rec.resident_bytes,
            has_alternatives,
        },
        "low_disk" => BuiltInCardView::LowDisk {
            model: rec.id,
            need: total.saturating_add(DISK_MARGIN_BYTES),
            free: total.saturating_sub(800_000_000).max(1_000_000_000),
            smaller: smaller_id,
        },
        "downloading" => BuiltInCardView::Downloading {
            model: rec.id,
            done: total * 42 / 100,
            total,
            bytes_per_sec: 38_000_000,
        },
        "paused" => BuiltInCardView::Paused {
            model: rec.id,
            done: total * 42 / 100,
            total,
            confirming_discard: false,
        },
        "verifying" => BuiltInCardView::Verifying { model: rec.id },
        "failed_damaged" => BuiltInCardView::DownloadFailed {
            model: rec.id,
            why: DownloadError::Damaged,
        },
        "failed_offline" => BuiltInCardView::DownloadFailed {
            model: rec.id,
            why: DownloadError::Offline,
        },
        "failed_blocked" => BuiltInCardView::DownloadFailed {
            model: rec.id,
            why: DownloadError::Blocked(403),
        },
        "ready" => BuiltInCardView::Ready {
            model: rec.id,
            memory: MemoryUse::Idle,
            on_battery,
        },
        "loading" => BuiltInCardView::Ready {
            model: rec.id,
            memory: MemoryUse::Loading,
            on_battery,
        },
        "loaded" => BuiltInCardView::Ready {
            model: rec.id,
            memory: MemoryUse::InUse {
                bytes: rec.resident_bytes.unwrap_or(rec.fit_bytes),
                busy: false,
            },
            on_battery,
        },
        "running" => BuiltInCardView::Ready {
            model: rec.id,
            memory: MemoryUse::InUse {
                bytes: rec.resident_bytes.unwrap_or(rec.fit_bytes),
                busy: true,
            },
            on_battery,
        },
        "oom" => BuiltInCardView::OutOfMemory {
            model: rec.id,
            smaller: smaller_id.map(|id| (id, false)),
        },
        "engine_missing" => BuiltInCardView::EngineMissing,
        "chooser" => BuiltInCardView::Choose {
            rows: chooser(&hw).into_iter().map(|(m, r)| (m.id, r)).collect(),
        },
        "terms" => BuiltInCardView::Terms {
            model: "medgemma-2-e4b",
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use gpui::{AppContext, Entity, HeadlessAppContext, px, size};
    use gpui_component::Root;
    use locus_ai::builtin::store::model_dir;
    use locus_ai::{AiError, ProviderModels};
    use locus_core::{AppSettings, LocalEndpointConfig, ThemePreference};

    use super::*;
    use crate::ai_bridge::tests::outcome;
    use crate::ai_bridge::{DualConflict, dual_conflict};
    use crate::cli::{CliConfig, WorkspaceSource};
    use crate::session::Session;
    use crate::ui::AppAssets;

    fn test_text_system() -> Arc<dyn gpui::PlatformTextSystem> {
        #[cfg(target_os = "macos")]
        return Arc::new(gpui_platform_apple::AppleTextSystem::new());
        #[cfg(not(target_os = "macos"))]
        return gpui_platform::current_platform(true).text_system();
    }

    fn open_test_app(temp_dir: &Path) -> (HeadlessAppContext, Entity<LocusApp>) {
        let mut cx = HeadlessAppContext::with_platform(
            test_text_system(),
            Arc::new(AppAssets),
            gpui_platform::current_headless_renderer,
        );
        cx.allow_parking();
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::app::bind_keys(cx);
        });
        let db_path = temp_dir.join("locus.db");
        let source = WorkspaceSource::Database(db_path);
        let session = Session::open(&source);
        let config = CliConfig {
            source,
            theme: Some(ThemePreference::Light),
            tab: None,
            modal: None,
            expanded: false,
            bench: true,
            onboarding: Some(false),
        };
        let mut app_entity = None;
        cx.open_window(size(px(1200.), px(800.)), |window, cx| {
            let view = cx.new(|cx| LocusApp::new(config, session, Instant::now(), window, cx));
            app_entity = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("open window");
        (cx, app_entity.expect("app entity"))
    }

    fn write_fake_installed_model(base_dir: &Path, id: ModelId) {
        let model = find_model(id).expect("catalog model");
        let dir = model_dir(base_dir, model);
        std::fs::create_dir_all(&dir).expect("mkdir");
        for file in model.files {
            let f = std::fs::File::create(dir.join(file.name)).expect("create");
            f.set_len(file.bytes).expect("set_len");
        }
    }

    #[test]
    fn set_local_endpoint_clears_models_only_when_kind_changes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (mut cx, app) = open_test_app(tmp.path());

        app.update(&mut cx, |app, cx| {
            app.update_settings(
                |s| {
                    s.local_endpoint = LocalEndpointConfig::BuiltIn;
                    s.primary_provider = "local".into();
                    s.primary_model = Some("qwen3.5-9b".into());
                    s.secondary_provider = Some("local".into());
                    s.secondary_model = Some("qwen3.5-4b".into());
                },
                cx,
            );

            // Same endpoint kind keeps both slots.
            app.set_local_endpoint(LocalEndpointConfig::BuiltIn, cx);
            assert_eq!(app.settings.primary_model.as_deref(), Some("qwen3.5-9b"));
            assert_eq!(app.settings.secondary_model.as_deref(), Some("qwen3.5-4b"));
            assert!(!app.builtin.viewing_external);

            // Switching to Ollama clears both Local slots so built-in ids are never sent to Ollama.
            app.set_local_endpoint(LocalEndpointConfig::Ollama, cx);
            assert_eq!(app.settings.primary_model, None);
            assert_eq!(app.settings.secondary_model, None);
            assert!(app.builtin.viewing_external);
        });
    }

    #[test]
    fn dual_conflict_blocks_two_builtin_and_allows_two_ollama() {
        let mut settings = AppSettings {
            local_endpoint: LocalEndpointConfig::BuiltIn,
            primary_provider: "local".into(),
            primary_model: Some("qwen3.5-9b".into()),
            secondary_provider: Some("local".into()),
            secondary_model: Some("qwen3.5-4b".into()),
            ..AppSettings::default()
        };
        assert_eq!(
            dual_conflict(&settings, &ProviderModels::default()),
            Some(DualConflict::TwoBuiltIn)
        );

        settings.local_endpoint = LocalEndpointConfig::Ollama;
        assert_eq!(dual_conflict(&settings, &ProviderModels::default()), None);
    }

    #[test]
    fn oom_pauses_batch_immediately_on_first_failure() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (mut cx, app) = open_test_app(tmp.path());

        app.update(&mut cx, |app, cx| {
            let project = app
                .store
                .create_project("OOM test", "")
                .expect("create project");
            let paper = app
                .store
                .add_paper(&project.id, "Paper 1", "/tmp/paper.pdf", 10)
                .expect("add paper");
            app.screening
                .track_batch_for_test(std::slice::from_ref(&paper.id));

            let oom = outcome(
                &paper.id,
                &project.id,
                Err(AiError::LocalOutOfMemory {
                    model: "Qwen3.5 9B".into(),
                }),
                None,
            );
            let ok = app.finish_screening(oom, cx);
            assert!(!ok);
            assert_eq!(
                app.screening.batch_pause_reason.as_deref(),
                Some("Paused. The model ran out of memory.")
            );
            assert!(app.screening.batch_status().expect("batch").paused);
        });
    }

    #[test]
    fn delete_model_selects_another_installed_model_or_clears_slot() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (mut cx, app) = open_test_app(tmp.path());

        app.update(&mut cx, |app, cx| {
            app.builtin.models_base_dir_override = Some(tmp.path().to_path_buf());
            write_fake_installed_model(tmp.path(), "qwen3.5-4b");
            write_fake_installed_model(tmp.path(), "qwen3.5-9b");
            app.refresh_builtin_models(cx);
            app.update_settings(
                |s| {
                    s.local_endpoint = LocalEndpointConfig::BuiltIn;
                    s.primary_provider = "local".into();
                    s.primary_model = Some("qwen3.5-9b".into());
                },
                cx,
            );
            app.builtin.selected_model = Some("qwen3.5-9b");

            // Deleting 9b promotes installed 4b.
            app.delete_model("qwen3.5-9b", cx);
            assert_eq!(app.settings.primary_model.as_deref(), Some("qwen3.5-4b"));
            assert_eq!(app.builtin.selected_model, Some("qwen3.5-4b"));
            assert!(!app.builtin.install_states.contains_key("qwen3.5-9b"));

            // Deleting the last installed model clears primary_model.
            app.delete_model("qwen3.5-4b", cx);
            assert_eq!(app.settings.primary_model, None);
            assert!(!app.builtin.install_states.contains_key("qwen3.5-4b"));
        });
    }

    #[cfg(debug_assertions)]
    #[test]
    fn simulate_local_parses_states_and_power_notes() {
        assert_eq!(
            parse_simulated_power_note("ready,16,battery"),
            Some(PowerNote::OnBattery)
        );
        assert_eq!(
            parse_simulated_power_note("ready,16,lowpower"),
            Some(PowerNote::LowPowerMode)
        );
        assert!(matches!(
            simulate_card_view("offer,8"),
            Some(BuiltInCardView::Offer {
                model: "qwen3.5-4b",
                has_alternatives: false,
                ..
            })
        ));
        assert!(matches!(
            simulate_card_view("ready,16,battery"),
            Some(BuiltInCardView::Ready {
                model: "qwen3.5-9b",
                on_battery: true,
                ..
            })
        ));
        assert!(matches!(
            simulate_card_view("engine_missing"),
            Some(BuiltInCardView::EngineMissing)
        ));
    }
}
