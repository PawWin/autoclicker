use crate::macros::Key;
use enigo::{Button, Direction, Enigo, Keyboard as _, Mouse, Settings};

#[cfg(target_os = "linux")]
mod virtual_keyboard;
#[cfg(target_os = "linux")]
mod wayland;

pub fn is_wayland() -> bool {
    cfg!(target_os = "linux")
        && (std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|value| value == "wayland"))
}

pub enum Input {
    Native(Box<Enigo>),
    #[cfg(target_os = "linux")]
    Wayland(wayland::Pointer),
}

impl Input {
    pub fn new() -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        if is_wayland() {
            // Never fall back to XWayland: that can report success without reaching
            // native applications, or duplicate clicks when both backends are used.
            return wayland::Pointer::new().map(Self::Wayland);
        }
        Enigo::new(&Settings::default())
            .map(|input| Self::Native(Box::new(input)))
            .map_err(|error| format!("Input unavailable: {error}"))
    }

    pub fn click(&mut self, button: usize) -> Result<(), String> {
        match self {
            Self::Native(input) => input
                .button(
                    [Button::Left, Button::Right, Button::Middle][button],
                    Direction::Click,
                )
                .map_err(|error| format!("Click failed: {error}")),
            #[cfg(target_os = "linux")]
            Self::Wayland(input) => input.click(button),
        }
    }
}

/// Types macro keys into the focused app.
pub enum Keyboard {
    Native(Box<Enigo>),
    #[cfg(target_os = "linux")]
    Wayland(virtual_keyboard::VirtualKeyboard),
}

impl Keyboard {
    /// `keys` lists every key the macro uses; Wayland builds its keymap from them.
    pub fn new(keys: &[Key]) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        if is_wayland() {
            return virtual_keyboard::VirtualKeyboard::new(keys).map(Self::Wayland);
        }
        let _ = keys;
        Enigo::new(&Settings::default())
            .map(|input| Self::Native(Box::new(input)))
            .map_err(|error| format!("Keyboard input unavailable: {error}"))
    }

    pub fn send(&mut self, key: Key, pressed: bool) -> Result<(), String> {
        match self {
            Self::Native(input) => {
                let direction = if pressed {
                    Direction::Press
                } else {
                    Direction::Release
                };
                // AltGr is already part of the recorded character, so it's skipped here.
                let Some(key) = native_key(key)? else {
                    return Ok(());
                };
                input
                    .key(key, direction)
                    .map_err(|error| format!("Key input failed: {error}"))
            }
            #[cfg(target_os = "linux")]
            Self::Wayland(keyboard) => keyboard.send(key, pressed),
        }
    }
}

fn native_key(key: Key) -> Result<Option<enigo::Key>, String> {
    use enigo::Key as K;
    Ok(Some(match key {
        Key::AltGr => return Ok(None),
        Key::Char(' ') => K::Space,
        Key::Char(c) => K::Unicode(c),
        Key::Shift => K::LShift,
        Key::ShiftRight => K::RShift,
        Key::Control => K::LControl,
        Key::ControlRight => K::RControl,
        Key::Alt => K::Alt,
        Key::Meta | Key::MetaRight => K::Meta,
        Key::CapsLock => K::CapsLock,
        Key::Return => K::Return,
        Key::Tab => K::Tab,
        Key::Escape => K::Escape,
        Key::Backspace => K::Backspace,
        Key::Delete => K::Delete,
        Key::Home => K::Home,
        Key::End => K::End,
        Key::PageUp => K::PageUp,
        Key::PageDown => K::PageDown,
        Key::Up => K::UpArrow,
        Key::Down => K::DownArrow,
        Key::Left => K::LeftArrow,
        Key::Right => K::RightArrow,
        Key::Function(n @ 1..=20) => [
            K::F1,
            K::F2,
            K::F3,
            K::F4,
            K::F5,
            K::F6,
            K::F7,
            K::F8,
            K::F9,
            K::F10,
            K::F11,
            K::F12,
            K::F13,
            K::F14,
            K::F15,
            K::F16,
            K::F17,
            K::F18,
            K::F19,
            K::F20,
        ][n as usize - 1],
        #[cfg(not(target_os = "macos"))]
        Key::Insert => K::Insert,
        _ => return Err(format!("{} can't be replayed on this system.", key.label())),
    }))
}
