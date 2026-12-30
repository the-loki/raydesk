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

macro_rules! binary_asset {
    ($path:literal,$type:literal) => {
        get(|| async {
            (
                [(header::CONTENT_TYPE, $type)],
                include_bytes!(concat!("../../../web/", $path)).as_slice(),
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
        .route("/logo.png", binary_asset!("logo.png", "image/png"))
        .route("/logo.svg", asset!("logo.svg", "image/svg+xml"))
        .route("/desks.svg", asset!("desks.svg", "image/svg+xml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn serves_png_logo_asset_with_image_png_content_type() {
        let dir = tempfile::tempdir().unwrap();
        let app = crate::router(Config::local(&dir.path().join("db"))).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });

        let resp = reqwest::get(format!("http://{addr}/logo.png"))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "image/png"
        );
        let bytes = resp.bytes().await.unwrap();
        assert_eq!(bytes.as_ref(), include_bytes!("../../../web/logo.png"));
        server.abort();
    }
}
