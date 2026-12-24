//! `kael-acp`: Kael as an Agent Client Protocol agent on stdin and stdout.

/// The settings files count here as in the terminal, local-only mode above all. They are read once,
/// before any thread starts, with the project file of the folder the editor started this in.
fn main() {
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    let here = std::env::current_dir().unwrap_or_default();
    let files = kael::approval::infrastructure::layered_settings::apply_files(&here);
    let code = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(async {
            let unsure = files.may_hide_local_only();
            let code = kael::acp::interface::server::run(files.problems, unsure).await;
            kael::backend::stops_ended().await;
            code
        });
    std::process::exit(code);
}
