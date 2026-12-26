//! Unified command registry driving keyboard dispatch, tooltips, and the Settings -> Hotkeys page.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandGroup {
    Papers,
    Decisions,
    Reading,
    Panels,
    Projects,
    App,
}

impl CommandGroup {
    pub const ALL: [Self; 6] = [
        Self::Papers,
        Self::Decisions,
        Self::Reading,
        Self::Panels,
        Self::Projects,
        Self::App,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Papers => "Papers",
            Self::Decisions => "Decisions",
            Self::Reading => "Reading",
            Self::Panels => "Panels",
            Self::Projects => "Projects",
            Self::App => "App",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    NextPaper,
    PrevPaper,
    AnalyzePaper,
    SettlePaper,
    PinPaper,
    SharePaper,
    ImportPdfs,
    RemovePaper,
    Decide,
    Include,
    Exclude,
    Unsure,
    WriteNote,
    Undo,
    Redo,
    FindInPaper,
    NextMatch,
    PrevMatch,
    CopySelection,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    IncreaseTextSize,
    DecreaseTextSize,
    ResetTextSize,
    ToggleFlags,
    TabChat,
    TabCriteria,
    TabFlags,
    NextTab,
    ToggleSidebar,
    ToggleRightSidebar,
    SwitchProject,
    NextProject,
    PrevProject,
    NewProject,
    OpenSettings,
    OpenHotkeys,
}

#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    pub command: Command,
    pub group: CommandGroup,
    pub label: &'static str,
    pub aliases: &'static str,
    pub keys_macos: &'static [&'static str],
    pub keys_other: &'static [&'static str],
}

impl CommandSpec {
    pub fn keycaps(self) -> &'static [&'static str] {
        if cfg!(target_os = "macos") {
            self.keys_macos
        } else {
            self.keys_other
        }
    }

    /// Compact inline shortcut label for tooltips (e.g. `⇧⌘S`, `⌘F`, `S`).
    pub fn shortcut_text(self) -> String {
        if cfg!(target_os = "macos") {
            self.keys_macos.join("")
        } else {
            self.keys_other.join("+")
        }
    }
}

