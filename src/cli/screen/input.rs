use std::collections::VecDeque;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::super::terminal::INPUT_LIMIT;

const HISTORY_LIMIT: usize = 64;

#[derive(Default)]
pub(super) struct Editor {
    value: String,
    cursor: usize,
    history: VecDeque<String>,
    selection: Option<usize>,
    draft: String,
}

impl Editor {
    pub fn reset(&mut self, initial: &str) {
        self.value.clear();
        self.value.push_str(initial);
        self.end();
        self.selection = None;
        self.draft.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    pub fn take(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.value)
    }

    pub fn insert(&mut self, character: char) {
        if !character.is_control() && self.value.len() + character.len_utf8() <= INPUT_LIMIT {
            self.value.insert(self.cursor, character);
            self.cursor += character.len_utf8();
        }
    }

    pub fn paste(&mut self, value: &str) {
        let mut pasted = String::new();
        let remaining = INPUT_LIMIT.saturating_sub(self.value.len());
        for character in value.chars() {
            let character = match character {
                '\r' => continue,
                '\n' | '\t' => ' ',
                other if other.is_control() => continue,
                other => other,
            };
            if pasted.len() + character.len_utf8() > remaining {
                break;
            }
            pasted.push(character);
        }
        self.value.insert_str(self.cursor, &pasted);
        self.cursor += pasted.len();
    }

    fn left_edge(&self) -> usize {
        self.value[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn right_edge(&self) -> usize {
        self.cursor
            + self.value[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    pub fn left(&mut self) {
        self.cursor = self.left_edge();
    }

    pub fn right(&mut self) {
        self.cursor = self.right_edge();
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.len();
    }

    pub fn backspace(&mut self) {
        let start = self.left_edge();
        self.value.drain(start..self.cursor);
        self.cursor = start;
    }

    pub fn delete(&mut self) {
        let end = self.right_edge();
        self.value.drain(self.cursor..end);
    }

    pub fn remember(&mut self, value: &str) {
        if self.history.back().is_some_and(|last| last == value) {
            return;
        }
        if self.history.len() == HISTORY_LIMIT {
            self.history.pop_front();
        }
        self.history.push_back(value.to_owned());
    }

    pub fn previous(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let index = match self.selection {
            Some(index) => index.saturating_sub(1),
            None => {
                self.draft.clone_from(&self.value);
                self.history.len() - 1
            }
        };
        self.value.clone_from(&self.history[index]);
        self.selection = Some(index);
        self.end();
    }

    pub fn next(&mut self) {
        let Some(index) = self.selection else {
            return;
        };
        if let Some(value) = self.history.get(index + 1) {
            self.value.clone_from(value);
            self.selection = Some(index + 1);
        } else {
            self.value.clone_from(&self.draft);
            self.selection = None;
        }
        self.end();
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.selection = None;
        self.draft.clear();
    }

    pub fn viewport(&self, width: usize) -> (&str, usize) {
        let mut start = self.cursor;
        let mut column = 0;
        for (index, grapheme) in self.value[..self.cursor].grapheme_indices(true).rev() {
            let width_after = column + grapheme.width();
            if width_after >= width {
                break;
            }
            column = width_after;
            start = index;
        }
        (&self.value[start..], column)
    }
}
