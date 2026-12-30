//! The plugin's native view: the page in the control center.
//!
//! `mochi plugins install` builds a `mochi-ui` that calls [`register`]. A
//! `mochi-ui` built without this crate, like a release's, draws
//! `views/Page.json` instead. The card and the island's translation are
//! `.json` views everywhere.

use mochi_sdk::ui::Registry;

mod lines;
mod page;
mod writing;

/// The plugin's id, which its views register under.
pub const MODULE: &str = "traducteur";

/// Registers every view `[views] native` names in mochi-plugin.toml.
pub fn register(reg: &mut Registry) {
    reg.register::<page::Page>(MODULE, "Page");
}
