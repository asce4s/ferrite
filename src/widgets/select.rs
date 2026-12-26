use ratatui::{
    Frame,
    crossterm::event::{Event, KeyCode},
    layout::{Constraint, Layout, Rect},
    widgets::{Paragraph, Widget},
};

use crate::widgets::widget::InputField;

#[derive(Debug, Default)]
pub struct SelectField<T, F> {
    pub selected_idx: usize,
    pub label: String,
    pub index: u8,
    pub items: Vec<T>,
    pub transform: F,
    /// Shown when there is nothing to choose from.
    pub placeholder: String,
}

impl<T, F> SelectField<T, F> {
    pub fn selected(&self) -> Option<&T> {
        self.items.get(self.selected_idx)
    }
}

impl<T, F> InputField for SelectField<T, F>
where
    F: Fn(&T) -> String,
{
    fn handle_event(&mut self, focus_index: u8, event: &Event) {
        if self.index != focus_index {
            return;
        }
        if let Event::Key(key) = &event {
            match key.code {
                KeyCode::Left => {
                    if self.selected_idx == 0 {
                        self.selected_idx = self.items.len().saturating_sub(1);
                    } else {
                        self.selected_idx -= 1;
                    }
                }
                KeyCode::Right => {
                    if self.selected_idx >= self.items.len().saturating_sub(1) {
                        self.selected_idx = 0;
                    } else {
                        self.selected_idx += 1;
                    }
                }
                _ => {}
            }
        };
    }

    fn render(&self, frame: &mut Frame, focus_index: &u8, area: Rect) {
        let is_focused = self.index == *focus_index;
        let style = self.base_style(is_focused);
        let [arrow_left, value, arrow_right] = Layout::horizontal([
            Constraint::Length(2),
            Constraint::Fill(1),
            Constraint::Length(2),
        ])
        .margin(1)
        .areas(area);

        if self.items.len() > 1 {
            Paragraph::new("<").render(arrow_left, frame.buffer_mut());
        }

        let text = self
            .selected()
            .map(|item| (self.transform)(item))
            .unwrap_or_else(|| self.placeholder.clone());

        Paragraph::new(text).render(value, frame.buffer_mut());

        if self.items.len() > 1 {
            Paragraph::new(">").render(arrow_right, frame.buffer_mut());
        }

        self.base_block()
            .style(style)
            .title(self.label.clone())
            .render(area, frame.buffer_mut());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    #[test]
    fn test_select_field_navigation() {
        let mut select = SelectField {
            selected_idx: 0,
            label: "Test".to_string(),
            index: 0,
            items: vec!["A".to_string(), "B".to_string(), "C".to_string()],
            transform: |s: &String| s.clone(),
            placeholder: String::new(),
        };

        let right_event = Event::Key(KeyEvent {
            code: KeyCode::Right,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });

        let left_event = Event::Key(KeyEvent {
            code: KeyCode::Left,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        });

        select.handle_event(0, &right_event);
        assert_eq!(select.selected_idx, 1);

        select.handle_event(0, &right_event);
        assert_eq!(select.selected_idx, 2);

        // Test wrapping (Right)
        select.handle_event(0, &right_event);
        assert_eq!(select.selected_idx, 0);

        select.handle_event(0, &left_event);
        assert_eq!(select.selected_idx, 2);

        select.handle_event(0, &left_event);
        assert_eq!(select.selected_idx, 1);

        select.handle_event(0, &left_event);
        assert_eq!(select.selected_idx, 0);

        // Test wrapping (Left)
        select.handle_event(0, &left_event);
        assert_eq!(select.selected_idx, 2);
    }

    #[test]
    fn test_select_field_selected() {
        let mut select = SelectField {
            selected_idx: 1,
            label: "Test".to_string(),
            index: 0,
            items: vec!["A".to_string(), "B".to_string(), "C".to_string()],
            transform: |s: &String| s.clone(),
            placeholder: String::new(),
        };

        assert_eq!(select.selected().map(String::as_str), Some("B"));
        select.items.clear();
        assert_eq!(select.selected(), None);
    }
}
