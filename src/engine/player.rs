//! Replaying a recorded key macro with its original timing.
use super::{Command, Event, countdown, wait};
use crate::macros::{Key, Macro};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Playback {
    /// `None` repeats until stopped.
    pub runs: Option<u64>,
    /// Wait after each run before the next one starts.
    pub pause: Duration,
}

/// How often a macro plays; matches the order of the choices in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    Once,
    Count,
    UntilStopped,
}

impl Playback {
    pub fn parse(repeat: Repeat, runs: i32, pause: &str) -> Result<Self, String> {
        let ms = pause
            .trim()
            .parse::<u64>()
            .map_err(|_| "Enter a whole number for the pause between runs.")?;
        if ms > 60_000 {
            return Err("Choose a pause between 0 and 60,000 ms.".into());
        }
        let runs = match repeat {
            Repeat::Once => Some(1),
            Repeat::Count if runs >= 1 => Some(runs as u64),
            Repeat::Count => return Err("Choose at least one run.".into()),
            Repeat::UntilStopped => None,
        };
        Ok(Self {
            runs,
            pause: Duration::from_millis(ms),
        })
    }
}

/// Plays `recorded` after the countdown. Keys still held when playback stops,
/// fails or is cancelled are released, so nothing stays pressed in the target app.
pub fn play(
    id: u64,
    recorded: &Macro,
    playback: Playback,
    rx: &mpsc::Receiver<Command>,
    tx: &mpsc::Sender<Event>,
    mut send: impl FnMut(Key, bool) -> Result<(), String>,
    countdown_tick: Duration,
) -> Result<(), Command> {
    let mut held = Vec::new();
    let mut press = |key, pressed| {
        send(key, pressed)?;
        held.retain(|other| *other != key);
        if pressed {
            held.push(key);
        }
        Ok(())
    };
    let result = run(id, recorded, playback, rx, tx, &mut press, countdown_tick);
    for key in held.into_iter().rev() {
        let _ = send(key, false);
    }
    result
}

fn run(
    id: u64,
    recorded: &Macro,
    playback: Playback,
    rx: &mpsc::Receiver<Command>,
    tx: &mpsc::Sender<Event>,
    press: &mut impl FnMut(Key, bool) -> Result<(), String>,
    countdown_tick: Duration,
) -> Result<(), Command> {
    countdown(id, rx, tx, countdown_tick)?;
    let mut runs = 0;
    loop {
        // Strokes are scheduled from the run's start, so slow injection never accumulates drift.
        let start = Instant::now();
        for stroke in &recorded.strokes {
            wait(
                rx,
                (start + stroke.at).saturating_duration_since(Instant::now()),
            )?;
            if let Err(error) = press(stroke.key, stroke.pressed) {
                let _ = tx.send(Event::Error(id, error));
                return Ok(());
            }
        }
        runs += 1;
        let _ = tx.send(Event::Progress(id, runs));
        if playback.runs.is_some_and(|limit| runs >= limit) {
            let _ = tx.send(Event::Finished(id));
            return Ok(());
        }
        wait(rx, playback.pause)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::Stroke;

    fn ctrl_c() -> Macro {
        let stroke = |key, pressed| Stroke {
            at: Duration::ZERO,
            key,
            pressed,
        };
        Macro {
            strokes: vec![
                stroke(Key::Control, true),
                stroke(Key::Char('c'), true),
                stroke(Key::Char('c'), false),
                stroke(Key::Control, false),
            ],
        }
    }

    #[test]
    fn parses_repeat_modes_and_pause() {
        let once = Playback::parse(Repeat::Once, 0, "250").unwrap();
        assert_eq!(once.runs, Some(1));
        assert_eq!(once.pause, Duration::from_millis(250));
        assert_eq!(
            Playback::parse(Repeat::Count, 4, "0").unwrap().runs,
            Some(4)
        );
        assert_eq!(
            Playback::parse(Repeat::UntilStopped, 0, "0").unwrap().runs,
            None
        );
        assert!(Playback::parse(Repeat::Count, 0, "0").is_err());
        for pause in ["", "-1", "1.5", "60001"] {
            assert!(Playback::parse(Repeat::Once, 1, pause).is_err());
        }
    }

    #[test]
    fn plays_the_requested_number_of_runs() {
        let (_commands, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let mut sent = Vec::new();
        let playback = Playback::parse(Repeat::Count, 2, "0").unwrap();
        let send = |key, pressed| {
            sent.push((key, pressed));
            Ok(())
        };
        assert!(play(3, &ctrl_c(), playback, &rx, &tx, send, Duration::ZERO).is_ok());
        assert_eq!(sent.len(), 8);
        assert_eq!(sent[4], (Key::Control, true));
        let events: Vec<_> = events.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::Progress(3, 2)))
        );
        assert!(matches!(events.last(), Some(Event::Finished(3))));
    }

    #[test]
    fn cancelling_mid_macro_releases_held_keys() {
        let (commands, rx) = mpsc::channel();
        let (tx, _) = mpsc::channel();
        let mut sent = Vec::new();
        let send = |key, pressed| {
            sent.push((key, pressed));
            // Stop as soon as the shortcut is fully held.
            if key == Key::Char('c') && pressed {
                commands.send(Command::Stop).unwrap();
            }
            Ok(())
        };
        let playback = Playback::parse(Repeat::UntilStopped, 0, "0").unwrap();
        assert!(matches!(
            play(1, &ctrl_c(), playback, &rx, &tx, send, Duration::ZERO),
            Err(Command::Stop)
        ));
        assert_eq!(
            sent,
            [
                (Key::Control, true),
                (Key::Char('c'), true),
                (Key::Char('c'), false),
                (Key::Control, false)
            ]
        );
    }

    #[test]
    fn input_errors_end_playback_and_release_keys() {
        let (_commands, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let mut released = Vec::new();
        let send = |key, pressed: bool| {
            if !pressed {
                released.push(key);
            }
            if key == Key::Char('c') {
                return Err("denied".to_string());
            }
            Ok(())
        };
        let playback = Playback::parse(Repeat::Once, 1, "0").unwrap();
        assert!(play(9, &ctrl_c(), playback, &rx, &tx, send, Duration::ZERO).is_ok());
        assert_eq!(released, [Key::Control]);
        assert!(
            events
                .try_iter()
                .any(|event| matches!(event, Event::Error(9, _)))
        );
    }
}
