//! The media keys of keyboards and headsets, and the song in Windows' own media panel.

use windows::Foundation::{TypedEventHandler, Uri};
use windows::Media::{MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton as Button};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::{HSTRING, Result, factory};

use crate::yt::Song;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Play,
    Pause,
    Next,
    Previous,
}

pub struct Media {
    controls: SystemMediaTransportControls,
    /// What Windows knows already: the song, and whether it plays.
    told: (String, Option<bool>),
}

impl Media {
    /// `press` is called on another thread.
    pub fn new(window: HWND, press: impl Fn(Key) + Send + 'static) -> Result<Media> {
        let ways = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let controls: SystemMediaTransportControls = unsafe { ways.GetForWindow(window)? };
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsStopEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.ButtonPressed(&TypedEventHandler::new(move |_, e: windows::core::Ref<windows::Media::SystemMediaTransportControlsButtonPressedEventArgs>| {
            match e.ok()?.Button()? {
                Button::Play => press(Key::Play),
                Button::Pause | Button::Stop => press(Key::Pause),
                Button::Next => press(Key::Next),
                Button::Previous => press(Key::Previous),
                _ => {}
            }
            Ok(())
        }))?;
        Ok(Media { controls, told: Default::default() })
    }

    /// Tells Windows what plays, if that has changed.
    pub fn tell(&mut self, song: &Song, playing: bool) {
        if self.told.0 != song.id {
            self.told.0.clone_from(&song.id);
            _ = self.show(song);
        }
        if self.told.1.replace(playing) != Some(playing) {
            _ = self.controls.SetPlaybackStatus(if playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused });
        }
    }

    fn show(&self, song: &Song) -> Result<()> {
        let panel = self.controls.DisplayUpdater()?;
        panel.ClearAll()?;
        panel.SetType(MediaPlaybackType::Music)?;
        let about = panel.MusicProperties()?;
        about.SetTitle(&HSTRING::from(&song.title))?;
        about.SetArtist(&HSTRING::from(&song.artist))?;
        // Windows gets the cover by itself.
        if let Ok(link) = Uri::CreateUri(&HSTRING::from(&song.thumb)) {
            panel.SetThumbnail(&RandomAccessStreamReference::CreateFromUri(&link)?)?;
        }
        panel.Update()
    }
}
