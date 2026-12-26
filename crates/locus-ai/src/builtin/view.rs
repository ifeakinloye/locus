//! Pure view derivation shared by the GPUI card and the onboarding blur painter.

use std::collections::BTreeMap;

use super::catalog::{
    CatalogModel, ChoiceReason, HardwareProfile, ModelId, ModelRole, catalog, chooser, find_model,
    fits, recommended,
};
use super::download::{DownloadError, InstallState};

/// Extra free disk space required above a model's remaining download size (2 GB).
pub const DISK_MARGIN_BYTES: u64 = 2_000_000_000;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MemoryUse {
    Idle,
    Loading,
    InUse { bytes: u64, busy: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuiltInCardView {
    Offer {
        model: ModelId,
        reason: ChoiceReason,
        resident: Option<u64>,
        has_alternatives: bool,
    },
    LowDisk {
        model: ModelId,
        need: u64,
        free: u64,
        smaller: Option<ModelId>,
    },
    Choose {
        rows: Vec<(ModelId, ChoiceReason)>,
    },
    Terms {
        model: ModelId,
    },
    Downloading {
        model: ModelId,
        done: u64,
        total: u64,
        bytes_per_sec: u64,
    },
    Verifying {
        model: ModelId,
    },
    Paused {
        model: ModelId,
        done: u64,
        total: u64,
        confirming_discard: bool,
    },
    DownloadFailed {
        model: ModelId,
        why: DownloadError,
    },
    Ready {
        model: ModelId,
        memory: MemoryUse,
        on_battery: bool,
    },
    OutOfMemory {
        model: ModelId,
        smaller: Option<(ModelId, bool)>,
    },
    EngineMissing,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInBlurSpec {
    Offer { model: ModelId, has_alternatives: bool },
    LowDisk { model: ModelId },
    Choose { row_count: u8 },
    Terms { model: ModelId },
    Downloading { model: ModelId, percent_step: u8 },
    Verifying { model: ModelId },
    Paused { model: ModelId, percent_step: u8, confirming_discard: bool },
    DownloadFailed { model: ModelId },
    Ready { model: ModelId, loaded: bool, on_battery: bool },
    OutOfMemory { model: ModelId },
    EngineMissing,
}

impl BuiltInBlurSpec {
    /// Converts a card view into a coarse, hashable key for cached blur backgrounds.
    /// Download percentages are rounded to multiples of 5 and speed/ETA are omitted
    /// so blur textures do not churn on every progress tick.
    pub fn from_view(view: &BuiltInCardView) -> Self {
        match view {
            BuiltInCardView::Offer {
                model,
                has_alternatives,
                ..
            } => Self::Offer {
                model: *model,
                has_alternatives: *has_alternatives,
            },
            BuiltInCardView::LowDisk { model, .. } => Self::LowDisk { model: *model },
            BuiltInCardView::Choose { rows } => Self::Choose {
                row_count: rows.len().min(u8::MAX as usize) as u8,
            },
            BuiltInCardView::Terms { model } => Self::Terms { model: *model },
            BuiltInCardView::Downloading {
                model, done, total, ..
            } => Self::Downloading {
                model: *model,
                percent_step: percent_step(*done, *total),
            },
            BuiltInCardView::Verifying { model } => Self::Verifying { model: *model },
            BuiltInCardView::Paused {
                model,
                done,
                total,
                confirming_discard,
            } => Self::Paused {
                model: *model,
                percent_step: percent_step(*done, *total),
                confirming_discard: *confirming_discard,
            },
            BuiltInCardView::DownloadFailed { model, .. } => {
                Self::DownloadFailed { model: *model }
            }
            BuiltInCardView::Ready {
                model,
                memory,
                on_battery,
            } => Self::Ready {
                model: *model,
                loaded: matches!(memory, MemoryUse::InUse { .. }),
                on_battery: *on_battery,
            },
            BuiltInCardView::OutOfMemory { model, .. } => Self::OutOfMemory { model: *model },
            BuiltInCardView::EngineMissing => Self::EngineMissing,
        }
    }
}

fn percent_step(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let pct = ((u128::from(done.min(total)) * 100) / u128::from(total)) as u8;
    ((pct.min(100) + 2) / 5).min(20) * 5
}

pub struct CardInputs<'a> {
    pub hardware: Option<&'a HardwareProfile>,
    pub selected_model: Option<ModelId>,
    pub chooser_open: bool,
    pub terms_model: Option<ModelId>,
    pub confirming_discard: bool,
    pub install_states: &'a BTreeMap<ModelId, InstallState>,
    pub free_disk_bytes: Option<u64>,
    pub memory: MemoryUse,
    pub on_battery: bool,
    pub engine_available: bool,
    pub out_of_memory: Option<ModelId>,
}

/// Footer privacy line covering cloud-first/local-second as well as local-first/cloud-second.
pub fn privacy_line(cloud_screener_name: Option<&str>) -> String {
    match cloud_screener_name {
        Some(name) => format!("{name} also receives each paper's text."),
        None => "Papers never leave this Mac.".to_string(),
    }
}

fn active_transfer(
    install_states: &BTreeMap<ModelId, InstallState>,
) -> Option<(ModelId, InstallState)> {
    install_states
        .iter()
        .find(|(_, s)| matches!(s, InstallState::Downloading { .. }))
        .or_else(|| {
            install_states
                .iter()
                .find(|(_, s)| matches!(s, InstallState::Verifying))
        })
        .or_else(|| {
            install_states
                .iter()
                .find(|(_, s)| matches!(s, InstallState::Paused { .. }))
        })
        .map(|(&id, &state)| (id, state))
}

fn find_smaller_for_oom(
    current: &CatalogModel,
    hardware: Option<&HardwareProfile>,
) -> Option<&'static CatalogModel> {
    catalog()
        .iter()
        .filter(|m| {
            m.id != current.id
                && m.fit_bytes < current.fit_bytes
                && m.role != ModelRole::Medical
                && hardware.map_or(true, |hw| fits(m, hw))
        })
        .min_by_key(|m| m.fit_bytes)
}

fn find_smaller_for_disk(
    current: &CatalogModel,
    hardware: Option<&HardwareProfile>,
    free_disk_bytes: u64,
) -> Option<&'static CatalogModel> {
    catalog()
        .iter()
        .filter(|m| {
            m.id != current.id
                && m.role != ModelRole::Medical
                && m.total_bytes() < current.total_bytes()
                && m.total_bytes().saturating_add(DISK_MARGIN_BYTES) <= free_disk_bytes
                && hardware.map_or(true, |hw| fits(m, hw))
        })
        .max_by_key(|m| m.total_bytes())
}

