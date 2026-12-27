//! What every part uses.

pub use gpui::{Context, Entity, EventEmitter, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, px};
pub use kit::{
    Badge, Button, ButtonKind, FluentBuilder as _, IconButton, IconName, InputState, ListRow, Segmented, SettingRow, Slider, Switch, Tone,
    h_flex, search_field, section_label, text_field, tokens::space, v_flex,
};
pub use crate::{Command, Group, Info, Note, Outcome, Part, Refusal, acts, column, failed, job, later, page, pick, press};

pub use crate::common::{Feed, chosen, drive_name, launch, muted, not_built, on_off, row, size_text, table};

pub fn done() -> Outcome {
    Ok(().into())
}
