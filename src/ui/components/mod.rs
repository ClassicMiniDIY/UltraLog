//! Night Drive components shared by every view.
//!
//! Each follows its spec in `design/design-system/components/<Name>/README.md` and reads colours
//! from `crate::ui::theme::current`, so it can be called from any `Ui` without an app reference.

pub mod button;
pub mod controls;
pub mod copy_menu;
pub mod notice;
pub mod picker;
pub mod section;
pub mod window;

pub use button::{Kind, button, button_sm, confirm_button, disabled_reason, icon_button};
pub use controls::{checkbox, intensity_slider, number_field, segmented};
pub use copy_menu::{CopyMenu, copy_menu, copy_menu_heading};
pub use notice::{Status, ecu_badge, notice, notice_inline, status_badge};
pub use picker::{ChannelOption, ChannelPicker, Picked};
pub use section::{Section, SectionStates};
pub use window::{finish_window, window};

/// Phosphor icons (regular weight, outline). Filled glyphs are only for transport (play, stop)
/// and the favourite star: draw those with `FontFamily::Name(fonts::PHOSPHOR_FILL)`.
pub use egui_phosphor::regular as icon;
