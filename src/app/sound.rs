//! How one song goes over into the next, and who's told what plays.

use super::*;

/// For how many seconds songs can overlap.
pub(super) const SMOOTH: [u32; 3] = [0, 3, 6];

impl App {
    /// How much of the song is left, in seconds.
    fn remains(&self) -> f32 {
        self.buf.as_ref().map_or(f32::MAX, |b| (b.secs - self.pos.as_secs_f64()) as f32)
    }

    /// How long the end of this song and the beginning of the next one overlap, in seconds. None
    /// if they shouldn't, or can't.
    fn overlap(&self) -> Option<f32> {
        let long = self.smooth as f32;
        let alone = self.smooth == 0 || self.queue.repeat == Repeat::One || self.sleeps_after() || self.paused || self.loading || self.player.is_none();
        let ready = self.queue.next().first().is_some_and(|n| self.ahead.as_ref().is_some_and(|(id, _)| *id == n.song.id));
        // (Short pieces would be nothing but fading.)
        (!alone && ready && self.length() >= long * 4.0).then_some(long)
    }

    /// Looks twice a second whether it's nearly time for the next song.
    pub(super) fn near_end(&self) {
        if let Some(long) = self.overlap()
            && self.remains() <= long + 0.7
        {
            unsafe { SetTimer(Some(self.hwnd), CROSS, ((self.remains() - long) * 1000.0).max(1.0) as u32, None) };
        }
    }

    /// The next song begins while this one still fades away.
    pub(super) fn cross(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), CROSS) };
        if let Some(p) = &self.player {
            self.pos = self.base + p.get_pos();
        }
        let left = self.remains();
        // (It may have been paused or jumped back in the meantime.)
        let Some(long) = self.overlap().filter(|l| left > 0.5 && left <= l + 0.1) else { return };
        let long = Duration::from_secs_f32(left.min(long));
        let (Some(player), Some(buf)) = (self.player.take(), self.buf.take()) else { return };
        self.leave.store(long.as_millis() as u32, Relaxed);
        // The bars listen to the new one.
        self.levels = Arc::default();
        self.levels.want(self.dancing);
        self.go(1, true);
        self.leaving = Some((player, buf));
        self.come = long;
        unsafe { SetTimer(Some(self.hwnd), LEFT, long.as_millis() as u32 + 500, None) };
    }

    /// The song before is gone for good, faded away or not.
    pub(super) fn part(&mut self) {
        self.come = Duration::ZERO;
        if let Some((player, buf)) = self.leaving.take() {
            unsafe { _ = KillTimer(Some(self.hwnd), LEFT) };
            drop(player);
            buf.cancel();
        }
    }

    // ---- Discord ----

    pub(super) fn set_discord(&mut self, on: bool) {
        self.discord = (on && !self.discord_app.is_empty()).then(|| Discord::new(self.discord_app.clone()));
        self.tell_discord();
    }

    pub(super) fn tell_discord(&mut self) {
        if self.loading {
            return;
        }
        let song = self.queue.now().filter(|_| !self.paused && self.player.is_some());
        let secs = song.map_or(0.0, |s| s.secs as f32);
        if let Some(d) = &mut self.discord {
            d.show(song.map(|s| (s, self.pos, secs)));
        }
    }
}
