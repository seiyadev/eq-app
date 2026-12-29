mod app;
mod autoeq;
mod engine;
mod eq;
mod hal;
mod i18n;
mod presets;
mod router;
mod spectrum;
mod system;
mod ui;

fn main() {
    #[cfg(debug_assertions)]
    if let [_, flag, folder, ..] = std::env::args().collect::<Vec<_>>().as_slice()
        && flag == "--snapshots"
    {
        return app::save_snapshots(folder.as_ref());
    }
    app::run();
}
