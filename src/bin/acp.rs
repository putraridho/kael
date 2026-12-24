//! `kael-acp`: Kael as an Agent Client Protocol agent on stdin and stdout.

/// The settings files count here as in the terminal, local-only mode above all. They are read once,
/// before any thread starts, with the project file of the folder the editor started this in.
fn main() -> std::io::Result<()> {
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    let here = std::env::current_dir().unwrap_or_default();
    let files = kael::approval::infrastructure::layered_settings::apply_files(&here);
    tokio::runtime::Runtime::new()?.block_on(async {
        let unsure = files.may_hide_local_only();
        let code = kael::acp::interface::server::run(files.problems, unsure).await;
        kael::backend::stops_ended().await;
        std::process::exit(code)
    })
}
