//! Decision made by the opt-in two-webview trial.
use serde::Serialize;

#[derive(Debug, Copy, Clone, Serialize)]
pub struct Observations {
    pub resize: bool,
    pub menu_visible: bool,
    pub focus: bool,
    pub commands_denied: bool,
}

impl Observations {
    pub fn embedded(self) -> bool {
        self.resize && self.menu_visible && self.focus && self.commands_denied
    }
}

#[test]
fn a_single_failed_check_requires_a_separate_window() {
    let ok = Observations {
        resize: true,
        menu_visible: true,
        focus: true,
        commands_denied: true,
    };
    assert!(ok.embedded());
    for blocked in [
        Observations {
            resize: false,
            ..ok
        },
        Observations {
            menu_visible: false,
            ..ok
        },
        Observations { focus: false, ..ok },
        Observations {
            commands_denied: false,
            ..ok
        },
    ] {
        assert!(!blocked.embedded(), "{blocked:?}");
    }
}
