#![forbid(unsafe_code)]
#![recursion_limit = "256"]

mod auth;
mod geist;
mod live;
mod records;
mod security;
mod settings;
mod signal_endpoints;
mod signal_streams;
mod users;

#[cfg(test)]
mod tests;

use std::{io, net::SocketAddr, sync::Arc};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};
use cell::CellRuntime;
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
};

pub struct Facade {
    pub address: SocketAddr,
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct State {
    cell: CellRuntime,
    auth: Arc<auth::Auth>,
    connections: Arc<Semaphore>,
    stop: watch::Receiver<bool>,
    security: security::Security,
    signal_endpoint_ingress: Arc<signal_endpoints::Ingress>,
}

impl Facade {
    pub async fn start(cell: CellRuntime, address: &str) -> Result<Self, io::Error> {
        Self::start_with_origin(cell, address, None).await
    }

    pub async fn start_public(
        cell: CellRuntime,
        address: &str,
        origin: &str,
    ) -> Result<Self, io::Error> {
        Self::start_with_origin(cell, address, Some(origin)).await
    }

    async fn start_with_origin(
        cell: CellRuntime,
        address: &str,
        origin: Option<&str>,
    ) -> Result<Self, io::Error> {
        let listen: SocketAddr = address.parse().map_err(io::Error::other)?;
        if !listen.ip().is_loopback() {
            return Err(io::Error::other(
                "Facade listens on loopback; publish its HTTPS origin through a reverse proxy on this server",
            ));
        }
        if !store::auth::admin_exists(&cell.store.pool)
            .await
            .map_err(io::Error::other)?
        {
            return Err(io::Error::other(
                "Create an administrator before starting Facade",
            ));
        }
        let listener = TcpListener::bind(address).await?;
        let address = listener.local_addr()?;
        let security = security::Security::new(
            origin.unwrap_or(&format!("http://{address}")),
            origin.is_some(),
        )?;
        let (stop, stopping) = watch::channel(false);
        let state = State {
            cell,
            auth: Arc::new(auth::Auth::default()),
            connections: Arc::new(Semaphore::new(128)),
            stop: stopping.clone(),
            security,
            signal_endpoint_ingress: Arc::new(signal_endpoints::Ingress::default()),
        };
        settings::ensure(&state)
            .await
            .map_err(|(_, message)| io::Error::other(message))?;
        let router = Router::new()
            .route("/source", get(source))
            .route("/session", get(auth::session))
            .route(
                "/geist",
                post(geist::request).layer(DefaultBodyLimit::max(64 << 20)),
            )
            .route("/login", post(auth::login))
            .route("/logout", post(auth::logout))
            .route("/live", get(live::upgrade))
            .route("/signals/{signal}/stream", get(signal_streams::publish))
            .route(
                "/ailuros/streams/{signal}",
                get(signal_streams::ailuros_publish),
            )
            .route(
                "/ailuros/clock",
                get(signal_endpoints::ailuros_clock).layer(axum::middleware::from_fn_with_state(
                    state.clone(),
                    signal_endpoints::admit,
                )),
            )
            .route(
                "/ailuros/readings",
                post(signal_endpoints::ailuros_reading)
                    .layer(DefaultBodyLimit::max(2048))
                    .layer(axum::middleware::from_fn_with_state(
                        state.clone(),
                        signal_endpoints::admit,
                    )),
            )
            .route("/signals/{signal}/stream/view", get(signal_streams::view))
            .route(
                "/signals/{signal}/readings",
                post(signal_endpoints::reading)
                    .layer(DefaultBodyLimit::max(2048))
                    .layer(axum::middleware::from_fn_with_state(
                        state.clone(),
                        signal_endpoints::admit,
                    )),
            )
            .layer(DefaultBodyLimit::max(8192))
            .layer(axum::middleware::from_fn_with_state(
                state.clone(),
                security_headers,
            ))
            .with_state(state);
        let task = tokio::spawn(async move {
            let mut stopping = stopping;
            if let Err(error) = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = stopping.changed().await;
                })
                .await
            {
                tracing::error!(%error, "Facade stopped");
            }
        });
        Ok(Self {
            address,
            stop,
            task,
        })
    }
}

impl Drop for Facade {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.task.abort();
    }
}

async fn source() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "revision": utils::build_info::revision(),
        "license": "AGPL-3.0-only",
        "source": utils::build_info::source_url(),
    }))
}

async fn security_headers(
    axum::extract::State(state): axum::extract::State<State>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if let Err(error) = state.security.request(request.headers()) {
        return error.into_response();
    }
    let mut response =
        match tokio::time::timeout(std::time::Duration::from_secs(30), next.run(request)).await {
            Ok(response) => response,
            Err(_) => axum::http::StatusCode::REQUEST_TIMEOUT.into_response(),
        };
    for (name, value) in [
        ("link", r#"</source>; rel="describedby"; title="Corresponding source""#),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
        (
            "content-security-policy",
            "default-src 'self'; script-src 'self' 'unsafe-eval' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
        ),
    ] {
        response.headers_mut().insert(
            axum::http::HeaderName::from_static(name),
            axum::http::HeaderValue::from_static(value),
        );
    }
    if state.security.public {
        response.headers_mut().insert(
            "strict-transport-security",
            axum::http::HeaderValue::from_static("max-age=31536000"),
        );
    }
    response
}
