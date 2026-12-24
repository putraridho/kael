//! The HTTP front of the gateway: the proxy, the orchestrate checks and the request guard.

mod check_handlers;
mod choose_model;
pub mod compose;
mod guard;
mod kept_here;
mod proxy_handler;
mod upstream;

#[cfg(test)]
mod auxiliary_tests;
#[cfg(test)]
mod golden_rig;
#[cfg(test)]
mod latency_bench;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod local_only_tests;
#[cfg(test)]
mod reroute_tests;
#[cfg(test)]
mod quota_tests;
