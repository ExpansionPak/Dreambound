use iced::futures::channel::mpsc;
use iced::futures::stream::Stream;
use modman_core::pad::Kind;
use sdl3_sys::everything::*;
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    pub kind: Kind,
    pub face: [String; 4],
}

/// everything held or tilted on a controller at one moment
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct State {
    buttons: u32,
    // left x, left y, right x, right y, left trigger, right trigger
    axes: [f32; 6],
}

impl State {
    pub fn held(&self, native: u32) -> bool {
        if let Some((axis, negative)) = modman_core::pad::axis_of(native) {
            let v = self.axes.get(axis).copied().unwrap_or(0.0);
            return if negative { v < -0.5 } else { v > 0.5 };
        }
        native < 32 && self.buttons & (1 << native) != 0
    }

    /// where a stick is, 0 left and 1 right. small drift near the middle reads as centred
    pub fn stick(&self, i: usize) -> (f32, f32) {
        const DEAD: f32 = 0.08;
        let (x, y) = (self.axes[i * 2], self.axes[i * 2 + 1]);
        let len = x.hypot(y);
        if len <= DEAD {
            return (0.0, 0.0);
        }
        // corners of a square-gated stick go past 1, keep the cap in its well
        let k = ((len - DEAD) / (1.0 - DEAD)).min(1.0) / len;
        (x * k, y * k)
    }

