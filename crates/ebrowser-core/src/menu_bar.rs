//! Keep ebrowser in the menu bar (Settings ▸ Advanced, Cra's MenuBarMode; not in Arc): ⌘Q puts
//! ebrowser's windows away and leaves it running behind an item in the menu bar, where Quit
//! quits.

/// Where a quit came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitSource {
    /// ⌘Q or ebrowser ▸ Quit.
    AppMenu,
    /// The menu bar item's Quit.
    MenuBarItem,
    /// Another app asked (a logout, a restart, an update): it quits.
    AppleEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitOutcome {
    Quit,
    StayInMenuBar,
}

pub fn outcome(enabled: bool, source: QuitSource) -> QuitOutcome {
    if enabled && source == QuitSource::AppMenu { QuitOutcome::StayInMenuBar } else { QuitOutcome::Quit }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_app_menus_quit_stays_and_only_when_asked() {
        assert_eq!(outcome(true, QuitSource::AppMenu), QuitOutcome::StayInMenuBar);
        assert_eq!(outcome(true, QuitSource::MenuBarItem), QuitOutcome::Quit);
        assert_eq!(outcome(true, QuitSource::AppleEvent), QuitOutcome::Quit);
        assert_eq!(outcome(false, QuitSource::AppMenu), QuitOutcome::Quit);
    }
}
