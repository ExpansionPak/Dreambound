// the menu music. it plays its intro once, then loops for as long as the launcher is open.
// it goes quiet while the game is running so the two don't play over each other

use sdl3_sys::everything::*;
use std::ffi::{c_int, c_void};
use std::io::Cursor;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

static TRACK: &[u8] = include_bytes!("../assets/music.ogg");
const CHANNELS: usize = 2;
// in sample frames. the song repeats itself 2 seconds in, but the jump sits a little later, where
// the first and second time round are identical and no echo gets cut off
const LOOP_START: usize = 151_780;
const LOOP_END: usize = 1_556_658;

/// medium: half of the track's own level
const VOLUME: f32 = 0.5;
const FADE_SECS: f32 = 0.35;

static PLAYING: AtomicBool = AtomicBool::new(false);
/// volume right now, as f32 bits
static LEVEL: AtomicU32 = AtomicU32::new(0);
static STREAM: AtomicPtr<SDL_AudioStream> = AtomicPtr::new(null_mut());

type Job = Box<dyn FnOnce() + Send>;

// SDL wants its start-up and events on one thread, so the music and the controllers share this one
static SDL_THREAD: LazyLock<Mutex<mpsc::Sender<Job>>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::spawn(move || {
        loop {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(job) => job(),
                // lets SDL follow headphones being plugged in and out
                Err(RecvTimeoutError::Timeout) => unsafe {
                    if SDL_WasInit(SDL_INIT_EVENTS).0 != 0 {
                        SDL_PumpEvents();
                        SDL_FlushEvents(SDL_EVENT_FIRST.0, SDL_EVENT_LAST.0);
                    }
                },
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    Mutex::new(tx)
});

pub fn on_sdl_thread(job: impl FnOnce() + Send + 'static) {
    if let Ok(tx) = SDL_THREAD.lock() {
        let _ = tx.send(Box::new(job));
    }
}

struct Player {
    samples: Vec<i16>,
    rate: i32,
    pos: usize,
    level: f32,
    out: Vec<i16>,
}

impl Player {
    fn load() -> Option<Self> {
        let mut ogg = lewton::inside_ogg::OggStreamReader::new(Cursor::new(TRACK)).ok()?;
        let rate = ogg.ident_hdr.audio_sample_rate as i32;
        let mut samples = Vec::with_capacity((LOOP_END + 8192) * CHANNELS);
        while let Ok(Some(packet)) = ogg.read_dec_packet_itl() {
            samples.extend(packet);
        }
        let right = ogg.ident_hdr.audio_channels as usize == CHANNELS && samples.len() >= LOOP_END * CHANNELS;
        right.then_some(Self { samples, rate, pos: 0, level: 0.0, out: Vec::new() })
    }

    fn fill(&mut self, frames: usize, target: f32) -> &[i16] {
        let step = VOLUME / (FADE_SECS * self.rate as f32);
        self.out.clear();
        for _ in 0..frames {
            if self.level != target {
                self.level = if self.level < target { (self.level + step).min(target) } else { (self.level - step).max(target) };
            }
            let i = self.pos * CHANNELS;
            self.out.extend(self.samples[i..i + CHANNELS].iter().map(|s| (*s as f32 * self.level) as i16));
            // fully faded out: hold the spot
            if self.level > 0.0 {
                self.pos += 1;
                if self.pos >= LOOP_END {
                    self.pos = LOOP_START;
                }
            }
        }
        &self.out
    }
}

// SDL calls this from its audio thread whenever it needs more sound
unsafe extern "C" fn feed(player: *mut c_void, stream: *mut SDL_AudioStream, more: c_int, _total: c_int) {
    const FRAME: usize = CHANNELS * size_of::<i16>();
    if more <= 0 {
        return;
    }
    unsafe {
        let player = &mut *player.cast::<Player>();
        let target = if PLAYING.load(Ordering::Relaxed) { VOLUME } else { 0.0 };
        let out = player.fill((more as usize).div_ceil(FRAME), target);
        SDL_PutAudioStreamData(stream, out.as_ptr().cast(), size_of_val(out) as c_int);
        LEVEL.store(player.level.to_bits(), Ordering::Relaxed);
    }
}

// no speakers or a broken sound driver just means no music
fn open() {
    let stream = STREAM.load(Ordering::Acquire);
    if !stream.is_null() {
        if PLAYING.load(Ordering::Relaxed) {
            unsafe { SDL_ResumeAudioStreamDevice(stream) };
        }
        return;
    }
    let Some(player) = Player::load() else { return };
    unsafe {
        if !SDL_Init(SDL_INIT_AUDIO) {
            return;
        }
        let spec = SDL_AudioSpec { format: SDL_AUDIO_S16, channels: CHANNELS as c_int, freq: player.rate };
        let player = Box::into_raw(Box::new(player));
        let stream = SDL_OpenAudioDeviceStream(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, &spec, Some(feed), player.cast());
        if stream.is_null() {
            drop(Box::from_raw(player));
            SDL_QuitSubSystem(SDL_INIT_AUDIO);
            return;
        }
        STREAM.store(stream, Ordering::Release);
        if PLAYING.load(Ordering::Relaxed) {
            SDL_ResumeAudioStreamDevice(stream);
        }
    }
}

/// fades the music in or out. safe to call every frame
pub fn set_playing(on: bool) {
    let changed = PLAYING.swap(on, Ordering::Relaxed) != on;
    let stream = STREAM.load(Ordering::Acquire);
    if stream.is_null() {
        if changed && on {
            on_sdl_thread(open);
        }
        return;
    }
    unsafe {
        if on && changed {
            SDL_ResumeAudioStreamDevice(stream);
        } else if !on && f32::from_bits(LEVEL.load(Ordering::Relaxed)) == 0.0 && !SDL_AudioStreamDevicePaused(stream) {
            // silent now, so stop working on it
            SDL_PauseAudioStreamDevice(stream);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loops_without_a_jump() {
        let mut p = Player::load().expect("track decodes");
        p.level = VOLUME;
        let out = p.fill(LOOP_END + 2 * (LOOP_END - LOOP_START), VOLUME).to_vec();
        assert_eq!(p.pos, LOOP_START);
        let step = |i: usize| (out[i * CHANNELS] as i32 - out[(i - 1) * CHANNELS] as i32).abs();
        let around = (LOOP_END - 400..LOOP_END - 1).map(step).max().unwrap();
        assert!(step(LOOP_END) <= around, "click at the loop: {} vs {around}", step(LOOP_END));
    }

    #[test]
    fn fades_out_and_holds_its_place() {
        let mut p = Player::load().expect("track decodes");
        p.fill(100_000, VOLUME);
        p.fill(50_000, 0.0);
        let pos = p.pos;
        assert!(p.fill(1000, 0.0).iter().all(|s| *s == 0));
        assert_eq!(p.pos, pos);
    }
}
