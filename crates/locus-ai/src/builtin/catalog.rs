//! Built-in local model catalog, hardware fit rules, and recommendations.

pub type ModelId = &'static str;

const GIB: u64 = 1024 * 1024 * 1024;
const METAL_RESERVE_BYTES: u64 = 1_000_000_000;
const FIT_MEMORY_PERCENT: u128 = 60;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ModelRole {
    General,
    Light,
    Medical,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChoiceReason {
    Recommended,
    LargerAndSlower,
    Lightest,
    Medical,
}

impl ChoiceReason {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Recommended => "Recommended for this Mac",
            Self::LargerAndSlower => "Larger and slower",
            Self::Lightest => "Lightest, easier on battery",
            Self::Medical => "Tuned for medical text",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CatalogFile {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelTerms {
    pub id: &'static str,
    pub version: &'static str,
    pub url: &'static str,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CatalogModel {
    pub id: ModelId,
    pub name: &'static str,
    pub role: ModelRole,
    pub repo: &'static str,
    /// Pinned 40-hex commit SHA; never a branch name.
    pub revision: &'static str,
    /// One or more GGUF shards; load the first file when launching `llama-server`.
    pub files: &'static [CatalogFile],
    /// Measured resident memory in bytes, or `None` until verified.
    pub resident_bytes: Option<u64>,
    /// Working resident estimate used by the hardware fit rule.
    pub fit_bytes: u64,
    /// Optional license/terms click-through required before downloading.
    pub terms: Option<ModelTerms>,
}

impl CatalogModel {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct HardwareProfile {
    pub memory_bytes: u64,
    pub metal_working_set_bytes: u64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PowerNote {
    OnBattery,
    LowPowerMode,
}

const HAI_DEF_TERMS: ModelTerms = ModelTerms {
    id: "hai-def",
    version: "2024-11-15",
    url: "https://developers.google.com/health-ai-developer-foundations/terms",
};

static QWEN35_4B_FILES: &[CatalogFile] = &[CatalogFile {
    name: "Qwen3.5-4B-Q4_K_M.gguf",
    bytes: 2_740_937_888,
    sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
}];

static QWEN35_9B_FILES: &[CatalogFile] = &[CatalogFile {
    name: "Qwen3.5-9B-Q4_K_M.gguf",
    bytes: 5_680_522_464,
    sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
}];

static GEMMA4_12B_FILES: &[CatalogFile] = &[CatalogFile {
    name: "gemma-4-12b-it-qat-q4_0.gguf",
    bytes: 6_975_879_296,
    sha256: "93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b",
}];

static GEMMA4_26B_FILES: &[CatalogFile] = &[CatalogFile {
    name: "gemma-4-26B_q4_0-it.gguf",
    bytes: 14_439_363_584,
    sha256: "3eca3b8f6d7baf218a7dd6bba5fb59a56ee25fe2d567b6f5f589b4f697eca51d",
}];

static QWEN4_35B_FILES: &[CatalogFile] = &[
    CatalogFile {
        name: "Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
        bytes: 10_948_032,
        sha256: "3541f3a49fa532033534566924d059f408365636fb0bb7e43743e3a1868e972c",
    },
    CatalogFile {
        name: "Qwen4-35B-A3B-Q4_K_M-00002-of-00003.gguf",
        bytes: 27_989_660_224,
        sha256: "5adee87dac6970b651dae0221d822f8ffbe99f3dbd49b9f654c750ae091a0634",
    },
    CatalogFile {
        name: "Qwen4-35B-A3B-Q4_K_M-00003-of-00003.gguf",
        bytes: 4_897_230_240,
        sha256: "70d8ede707bb6c36bdd91c3d728b76378e61a991177cdcc7b65bee70dde5f5e7",
    },
];

static MEDGEMMA2_E4B_FILES: &[CatalogFile] = &[CatalogFile {
    name: "medgemma-2-E4B-it-Q4_K_M.gguf",
    bytes: 5_648_984_352,
    sha256: "dd1faa93f7ad4c163101340870d38a33d16d1006701290d96fc515fe5341da6f",
}];

static MEDGEMMA2_26B_FILES: &[CatalogFile] = &[CatalogFile {
    name: "medgemma-2-26B-A4B-it-Q4_K_M.gguf",
    bytes: 16_392_451_136,
    sha256: "b2fcdd1cb5c8f7d78b6996969840f0a189575258ebf9c7a27962391a37b722b9",
}];

static CATALOG: &[CatalogModel] = &[
    CatalogModel {
        id: "qwen3.5-4b",
        name: "Qwen3.5 4B",
        role: ModelRole::Light,
        repo: "unsloth/Qwen3.5-4B-GGUF",
        revision: "e87f176479d0855a907a41277aca2f8ee7a09523",
        files: QWEN35_4B_FILES,
        // Measured at 32k context (3.3 GB at 16k).
        resident_bytes: Some(3_600_000_000),
        fit_bytes: 3_600_000_000,
        terms: None,
    },
    CatalogModel {
        id: "qwen3.5-9b",
        name: "Qwen3.5 9B",
        role: ModelRole::General,
        repo: "unsloth/Qwen3.5-9B-GGUF",
        revision: "3885219b6810b007914f3a7950a8d1b469d598a5",
        files: QWEN35_9B_FILES,
        resident_bytes: None,
        fit_bytes: 6_800_000_000,
        terms: None,
    },
    CatalogModel {
        id: "gemma-4-12b",
        name: "Gemma 4 12B",
        role: ModelRole::General,
        repo: "google/gemma-4-12B-it-qat-q4_0-gguf",
        revision: "29d097773436b69ff9feafd636ab4cf873786537",
        files: GEMMA4_12B_FILES,
        resident_bytes: None,
        fit_bytes: 8_300_000_000,
        terms: None,
    },
    CatalogModel {
        id: "gemma-4-26b-a4b",
        name: "Gemma 4 26B",
        role: ModelRole::General,
        repo: "google/gemma-4-26B-A4B-it-qat-q4_0-gguf",
        revision: "d1c082be9cf3c8a514acf63b8761f4b41935842e",
        files: GEMMA4_26B_FILES,
        resident_bytes: None,
        fit_bytes: 16_000_000_000,
        terms: None,
    },
    CatalogModel {
        id: "qwen4-35b-a3b",
        name: "Qwen4 35B",
        role: ModelRole::General,
        repo: "ggml-org/Qwen4-35B-A3B-GGUF",
        revision: "3491e7cd686ae33d406931faf76db98fc6cb9c06",
        files: QWEN4_35B_FILES,
        resident_bytes: None,
        fit_bytes: 25_000_000_000,
        terms: None,
    },
    CatalogModel {
        id: "medgemma-2-e4b",
        name: "MedGemma 2 E4B",
        role: ModelRole::Medical,
        repo: "ggml-org/medgemma-2-E4B-it-GGUF",
        revision: "4f44cb925ca052cb7152d759c0edfcfea68a6116",
        files: MEDGEMMA2_E4B_FILES,
        resident_bytes: None,
        fit_bytes: 6_800_000_000,
        terms: Some(HAI_DEF_TERMS),
    },
    CatalogModel {
        id: "medgemma-2-26b-a4b",
        name: "MedGemma 2 26B",
        role: ModelRole::Medical,
        repo: "ggml-org/medgemma-2-26B-A4B-it-GGUF",
        revision: "81e8c820099d82ce84cdc907dcc9618f9749e976",
        files: MEDGEMMA2_26B_FILES,
        resident_bytes: None,
        fit_bytes: 18_000_000_000,
        terms: Some(HAI_DEF_TERMS),
    },
];

pub fn catalog() -> &'static [CatalogModel] {
    CATALOG
}

pub fn find_model(id: &str) -> Option<&'static CatalogModel> {
    CATALOG.iter().find(|m| m.id == id)
}

pub fn fits(m: &CatalogModel, hw: &HardwareProfile) -> bool {
    let mem_budget = (u128::from(hw.memory_bytes) * FIT_MEMORY_PERCENT) / 100;
    let metal_budget = hw.metal_working_set_bytes.saturating_sub(METAL_RESERVE_BYTES);
    u128::from(m.fit_bytes) <= mem_budget && m.fit_bytes <= metal_budget
}

fn tier_candidates(memory_bytes: u64) -> &'static [(&'static str, ChoiceReason)] {
    if memory_bytes < 12 * GIB {
        &[("qwen3.5-4b", ChoiceReason::Recommended)]
    } else if memory_bytes < 20 * GIB {
        &[
            ("qwen3.5-9b", ChoiceReason::Recommended),
            ("gemma-4-12b", ChoiceReason::LargerAndSlower),
            ("qwen3.5-4b", ChoiceReason::Lightest),
            ("medgemma-2-e4b", ChoiceReason::Medical),
        ]
    } else if memory_bytes < 28 * GIB {
        &[
            ("gemma-4-12b", ChoiceReason::Recommended),
            ("qwen3.5-9b", ChoiceReason::Lightest),
            ("qwen3.5-4b", ChoiceReason::Lightest),
            ("medgemma-2-e4b", ChoiceReason::Medical),
        ]
    } else if memory_bytes < 44 * GIB {
        &[
            ("gemma-4-26b-a4b", ChoiceReason::Recommended),
            ("gemma-4-12b", ChoiceReason::Lightest),
            ("qwen3.5-4b", ChoiceReason::Lightest),
            ("medgemma-2-26b-a4b", ChoiceReason::Medical),
        ]
    } else {
        &[
            ("gemma-4-26b-a4b", ChoiceReason::Recommended),
            ("qwen4-35b-a3b", ChoiceReason::LargerAndSlower),
            ("qwen3.5-4b", ChoiceReason::Lightest),
            ("medgemma-2-26b-a4b", ChoiceReason::Medical),
        ]
    }
}

pub fn recommended(hw: &HardwareProfile) -> &'static CatalogModel {
    for &(id, _) in tier_candidates(hw.memory_bytes) {
        if let Some(model) = find_model(id)
            && fits(model, hw)
            && model.role != ModelRole::Medical
        {
            return model;
        }
    }
    // Constrained Metal working set fallback: pick the largest fitting non-medical model.
    const FALLBACK_ORDER: &[&str] = &["gemma-4-26b-a4b", "gemma-4-12b", "qwen3.5-9b", "qwen3.5-4b"];
    for &id in FALLBACK_ORDER {
        if let Some(model) = find_model(id)
            && fits(model, hw)
        {
            return model;
        }
    }
    &CATALOG[0]
}

