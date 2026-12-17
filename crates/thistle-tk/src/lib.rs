// SPDX-License-Identifier: BSD-3-Clause
#![doc = include_str!("../README.md")]
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod color;
pub mod input;
pub mod layout;
pub mod render;
pub mod theme;
pub mod tree;
pub mod widget;

pub use color::Color;
pub use render::{render, render_dirty, ColorMapper, MonoMapper, RgbMapper};
pub use theme::Theme;
pub use tree::UiTree;
pub use widget::{Widget, WidgetId};
