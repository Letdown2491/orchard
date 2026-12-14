//! The one-line text editing the search box, the review draft and the
//! relay field share: a text, a cursor and an optional selection anchor,
//! all byte offsets that always sit on char boundaries.

/// `offset` moved onto `text`: clamped to its end, then back to the
/// start of the char it falls inside. A cursor or anchor left over from
/// another text can't then slice it mid-char.
fn snap(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The ordered selected byte range of `text`, `(cursor, cursor)` when
/// nothing is selected, both ends snapped onto it (see [`snap`]).
pub fn selection(cursor: usize, anchor: Option<usize>, text: &str) -> (usize, usize) {
    let cursor = snap(text, cursor);
    match anchor.map(|anchor| snap(text, anchor)) {
        Some(anchor) => (anchor.min(cursor), anchor.max(cursor)),
        None => (cursor, cursor),
    }
}

/// An editor over one field's three parts, borrowed from wherever the
/// field keeps them.
pub struct LineEdit<'a> {
    pub text: &'a mut String,
    pub cursor: &'a mut usize,
    pub anchor: &'a mut Option<usize>,
}

impl LineEdit<'_> {
    pub fn selection(&self) -> (usize, usize) {
        selection(*self.cursor, *self.anchor, self.text)
    }

    pub fn selected(&self) -> &str {
        let (start, end) = self.selection();
        &self.text[start..end]
    }

    pub fn select_all(&mut self) {
        *self.anchor = Some(0);
        *self.cursor = self.text.len();
    }

    /// The selected text, for the clipboard; None when nothing is.
    pub fn copy(&self) -> Option<String> {
        Some(self.selected().to_string()).filter(|text| !text.is_empty())
    }

    /// Take the selected text out, for the clipboard.
    pub fn cut(&mut self) -> Option<String> {
        let taken = self.copy()?;
        self.insert("");
        Some(taken)
    }

    /// Insert at the cursor, replacing any selection.
    pub fn insert(&mut self, text: &str) {
        let (start, end) = self.selection();
        self.text.replace_range(start..end, text);
        *self.cursor = start + text.len();
        *self.anchor = None;
    }

    /// Delete the selection, or one char before the cursor (`backspace`)
    /// or after it.
    pub fn delete(&mut self, backspace: bool) {
        let (start, end) = self.selection();
        let (start, end) = if start != end {
            (start, end)
        } else if backspace {
            let before = self.text[..start].chars().next_back();
            (start - before.map_or(0, char::len_utf8), start)
        } else {
            let after = self.text[end..].chars().next();
            (end, end + after.map_or(0, char::len_utf8))
        };
        self.text.replace_range(start..end, "");
        *self.cursor = start;
        *self.anchor = None;
    }

    /// Handle an editing key by gpui's name for it: the arrows, Home and
    /// End move (extending the selection when `extend`), Backspace and
    /// Delete delete. False for any other key.
    pub fn key(&mut self, key: &str, extend: bool) -> bool {
        let cursor = snap(self.text, *self.cursor);
        let target = match key {
            "backspace" | "delete" => {
                self.delete(key == "backspace");
                return true;
            }
            "left" => self.text[..cursor]
                .chars()
                .next_back()
                .map_or(0, |c| cursor - c.len_utf8()),
            "right" => self.text[cursor..]
                .chars()
                .next()
                .map_or(cursor, |c| cursor + c.len_utf8()),
            "home" => 0,
            "end" => self.text.len(),
            _ => return false,
        };
        if extend {
            self.anchor.get_or_insert(cursor);
        } else {
            *self.anchor = None;
        }
        *self.cursor = target;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Field(String, usize, Option<usize>);

    impl Field {
        fn new(text: &str) -> Self {
            Field(text.into(), text.len(), None)
        }
        fn edit(&mut self) -> LineEdit<'_> {
            LineEdit {
                text: &mut self.0,
                cursor: &mut self.1,
                anchor: &mut self.2,
            }
        }
    }

    /// Issue #28: the relay field ignored its selection.
    #[test]
    fn select_all_then_backspace_clears_the_field() {
        let mut field = Field::new("wss://relay.example");
        field.edit().select_all();
        field.edit().key("backspace", false);
        assert_eq!((field.0.as_str(), field.1, field.2), ("", 0, None));
    }

    #[test]
    fn shift_extends_and_typing_replaces_the_selection() {
        let mut field = Field::new("héllo");
        field.edit().key("home", false);
        field.edit().key("right", true);
        field.edit().key("right", true);
        assert_eq!(field.edit().selected(), "hé");
        field.edit().insert("J");
        assert_eq!((field.0.as_str(), field.1), ("Jllo", 1));
        // a plain move drops the selection
        field.edit().key("end", true);
        field.edit().key("left", false);
        assert_eq!(field.2, None);
    }

    #[test]
    fn deletes_whole_chars_at_either_side() {
        let mut field = Field::new("aé😀");
        field.edit().key("backspace", false);
        assert_eq!(field.0, "aé");
        field.edit().key("home", false);
        field.edit().key("delete", false);
        assert_eq!((field.0.as_str(), field.1), ("é", 0));
        // nothing to delete at the edges
        field.edit().key("backspace", false);
        field.edit().key("end", false);
        field.edit().key("delete", false);
        assert_eq!(field.0, "é");
    }

    #[test]
    fn a_stale_cursor_is_clamped() {
        assert_eq!(selection(10, Some(2), "abcd"), (2, 4));
        assert_eq!(selection(10, None, "abcd"), (4, 4));
    }

    /// The 0.6.0 audit's crash: an anchor left over from another draft
    /// lands inside a multi-byte char of the new one.
    #[test]
    fn a_stale_anchor_snaps_to_a_char_boundary() {
        let mut field = Field("aé😀b".into(), 0, Some(4));
        assert_eq!(field.edit().selection(), (0, 3));
        field.1 = 2;
        field.2 = None;
        field.edit().insert("x");
        assert_eq!(field.0, "axé😀b");
        // inside the emoji: snapped to its start, then one char left
        field.1 = 6;
        field.edit().key("left", false);
        assert_eq!(field.1, 2);
    }

    #[test]
    fn copy_and_cut_take_the_selection_only() {
        let mut field = Field::new("relay");
        assert_eq!(field.edit().copy(), None);
        assert_eq!(field.edit().cut(), None);
        assert_eq!(field.0, "relay");
        field.edit().key("left", true);
        field.edit().key("left", true);
        assert_eq!(field.edit().copy().as_deref(), Some("ay"));
        assert_eq!(field.edit().cut().as_deref(), Some("ay"));
        assert_eq!((field.0.as_str(), field.1, field.2), ("rel", 3, None));
    }
}
