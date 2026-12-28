//! Interactive terminal client of the runtime.
mod app;
mod changes;
mod checks;
mod command;
mod composer;
mod decision;
mod display;
mod external;
mod gate;
mod history;
mod keyboard;
mod keymap;
mod list;
mod motion;
mod overlay;
mod packs;
mod pane;
mod scrollback;
mod sessions;
mod status;
mod terminal;
mod text;
mod view;
mod worker;
pub use checks::excerpt as check_excerpt;
use display::Status;
pub use display::{DisplayOptions, Language, Motion, Screen, Theme};
use ievolve_runtime::{LaunchOptions, Picture, Selection};
pub use sessions::{ago, choose_session, readable, rows as session_rows, title as session_title};
use std::path::PathBuf;
pub use terminal::{open, read_hidden, terminal_size};

pub struct Options {
    pub display: DisplayOptions,
    pub project: PathBuf,
    pub id: Option<String>,
    /// A message from the command line to send when the interface opens.
    pub prompt: Option<String>,
    pub selection: Option<Selection>,
    pub launch: LaunchOptions,
    /// Images from the command line for the first message.
    pub pictures: Vec<Picture>,
    pub record: Option<PathBuf>,
}
