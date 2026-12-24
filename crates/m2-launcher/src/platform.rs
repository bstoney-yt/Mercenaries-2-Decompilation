//! What differs between the computers the launcher runs on, as a value,
//! so that both are tested on either.
//!
//! **Invented**: the launcher's own; nothing is from the game.

/// The kind of computer. `Linux` stands for every one that is not Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
}

impl Platform {
    /// The one this launcher was built for.
    pub const fn current() -> Self {
        if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }

    /// The game's program file.
    pub const fn game(self) -> &'static str {
        match self {
            Platform::Windows => "m2-alpha.exe",
            Platform::Linux => "m2-alpha",
        }
    }

    /// The beta release's game program file.
    pub const fn beta_game(self) -> &'static str {
        match self {
            Platform::Windows => "m2-beta.exe",
            Platform::Linux => "m2-beta",
        }
    }

    /// The launcher's program file.
    pub const fn launcher(self) -> &'static str {
        match self {
            Platform::Windows => "m2-launcher.exe",
            Platform::Linux => "m2-launcher",
        }
    }

    /// The file that marks the game's data folder, as a path reads here.
    pub const fn world_archive(self) -> &'static str {
        match self {
            Platform::Windows => r"data\vz.wad",
            Platform::Linux => "data/vz.wad",
        }
    }

    /// Whether builds can be downloaded, swapped in and rolled back: the
    /// releases hold only Windows programs.
    pub const fn updates(self) -> bool {
        matches!(self, Platform::Windows)
    }

    /// What the launcher says in place of the updates, where there are
    /// none.
    pub const fn no_updates_note(self) -> Option<&'static str> {
        if self.updates() {
            None
        } else {
            Some("Updates are not available for Linux yet.")
        }
    }

    /// Whether a window can be taken off the screen. Wayland has no such
    /// request (winit's `set_visible` does nothing there), so elsewhere
    /// than Windows the launcher is minimised instead.
    pub const fn hides_windows(self) -> bool {
        matches!(self, Platform::Windows)
    }

    /// Whether a launcher put out of the way for the game closes once the
    /// game exits. `m2-alpha` shows why it could not start only on
    /// Windows (its `error_box`), so elsewhere a game that failed leaves
    /// the launcher open to say so.
    pub const fn closes_after_game(self, succeeded: bool) -> bool {
        succeeded || matches!(self, Platform::Windows)
    }

    /// Whether the launcher gives the game a file for its log. On Windows
    /// the game opens `last-run.log` itself; elsewhere it does not.
    pub const fn launcher_keeps_the_log(self) -> bool {
        !matches!(self, Platform::Windows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_programs_end_in_exe() {
        let p = Platform::Windows;
        assert_eq!(p.game(), "m2-alpha.exe");
        assert_eq!(p.beta_game(), "m2-beta.exe");
        assert_eq!(p.launcher(), "m2-launcher.exe");
    }

    #[test]
    fn linux_programs_have_no_suffix() {
        let p = Platform::Linux;
        assert_eq!(p.game(), "m2-alpha");
        assert_eq!(p.beta_game(), "m2-beta");
        assert_eq!(p.launcher(), "m2-launcher");
    }

    #[test]
    fn only_windows_has_updates() {
        assert!(Platform::Windows.updates());
        assert_eq!(Platform::Windows.no_updates_note(), None);
        assert!(!Platform::Linux.updates());
        assert_eq!(
            Platform::Linux.no_updates_note(),
            Some("Updates are not available for Linux yet.")
        );
    }

    #[test]
    fn only_linux_stays_open_after_a_game_that_failed() {
        assert!(Platform::Windows.closes_after_game(true));
        assert!(Platform::Windows.closes_after_game(false));
        assert!(Platform::Linux.closes_after_game(true));
        assert!(!Platform::Linux.closes_after_game(false));
    }

    #[test]
    fn the_current_platform_names_programs_as_the_system_does() {
        let p = Platform::current();
        assert_eq!(
            p.game(),
            format!("m2-alpha{}", std::env::consts::EXE_SUFFIX)
        );
    }
}
