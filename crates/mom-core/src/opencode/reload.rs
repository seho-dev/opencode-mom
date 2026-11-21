use std::time::{Duration, Instant};

use crate::error::{AppError, MutationDisposition, MutationOutcome};

use super::transport;

pub fn reload_via_service() -> Result<MutationOutcome, AppError> {
    let deadline = Instant::now() + Duration::from_secs(20);
    transport::connect(deadline)
        .map_err(|error| error.with_outcome(MutationDisposition::NotDispatched))?
        .reload(deadline)
}

#[cfg(test)]
mod tests;
