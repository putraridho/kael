//! `kael-acp`: Kael as an Agent Client Protocol agent on stdin and stdout.

#[tokio::main]
async fn main() {
    kael::shared::infrastructure::env_file::apply_kael_names();
    let code = kael::acp::interface::server::run().await;
    kael::backend::stops_ended().await;
    std::process::exit(code);
}
