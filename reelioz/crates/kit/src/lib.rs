//! Shared look and controls for the suite's apps. See README.md for a tour.
//!
//! The base crate supplies text editing, scrolling, selection, tooltips and the window frame.
//! This crate adds the palette, everyday controls and one call that opens a finished window.

mod chart;
mod controls;
mod crop;
mod date;
pub mod files;
mod form;
mod glance;
mod layout;
mod look;
mod menu;
mod notice;
mod overlay;
mod pad;
mod palette;
mod pieces;
mod portions;
mod press;
mod shell;
pub mod style;
pub mod theme;
mod tile;
mod wave;
mod window_card;

pub use chart::History;
pub use pieces::{Piece, Pieces};
pub use portions::{Portion, Portions};
pub use controls::{
    Badge, Button, Chips, ButtonKind, IconButton, ListRow, Progress, Segmented, Slider, Switch, Tone, card, divider, empty_state,
    key_cap, key_hint, password_field, search_field, adapt, section_label, text_area, text_field, text_input,
};
pub use crop::{CropBox, CropPart, WHOLE};
pub use date::{Calendar, CalendarNames, Date};
pub use form::{Checkbox, Field, Link, RadioGroup, SettingRow, Stepper, Swatches, setting_group};
pub use glance::Glance;
pub use layout::{Banner, Column, Disclosure, ScrollArea, Spinner, Split, Table, Tabs, skeleton, status_bar, toolbar};
pub use look::{LookPanel, ThemeCards};
pub use menu::{ContextMenu, MenuButton, MenuItem, Select};
pub use notice::NoticeCard;
pub use overlay::{Answer, Dialog, Popover, Toasts};
pub use pad::{Keypad, PadKey, figure};
pub use palette::Palette;
pub use rf_ui::{
    FluentBuilder, Icon, IconName, h_flex,
    input::{InputEvent, InputState},
    scrollbar::{Scrollbar, ScrollbarMode},
    title_bar::Labels,
    tokens, tooltip, v_flex,
};
pub use shell::{frame, hwnd, labels, open, popup, run, title_bar};
pub use tile::{Activity, Tile, hint, hint_width, moved_order, plate};
pub use wave::Waveform;
pub use window_card::WindowCard;