fn low_disk_view(
    model: &CatalogModel,
    hardware: Option<&HardwareProfile>,
    free: u64,
) -> BuiltInCardView {
    let need = model.total_bytes().saturating_add(DISK_MARGIN_BYTES);
    let smaller = find_smaller_for_disk(model, hardware, free).map(|m| m.id);
    BuiltInCardView::LowDisk {
        model: model.id,
        need,
        free,
        smaller,
    }
}

fn offer_reason(
    target: &CatalogModel,
    rec: &CatalogModel,
    hardware: Option<&HardwareProfile>,
) -> ChoiceReason {
    if target.id == rec.id {
        return ChoiceReason::Recommended;
    }
    if let Some(hw) = hardware
        && let Some((_, reason)) = chooser(hw).into_iter().find(|(m, _)| m.id == target.id)
    {
        return reason;
    }
    match target.role {
        ModelRole::Medical => ChoiceReason::Medical,
        ModelRole::Light => ChoiceReason::Lightest,
        ModelRole::General => {
            if target.total_bytes() > rec.total_bytes() {
                ChoiceReason::LargerAndSlower
            } else {
                ChoiceReason::Lightest
            }
        }
    }
}

/// Derives the single shared card view from hardware, install, and engine inputs.
pub fn card_view(inputs: &CardInputs<'_>) -> BuiltInCardView {
    if !inputs.engine_available {
        return BuiltInCardView::EngineMissing;
    }

    if let Some(model) = inputs.terms_model {
        let id = find_model(model).map_or(model, |m| m.id);
        return BuiltInCardView::Terms { model: id };
    }

    if inputs.chooser_open {
        let rows = match inputs.hardware {
            Some(hw) => chooser(hw).into_iter().map(|(m, r)| (m.id, r)).collect(),
            None => vec![(catalog()[0].id, ChoiceReason::Recommended)],
        };
        return BuiltInCardView::Choose { rows };
    }

    if let Some((model, state)) = active_transfer(inputs.install_states) {
        let id = find_model(model).map_or(model, |m| m.id);
        return match state {
            InstallState::Downloading {
                done,
                total,
                bytes_per_sec,
            } => BuiltInCardView::Downloading {
                model: id,
                done,
                total,
                bytes_per_sec,
            },
            InstallState::Verifying => BuiltInCardView::Verifying { model: id },
            InstallState::Paused { done, total } => BuiltInCardView::Paused {
                model: id,
                done,
                total,
                confirming_discard: inputs.confirming_discard,
            },
            InstallState::Installed | InstallState::Failed(_) => unreachable!(),
        };
    }

    let rec = inputs.hardware.map(recommended).unwrap_or(&catalog()[0]);
    let selected = inputs.selected_model.and_then(find_model);
    let target = selected.unwrap_or(rec);

    let failed = match inputs.install_states.get(target.id) {
        Some(InstallState::Failed(why)) => Some((target, *why)),
        _ if selected.is_none() => inputs.install_states.iter().find_map(|(&id, state)| match state {
            InstallState::Failed(why) => find_model(id).map(|m| (m, *why)),
            _ => None,
        }),
        _ => None,
    };

    if let Some((failed_model, why)) = failed {
        return match why {
            DownloadError::DiskFull => low_disk_view(
                failed_model,
                inputs.hardware,
                inputs.free_disk_bytes.unwrap_or(0),
            ),
            other => BuiltInCardView::DownloadFailed {
                model: failed_model.id,
                why: other,
            },
        };
    }

    if let Some(oom_id) = inputs.out_of_memory {
        let oom_model = find_model(oom_id).unwrap_or(target);
        let smaller = find_smaller_for_oom(oom_model, inputs.hardware).map(|m| {
            let installed = matches!(
                inputs.install_states.get(m.id),
                Some(InstallState::Installed)
            );
            (m.id, installed)
        });
        return BuiltInCardView::OutOfMemory {
            model: oom_model.id,
            smaller,
        };
    }

    if matches!(
        inputs.install_states.get(target.id),
        Some(InstallState::Installed)
    ) {
        return BuiltInCardView::Ready {
            model: target.id,
            memory: inputs.memory,
            on_battery: inputs.on_battery,
        };
    }

    if let Some(free) = inputs.free_disk_bytes
        && target.total_bytes().saturating_add(DISK_MARGIN_BYTES) > free
    {
        return low_disk_view(target, inputs.hardware, free);
    }

    let has_alternatives = inputs.hardware.is_some_and(|hw| chooser(hw).len() > 1);
    BuiltInCardView::Offer {
        model: target.id,
        reason: offer_reason(target, rec, inputs.hardware),
        resident: target.resident_bytes,
        has_alternatives,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn mac(gib: u64, metal_gb: u64) -> HardwareProfile {
        HardwareProfile {
            memory_bytes: gib * GIB,
            metal_working_set_bytes: metal_gb * 1_000_000_000,
        }
    }

    fn base_inputs<'a>(
        hw: Option<&'a HardwareProfile>,
        states: &'a BTreeMap<ModelId, InstallState>,
    ) -> CardInputs<'a> {
        CardInputs {
            hardware: hw,
            selected_model: None,
            chooser_open: false,
            terms_model: None,
            confirming_discard: false,
            install_states: states,
            free_disk_bytes: Some(100_000_000_000),
            memory: MemoryUse::Idle,
            on_battery: false,
            engine_available: true,
            out_of_memory: None,
        }
    }

    #[test]
    fn privacy_line_covers_local_and_cloud_screeners() {
        assert_eq!(privacy_line(None), "Papers never leave this Mac.");
        assert_eq!(
            privacy_line(Some("OpenRouter")),
            "OpenRouter also receives each paper's text."
        );
        assert_eq!(
            privacy_line(Some("Anthropic")),
            "Anthropic also receives each paper's text."
        );
    }

    #[test]
    fn card_view_covers_engine_missing_terms_and_chooser() {
        let hw = mac(16, 12);
        let states = BTreeMap::new();

        let mut missing = base_inputs(Some(&hw), &states);
        missing.engine_available = false;
        missing.terms_model = Some("medgemma-2-e4b");
        assert_eq!(card_view(&missing), BuiltInCardView::EngineMissing);

        let mut terms = base_inputs(Some(&hw), &states);
        terms.terms_model = Some("medgemma-2-e4b");
        terms.chooser_open = true;
        assert_eq!(
            card_view(&terms),
            BuiltInCardView::Terms {
                model: "medgemma-2-e4b"
            }
        );

        let mut choose = base_inputs(Some(&hw), &states);
        choose.chooser_open = true;
        match card_view(&choose) {
            BuiltInCardView::Choose { rows } => {
                assert_eq!(rows.len(), 4);
                assert_eq!(rows[0], ("qwen3.5-9b", ChoiceReason::Recommended));
            }
            other => panic!("expected Choose, got {other:?}"),
        }
    }

    #[test]
    fn card_view_covers_transfer_states_and_failures() {
        let hw = mac(16, 12);

        let mut dl = BTreeMap::new();
        dl.insert(
            "gemma-4-12b",
            InstallState::Downloading {
                done: 2_400_000_000,
                total: 6_975_879_296,
                bytes_per_sec: 38_000_000,
            },
        );
        let mut inputs = base_inputs(Some(&hw), &dl);
        inputs.selected_model = Some("qwen3.5-9b");
        assert_eq!(
            card_view(&inputs),
            BuiltInCardView::Downloading {
                model: "gemma-4-12b",
                done: 2_400_000_000,
                total: 6_975_879_296,
                bytes_per_sec: 38_000_000,
            }
        );

        let mut ver = BTreeMap::new();
        ver.insert("qwen3.5-9b", InstallState::Verifying);
        assert_eq!(
            card_view(&base_inputs(Some(&hw), &ver)),
            BuiltInCardView::Verifying {
                model: "qwen3.5-9b"
            }
        );

        let mut paused = BTreeMap::new();
        paused.insert(
            "qwen3.5-9b",
            InstallState::Paused {
                done: 2_400_000_000,
                total: 5_680_522_464,
            },
        );
        let mut paused_inputs = base_inputs(Some(&hw), &paused);
        paused_inputs.confirming_discard = true;
        assert_eq!(
            card_view(&paused_inputs),
            BuiltInCardView::Paused {
                model: "qwen3.5-9b",
                done: 2_400_000_000,
                total: 5_680_522_464,
                confirming_discard: true,
            }
        );

        let mut failed = BTreeMap::new();
        failed.insert("qwen3.5-9b", InstallState::Failed(DownloadError::Offline));
        assert_eq!(
            card_view(&base_inputs(Some(&hw), &failed)),
            BuiltInCardView::DownloadFailed {
                model: "qwen3.5-9b",
                why: DownloadError::Offline,
            }
        );

        let mut disk_failed = BTreeMap::new();
        disk_failed.insert("qwen3.5-9b", InstallState::Failed(DownloadError::DiskFull));
        let mut disk_inputs = base_inputs(Some(&hw), &disk_failed);
        disk_inputs.free_disk_bytes = Some(4_800_000_000);
        assert_eq!(
            card_view(&disk_inputs),
            BuiltInCardView::LowDisk {
                model: "qwen3.5-9b",
                need: 5_680_522_464 + DISK_MARGIN_BYTES,
                free: 4_800_000_000,
                smaller: Some("qwen3.5-4b"),
            }
        );
    }

    #[test]
    fn card_view_covers_ready_oom_low_disk_and_offer() {
        let hw = mac(16, 12);

        let mut ready_states = BTreeMap::new();
        ready_states.insert("qwen3.5-9b", InstallState::Installed);
        let mut ready_inputs = base_inputs(Some(&hw), &ready_states);
        ready_inputs.memory = MemoryUse::InUse {
            bytes: 6_800_000_000,
            busy: true,
        };
        ready_inputs.on_battery = true;
        ready_inputs.free_disk_bytes = Some(1_000_000_000);
        assert_eq!(
            card_view(&ready_inputs),
            BuiltInCardView::Ready {
                model: "qwen3.5-9b",
                memory: MemoryUse::InUse {
                    bytes: 6_800_000_000,
                    busy: true,
                },
                on_battery: true,
            }
        );

        // OOM reports whether the smaller model is already installed.
        let mut oom_states = BTreeMap::new();
        oom_states.insert("qwen3.5-9b", InstallState::Installed);
        let mut oom_inputs = base_inputs(Some(&hw), &oom_states);
        oom_inputs.out_of_memory = Some("qwen3.5-9b");
        assert_eq!(
            card_view(&oom_inputs),
            BuiltInCardView::OutOfMemory {
                model: "qwen3.5-9b",
                smaller: Some(("qwen3.5-4b", false)),
            }
        );

        oom_states.insert("qwen3.5-4b", InstallState::Installed);
        assert_eq!(
            card_view(&base_inputs_with_oom(Some(&hw), &oom_states, "qwen3.5-9b")),
            BuiltInCardView::OutOfMemory {
                model: "qwen3.5-9b",
                smaller: Some(("qwen3.5-4b", true)),
            }
        );
        assert_eq!(
            card_view(&base_inputs_with_oom(Some(&hw), &oom_states, "qwen3.5-4b")),
            BuiltInCardView::OutOfMemory {
                model: "qwen3.5-4b",
                smaller: None,
            }
        );

        // Low disk uses exact 2 GB margin.
        let empty = BTreeMap::new();
        let exact_need = 5_680_522_464 + DISK_MARGIN_BYTES;
        let mut tight = base_inputs(Some(&hw), &empty);
        tight.free_disk_bytes = Some(exact_need - 1);
        assert_eq!(
            card_view(&tight),
            BuiltInCardView::LowDisk {
                model: "qwen3.5-9b",
                need: exact_need,
                free: exact_need - 1,
                smaller: Some("qwen3.5-4b"),
            }
        );

        let mut very_tight = base_inputs(Some(&hw), &empty);
        very_tight.free_disk_bytes = Some(2_000_000_000);
        assert_eq!(
            card_view(&very_tight),
            BuiltInCardView::LowDisk {
                model: "qwen3.5-9b",
                need: exact_need,
                free: 2_000_000_000,
                smaller: None,
            }
        );

        let mut exact = base_inputs(Some(&hw), &empty);
        exact.free_disk_bytes = Some(exact_need);
        assert_eq!(
            card_view(&exact),
            BuiltInCardView::Offer {
                model: "qwen3.5-9b",
                reason: ChoiceReason::Recommended,
                resident: None,
                has_alternatives: true,
            }
        );

        let hw_8 = mac(8, 6);
        assert_eq!(
            card_view(&base_inputs(Some(&hw_8), &empty)),
            BuiltInCardView::Offer {
                model: "qwen3.5-4b",
                reason: ChoiceReason::Recommended,
                resident: Some(3_600_000_000),
                has_alternatives: false,
            }
        );
    }

    fn base_inputs_with_oom<'a>(
        hw: Option<&'a HardwareProfile>,
        states: &'a BTreeMap<ModelId, InstallState>,
        oom: ModelId,
    ) -> CardInputs<'a> {
        let mut inputs = base_inputs(hw, states);
        inputs.out_of_memory = Some(oom);
        inputs
    }

    #[test]
    fn blur_spec_rounds_percent_to_multiples_of_five() {
        let dl_42 = BuiltInCardView::Downloading {
            model: "qwen3.5-9b",
            done: 42,
            total: 100,
            bytes_per_sec: 1_000_000,
        };
        let dl_41 = BuiltInCardView::Downloading {
            model: "qwen3.5-9b",
            done: 41,
            total: 100,
            bytes_per_sec: 99_000_000,
        };
        let dl_43 = BuiltInCardView::Downloading {
            model: "qwen3.5-9b",
            done: 43,
            total: 100,
            bytes_per_sec: 1_000_000,
        };
        assert_eq!(
            BuiltInBlurSpec::from_view(&dl_42),
            BuiltInBlurSpec::Downloading {
                model: "qwen3.5-9b",
                percent_step: 40,
            }
        );
        assert_eq!(
            BuiltInBlurSpec::from_view(&dl_42),
            BuiltInBlurSpec::from_view(&dl_41)
        );
        assert_eq!(
            BuiltInBlurSpec::from_view(&dl_43),
            BuiltInBlurSpec::Downloading {
                model: "qwen3.5-9b",
                percent_step: 45,
            }
        );
        assert_eq!(
            BuiltInBlurSpec::from_view(&BuiltInCardView::Paused {
                model: "qwen3.5-9b",
                done: 98,
                total: 100,
                confirming_discard: false,
            }),
            BuiltInBlurSpec::Paused {
                model: "qwen3.5-9b",
                percent_step: 100,
                confirming_discard: false,
            }
        );
        assert_eq!(
            BuiltInBlurSpec::from_view(&BuiltInCardView::Downloading {
                model: "qwen3.5-9b",
                done: 0,
                total: 0,
                bytes_per_sec: 0,
            }),
            BuiltInBlurSpec::Downloading {
                model: "qwen3.5-9b",
                percent_step: 0,
            }
        );
    }
}
