use iced::futures::channel::mpsc;
use iced::futures::stream::Stream;
use modman_core::pad::Kind;
use sdl3_sys::everything::*;
use std::collections::HashMap;
use std::ffi::CStr;

#[derive(Debug, Clone)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    pub kind: Kind,
    pub face: [String; 4],
}

#[derive(Debug, Clone)]
pub enum Event {
    Started,
    Added(Device),
    Removed(u32),
    Button(u32, u32),
    Failed(String),
}

pub fn events() -> impl Stream<Item = Event> {
    let (tx, rx) = mpsc::unbounded();
    std::thread::spawn(move || run(tx));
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

fn run(tx: mpsc::UnboundedSender<Event>) {
    unsafe {
        SDL_SetHint(SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1".as_ptr());
        if !SDL_Init(SDL_INIT_GAMEPAD) {
            let _ = tx.unbounded_send(Event::Failed(text(SDL_GetError())));
            return;
        }
        if tx.unbounded_send(Event::Started).is_err() {
            SDL_Quit();
            return;
        }
        let mut open: HashMap<u32, *mut SDL_Gamepad> = HashMap::new();
        while !tx.is_closed() {
            let mut ev: SDL_Event = std::mem::zeroed();
            if !SDL_WaitEventTimeout(&mut ev, 200) {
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
                    tx.unbounded_send(Event::Added(describe(id, pad)))
                }
                SDL_EVENT_GAMEPAD_REMOVED => {
                    let id = ev.gdevice.which.0;
                    if let Some(pad) = open.remove(&id) {
                        SDL_CloseGamepad(pad);
                    }
                    tx.unbounded_send(Event::Removed(id))
                }
                SDL_EVENT_GAMEPAD_BUTTON_DOWN => tx.unbounded_send(Event::Button(ev.gbutton.which.0, ev.gbutton.button as u32)),
                _ => Ok(()),
            };
            if sent.is_err() {
                break;
            }
        }
        for pad in open.into_values() {
            SDL_CloseGamepad(pad);
        }
        SDL_Quit();
    }
}

pub fn button_name(native: u32, face: &[String; 4]) -> String {
    use modman_core::pad::{NATIVE_DISABLED, NATIVE_INVALID};
    let face_name = |i: usize, fallback: &str| if face[i].is_empty() { fallback.to_string() } else { face[i].clone() };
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
