//! Python virtual environment discovery, post-RC terminal activation,
//! linter toolchain wiring, and terminal session restore (SPEC-07).

pub mod discovery;
pub mod terminal_sessions;
mod ui_modal;

use gpui::{App, actions};

pub use discovery::{
    ActivationScripts, NO_PYTHON_ENVIRONMENT, PythonEnvSelection, PythonEnvironment,
    PythonSelectionStore, build_post_rc_zsh_zdotdir, discover_python_environments,
    parse_pyvenv_version,
};
pub use terminal_sessions::{SavedTerminal, TerminalSessionStore, WorkspaceTerminalSnapshot};
pub use ui_modal::{PythonEnvStatusItem, PythonGlobalState};

actions!(
    kot_python,
    [
        /// Opens the Python virtual environment selector for the current workspace.
        SelectEnvironment,
    ]
);

pub fn init(cx: &mut App) {
    ui_modal::init(cx);
}
