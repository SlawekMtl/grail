pub mod assets;
pub mod catalog_icons;
pub(crate) mod contacts;
pub(crate) mod dock;
mod icon_picker;
mod layout;
mod library;
pub mod mutations;
pub mod navigation;
mod note_lock;
pub mod notes;
mod open_note;
#[cfg(test)]
mod persistence_tests;
mod picker;
pub mod pins;
pub mod resource_list;
mod search;
mod shell;
mod sidebar;
mod template_text;
pub mod templates;
pub mod templates_view;
mod timeline;
mod undo_delete;

pub use contacts::facehash;
#[cfg(test)]
pub(crate) use library::OpenNote;
pub(crate) use open_note::{
    NoteEvent, NoteView, SummaryJobs, summary_has_content, summary_unwritten,
};
pub(crate) use shell::{
    GoBack, GoForward, KEY_CONTEXT, OpenPicker, StartMeeting, ToggleSidebar, shortcut_hint,
};
pub use shell::{StartupNoteList, WorkspaceAction, WorkspaceView};
pub(crate) use sidebar::nav_item;
