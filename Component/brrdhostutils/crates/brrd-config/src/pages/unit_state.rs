// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::Page;
use crate::app::{Binding, Intent, Source};
use crossterm::event::KeyCode;
use ratatui::{Frame, layout::Rect, style::Style, text::Span, widgets::Paragraph};
use std::cell::{Cell, RefCell};

struct UnitState {
    source: Source,
    fields: Vec<String>,
    wrapped: RefCell<Vec<String>>,
    width: Cell<u16>,
    first: Cell<usize>,
    last: Cell<usize>,
}

pub fn unit_state(source: Source) -> Box<dyn Page> {
    let fields = source.borrow_mut().unit_report();
    Box::new(UnitState {
        source,
        fields,
        wrapped: RefCell::default(),
        width: Cell::default(),
        first: Cell::new(0),
        last: Cell::new(0),
    })
}

impl UnitState {
    // Keep the snapshot pinned across redraws. Reflow on resize so even a long
    // diagnostic can be read one screen row at a time on an 80-column terminal.
    fn wrap(&self, width: u16) {
        if self.width.replace(width) == width {
            return;
        }
        let mut rows = self.wrapped.borrow_mut();
        rows.clear();
        for field in &self.fields {
            let mut row = String::new();
            let mut used = 0;
            for g in Span::raw(field).styled_graphemes(Style::default()) {
                let columns = Span::raw(g.symbol).width();
                if used + columns > usize::from(width) && used > 0 {
                    rows.push(std::mem::take(&mut row));
                    used = 0;
                }
                row.push_str(g.symbol);
                used += columns;
            }
            rows.push(row);
        }
    }
}

impl Page for UnitState {
    fn tick(&mut self) {}
    fn intent(&mut self, intent: Intent) {
        let first = self.first.get();
        match intent {
            Intent::MoveUp => self.first.set(first.saturating_sub(1)),
            Intent::MoveDown => self.first.set((first + 1).min(self.last.get())),
            Intent::Refresh => {
                self.fields = self.source.borrow_mut().unit_report();
                self.width.set(0);
                self.first.set(0);
                self.last.set(0);
            }
            _ => (),
        }
    }
    fn draw(&self, frame: &mut Frame, area: Rect) {
        self.wrap(area.width);
        let rows = self.wrapped.borrow();
        let last = rows.len().saturating_sub(usize::from(area.height));
        self.last.set(last);
        let first = self.first.get().min(last);
        self.first.set(first);
        let end = (first + usize::from(area.height)).min(rows.len());
        frame.render_widget(Paragraph::new(rows[first..end].join("\n")), area);
    }
    fn bindings(&self) -> Vec<Binding> {
        vec![
            Binding::new(&[KeyCode::Up], Intent::MoveUp, "Up/Down scroll"),
            Binding::new(&[KeyCode::Down], Intent::MoveDown, ""),
            Binding::new(&[KeyCode::Char('r')], Intent::Refresh, "r refresh"),
        ]
    }
}
