use crate::{
    State,
    auth::{self, Failure},
};
use axum::{
    Json,
    extract::State as Extract,
    http::{HeaderMap, StatusCode},
};

pub(crate) async fn request(
    Extract(state): Extract<State>,
    headers: HeaderMap,
    Json(request): Json<nucleus::geist::Request>,
) -> Result<Json<serde_json::Value>, Failure> {
    state.security.same_origin(&headers)?;
    let user = auth::authenticated(&state, &headers).await?;
    let _permit = user.connections.try_acquire().map_err(|_| {
        (
            StatusCode::TOO_MANY_REQUESTS,
            "Too many active requests".into(),
        )
    })?;
    let engine = &state.cell.engine;
    user.login
        .run_unlocked(engine, engine.geist(Some(user.login.person_uid()), request))
        .await
        .map(Json)
        .map_err(|e| match e {
            engine::EngineError::Forbidden(_) => auth::refused(),
            engine::EngineError::Consequence(msg) => (StatusCode::UNPROCESSABLE_ENTITY, msg),
            other => auth::internal(other),
        })
}
