use anyhow::{Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

pub const PAD_LEFT: u32 = 0x0001;
pub const PAD_RIGHT: u32 = 0x0002;
pub const PAD_DOWN: u32 = 0x0004;
pub const PAD_UP: u32 = 0x0008;
pub const PAD_Z: u32 = 0x0010;
pub const PAD_R: u32 = 0x0020;
pub const PAD_L: u32 = 0x0040;
pub const PAD_A: u32 = 0x0100;
pub const PAD_B: u32 = 0x0200;
pub const PAD_X: u32 = 0x0400;
pub const PAD_Y: u32 = 0x0800;
pub const PAD_START: u32 = 0x1000;

pub const NATIVE_INVALID: u32 = 0xFFFF_FFFF;
pub const NATIVE_DISABLED: u32 = 0xFFFF_FFFE;

// same encoding as PADEncodeAxisButton, 50% threshold
pub const LEFT_TRIGGER: u32 = 0x1_3204;
pub const RIGHT_TRIGGER: u32 = 0x1_3205;

/// axis and direction of a stick or trigger mapping
pub fn axis_of(native: u32) -> Option<(usize, bool)> {
    (native & 0xFFFF_0000 == 0x1_0000).then_some(((native & 0x7F) as usize, native & 0x80 != 0))
}

pub mod sdl {
    pub const SOUTH: u32 = 0;
    pub const EAST: u32 = 1;
    pub const WEST: u32 = 2;
    pub const NORTH: u32 = 3;
    pub const BACK: u32 = 4;
    pub const START: u32 = 6;
    pub const LEFT_SHOULDER: u32 = 9;
    pub const RIGHT_SHOULDER: u32 = 10;
    pub const DPAD_UP: u32 = 11;
    pub const DPAD_DOWN: u32 = 12;
    pub const DPAD_LEFT: u32 = 13;
    pub const DPAD_RIGHT: u32 = 14;
    pub const MISC3: u32 = 23;
    pub const MISC4: u32 = 24;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Standard,
    Xbox,
    GameCube,
    NsoGameCube,
    WiiUPro,
}

const BUTTON_COUNT: usize = 12;
const AXIS_COUNT: usize = 10;
const VERSION: u32 = 4;
const DATA_START: usize = 32;
const DEAD_ZONES: usize = 10;
const BUTTONS_AT: usize = DATA_START + DEAD_ZONES;
const AXES_AT: usize = BUTTONS_AT + BUTTON_COUNT * 8;
const FILE_SIZE: usize = AXES_AT + AXIS_COUNT * 16 + 5;

pub fn default_buttons(kind: Kind) -> [(u32, u32); BUTTON_COUNT] {
    use sdl::*;
    let face = match kind {
        Kind::Standard => [(SOUTH, PAD_A), (EAST, PAD_B), (WEST, PAD_X), (NORTH, PAD_Y)],
        Kind::Xbox | Kind::GameCube | Kind::NsoGameCube => [(SOUTH, PAD_A), (EAST, PAD_X), (WEST, PAD_B), (NORTH, PAD_Y)],
        Kind::WiiUPro => [(EAST, PAD_A), (SOUTH, PAD_B), (NORTH, PAD_X), (WEST, PAD_Y)],
    };
    let (z, l, r) = match kind {
        Kind::GameCube => (RIGHT_SHOULDER, MISC3, MISC4),
        Kind::NsoGameCube => (BACK, LEFT_SHOULDER, RIGHT_SHOULDER),
        Kind::WiiUPro => (BACK, NATIVE_INVALID, NATIVE_INVALID),
        _ => (RIGHT_SHOULDER, NATIVE_INVALID, NATIVE_INVALID),
    };
    [
        face[0],
        face[1],
        face[2],
        face[3],
        (START, PAD_START),
        (z, PAD_Z),
        (l, PAD_L),
        (r, PAD_R),
        (DPAD_UP, PAD_UP),
        (DPAD_DOWN, PAD_DOWN),
        (DPAD_LEFT, PAD_LEFT),
        (DPAD_RIGHT, PAD_RIGHT),
    ]
}

#[derive(Debug, Clone)]
pub struct Profile {
    bytes: Vec<u8>,
}

impl Profile {
    pub fn new(kind: Kind) -> Self {
        let mut b = vec![0u8; FILE_SIZE];
        b[0..4].copy_from_slice(b"CTRL");
        b[4..8].copy_from_slice(&VERSION.to_le_bytes());
        b[DATA_START] = 1;
        b[DATA_START + 1] = 1;
        for (i, v) in [8000u16, 8000, 31150, 31150].iter().enumerate() {
            let at = DATA_START + 2 + i * 2;
            b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        let mut p = Self { bytes: b };
        p.set_all(default_buttons(kind));
        const AXES: [(i32, i32); AXIS_COUNT] = [(0, 1), (0, -1), (1, -1), (1, 1), (2, 1), (2, -1), (3, -1), (3, 1), (4, 1), (5, 1)];
        for (i, (axis, sign)) in AXES.iter().enumerate() {
            let at = AXES_AT + i * 16;
            for (j, v) in [*axis, *sign, -1, i as i32].iter().enumerate() {
                p.bytes[at + j * 4..at + j * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        let rumble = AXES_AT + AXIS_COUNT * 16;
        p.bytes[rumble..rumble + 2].copy_from_slice(&32767u16.to_le_bytes());
        p.bytes[rumble + 2..rumble + 4].copy_from_slice(&32767u16.to_le_bytes());
        p
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path)?;
        if bytes.len() < AXES_AT || &bytes[0..4] != b"CTRL" {
            bail!("not a controller profile");
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into()?);
        if !(3..=VERSION).contains(&version) {
            bail!("profile version {version}");
        }
        if bytes[8] != 0 {
            bail!("gamecube adapter profile");
        }
        Ok(Self { bytes })
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("controller.tmp");
        fs::write(&tmp, &self.bytes)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    fn slot(&self, pad: u32) -> Option<usize> {
        (0..BUTTON_COUNT).map(|i| BUTTONS_AT + i * 8).find(|&at| self.u32_at(at + 4) == pad)
    }

    fn u32_at(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap())
    }

    pub fn native(&self, pad: u32) -> u32 {
        self.slot(pad).map(|at| self.u32_at(at)).unwrap_or(NATIVE_INVALID)
    }

    pub fn set(&mut self, pad: u32, native: u32) {
        if let Some(at) = self.slot(pad) {
            self.bytes[at..at + 4].copy_from_slice(&native.to_le_bytes());
        }
    }

    /// what really presses it: L and R left unset are the triggers
    pub fn effective(&self, pad: u32) -> u32 {
        match (pad, self.native(pad)) {
            (PAD_L, NATIVE_INVALID) => LEFT_TRIGGER,
            (PAD_R, NATIVE_INVALID) => RIGHT_TRIGGER,
            (_, native) => native,
        }
    }

    pub fn is_bound_to(&self, pad: u32, native: u32) -> bool {
        let bound = self.effective(pad);
        // thresholds can differ
        bound == native || axis_of(bound).is_some_and(|a| axis_of(native) == Some(a))
    }

    /// map one button, whatever had it before gets the old one
    pub fn bind(&mut self, target: u32, native: u32) {
        let old = self.effective(target);
        let other = (0..BUTTON_COUNT)
            .map(|i| self.u32_at(BUTTONS_AT + i * 8 + 4))
            .find(|&pb| pb != target && pb != PAD_Z && self.is_bound_to(pb, native));
        if let Some(other) = other {
            self.put(other, old);
        }
        self.put(target, native);
    }

    fn put(&mut self, pad: u32, native: u32) {
        // unset keeps the trigger analog
        let native = match (pad, native) {
            (PAD_L, LEFT_TRIGGER) | (PAD_R, RIGHT_TRIGGER) => NATIVE_INVALID,
            _ => native,
        };
        self.set(pad, native);
    }

    pub fn clear(&mut self) {
        for i in 0..BUTTON_COUNT {
            let at = BUTTONS_AT + i * 8;
            self.bytes[at..at + 4].copy_from_slice(&NATIVE_DISABLED.to_le_bytes());
        }
    }

    pub fn set_all(&mut self, buttons: [(u32, u32); BUTTON_COUNT]) {
        for (i, (native, pad)) in buttons.iter().enumerate() {
            let at = BUTTONS_AT + i * 8;
            self.bytes[at..at + 4].copy_from_slice(&native.to_le_bytes());
            self.bytes[at + 4..at + 8].copy_from_slice(&pad.to_le_bytes());
        }
    }
}

pub fn profile_path(user_data: &Path, name: &str, vid: u16, pid: u16) -> PathBuf {
    user_data.join(format!("{name}_{vid:04X}_{pid:04X}.controller"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_matches_runtime_file() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../play-kirby/UserData/Xbox Series X Controller_045E_0B13.controller");
        let Ok(real) = fs::read(&path) else { return };
        let ours = Profile::new(Kind::Xbox);
        assert_eq!(real.len(), ours.bytes.len());
        assert_eq!(&real[..AXES_AT], &ours.bytes[..AXES_AT], "header + buttons");
        assert_eq!(&real[AXES_AT..], &ours.bytes[AXES_AT..], "axes + rumble");
    }

    #[test]
    fn map_from_scratch() {
        let mut p = Profile::new(Kind::Xbox);
        let axes = p.bytes[AXES_AT..].to_vec();
        p.clear();
        for (_, pb) in default_buttons(Kind::Xbox) {
            assert_eq!(p.effective(pb), NATIVE_DISABLED);
        }
        assert_eq!(&p.bytes[AXES_AT..], &axes[..], "sticks stay");
        p.bind(PAD_L, LEFT_TRIGGER);
        assert_eq!(p.native(PAD_L), NATIVE_INVALID);
        // trigger moves over, L goes back to nothing
        p.bind(PAD_A, LEFT_TRIGGER);
        assert_eq!((p.native(PAD_A), p.native(PAD_L)), (LEFT_TRIGGER, NATIVE_DISABLED));
        p.bind(PAD_B, sdl::SOUTH);
        p.bind(PAD_A, sdl::SOUTH);
        assert_eq!((p.native(PAD_A), p.native(PAD_B)), (sdl::SOUTH, LEFT_TRIGGER));
    }

    #[test]
    fn set_roundtrip() {
        let mut p = Profile::new(Kind::Standard);
        p.set(PAD_X, sdl::LEFT_SHOULDER);
        assert_eq!(p.native(PAD_X), sdl::LEFT_SHOULDER);
        assert_eq!(p.native(PAD_A), sdl::SOUTH);
    }
}
