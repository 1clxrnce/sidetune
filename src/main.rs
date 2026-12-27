#![windows_subsystem = "windows"]

mod app;
mod draw;
mod glass;
mod history;
mod library;
#[cfg(target_os = "macos")]
mod mac;
#[cfg_attr(target_os = "macos", path = "media_mac.rs")]
mod media;
mod meter;
mod notch;
mod queue;
mod session;
#[cfg(windows)]
mod setup;
mod stream;
mod sys;
mod update;
mod voice;
mod yt;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    if setup::first() { app::run() } else { Ok(()) }
}

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    app::run()
}
