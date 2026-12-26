//! Command-line options. The flags beyond `--db` exist for demos, benchmarks and screenshots.

use std::path::PathBuf;

use locus_core::{LocusStore, ThemePreference};

use crate::modals::ModalKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightTab {
    Chat,
    Criteria,
    Flags,
}

impl RightTab {
    /// The spelling used by `--tab` and by `AppSettings::last_tab`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Criteria => "criteria",
            Self::Chat => "chat",
            Self::Flags => "flags",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "criteria" => Some(Self::Criteria),
            "chat" => Some(Self::Chat),
            "flags" => Some(Self::Flags),
            _ => None,
        }
    }

    /// Where the tab sits from the left.
    pub fn index(self) -> u8 {
        match self {
            Self::Chat => 0,
            Self::Criteria => 1,
            Self::Flags => 2,
        }
    }

    /// What Tab and C switch to, going round from left to right.
    pub fn next(self) -> Self {
        match self {
            Self::Chat => Self::Criteria,
            Self::Criteria => Self::Flags,
            Self::Flags => Self::Chat,
        }
    }
}

/// Where the session's projects come from. Only `Database` survives a quit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceSource {
    Database(PathBuf),
    Demo,
    PapersDir(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliConfig {
    pub source: WorkspaceSource,
    /// Overrides the saved theme and tab for this session without changing them.
    pub theme: Option<ThemePreference>,
    pub tab: Option<RightTab>,
    pub modal: Option<ModalKind>,
    pub expanded: bool,
    pub bench: bool,
    /// `Some(true)` forces onboarding (default for `--demo`), `Some(false)` suppresses it,
    /// and `None` uses the automatic first-run rule on empty persistent libraries.
    pub onboarding: Option<bool>,
}

impl CliConfig {
    pub fn from_env() -> Self {
        let (config, problems) = Self::parse(std::env::args().skip(1));
        for problem in problems {
            eprintln!("locus: {problem}");
        }
        config
    }

    /// Bad options are reported and skipped, because desktop launchers add their own arguments.
    pub fn parse(args: impl IntoIterator<Item = String>) -> (Self, Vec<String>) {
        let mut args = args.into_iter();
        let mut problems = Vec::new();
        let mut db = None;
        let mut papers_dir = None;
        let mut demo = false;
        let mut force_onboarding: Option<bool> = None;
        let mut config = Self {
            source: WorkspaceSource::Demo,
            theme: None,
            tab: None,
            modal: None,
            expanded: false,
            bench: false,
            onboarding: None,
        };

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--demo" => demo = true,
                "--onboarding" => force_onboarding = Some(true),
                "--no-onboarding" => force_onboarding = Some(false),
                "--expanded" => config.expanded = true,
                "--bench" => config.bench = true,
                "--db" | "--papers-dir" | "--theme" | "--tab" | "--modal" => {
                    let Some(value) = args.next() else {
                        problems.push(format!("{arg} needs a value"));
                        break;
                    };
                    let known = match arg.as_str() {
                        "--db" => {
                            db = Some(PathBuf::from(&value));
                            true
                        }
                        "--papers-dir" => {
                            papers_dir = Some(PathBuf::from(&value));
                            true
                        }
                        "--theme" => {
                            config.theme = parse_theme(&value);
                            config.theme.is_some()
                        }
                        "--tab" => {
                            config.tab = RightTab::parse(&value);
                            config.tab.is_some()
                        }
                        _ => {
                            config.modal = ModalKind::parse(&value);
                            config.modal.is_some()
                        }
                    };
                    if !known {
                        problems.push(format!("{arg} does not accept '{value}'"));
                    }
                }
                _ => problems.push(format!("ignoring unknown option '{arg}'")),
            }
        }

        config.source = match (papers_dir, demo) {
            (Some(dir), _) => WorkspaceSource::PapersDir(dir),
            (None, true) => WorkspaceSource::Demo,
            (None, false) => {
                WorkspaceSource::Database(db.unwrap_or_else(LocusStore::default_db_path))
            }
        };
        config.onboarding = force_onboarding.or_else(|| {
            (config.source == WorkspaceSource::Demo && !config.bench && config.modal.is_none())
                .then_some(true)
        });
        (config, problems)
    }
}

fn parse_theme(s: &str) -> Option<ThemePreference> {
    match s.to_ascii_lowercase().as_str() {
        "light" => Some(ThemePreference::Light),
        "dark" => Some(ThemePreference::Dark),
        "system" => Some(ThemePreference::System),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> (CliConfig, Vec<String>) {
        CliConfig::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn a_plain_launch_opens_the_saved_library() {
        let (config, problems) = parse(&[]);
        assert_eq!(
            config.source,
            WorkspaceSource::Database(LocusStore::default_db_path())
        );
        assert!(problems.is_empty());
    }

    #[test]
    fn options_select_the_source_and_the_opening_view() {
        let (config, problems) = parse(&["--db", "/tmp/a.db", "--theme", "dark", "--tab", "chat"]);
        assert_eq!(
            config.source,
            WorkspaceSource::Database(PathBuf::from("/tmp/a.db"))
        );
        assert_eq!(config.theme, Some(ThemePreference::Dark));
        assert_eq!(config.tab, Some(RightTab::Chat));
        assert!(problems.is_empty());

        let (config, _) = parse(&["--demo", "--modal", "new-project"]);
        assert_eq!(config.source, WorkspaceSource::Demo);
        assert_eq!(config.modal, Some(ModalKind::NewProject));

        let (config, _) = parse(&["--demo", "--papers-dir", "/tmp/papers", "--bench"]);
        assert_eq!(
            config.source,
            WorkspaceSource::PapersDir(PathBuf::from("/tmp/papers"))
        );
        assert!(config.bench);
    }

    #[test]
    fn every_right_tab_can_be_asked_for_by_name() {
        for tab in [RightTab::Chat, RightTab::Criteria, RightTab::Flags] {
            let (config, problems) = parse(&["--tab", tab.as_str()]);
            assert_eq!(config.tab, Some(tab));
            assert!(problems.is_empty());
        }
    }

    #[test]
    fn bad_options_are_reported_and_skipped() {
        let (config, problems) = parse(&["-psn_0_1", "--modal", "nope", "--demo", "--tab"]);
        assert_eq!(config.source, WorkspaceSource::Demo);
        assert_eq!(config.modal, None);
        assert_eq!(problems.len(), 3);
    }
}
