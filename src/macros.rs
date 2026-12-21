//! Keyboard macros: keys recorded in Tap's window and replayed into the focused app.
use std::time::{Duration, Instant};

/// A key as Slint reports it. Characters keep their shifted form ("A", "!"),
/// so replaying them with the recorded modifiers reproduces the same input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Shift,
    ShiftRight,
    Control,
    ControlRight,
    Alt,
    AltGr,
    Meta,
    MetaRight,
    CapsLock,
    Return,
    Tab,
    Escape,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// F1 to F24.
    Function(u8),
}

impl Key {
    /// Maps the text of a Slint key event, including its private-use codes for
    /// named keys. Returns `None` for keys Tap cannot replay.
    pub fn from_slint(text: &str) -> Option<Self> {
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return None;
        };
        Some(match c {
            '\u{8}' => Self::Backspace,
            '\t' => Self::Tab,
            '\n' => Self::Return,
            '\u{1b}' => Self::Escape,
            '\u{7f}' => Self::Delete,
            '\u{10}' => Self::Shift,
            '\u{11}' => Self::Control,
            '\u{12}' => Self::Alt,
            '\u{13}' => Self::AltGr,
            '\u{14}' => Self::CapsLock,
            '\u{15}' => Self::ShiftRight,
            '\u{16}' => Self::ControlRight,
            '\u{17}' => Self::Meta,
            '\u{18}' => Self::MetaRight,
            '\u{F700}' => Self::Up,
            '\u{F701}' => Self::Down,
            '\u{F702}' => Self::Left,
            '\u{F703}' => Self::Right,
            '\u{F704}'..='\u{F71B}' => Self::Function((c as u32 - 0xF704 + 1) as u8),
            '\u{F727}' => Self::Insert,
            '\u{F729}' => Self::Home,
            '\u{F72B}' => Self::End,
            '\u{F72C}' => Self::PageUp,
            '\u{F72D}' => Self::PageDown,
            c if c.is_control() || ('\u{E000}'..='\u{F8FF}').contains(&c) => return None,
            c => Self::Char(c),
        })
    }

    /// Modifiers are shown as part of the next key ("Ctrl+C") instead of on their own.
    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::Shift
                | Self::ShiftRight
                | Self::Control
                | Self::ControlRight
                | Self::Alt
                | Self::AltGr
                | Self::Meta
                | Self::MetaRight
        )
    }

    pub fn label(self) -> String {
        let label = match self {
            Self::Char(' ') => "Space",
            Self::Char(c) => return c.to_uppercase().collect(),
            Self::Shift | Self::ShiftRight => "Shift",
            Self::Control | Self::ControlRight => "Ctrl",
            Self::Alt => "Alt",
            Self::AltGr => "AltGr",
            Self::Meta | Self::MetaRight => "Super",
            Self::CapsLock => "Caps Lock",
            Self::Return => "Enter",
            Self::Tab => "Tab",
            Self::Escape => "Esc",
            Self::Backspace => "Backspace",
            Self::Delete => "Del",
            Self::Insert => "Ins",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PgUp",
            Self::PageDown => "PgDn",
            Self::Up => "↑",
            Self::Down => "↓",
            Self::Left => "←",
            Self::Right => "→",
            Self::Function(n) => return format!("F{n}"),
        };
        label.into()
    }
}

/// One key press or release, `at` after the first recorded key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    pub at: Duration,
    pub key: Key,
    pub pressed: bool,
}

/// A recorded sequence. Every pressed key is released before the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Macro {
    pub strokes: Vec<Stroke>,
}

impl Macro {
    /// Distinct keys in first-use order, for building a playback keymap.
    pub fn keys(&self) -> Vec<Key> {
        let mut keys = Vec::new();
        for stroke in &self.strokes {
            if !keys.contains(&stroke.key) {
                keys.push(stroke.key);
            }
        }
        keys
    }

    pub fn duration(&self) -> Duration {
        self.strokes
            .last()
            .map_or(Duration::ZERO, |stroke| stroke.at)
    }

    /// "Ctrl+C → Tab → h → i → Enter": one step per key, combos joined with "+".
    pub fn describe(&self) -> String {
        let mut steps: Vec<String> = Vec::new();
        let mut held: Vec<Key> = Vec::new();
        // A modifier pressed and released alone is shown by itself.
        let mut lone_modifier = None;
        for stroke in &self.strokes {
            if !stroke.pressed {
                held.retain(|key| *key != stroke.key);
                if lone_modifier.take() == Some(stroke.key) {
                    steps.push(stroke.key.label());
                }
                continue;
            }
            if stroke.key.is_modifier() {
                held.push(stroke.key);
                lone_modifier = Some(stroke.key);
                continue;
            }
            lone_modifier = None;
            let shortcut = held
                .iter()
                .any(|key| !matches!(key, Key::Shift | Key::ShiftRight | Key::AltGr));
            match stroke.key {
                // Shift and AltGr are already reflected in the typed character.
                Key::Char(c) if !shortcut && c != ' ' => steps.push(c.into()),
                key => {
                    let mut combo: Vec<String> = Vec::new();
                    for label in held.iter().map(|modifier| modifier.label()) {
                        if !combo.contains(&label) {
                            combo.push(label);
                        }
                    }
                    combo.push(key.label());
                    steps.push(combo.join("+"));
                }
            }
        }
        steps.join(" → ")
    }

