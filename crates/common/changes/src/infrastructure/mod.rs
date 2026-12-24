pub mod git_output;
pub mod git_temp_index;
pub mod git_tree;
pub mod git_working_tree;
pub mod undo_files;
#[cfg(test)]
mod attribution_tests;
#[cfg(test)]
mod temp_index_tests;
#[cfg(test)]
mod working_tree_tests;
#[cfg(all(test, unix))]
mod turn_perf_tests;
