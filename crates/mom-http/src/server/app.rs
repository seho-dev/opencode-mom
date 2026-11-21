use super::*;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/app/info", get(info))
        .route("/api/v1/app/update", get(update))
}

async fn info(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |_| {
        Ok(mom_core::updates::app_info(env!("MOM_APP_VERSION").into()))
    })
    .await
}

async fn update(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |_| {
        mom_core::updates::check_for_updates(env!("MOM_APP_VERSION"))
    })
    .await
}
