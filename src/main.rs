#![windows_subsystem = "windows"]

mod app;
mod draw;
mod stream;
mod yt;

fn main() -> anyhow::Result<()> {
    app::run()
}