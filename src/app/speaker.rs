//! Where the sound comes out: the speakers or headphones the system uses now, also when that
//! changes while a song plays.

use super::*;

/// Headphones that have just connected may refuse at first. It's tried this often, this many ms
/// apart, before it says that there are none.
const TRIES: u32 = 8;
const AGAIN: u32 = 500;
/// How long nothing should have changed before it goes over to other ones, in ms.
const SETTLE: u32 = 400;

/// Opens the ones the system uses now. `lost` is called when they're gone, or no longer the ones.
fn open(lost: impl FnMut(rodio::cpal::Error) + Clone + Send + 'static) -> Option<MixerDeviceSink> {
    let builder = || DeviceSinkBuilder::from_default_device().map(|d| d.with_error_callback(lost.clone()));
    let mut device = builder()
        .and_then(|d| d.open_stream())
        // Some, like headphones that also use their microphone, can't do it the usual way.
        .or_else(|_| builder()?.with_buffer_size(BufferSize::Default).open_sink_or_fallback())
        .ok()?;
    device.log_on_drop(false);
    Some(device)
}

impl App {
    /// Gets the speakers ready, if they aren't yet. While that fails it's tried again for a few
    /// seconds, and then it says so.
    pub(super) fn find_speakers(&mut self) -> bool {
        if self.device.is_none() {
            let hwnd = self.hwnd.0 as isize;
            self.device = open(move |e| {
                if matches!(e.kind(), ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated | ErrorKind::DeviceChanged) {
                    post(hwnd, Event::AudioLost);
                }
            });
        }
        if self.device.is_some() {
            self.tries = 0;
            unsafe { _ = KillTimer(Some(self.hwnd), SPEAKER) };
            return true;
        }
        self.tries += 1;
        if self.tries < TRIES {
            self.loading = true;
            unsafe { SetTimer(Some(self.hwnd), SPEAKER, AGAIN, None) };
        } else {
            self.tries = 0;
            self.trouble = "No speakers or headphones found".into();
            self.paused = true;
        }
        self.redraw();
        false
    }

    /// Other speakers or headphones are there, or these are gone. Often that's said more than once.
    pub(super) fn speakers_changed(&self) {
        if self.device.is_some() {
            unsafe { SetTimer(Some(self.hwnd), SPEAKER, SETTLE, None) };
        }
    }

    /// Goes over to the ones the system uses now, or tries again to open them.
    pub(super) fn change_speakers(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), SPEAKER) };
        if self.device.is_none() {
            // (Unless the song was skipped in the meantime: then that one tries.)
            if self.tries > 0 && self.loading {
                self.load(self.base);
            }
            return;
        }
        // (The old ones may have gone on until now.)
        if let Some(at) = self.player.as_ref().map(|p| p.get_pos()).filter(|at| !at.is_zero()) {
            self.pos = self.base + at;
        }
        self.device = None;
        self.player = None;
        self.part();
        if !self.loading {
            self.base = self.pos;
            if !self.paused {
                self.load(self.pos);
            }
        }
    }
}
