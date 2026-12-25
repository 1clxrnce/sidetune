#![windows_subsystem = "windows"]

mod app;
mod draw;
mod glass;
mod history;
mod library;
mod media;
mod meter;
mod notch;
mod queue;
mod session;
mod setup;
mod stream;
mod voice;
mod yt;

fn main() -> anyhow::Result<()> {
    if setup::first() { app::run() } else { Ok(()) }
}