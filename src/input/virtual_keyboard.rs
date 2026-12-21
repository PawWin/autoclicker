//! Wayland key playback through `zwp_virtual_keyboard_v1`.
//!
//! The compositor switches to a keymap Tap uploads, containing only the macro's
//! keys. Characters are mapped to their exact keysyms, so playback doesn't
//! depend on the user's layout, and modifier keys drive the compositor's XKB state.
use crate::macros::Key;
use std::{
    fs::File,
    io::Write,
    os::{fd::AsFd, unix::fs::OpenOptionsExt},
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use wayland_client::{
    Connection, EventQueue, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_keyboard::KeymapFormat, wl_registry, wl_seat::WlSeat},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

struct State;

impl wayland_client::Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);

// XKB real modifier masks; their bit positions are fixed by XKB.
const SHIFT: u32 = 1 << 0;
const LOCK: u32 = 1 << 1;
const CONTROL: u32 = 1 << 2;
const MOD1: u32 = 1 << 3;
const MOD4: u32 = 1 << 6;
const MOD5: u32 = 1 << 7;

/// The keysym name and the modifier a key sets, if any.
fn symbol(key: Key) -> (String, Option<(&'static str, u32)>) {
    let (name, modifier) = match key {
        // Exact Unicode keysyms make shifted and AltGr characters layout independent.
        Key::Char(c) => return (format!("U{:04X}", c as u32), None),
        Key::Function(n) => return (format!("F{n}"), None),
        Key::Shift => ("Shift_L", Some(("Shift", SHIFT))),
        Key::ShiftRight => ("Shift_R", Some(("Shift", SHIFT))),
        Key::Control => ("Control_L", Some(("Control", CONTROL))),
        Key::ControlRight => ("Control_R", Some(("Control", CONTROL))),
        Key::Alt => ("Alt_L", Some(("Mod1", MOD1))),
        Key::AltGr => ("ISO_Level3_Shift", Some(("Mod5", MOD5))),
        Key::Meta => ("Super_L", Some(("Mod4", MOD4))),
        Key::MetaRight => ("Super_R", Some(("Mod4", MOD4))),
        Key::CapsLock => ("Caps_Lock", Some(("Lock", LOCK))),
        Key::Return => ("Return", None),
        Key::Tab => ("Tab", None),
        Key::Escape => ("Escape", None),
        Key::Backspace => ("BackSpace", None),
        Key::Delete => ("Delete", None),
        Key::Insert => ("Insert", None),
        Key::Home => ("Home", None),
        Key::End => ("End", None),
        Key::PageUp => ("Prior", None),
        Key::PageDown => ("Next", None),
        Key::Up => ("Up", None),
        Key::Down => ("Down", None),
        Key::Left => ("Left", None),
        Key::Right => ("Right", None),
    };
    (name.into(), modifier)
}

/// Builds an XKB keymap where `keys[i]` has evdev code `i + 1` (XKB keycode `i + 9`).
///
/// `name` must differ between playbacks: some compositors (niri 26.04) skip sending a
/// keymap identical to the last one, so windows opened since then would keep their
/// own layout and misread the keys.
fn keymap(keys: &[Key], name: &str) -> Result<String, String> {
    if keys.len() > 247 {
        return Err("This macro uses too many different keys to replay.".into());
    }
    let mut codes = String::new();
    let mut symbols = String::new();
    for (index, key) in keys.iter().enumerate() {
        let (name, modifier) = symbol(*key);
        let code = index + 1;
        codes += &format!("    <K{code}> = {};\n", code + 8);
        symbols += &format!("    key <K{code}> {{ [ {name} ] }};\n");
        if let Some((modifier, _)) = modifier {
            symbols += &format!("    modifier_map {modifier} {{ <K{code}> }};\n");
        }
    }
    Ok(format!(
        "xkb_keymap {{\n\
         xkb_keycodes \"{name}\" {{\n    minimum = 8;\n    maximum = 255;\n{codes}}};\n\
         xkb_types \"tap\" {{ include \"complete\" }};\n\
         xkb_compatibility \"tap\" {{ include \"complete\" }};\n\
         xkb_symbols \"tap\" {{\n{symbols}}};\n\
         }};\n"
    ))
}

/// Keymaps are passed as a file descriptor; the file is unlinked right away.
fn keymap_file(keymap: &str, name: &str) -> std::io::Result<File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let path = dir.join(format!("{name}-keymap"));
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    let _ = std::fs::remove_file(&path);
    file.write_all(keymap.as_bytes())?;
    file.write_all(&[0])?;
    Ok(file)
}

