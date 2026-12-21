//! `cargo xtask feature-map`: the repository's run of the feature-map check Kael ships
//! (`kael_checks`): docs/features.md against the command table, as docs/features.toml says.

pub fn main(_args: &[String]) -> anyhow::Result<i32> {
    Ok(kael_checks::interface::feature_map_cli::run(&crate::util::root()).print())
}
