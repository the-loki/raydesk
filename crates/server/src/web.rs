use super::App;
use axum::{Router, http::header, routing::get};

macro_rules! asset {
    ($path:literal,$type:literal) => {
        get(|| async {
            (
                [(header::CONTENT_TYPE, $type)],
                include_str!(concat!("../../../web/", $path)),
            )
        })
    };
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/workbench.js",
            asset!("workbench.js", "text/javascript; charset=utf-8"),
        )
        .route(
            "/input_channel.js",
            asset!("input_channel.js", "text/javascript; charset=utf-8"),
        )
        .route(
            "/transfer_protocol.js",
            asset!("transfer_protocol.js", "text/javascript; charset=utf-8"),
        )
        .route(
            "/transfer.js",
            asset!("transfer.js", "text/javascript; charset=utf-8"),
        )
        .route(
            "/session.js",
            asset!("session.js", "text/javascript; charset=utf-8"),
        )
        .route("/", asset!("index.html", "text/html; charset=utf-8"))
        .route(
            "/app.js",
            asset!("app.js", "text/javascript; charset=utf-8"),
        )
        .route("/style.css", asset!("style.css", "text/css; charset=utf-8"))
        .route("/logo.svg", asset!("logo.svg", "image/svg+xml"))
        .route("/desks.svg", asset!("desks.svg", "image/svg+xml"))
}
