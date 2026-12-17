// services: proxy, logging, operation log, owner hooks, desktop
// plugin and upstream stay in separate binaries: target::initialize is a process-global OnceLock.
#[forbid(unsafe_code)]
#[path = "../common/mod.rs"]
mod common;
#[forbid(unsafe_code)]
mod desktop;
#[forbid(unsafe_code)]
mod logging;
#[forbid(unsafe_code)]
mod operation_logging;
#[forbid(unsafe_code)]
mod owner_hooks;
#[forbid(unsafe_code)]
mod proxy;
