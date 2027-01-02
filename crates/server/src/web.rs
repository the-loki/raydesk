use super::App;
use axum::{Router, http::header, routing::get};

const HTML: &str = "text/html; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const SVG: &str = "image/svg+xml";
const PNG: &str = "image/png";
const OTF: &str = "font/otf";

macro_rules! assets {
    ($($route:literal => $file:literal, $content_type:expr;)*) => {
        Router::new()$(.route($route, get(|| async {
            (
                [(header::CONTENT_TYPE, $content_type)],
                include_bytes!(concat!("../../../web/", $file)).as_slice(),
            )
        })))*
    };
}

pub(super) fn routes() -> Router<App> {
    assets! {
        "/" => "index.html", HTML;
        "/base.css" => "base.css", CSS;
        "/controls.css" => "controls.css", CSS;
        "/pages.css" => "pages.css", CSS;
        "/session.css" => "session.css", CSS;
        "/account.js" => "account.js", JS;
        "/address.js" => "address.js", JS;
        "/api.js" => "api.js", JS;
        "/app.js" => "app.js", JS;
        "/computers_view.js" => "computers_view.js", JS;
        "/connect_form.js" => "connect_form.js", JS;
        "/dialogs.js" => "dialogs.js", JS;
        "/dom.js" => "dom.js", JS;
        "/forms.js" => "forms.js", JS;
        "/i18n.js" => "i18n.js", JS;
        "/input_channel.js" => "input_channel.js", JS;
        "/invitation.js" => "invitation.js", JS;
        "/menu.js" => "menu.js", JS;
        "/opened.js" => "opened.js", JS;
        "/organization_view.js" => "organization_view.js", JS;
        "/recent.js" => "recent.js", JS;
        "/server_page.js" => "server_page.js", JS;
        "/session.js" => "session.js", JS;
        "/session_controls.js" => "session_controls.js", JS;
        "/session_layout.js" => "session_layout.js", JS;
        "/session_gamepads.js" => "session_gamepads.js", JS;
        "/session_mouse.js" => "session_mouse.js", JS;
        "/session_overlay.js" => "session_overlay.js", JS;
        "/session_peer.js" => "session_peer.js", JS;
        "/session_picture.js" => "session_picture.js", JS;
        "/session_picture_view.js" => "session_picture_view.js", JS;
        "/session_telemetry.js" => "session_telemetry.js", JS;
        "/transfer.js" => "transfer.js", JS;
        "/transfer_protocol.js" => "transfer_protocol.js", JS;
        "/workbench.js" => "workbench.js", JS;
        "/aileron-medium.otf" => "aileron-medium.otf", OTF;
        "/aileron-regular.otf" => "aileron-regular.otf", OTF;
        "/logo.png" => "logo.png", PNG;
        "/logo.svg" => "logo.svg", SVG;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn every_file_in_web_is_served_unchanged_with_its_content_type() {
        let dir = tempfile::tempdir().unwrap();
        let app = crate::router(Config::local(&dir.path().join("db"))).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });

        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web")).unwrap() {
            let file = entry.unwrap().path();
            let name = file.file_name().unwrap().to_str().unwrap();
            let content_type = match file.extension().and_then(|ext| ext.to_str()) {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript; charset=utf-8",
                Some("css") => "text/css; charset=utf-8",
                Some("svg") => "image/svg+xml",
                Some("png") => "image/png",
                Some("otf") => "font/otf",
                _ => panic!("web/{name} is not a servable asset"),
            };
            let route = if name == "index.html" { "" } else { name };
            let resp = reqwest::get(format!("http://{addr}/{route}"))
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "web/{name} has no route");
            assert_eq!(
                resp.headers()[header::CONTENT_TYPE],
                content_type,
                "web/{name}"
            );
            assert!(
                resp.bytes().await.unwrap() == std::fs::read(&file).unwrap(),
                "web/{name} is served with different content"
            );
        }
        server.abort();
    }
}