pub fn chooser(hw: &HardwareProfile) -> Vec<(&'static CatalogModel, ChoiceReason)> {
    let mut rows: Vec<(&'static CatalogModel, ChoiceReason)> = tier_candidates(hw.memory_bytes)
        .iter()
        .filter_map(|&(id, reason)| {
            let model = find_model(id)?;
            fits(model, hw).then_some((model, reason))
        })
        .take(4)
        .collect();

    if !rows.iter().any(|(_, reason)| *reason == ChoiceReason::Recommended) {
        let rec = recommended(hw);
        if fits(rec, hw) {
            if let Some(pos) = rows.iter().position(|(m, _)| m.id == rec.id) {
                rows[pos].1 = ChoiceReason::Recommended;
                rows.swap(0, pos);
            } else {
                rows.insert(0, (rec, ChoiceReason::Recommended));
                rows.truncate(4);
            }
        }
    }

    rows
}

pub fn context_tokens(hw: &HardwareProfile) -> u32 {
    if hw.memory_bytes <= 10 * GIB {
        16_384
    } else {
        32_768
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(gib: u64, metal_gb: u64) -> HardwareProfile {
        HardwareProfile {
            memory_bytes: gib * GIB,
            metal_working_set_bytes: metal_gb * 1_000_000_000,
        }
    }

    fn is_lowercase_hex(s: &str, len: usize) -> bool {
        s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    #[test]
    fn catalog_pins_and_metadata_are_valid() {
        assert_eq!(catalog().len(), 7);
        for m in catalog() {
            assert!(
                is_lowercase_hex(m.revision, 40),
                "{} revision must be 40 lowercase hex chars",
                m.id
            );
            assert!(!m.files.is_empty(), "{} must list at least one file", m.id);
            for f in m.files {
                assert!(f.bytes > 0, "{} file {} must be non-empty", m.id, f.name);
                assert!(
                    is_lowercase_hex(f.sha256, 64),
                    "{} file {} sha256 must be 64 lowercase hex chars",
                    m.id,
                    f.name
                );
            }
            if m.id == "qwen3.5-4b" {
                assert_eq!(m.resident_bytes, Some(3_600_000_000));
            } else {
                assert_eq!(
                    m.resident_bytes, None,
                    "{} resident_bytes must stay None until measured",
                    m.id
                );
            }
            if m.role == ModelRole::Medical {
                let terms = m.terms.expect("medical model must carry terms");
                assert_eq!(terms.id, "hai-def");
                assert_eq!(terms.version, "2024-11-15");
            } else {
                assert_eq!(m.terms, None);
            }
        }
        assert_eq!(find_model("qwen4-35b-a3b").unwrap().files.len(), 3);
        assert_eq!(
            find_model("qwen4-35b-a3b").unwrap().total_bytes(),
            32_897_838_496
        );
    }

    #[test]
    fn recommendations_and_chooser_match_tier_table() {
        let cases: &[(HardwareProfile, &str, &[&str], u32)] = &[
            (mac(8, 6), "qwen3.5-4b", &["qwen3.5-4b"], 16_384),
            (
                mac(16, 12),
                "qwen3.5-9b",
                &["qwen3.5-9b", "gemma-4-12b", "qwen3.5-4b", "medgemma-2-e4b"],
                32_768,
            ),
            (
                mac(24, 18),
                "gemma-4-12b",
                &["gemma-4-12b", "qwen3.5-9b", "qwen3.5-4b", "medgemma-2-e4b"],
                32_768,
            ),
            (
                mac(36, 28),
                "gemma-4-26b-a4b",
                &[
                    "gemma-4-26b-a4b",
                    "gemma-4-12b",
                    "qwen3.5-4b",
                    "medgemma-2-26b-a4b",
                ],
                32_768,
            ),
            (
                mac(48, 40),
                "gemma-4-26b-a4b",
                &[
                    "gemma-4-26b-a4b",
                    "qwen4-35b-a3b",
                    "qwen3.5-4b",
                    "medgemma-2-26b-a4b",
                ],
                32_768,
            ),
        ];

        for (hw, expected_rec, expected_chooser, expected_ctx) in cases {
            let rec = recommended(hw);
            assert_eq!(rec.id, *expected_rec);
            assert!(fits(rec, hw), "recommended {} must fit {:?}", rec.id, hw);
            let rows = chooser(hw);
            assert!(rows.len() <= 4);
            let ids: Vec<&str> = rows.iter().map(|(m, _)| m.id).collect();
            assert_eq!(ids, *expected_chooser);
            for (m, _) in &rows {
                assert!(fits(m, hw), "chooser entry {} must fit {:?}", m.id, hw);
            }
            assert_eq!(rows[0].1, ChoiceReason::Recommended);
            assert_eq!(context_tokens(hw), *expected_ctx);
        }
        assert_eq!(chooser(&mac(8, 6)).len(), 1);
    }

    #[test]
    fn constrained_metal_working_set_filters_and_falls_back() {
        // 36 GB RAM, but Metal working set only allows 10 GB (-1 GB reserve = 9 GB).
        let hw = mac(36, 10);
        let rec = recommended(&hw);
        assert_eq!(rec.id, "gemma-4-12b");
        assert!(fits(rec, &hw));
        let rows = chooser(&hw);
        assert_eq!(rows[0].0.id, "gemma-4-12b");
        assert_eq!(rows[0].1, ChoiceReason::Recommended);
        assert!(rows.iter().all(|(m, _)| fits(m, &hw)));
        assert!(!rows.iter().any(|(m, _)| m.id == "gemma-4-26b-a4b"));
        assert!(!rows.iter().any(|(m, _)| m.id == "medgemma-2-26b-a4b"));

        // 16 GB RAM, but Metal working set only allows 8 GB (-1 GB reserve = 7 GB): gemma-4-12b filtered out.
        let tight_16 = mac(16, 8);
        let ids: Vec<&str> = chooser(&tight_16).iter().map(|(m, _)| m.id).collect();
        assert!(!ids.contains(&"gemma-4-12b"));
        assert!(ids.contains(&"qwen3.5-9b"));
        assert!(ids.contains(&"qwen3.5-4b"));
    }

    #[test]
    fn fit_rule_checks_both_memory_ratio_and_metal_reserve() {
        let qwen_9b = find_model("qwen3.5-9b").unwrap();
        // 60% of 10 GiB = ~6.44 GB < 6.8 GB fit_bytes
        assert!(!fits(qwen_9b, &mac(10, 10)));
        // 60% of 12 GiB = ~7.73 GB >= 6.8 GB, Metal 7 GB - 1 GB = 6 GB < 6.8 GB
        assert!(!fits(qwen_9b, &mac(12, 7)));
        // Both pass
        assert!(fits(qwen_9b, &mac(12, 8)));
    }
}
