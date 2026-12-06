// services: proxy, logging, operation log, owner hooks, desktop
// plugin and upstream stay in separate binaries: target::initialize is a process-global OnceLock.
#[forbid(unsafe_code)]
mod desktop;
mod logging;
mod operation_logging;
mod owner_hooks;
mod proxy;
