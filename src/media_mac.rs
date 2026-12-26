//! The media keys of keyboards and headsets, and the song in the Mac's own "Now Playing".

use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use anyhow::Result;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSString};
use objc2_media_player::{
    MPMediaItemPropertyArtist, MPMediaItemPropertyTitle, MPNowPlayingInfoCenter, MPNowPlayingPlaybackState, MPRemoteCommand, MPRemoteCommandCenter, MPRemoteCommandEvent, MPRemoteCommandHandlerStatus,
};

use crate::sys::HWND;
use crate::yt::Song;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Play,
    Pause,
    Next,
    Previous,
}

pub struct Media {
    /// The keys, and what they're connected to.
    keys: Vec<(Retained<MPRemoteCommand>, Retained<AnyObject>)>,
    playing: Arc<AtomicBool>,
    /// What the Mac knows already: the song, and whether it plays.
    told: (String, Option<bool>),
}

impl Media {
    pub fn new(_: HWND, press: impl Fn(Key) + Send + 'static) -> Result<Media> {
        let (press, playing) = (Arc::new(press), Arc::new(AtomicBool::new(false)));
        let center = unsafe { MPRemoteCommandCenter::sharedCommandCenter() };
        let connect = |command: Retained<MPRemoteCommand>, key: Option<Key>| {
            let (press, playing) = (press.clone(), playing.clone());
            let block = RcBlock::new(move |_: NonNull<MPRemoteCommandEvent>| {
                // (Headsets have one button for both.)
                press(key.unwrap_or(if playing.load(Relaxed) { Key::Pause } else { Key::Play }));
                MPRemoteCommandHandlerStatus::Success
            });
            let link = unsafe { command.addTargetWithHandler(&block) };
            (command, link)
        };
        let keys = unsafe {
            vec![
                connect(center.playCommand(), Some(Key::Play)),
                connect(center.pauseCommand(), Some(Key::Pause)),
                connect(center.stopCommand(), Some(Key::Pause)),
                connect(center.togglePlayPauseCommand(), None),
                connect(center.nextTrackCommand(), Some(Key::Next)),
                connect(center.previousTrackCommand(), Some(Key::Previous)),
            ]
        };
        Ok(Media { keys, playing, told: Default::default() })
    }

    /// Tells the Mac what plays, if that has changed.
    pub fn tell(&mut self, song: &Song, playing: bool) {
        let center = unsafe { MPNowPlayingInfoCenter::defaultCenter() };
        if self.told.0 != song.id {
            self.told.0.clone_from(&song.id);
            let (title, artist) = (NSString::from_str(&song.title), NSString::from_str(&song.artist));
            unsafe {
                let about = NSDictionary::<NSString, AnyObject>::from_slices(&[MPMediaItemPropertyTitle, MPMediaItemPropertyArtist], &[title.as_ref(), artist.as_ref()]);
                center.setNowPlayingInfo(Some(&about));
            }
        }
        if self.told.1.replace(playing) != Some(playing) {
            self.playing.store(playing, Relaxed);
            unsafe { center.setPlaybackState(if playing { MPNowPlayingPlaybackState::Playing } else { MPNowPlayingPlaybackState::Paused }) };
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        for (command, link) in &self.keys {
            unsafe { command.removeTarget(Some(link)) };
        }
    }
}
