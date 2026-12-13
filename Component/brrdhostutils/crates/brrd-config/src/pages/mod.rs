// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
mod system_info;
mod unit_state;
use crate::app::{Binding, Intent, Source};
use ratatui::{Frame, layout::Rect};
pub use unit_state::unit_state;

/// Pages own their content and behavior; the frame only supplies an area.
pub trait Page {
    fn tick(&mut self);
    fn intent(&mut self, intent: Intent);
    fn draw(&self, frame: &mut Frame, area: Rect);
    fn bindings(&self) -> Vec<Binding>;
    fn message(&self) -> Option<&str> {
        None
    }
}

pub fn system_info(source: Source) -> Box<dyn Page> {
    Box::new(system_info::SystemInfo::new(source))
}
