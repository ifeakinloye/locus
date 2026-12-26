//! Built-in local model catalog, storage, downloads, view derivation, and engine supervisor.

pub mod catalog;
pub mod download;
pub mod engine;
pub mod store;
pub mod view;

pub use catalog::{
    CatalogFile, CatalogModel, ChoiceReason, HardwareProfile, ModelId, ModelRole, ModelTerms,
    PowerNote, catalog, chooser, context_tokens, find_model, fits, recommended,
};
pub use download::{
    DownloadError, DownloadHandle, DownloadProgress, InstallState, start_download,
};
pub use engine::{
    BuiltInEngine, Effect, EngineEvent, EngineFailure, EngineLease, EngineState, ExitInfo,
    RedactedKey, step,
};
pub use store::{
    delete_model_files, is_installed, model_dir, models_dir, part_path, scan_installed,
    total_storage_bytes,
};
pub use view::{BuiltInBlurSpec, BuiltInCardView, CardInputs, MemoryUse, card_view, privacy_line};
