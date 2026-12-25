#![windows_subsystem = "windows"]

mod app;
mod discord;
mod draw;
mod glass;
mod history;
mod library;
mod media;
mod meter;
mod notch;
mod queue;
mod session;
mod stream;
mod voice;
mod yt;

fn main() -> anyhow::Result<()> {
    app::run()
}