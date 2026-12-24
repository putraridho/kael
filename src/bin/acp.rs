//! `kael-acp`: Kael as an Agent Client Protocol agent on stdin and stdout.

fn main() {
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    let code = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(async {
            let code = kael::acp::interface::server::run().await;
            kael::backend::stops_ended().await;
            code
        });
    std::process::exit(code);
}