pub struct VirtualKeyboard {
    queue: EventQueue<State>,
    keyboard: ZwpVirtualKeyboardV1,
    keys: Vec<Key>,
    depressed: u32,
    locked: u32,
    started: Instant,
}

impl VirtualKeyboard {
    pub fn new(keys: &[Key]) -> Result<Self, String> {
        let connection = Connection::connect_to_env()
            .map_err(|error| format!("Cannot connect to Wayland: {error}"))?;
        Self::from_connection(connection, keys)
    }

    fn from_connection(connection: Connection, keys: &[Key]) -> Result<Self, String> {
        let (globals, mut queue) = registry_queue_init::<State>(&connection)
            .map_err(|error| format!("Cannot query Wayland protocols: {error}"))?;
        let handle = queue.handle();
        let manager: ZwpVirtualKeyboardManagerV1 = globals
            .bind(&handle, 1..=1, ())
            .map_err(|_| "This compositor does not expose virtual-keyboard. Use niri or Hyprland to replay keys.".to_string())?;
        let seat: WlSeat = globals
            .bind(&handle, 1..=1, ())
            .map_err(|_| "This Wayland session has no seat for keyboard input.".to_string())?;
        let keyboard = manager.create_virtual_keyboard(&seat, &handle, ());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let name = format!("tap-{}-{nanos}", std::process::id());
        let keymap = keymap(keys, &name)?;
        let file = keymap_file(&keymap, &name)
            .map_err(|error| format!("Cannot prepare the macro keymap: {error}"))?;
        keyboard.keymap(
            KeymapFormat::XkbV1.into(),
            file.as_fd(),
            keymap.len() as u32 + 1,
        );
        queue
            .roundtrip(&mut State)
            .map_err(|error| format!("Wayland keyboard unavailable: {error}"))?;
        Ok(Self {
            queue,
            keyboard,
            keys: keys.to_vec(),
            depressed: 0,
            locked: 0,
            started: Instant::now(),
        })
    }

    pub fn send(&mut self, key: Key, pressed: bool) -> Result<(), String> {
        let index = self
            .keys
            .iter()
            .position(|other| *other == key)
            .ok_or_else(|| format!("{} is missing from the macro keymap.", key.label()))?;
        let time = self.started.elapsed().as_millis() as u32;
        self.keyboard.key(time, index as u32 + 1, pressed.into());
        // State the modifiers explicitly too, as compositors differ in deriving them.
        if let (_, Some((_, mask))) = symbol(key) {
            match (mask, pressed) {
                (LOCK, true) => self.locked ^= LOCK,
                (LOCK, false) => {}
                (mask, true) => self.depressed |= mask,
                (mask, false) => self.depressed &= !mask,
            }
            self.keyboard.modifiers(self.depressed, 0, self.locked, 0);
        }
        // Wait until the compositor has handled the key, as for pointer clicks.
        self.queue
            .roundtrip(&mut State)
            .map(|_| ())
            .map_err(|error| format!("Wayland key input failed: {error}"))
    }
}

impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        // Removing the device first could drop releases the compositor hasn't processed.
        let _ = self.queue.roundtrip(&mut State);
        self.keyboard.destroy();
        let _ = self.queue.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_assigns_codes_in_order_and_maps_modifiers() {
        let map = keymap(
            &[Key::Control, Key::Char('ą'), Key::Function(5), Key::PageUp],
            "tap-1",
        )
        .unwrap();
        assert!(map.contains("xkb_keycodes \"tap-1\""));
        assert!(map.contains("<K1> = 9;"));
        assert!(map.contains("key <K1> { [ Control_L ] };"));
        assert!(map.contains("modifier_map Control { <K1> };"));
        assert!(map.contains("key <K2> { [ U0105 ] };"));
        assert!(map.contains("key <K3> { [ F5 ] };"));
        assert!(map.contains("key <K4> { [ Prior ] };"));
    }

    #[test]
    fn keymap_rejects_more_keys_than_keycodes() {
        let keys: Vec<_> = ('a'..).take(248).map(Key::Char).collect();
        assert!(keymap(&keys, "tap").is_err());
        assert!(keymap(&keys[..247], "tap").is_ok());
    }
}