    /// "6 keys · 1.4 s", counting presses of non-modifier keys.
    pub fn summary(&self) -> String {
        let keys = self
            .strokes
            .iter()
            .filter(|stroke| stroke.pressed && !stroke.key.is_modifier())
            .count();
        let unit = if keys == 1 { "key" } else { "keys" };
        format!("{keys} {unit} · {:.1} s", self.duration().as_secs_f64())
    }
}

/// Builds a macro from window key events. Time before the first key is skipped
/// and auto-repeat presses are ignored; the compositor or OS repeats held keys.
#[derive(Default)]
pub struct Recorder {
    started: Option<Instant>,
    strokes: Vec<Stroke>,
    held: Vec<Key>,
}

impl Recorder {
    pub fn key(&mut self, now: Instant, key: Key, pressed: bool) {
        let key = if pressed {
            if self.held.contains(&key) {
                return;
            }
            self.held.push(key);
            key
        } else {
            // Releasing after Shift changes reports the other form: press "A", release "a".
            let held = if self.held.contains(&key) {
                Some(key)
            } else if matches!(key, Key::Char(_)) {
                self.held
                    .iter()
                    .copied()
                    .find(|key| matches!(key, Key::Char(_)))
            } else {
                None
            };
            // A release without a press began before recording, e.g. Enter on the Record button.
            let Some(key) = held else { return };
            self.held.retain(|other| *other != key);
            key
        };
        let started = *self.started.get_or_insert(now);
        self.strokes.push(Stroke {
            at: now.saturating_duration_since(started),
            key,
            pressed,
        });
    }

    /// Preview of what has been recorded so far.
    pub fn describe(&self) -> String {
        Macro {
            strokes: self.strokes.clone(),
        }
        .describe()
    }

    /// Ends recording, releasing keys still held so playback never leaves one down.
    pub fn finish(mut self) -> Macro {
        let at = self
            .strokes
            .last()
            .map_or(Duration::ZERO, |stroke| stroke.at);
        for key in self.held.drain(..).rev() {
            self.strokes.push(Stroke {
                at,
                key,
                pressed: false,
            });
        }
        Macro {
            strokes: self.strokes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(events: &[(u64, &str, bool)]) -> Macro {
        let start = Instant::now();
        let mut recorder = Recorder::default();
        for (ms, text, pressed) in events {
            let key = Key::from_slint(text).unwrap();
            recorder.key(start + Duration::from_millis(*ms), key, *pressed);
        }
        recorder.finish()
    }

    #[test]
    fn maps_slint_key_codes() {
        assert_eq!(Key::from_slint("a"), Some(Key::Char('a')));
        assert_eq!(Key::from_slint("\u{11}"), Some(Key::Control));
        assert_eq!(Key::from_slint("\u{F704}"), Some(Key::Function(1)));
        assert_eq!(Key::from_slint("\u{F71B}"), Some(Key::Function(24)));
        assert_eq!(Key::from_slint("\u{F735}"), None);
        assert_eq!(Key::from_slint("ab"), None);
    }

    #[test]
    fn skips_idle_start_and_auto_repeat() {
        let recorded = record(&[(500, "a", true), (600, "a", true), (700, "a", false)]);
        assert_eq!(
            recorded.strokes,
            [
                Stroke {
                    at: Duration::ZERO,
                    key: Key::Char('a'),
                    pressed: true
                },
                Stroke {
                    at: Duration::from_millis(200),
                    key: Key::Char('a'),
                    pressed: false
                },
            ]
        );
    }

    #[test]
    fn pairs_release_reported_after_shift_changed() {
        let recorded = record(&[
            (0, "\u{10}", true),
            (10, "A", true),
            (20, "\u{10}", false),
            (30, "a", false),
        ]);
        assert_eq!(recorded.strokes[3].key, Key::Char('A'));
        assert!(!recorded.strokes[3].pressed);
    }

    #[test]
    fn releases_held_keys_and_ignores_unpaired_releases() {
        let recorded = record(&[(0, "\n", false), (10, "\u{11}", true), (20, "c", true)]);
        let released: Vec<_> = recorded
            .strokes
            .iter()
            .filter(|stroke| !stroke.pressed)
            .map(|stroke| stroke.key)
            .collect();
        assert_eq!(released, [Key::Char('c'), Key::Control]);
        assert_eq!(recorded.duration(), Duration::from_millis(10));
    }

    #[test]
    fn describes_shortcuts_text_and_lone_modifiers() {
        let recorded = record(&[
            (0, "\u{11}", true),
            (1, "\u{10}", true),
            (2, "S", true),
            (3, "S", false),
            (4, "\u{10}", false),
            (5, "\u{11}", false),
            (6, "\u{10}", true),
            (7, "H", true),
            (8, "H", false),
            (9, "\u{10}", false),
            (10, "i", true),
            (11, "i", false),
            (12, "\n", true),
            (13, "\n", false),
            (14, "\u{17}", true),
            (15, "\u{17}", false),
        ]);
        assert_eq!(recorded.describe(), "Ctrl+Shift+S → H → i → Enter → Super");
        assert_eq!(recorded.summary(), "4 keys · 0.0 s");
    }
}
