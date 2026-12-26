use core::fmt;
use ratatui::{
    Frame,
    crossterm::event::{Event, KeyCode, KeyModifiers},
    layout::Rect,
    text::Line,
    widgets::Paragraph,
};
use zeroize::{Zeroize, Zeroizing};

use crate::widgets::widget::InputField;

/// PAM takes at most 512 bytes. The text never grows past what is reserved here,
/// because growing would leave a copy of it behind in memory.
const MAX_BYTES: usize = 512;

/// A line of text to type into. What was typed is wiped from memory when it is
/// taken, cleared or dropped, and never shows in debug output.
pub struct TextField {
    text: Zeroizing<String>,
    /// Where the next character goes, in bytes.
    cursor: usize,
    pub label: String,
    pub index: u8,
    pub mask: Option<char>,
}

impl fmt::Debug for TextField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextField")
            .field("label", &self.label)
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl TextField {
    pub fn new(index: u8, label: &str, mask: Option<char>) -> Self {
        Self {
            text: empty(),
            cursor: 0,
            label: label.to_string(),
            index,
            mask,
        }
    }

    /// Hand over what was typed and leave the field empty.
    pub fn take(&mut self) -> Zeroizing<String> {
        self.cursor = 0;
        std::mem::replace(&mut self.text, empty())
    }

    pub fn clear(&mut self) {
        self.cursor = 0;
        self.text.zeroize();
    }

    fn insert(&mut self, c: char) {
        if self.text.len() + c.len_utf8() <= MAX_BYTES {
            self.text.insert(self.cursor, c);
            self.cursor += c.len_utf8();
        }
    }

    /// Remove the text between the cursor and `other`.
    fn remove_to(&mut self, other: usize) {
        let (from, to) = (self.cursor.min(other), self.cursor.max(other));
        self.text.replace_range(from..to, "");
        self.cursor = from;
    }

    fn before(&self) -> usize {
        let start = self.text[..self.cursor].char_indices().next_back();
        start.map_or(0, |(i, _)| i)
    }

    fn after(&self) -> usize {
        let next = self.text[self.cursor..].chars().next();
        self.cursor + next.map_or(0, char::len_utf8)
    }

    fn start_of_word(&self) -> usize {
        let before = self.text[..self.cursor].trim_end();
        before
            .char_indices()
            .rfind(|(_, c)| c.is_whitespace())
            .map_or(0, |(i, c)| i + c.len_utf8())
    }
}

fn empty() -> Zeroizing<String> {
    Zeroizing::new(String::with_capacity(MAX_BYTES))
}

impl InputField for TextField {
    fn handle_event(&mut self, focus_index: u8, event: &Event) {
        let Event::Key(key) = event else { return };
        if self.index != focus_index {
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('u') if ctrl => self.clear(),
            KeyCode::Char('w') if ctrl => self.remove_to(self.start_of_word()),
            KeyCode::Char('k') if ctrl => self.remove_to(self.text.len()),
            KeyCode::Char('h') if ctrl => self.remove_to(self.before()),
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.text.len(),
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.insert(c);
            }
            KeyCode::Backspace => self.remove_to(self.before()),
            KeyCode::Delete => self.remove_to(self.after()),
            KeyCode::Left => self.cursor = self.before(),
            KeyCode::Right => self.cursor = self.after(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            _ => {}
        }
    }

    fn render(&self, frame: &mut Frame, focus_index: &u8, area: Rect) {
        let is_focused = self.index == *focus_index;
        let shown = |text: &str| match self.mask {
            Some(mask) => mask.to_string().repeat(text.chars().count()),
            None => text.to_string(),
        };

        // Keep the cursor inside the box when the text is longer than the box.
        let cursor = Line::raw(shown(&self.text[..self.cursor])).width();
        let last_column = usize::from(area.width.saturating_sub(3));
        let scroll = cursor.saturating_sub(last_column);

        let input = Paragraph::new(shown(&self.text))
            .style(self.base_style(is_focused))
            .scroll((0, u16::try_from(scroll).unwrap_or(u16::MAX)))
            .block(self.base_block().title(self.label.clone()));
        frame.render_widget(input, area);

        if is_focused {
            let column = u16::try_from(cursor - scroll).unwrap_or(u16::MAX);
            frame.set_cursor_position((area.x + 1 + column, area.y + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyEvent;

    fn field_after(keys: &[(KeyCode, KeyModifiers)]) -> TextField {
        let mut field = TextField::new(0, "Password", Some('*'));
        for (code, modifiers) in keys {
            field.handle_event(0, &Event::Key(KeyEvent::new(*code, *modifiers)));
        }
        field
    }

    fn typed(text: &str) -> Vec<(KeyCode, KeyModifiers)> {
        let key = |c| (KeyCode::Char(c), KeyModifiers::NONE);
        text.chars().map(key).collect()
    }

    fn text_after(text: &str, keys: &[(KeyCode, KeyModifiers)]) -> String {
        field_after(&[typed(text).as_slice(), keys].concat())
            .take()
            .to_string()
    }

    #[test]
    fn keys_edit_the_text() {
        use KeyCode::{Backspace, Char, Delete, End, Home, Left, Right};
        let plain = |code| (code, KeyModifiers::NONE);
        let ctrl = |c| (Char(c), KeyModifiers::CONTROL);

        assert_eq!(
            text_after("añb", &[plain(Backspace), plain(Backspace)]),
            "a"
        );
        assert_eq!(text_after("ab", &[plain(Left), plain(Char('ñ'))]), "añb");
        assert_eq!(text_after("ñab", &[plain(Home), plain(Delete)]), "ab");
        assert_eq!(
            text_after(
                "ab",
                &[plain(Home), plain(Right), plain(End), plain(Char('c'))]
            ),
            "abc"
        );
        assert_eq!(text_after("one two ", &[ctrl('w')]), "one ");
        assert_eq!(text_after("one two", &[ctrl('u')]), "");
        assert_eq!(
            text_after("abc", &[ctrl('a'), plain(Right), ctrl('k')]),
            "a"
        );
        // At either end there is nothing to remove or move to.
        assert_eq!(text_after("a", &[plain(Right), plain(Delete)]), "a");
        assert_eq!(
            text_after("a", &[plain(Home), plain(Left), plain(Backspace)]),
            "a"
        );
        // Shortcuts that mean nothing here are not typed.
        assert_eq!(text_after("a", &[ctrl('x')]), "a");
    }

    #[test]
    fn keys_for_another_field_are_ignored() {
        let mut field = TextField::new(2, "Password", None);
        field.handle_event(0, &Event::Key(KeyEvent::from(KeyCode::Char('a'))));
        assert_eq!(*field.take(), "");
    }

    #[test]
    fn the_text_never_moves_in_memory_and_never_shows_in_debug_output() {
        let mut field = field_after(&typed("hunter2"));
        let start = field.text.as_ptr();
        assert!(!format!("{field:?}").contains("hunter2"));

        for _ in 0..2 * MAX_BYTES {
            field.handle_event(0, &Event::Key(KeyEvent::from(KeyCode::Char('ñ'))));
        }
        assert!(field.text.len() <= MAX_BYTES);
        assert_eq!(field.text.as_ptr(), start);
    }
}
