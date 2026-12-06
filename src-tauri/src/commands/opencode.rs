use tauri::{AppHandle, Manager};

use crate::error::AppError;
use crate::logging::{record, LogStatus, LogType};
use mom_core::opencode::{self, target::OpenCodeServiceStatus};

type CommandResult<T> = Result<T, AppError>;

pub(crate) fn set_service_target(
    app: &AppHandle,
    url: Option<String>,
    password: Option<String>,
) -> CommandResult<OpenCodeServiceStatus> {
    let power = app.state::<crate::power::PowerService>();
    let island = app.state::<crate::island::IslandService>();
    let notifications = app.state::<crate::notifications::NotificationService>();
    set_service_target_owned(
        opencode::target::runtime().map_err(|error| {
            error.with_outcome(crate::error::MutationDisposition::NotDispatched)
        })?,
        &power,
        &island,
        &notifications,
        url,
        password,
        |generation| {
            if island.finish_target_refresh(app, generation).is_err() {
                record(
                    LogType::Opencode,
                    LogStatus::Error,
                    "opencode_target_committed_island_unavailable",
                );
            }
        },
    )
}

pub(crate) fn set_service_target_owned(
    runtime: &std::sync::Arc<opencode::target::TargetRuntime>,
    power: &crate::power::PowerService,
    island: &crate::island::IslandService,
    notifications: &crate::notifications::NotificationService,
    url: Option<String>,
    password: Option<String>,
    finish_island: impl FnOnce(Option<u64>),
) -> CommandResult<OpenCodeServiceStatus> {
    opencode::transport::set_target_on(
        runtime,
        url,
        password,
        || {
            Ok((
                power.prepare_target_refresh()?,
                island.prepare_target_refresh(),
                notifications.prepare_target_refresh(),
            ))
        },
        |(power, island, notifications)| {
            power.invalidate();
            notifications.invalidate();
            island.invalidate()
        },
        |generation| {
            notifications.finish_target_refresh();
            power.finish_target_refresh();
            finish_island(generation);
        },
    )
}