pub const COMMANDS: &[CommandSpec] = &[
    // Papers
    CommandSpec {
        command: Command::NextPaper,
        group: CommandGroup::Papers,
        label: "Next paper",
        aliases: "down arrow move",
        keys_macos: &["J"],
        keys_other: &["J"],
    },
    CommandSpec {
        command: Command::PrevPaper,
        group: CommandGroup::Papers,
        label: "Previous paper",
        aliases: "up arrow move",
        keys_macos: &["K"],
        keys_other: &["K"],
    },
    CommandSpec {
        command: Command::AnalyzePaper,
        group: CommandGroup::Papers,
        label: "Analyze paper",
        aliases: "ai screen run",
        keys_macos: &["A"],
        keys_other: &["A"],
    },
    CommandSpec {
        command: Command::SettlePaper,
        group: CommandGroup::Papers,
        label: "Settle or reopen",
        aliases: "done archive complete",
        keys_macos: &["S"],
        keys_other: &["S"],
    },
    CommandSpec {
        command: Command::PinPaper,
        group: CommandGroup::Papers,
        label: "Pin to top",
        aliases: "unpin star bookmark",
        keys_macos: &["P"],
        keys_other: &["P"],
    },
    CommandSpec {
        command: Command::SharePaper,
        group: CommandGroup::Papers,
        label: "Share PDF",
        aliases: "export send annotated",
        keys_macos: &["⇧", "⌘", "S"],
        keys_other: &["Shift", "Ctrl", "S"],
    },
    CommandSpec {
        command: Command::ImportPdfs,
        group: CommandGroup::Papers,
        label: "Add papers",
        aliases: "import pdf open",
        keys_macos: &["⌘", "O"],
        keys_other: &["Ctrl", "O"],
    },
    CommandSpec {
        command: Command::RemovePaper,
        group: CommandGroup::Papers,
        label: "Remove from project",
        aliases: "delete trash",
        keys_macos: &["⌘", "⌫"],
        keys_other: &["Ctrl", "Backspace"],
    },
    // Decisions
    CommandSpec {
        command: Command::Decide,
        group: CommandGroup::Decisions,
        label: "Decide",
        aliases: "verdict island vote",
        keys_macos: &["D"],
        keys_other: &["D"],
    },
    CommandSpec {
        command: Command::Include,
        group: CommandGroup::Decisions,
        label: "Include",
        aliases: "accept yes approve",
        keys_macos: &["I"],
        keys_other: &["I"],
    },
    CommandSpec {
        command: Command::Exclude,
        group: CommandGroup::Decisions,
        label: "Exclude",
        aliases: "reject no",
        keys_macos: &["E"],
        keys_other: &["E"],
    },
    CommandSpec {
        command: Command::Unsure,
        group: CommandGroup::Decisions,
        label: "Unsure",
        aliases: "maybe defer",
        keys_macos: &["U"],
        keys_other: &["U"],
    },
    CommandSpec {
        command: Command::WriteNote,
        group: CommandGroup::Decisions,
        label: "Write a note",
        aliases: "comment memo",
        keys_macos: &["N"],
        keys_other: &["N"],
    },
    CommandSpec {
        command: Command::Undo,
        group: CommandGroup::Decisions,
        label: "Undo",
        aliases: "revert back",
        keys_macos: &["⌘", "Z"],
        keys_other: &["Ctrl", "Z"],
    },
    CommandSpec {
        command: Command::Redo,
        group: CommandGroup::Decisions,
        label: "Redo",
        aliases: "repeat",
        keys_macos: &["⇧", "⌘", "Z"],
        keys_other: &["Shift", "Ctrl", "Z"],
    },
    // Reading
    CommandSpec {
        command: Command::FindInPaper,
        group: CommandGroup::Reading,
        label: "Find in paper",
        aliases: "search pdf text",
        keys_macos: &["⌘", "F"],
        keys_other: &["Ctrl", "F"],
    },
    CommandSpec {
        command: Command::NextMatch,
        group: CommandGroup::Reading,
        label: "Next match",
        aliases: "find next",
        keys_macos: &["⌘", "G"],
        keys_other: &["Ctrl", "G"],
    },
    CommandSpec {
        command: Command::PrevMatch,
        group: CommandGroup::Reading,
        label: "Previous match",
        aliases: "find previous",
        keys_macos: &["⇧", "⌘", "G"],
        keys_other: &["Shift", "Ctrl", "G"],
    },
    CommandSpec {
        command: Command::CopySelection,
        group: CommandGroup::Reading,
        label: "Copy selected text",
        aliases: "clipboard quote",
        keys_macos: &["⌘", "C"],
        keys_other: &["Ctrl", "C"],
    },
    CommandSpec {
        command: Command::ZoomIn,
        group: CommandGroup::Reading,
        label: "Zoom PDF in",
        aliases: "larger bigger pdf",
        keys_macos: &["+"],
        keys_other: &["+"],
    },
    CommandSpec {
        command: Command::ZoomOut,
        group: CommandGroup::Reading,
        label: "Zoom PDF out",
        aliases: "smaller pdf",
        keys_macos: &["−"],
        keys_other: &["-"],
    },
    CommandSpec {
        command: Command::ZoomReset,
        group: CommandGroup::Reading,
        label: "Actual PDF size",
        aliases: "reset zoom 100% pdf",
        keys_macos: &["0"],
        keys_other: &["0"],
    },
    CommandSpec {
        command: Command::IncreaseTextSize,
        group: CommandGroup::App,
        label: "Increase text size",
        aliases: "larger font zoom ui text",
        keys_macos: &["⌘", "+"],
        keys_other: &["Ctrl", "+"],
    },
    CommandSpec {
        command: Command::DecreaseTextSize,
        group: CommandGroup::App,
        label: "Decrease text size",
        aliases: "smaller font zoom ui text",
        keys_macos: &["⌘", "−"],
        keys_other: &["Ctrl", "-"],
    },
    CommandSpec {
        command: Command::ResetTextSize,
        group: CommandGroup::App,
        label: "Reset text size",
        aliases: "default font size 100%",
        keys_macos: &["⌘", "0"],
        keys_other: &["Ctrl", "0"],
    },
    CommandSpec {
        command: Command::ToggleFlags,
        group: CommandGroup::Reading,
        label: "Show or hide keyword highlights",
        aliases: "flags terms",
        keys_macos: &["F"],
        keys_other: &["F"],
    },
    // Panels
    CommandSpec {
        command: Command::TabChat,
        group: CommandGroup::Panels,
        label: "Go to Chat",
        aliases: "ask assistant",
        keys_macos: &["⌘", "1"],
        keys_other: &["Ctrl", "1"],
    },
    CommandSpec {
        command: Command::TabCriteria,
        group: CommandGroup::Panels,
        label: "Go to Criteria",
        aliases: "eligibility checklist",
        keys_macos: &["⌘", "2"],
        keys_other: &["Ctrl", "2"],
    },
    CommandSpec {
        command: Command::TabFlags,
        group: CommandGroup::Panels,
        label: "Go to Flags",
        aliases: "keywords highlights",
        keys_macos: &["⌘", "3"],
        keys_other: &["Ctrl", "3"],
    },
    CommandSpec {
        command: Command::NextTab,
        group: CommandGroup::Panels,
        label: "Cycle right panel",
        aliases: "switch chat criteria flags",
        keys_macos: &["Tab"],
        keys_other: &["Tab"],
    },
    CommandSpec {
        command: Command::ToggleSidebar,
        group: CommandGroup::Panels,
        label: "Show or hide sidebar",
        aliases: "left panel",
        keys_macos: &["⌘", "\\"],
        keys_other: &["Ctrl", "\\"],
    },
    CommandSpec {
        command: Command::ToggleRightSidebar,
        group: CommandGroup::Panels,
        label: "Show or hide right sidebar",
        aliases: "right panel tray",
        keys_macos: &["⇧", "⌘", "\\"],
        keys_other: &["Shift", "Ctrl", "\\"],
    },
    // Projects
    CommandSpec {
        command: Command::SwitchProject,
        group: CommandGroup::Projects,
        label: "Switch project",
        aliases: "project menu open",
        keys_macos: &["⌘", "K"],
        keys_other: &["Ctrl", "K"],
    },
    CommandSpec {
        command: Command::NextProject,
        group: CommandGroup::Projects,
        label: "Next project",
        aliases: "cycle project forward",
        keys_macos: &["⇧", "⌘", "]"],
        keys_other: &["Shift", "Ctrl", "]"],
    },
    CommandSpec {
        command: Command::PrevProject,
        group: CommandGroup::Projects,
        label: "Previous project",
        aliases: "cycle project back",
        keys_macos: &["⇧", "⌘", "["],
        keys_other: &["Shift", "Ctrl", "["],
    },
    CommandSpec {
        command: Command::NewProject,
        group: CommandGroup::Projects,
        label: "New project",
        aliases: "create review",
        keys_macos: &["⌘", "N"],
        keys_other: &["Ctrl", "N"],
    },
    // App
    CommandSpec {
        command: Command::OpenSettings,
        group: CommandGroup::App,
        label: "Settings",
        aliases: "preferences appearance theme",
        keys_macos: &["⌘", ","],
        keys_other: &["Ctrl", ","],
    },
    CommandSpec {
        command: Command::OpenHotkeys,
        group: CommandGroup::App,
        label: "Keyboard shortcuts",
        aliases: "hotkeys keybindings help",
        keys_macos: &["⌘", "/"],
        keys_other: &["Ctrl", "/"],
    },
];

pub fn spec(command: Command) -> CommandSpec {
    COMMANDS
        .iter()
        .copied()
        .find(|s| s.command == command)
        .expect("every Command variant is listed in COMMANDS")
}

pub fn matches_query(s: CommandSpec, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {} {} {}",
        s.label.to_ascii_lowercase(),
        s.aliases.to_ascii_lowercase(),
        s.group.title().to_ascii_lowercase(),
        s.shortcut_text().to_ascii_lowercase(),
        s.keycaps().join(" ").to_ascii_lowercase(),
    );
    let normalized = q
        .replace('+', " ")
        .replace("cmd", "⌘")
        .replace("command", "⌘")
        .replace("shift", "⇧");
    q.split_whitespace().all(|tok| hay.contains(tok))
        || normalized.split_whitespace().all(|tok| hay.contains(tok))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_command_shortcut_is_unique() {
        let mut seen = HashSet::new();
        for s in COMMANDS {
            let key = s.shortcut_text();
            assert!(seen.insert(key.clone()), "duplicate shortcut {key}");
        }
    }
}
