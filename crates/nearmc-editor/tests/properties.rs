//! Property tests of the editor: random edits against a plain model,
//! undo and redo that always lead back, and files that survive a save in
//! every encoding and line ending.

use std::path::Path;

use nearmc_editor::doc::{self, Eol, Format};
use nearmc_editor::{Editor, Options};
use nearmc_viewer::encoding::{self, Encoding};
use proptest::prelude::*;
use ropey::Rope;

#[derive(Clone, Debug)]
enum Op {
    Type(char),
    Insert(String),
    Backspace,
    Delete,
    Left(bool),
    Right(bool),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => prop::sample::select(vec!['a', 'B', ' ', 'ž', '\n', '\t', '😀', '1']).prop_map(Op::Type),
        1 => "[ab\\nč ]{0,5}".prop_map(Op::Insert),
        2 => Just(Op::Backspace),
        2 => Just(Op::Delete),
        2 => any::<bool>().prop_map(Op::Left),
        2 => any::<bool>().prop_map(Op::Right),
    ]
}

/// What the editor should do, on a plain vector of characters.
#[derive(Debug, Default)]
struct Model {
    text: Vec<char>,
    pos: usize,
    anchor: Option<usize>,
}

impl Model {
    fn new(text: &str) -> Self {
        Self { text: text.chars().collect(), ..Self::default() }
    }

    /// Removes the block; true when there was one.
    fn remove_selection(&mut self) -> bool {
        match self.anchor.take() {
            Some(at) if at != self.pos => {
                let (start, end) = (at.min(self.pos), at.max(self.pos));
                self.text.drain(start..end);
                self.pos = start;
                true
            }
            _ => false,
        }
    }

    fn insert(&mut self, text: &str) {
        self.remove_selection();
        for c in text.chars() {
            self.text.insert(self.pos, c);
            self.pos += 1;
        }
    }

    fn mark(&mut self, select: bool) {
        if !select {
            self.anchor = None;
        } else if self.anchor.is_none() {
            self.anchor = Some(self.pos);
        }
    }

    fn apply(&mut self, op: &Op) {
        match op {
            Op::Type(c) => self.insert(&c.to_string()),
            Op::Insert(text) => self.insert(text),
            Op::Backspace => {
                if !self.remove_selection() && self.pos > 0 {
                    self.pos -= 1;
                    self.text.remove(self.pos);
                }
            }
            Op::Delete => {
                if !self.remove_selection() && self.pos < self.text.len() {
                    self.text.remove(self.pos);
                }
            }
            Op::Left(select) => {
                self.mark(*select);
                self.pos = self.pos.saturating_sub(1);
            }
            Op::Right(select) => {
                self.mark(*select);
                self.pos = (self.pos + 1).min(self.text.len());
            }
        }
    }
}

fn plain() -> Options {
    Options { tab_size: 4, expand_tabs: false, auto_indent: false }
}

fn editor(text: &str) -> Editor {
    Editor::with_text(text, Path::new("/nonexistent/file.txt"), plain())
}

fn apply(ed: &mut Editor, op: &Op) {
    match op {
        Op::Type(c) => ed.type_char(*c),
        Op::Insert(text) => ed.insert_text(text),
        Op::Backspace => ed.backspace(),
        Op::Delete => ed.delete(),
        Op::Left(select) => ed.left_by(*select),
        Op::Right(select) => ed.right_by(*select),
    }
}

/// More edits for the undo tests, moving around in every way.
fn any_edit(ed: &mut Editor, n: u8) {
    match n % 14 {
        0 => ed.type_char('x'),
        1 => ed.type_char(' '),
        2 => ed.newline(),
        3 => ed.backspace(),
        4 => ed.delete(),
        5 => ed.delete_line(),
        6 => ed.delete_word_left(),
        7 => ed.up(1, n.is_multiple_of(3)),
        8 => ed.down(1, n.is_multiple_of(3)),
        9 => ed.word_left(n.is_multiple_of(2)),
        10 => ed.end(n.is_multiple_of(2)),
        11 => {
            let _ = ed.cut();
        }
        12 => ed.indent(n.is_multiple_of(2)),
        _ => ed.insert_text("ab\nč"),
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn edits_do_what_the_model_does(start in "[ab\\nž]{0,12}", ops in prop::collection::vec(op(), 0..40)) {
        let mut ed = editor(&start);
        let mut model = Model::new(&start);
        for op in &ops {
            apply(&mut ed, op);
            model.apply(op);
            prop_assert_eq!(ed.text(), model.text.iter().collect::<String>(), "after {:?}", op);
            prop_assert_eq!(ed.pos(), model.pos, "after {:?}", op);
        }
    }

    #[test]
    fn undo_and_redo_always_lead_back(start in "[ab \\n\\tž]{0,20}", edits in prop::collection::vec(any::<u8>(), 1..40), split in 0usize..40) {
        let mut ed = editor(&start);
        for &n in &edits {
            any_edit(&mut ed, n);
        }
        let end = ed.text();
        while ed.undo() {}
        prop_assert_eq!(ed.text(), start.clone());
        while ed.redo() {}
        prop_assert_eq!(ed.text(), end.clone());

        // Undo part of it, edit something else: that edit can be undone
        // too, and before it lies the same history.
        let mut steps = 0;
        while steps < split && ed.undo() {
            steps += 1;
        }
        let middle = ed.text();
        ed.insert_text("NEW");
        prop_assert!(!ed.redo(), "a new edit drops what was undone");
        prop_assert!(ed.undo());
        prop_assert_eq!(ed.text(), middle);
        while ed.undo() {}
        prop_assert_eq!(ed.text(), start);
    }

    #[test]
    fn saving_keeps_the_text(text in "[aAžŘěé€ß\\n\\t ;~]{0,40}", encoding in 0..encoding::ALL.len(), eol in 0..3usize, bom in any::<bool>()) {
        let encoding = encoding::ALL[encoding];
        // Only what the encoding can express survives it.
        let text: String = text.chars().filter(|&c| encoding.encode(c).is_some()).collect();
        let eol = [Eol::Lf, Eol::CrLf, Eol::Cr][eol];
        let bom = bom && doc::has_bom(encoding);
        let format = Format { encoding, bom, eol };
        let (bytes, missing) = doc::encode(&Rope::from_str(&text), format);
        prop_assert_eq!(missing, 0);
        let loaded = doc::decode(&bytes, encoding, bom);
        prop_assert_eq!(&loaded.text, &text);
        prop_assert!(!loaded.lossy);
        if text.contains('\n') {
            prop_assert_eq!(loaded.eol, eol);
            prop_assert!(!loaded.mixed_eol);
        }
    }

    #[test]
    fn a_saved_file_opens_the_same(text in "[ažŘ€\\n ]{0,30}", eol in 0..3usize, encoding in prop::sample::select(vec![Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be])) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        let eol = [Eol::Lf, Eol::CrLf, Eol::Cr][eol];
        // UTF-16 is recognized by its byte order mark.
        let format = Format { encoding, bom: encoding != Encoding::Utf8, eol };
        let mut ed = Editor::with_text(&text, &path, plain());
        ed.save_as(&path, format).unwrap();
        prop_assert!(!ed.modified());
        let opened = Editor::open(&path, plain()).unwrap();
        prop_assert_eq!(opened.text(), text.clone());
        prop_assert_eq!(opened.format().encoding, encoding);
        if text.contains('\n') {
            prop_assert_eq!(opened.format().eol, eol);
        }
        prop_assert!(!opened.modified());
    }
}
