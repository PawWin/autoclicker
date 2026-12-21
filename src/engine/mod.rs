//! The input worker thread: runs one clicking or macro session at a time.
pub mod clicker;
pub mod player;

use crate::macros::Macro;
use std::{sync::mpsc, time::Duration};

pub enum Command {
    Click(u64, clicker::Config),
    Play(u64, Macro, player::Playback),
    Stop,
    Shutdown,
}

pub enum Event {
    Countdown(u64, i32),
    /// Clicks made or macro runs completed so far.
    Progress(u64, u64),
    Finished(u64),
    Error(u64, String),
}

// Every wait is interruptible, including long intervals and the initial countdown.
// Returning the received command preserves a new start or shutdown for the outer loop.
fn wait(rx: &mpsc::Receiver<Command>, duration: Duration) -> Result<(), Command> {
    match rx.recv_timeout(duration) {
        Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Command::Shutdown),
        Ok(command) => Err(command),
    }
}

/// Three ticks that give the user time to focus the target.
fn countdown(
    id: u64,
    rx: &mpsc::Receiver<Command>,
    tx: &mpsc::Sender<Event>,
    tick: Duration,
) -> Result<(), Command> {
    for seconds in (1..=3).rev() {
        let _ = tx.send(Event::Countdown(id, seconds));
        wait(rx, tick)?;
    }
    let _ = tx.send(Event::Countdown(id, 0));
    Ok(())
}

pub fn worker(rx: mpsc::Receiver<Command>, tx: mpsc::Sender<Event>) {
    use crate::input::{Input, Keyboard};
    let mut pending = None;
    loop {
        let command = pending.take().or_else(|| rx.recv().ok());
        let tick = Duration::from_secs(1);
        let (id, result) = match command {
            Some(Command::Click(id, config)) => (
                id,
                Input::new().map(|mut input| {
                    clicker::session(id, config, &rx, &tx, |button| input.click(button), tick)
                }),
            ),
            Some(Command::Play(id, recorded, playback)) => (
                id,
                Keyboard::new(&recorded.keys()).map(|mut keyboard| {
                    let send = |key, pressed| keyboard.send(key, pressed);
                    player::play(id, &recorded, playback, &rx, &tx, send, tick)
                }),
            ),
            Some(Command::Stop) => continue,
            Some(Command::Shutdown) | None => break,
        };
        match result {
            Ok(session) => pending = session.err(),
            Err(error) => {
                let _ = tx.send(Event::Error(id, error));
            }
        }
    }
}