    /// how far a trigger is pulled, 0 left and 1 right
    pub fn trigger(&self, i: usize) -> f32 {
        self.axes[4 + i].clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Started,
    Added(Device),
    Removed(u32),
    Button(u32, u32),
    State(u32, State),
    Failed(String),
}

pub fn events() -> impl Stream<Item = Event> {
    let (tx, rx) = mpsc::unbounded();
    crate::music::on_sdl_thread(move || run(tx));
    rx
}

fn text(p: *const std::ffi::c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

fn label(kind: SDL_GamepadType, button: SDL_GamepadButton) -> String {
    let l = unsafe { SDL_GetGamepadButtonLabelForType(kind, button) };
    match l {
        SDL_GAMEPAD_BUTTON_LABEL_A => "A",
        SDL_GAMEPAD_BUTTON_LABEL_B => "B",
        SDL_GAMEPAD_BUTTON_LABEL_X => "X",
        SDL_GAMEPAD_BUTTON_LABEL_Y => "Y",
        SDL_GAMEPAD_BUTTON_LABEL_CROSS => "Cross",
        SDL_GAMEPAD_BUTTON_LABEL_CIRCLE => "Circle",
        SDL_GAMEPAD_BUTTON_LABEL_SQUARE => "Square",
        SDL_GAMEPAD_BUTTON_LABEL_TRIANGLE => "Triangle",
        _ => "",
    }
    .to_string()
}

unsafe fn describe(id: SDL_JoystickID, pad: *mut SDL_Gamepad) -> Device {
    unsafe {
        let name = text(SDL_GetGamepadName(pad));
        let vid = SDL_GetGamepadVendor(pad);
        let pid = SDL_GetGamepadProduct(pad);
        let ty = SDL_GetGamepadType(pad);
        let kind = if (vid == 0x057e && pid == 0x0330) || name.contains("Wii U Pro Controller") {
            Kind::WiiUPro
        } else {
            match ty {
                SDL_GAMEPAD_TYPE_XBOX360 | SDL_GAMEPAD_TYPE_XBOXONE => Kind::Xbox,
                SDL_GAMEPAD_TYPE_GAMECUBE => Kind::GameCube,
                SDL_GAMEPAD_TYPE_NINTENDO_SWITCH_PRO if pid == 0x2073 => Kind::NsoGameCube,
                _ => Kind::Standard,
            }
        };
        let face = [
            SDL_GAMEPAD_BUTTON_SOUTH,
            SDL_GAMEPAD_BUTTON_EAST,
            SDL_GAMEPAD_BUTTON_WEST,
            SDL_GAMEPAD_BUTTON_NORTH,
        ]
        .map(|b| label(ty, b));
        Device { id: id.0, name, vid, pid, kind, face }
    }
}

unsafe fn state(pad: *mut SDL_Gamepad) -> State {
    unsafe {
        let axes = [
            SDL_GAMEPAD_AXIS_LEFTX,
            SDL_GAMEPAD_AXIS_LEFTY,
            SDL_GAMEPAD_AXIS_RIGHTX,
            SDL_GAMEPAD_AXIS_RIGHTY,
            SDL_GAMEPAD_AXIS_LEFT_TRIGGER,
            SDL_GAMEPAD_AXIS_RIGHT_TRIGGER,
        ]
        .map(|a| (SDL_GetGamepadAxis(pad, a) as f32 / 32767.0).max(-1.0));
        let mut buttons = 0;
        for b in 0..SDL_GAMEPAD_BUTTON_COUNT.0.min(32) {
            if SDL_GetGamepadButton(pad, SDL_GamepadButton(b)) {
                buttons |= 1 << b;
            }
        }
        State { buttons, axes }
    }
}

// sticks can report 1000 times a second; the window only needs to hear about it every frame or so
const STATE_EVERY: Duration = Duration::from_millis(8);

fn run(tx: mpsc::UnboundedSender<Event>) {
    unsafe {
        SDL_SetHint(SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1".as_ptr());
        if !SDL_Init(SDL_INIT_GAMEPAD) {
            let _ = tx.unbounded_send(Event::Failed(text(SDL_GetError())));
            return;
        }
        if tx.unbounded_send(Event::Started).is_err() {
            SDL_QuitSubSystem(SDL_INIT_GAMEPAD);
            return;
        }
        let mut open: HashMap<u32, *mut SDL_Gamepad> = HashMap::new();
        let mut moved: HashSet<u32> = HashSet::new();
        let mut sent_at = Instant::now();
        while !tx.is_closed() {
            if !moved.is_empty() && sent_at.elapsed() >= STATE_EVERY {
                sent_at = Instant::now();
                for id in moved.drain() {
                    if let Some(&pad) = open.get(&id) {
                        let _ = tx.unbounded_send(Event::State(id, state(pad)));
                    }
                }
            }
            let mut ev: SDL_Event = std::mem::zeroed();
            if !SDL_WaitEventTimeout(&mut ev, if moved.is_empty() { 200 } else { STATE_EVERY.as_millis() as i32 }) {
                continue;
            }
            let sent = match SDL_EventType(ev.r#type) {
                SDL_EVENT_GAMEPAD_ADDED => {
                    let id = ev.gdevice.which;
                    let pad = SDL_OpenGamepad(id);
                    if pad.is_null() {
                        continue;
                    }
                    open.insert(id.0, pad);
                    moved.insert(id.0);
                    tx.unbounded_send(Event::Added(describe(id, pad)))
                }
                SDL_EVENT_GAMEPAD_REMOVED => {
                    let id = ev.gdevice.which.0;
                    if let Some(pad) = open.remove(&id) {
                        SDL_CloseGamepad(pad);
                    }
                    tx.unbounded_send(Event::Removed(id))
                }
                SDL_EVENT_GAMEPAD_BUTTON_DOWN => {
                    moved.insert(ev.gbutton.which.0);
                    tx.unbounded_send(Event::Button(ev.gbutton.which.0, ev.gbutton.button as u32))
                }
                SDL_EVENT_GAMEPAD_BUTTON_UP => {
                    moved.insert(ev.gbutton.which.0);
                    Ok(())
                }
                SDL_EVENT_GAMEPAD_AXIS_MOTION => {
                    moved.insert(ev.gaxis.which.0);
                    Ok(())
                }
                _ => Ok(()),
            };
            if sent.is_err() {
                break;
            }
        }
        for pad in open.into_values() {
            SDL_CloseGamepad(pad);
        }
        // not SDL_Quit, the music is still using it
        SDL_QuitSubSystem(SDL_INIT_GAMEPAD);
        SDL_FlushEvents(SDL_EVENT_FIRST.0, SDL_EVENT_LAST.0);
    }
}

pub fn button_name(native: u32, face: &[String; 4]) -> String {
    use modman_core::pad::{NATIVE_DISABLED, NATIVE_INVALID};
    let face_name = |i: usize, fallback: &str| if face[i].is_empty() { fallback.to_string() } else { face[i].clone() };
    if let Some((axis, negative)) = modman_core::pad::axis_of(native) {
        let name = match (axis, negative) {
            (0, true) => "Left stick left",
            (0, false) => "Left stick right",
            (1, true) => "Left stick up",
            (1, false) => "Left stick down",
            (2, true) => "Right stick left",
            (2, false) => "Right stick right",
            (3, true) => "Right stick up",
            (3, false) => "Right stick down",
            (4, _) => "LT",
            (5, _) => "RT",
            _ => "Unknown",
        };
        return name.into();
    }
    match native {
        0 => face_name(0, "Bottom button"),
        1 => face_name(1, "Right button"),
        2 => face_name(2, "Left button"),
        3 => face_name(3, "Top button"),
        4 => "Back".into(),
        5 => "Guide".into(),
        6 => "Start".into(),
        7 => "Left stick click".into(),
        8 => "Right stick click".into(),
        9 => "Left bumper".into(),
        10 => "Right bumper".into(),
        11 => "D-pad up".into(),
        12 => "D-pad down".into(),
        13 => "D-pad left".into(),
        14 => "D-pad right".into(),
        15 => "Share".into(),
        16 => "Right paddle 1 (R4)".into(),
        17 => "Left paddle 1 (L4)".into(),
        18 => "Right paddle 2 (R5)".into(),
        19 => "Left paddle 2 (L5)".into(),
        20 => "Touchpad".into(),
        NATIVE_INVALID => "Not set".into(),
        NATIVE_DISABLED => "Off".into(),
        n => format!("Button {n}"),
    }
}
