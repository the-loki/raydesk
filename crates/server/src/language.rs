//! Answers in the language that a request asks for.

use super::{_RUST_I18N_BACKEND, App};
use axum::{
    Json, Router,
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderValue, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;
use std::{borrow::Cow, collections::BTreeMap};

/// Names the text that tells what went wrong. `translate_error` puts that text in the answer.
#[derive(Clone, Copy)]
pub(super) struct ErrorKey(pub &'static str);

/// The locale of the first language in `Accept-Language` that has one.
/// Clients that send no such header are older than the English texts.
pub(super) fn requested_locale(headers: &HeaderMap) -> Cow<'static, str> {
    let locales = rust_i18n::available_locales!();
    headers
        .get(header::ACCEPT_LANGUAGE)
        .map_or("zh", |wanted| wanted.to_str().unwrap_or_default())
        .split(',')
        .filter_map(|range| range.split(['-', ';']).next())
        .find_map(|language| {
            let speaks = |locale: &&Cow<str>| locale.eq_ignore_ascii_case(language.trim());
            locales.iter().find(speaks).cloned()
        })
        .unwrap_or("en".into())
}

pub(super) async fn translate_error(req: Request, next: Next) -> Response {
    let locale = requested_locale(req.headers());
    let mut response = next.run(req).await;
    if let Some(ErrorKey(key)) = response.extensions().get().copied() {
        let text = json!({"error": t!(key, locale = &locale)});
        *response.body_mut() = Body::from(text.to_string());
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
    }
    response
}

/// Everything the page needs to show its texts, and to offer the other languages.
async fn locale(headers: HeaderMap) -> impl IntoResponse {
    let locale = requested_locale(&headers);
    let messages: BTreeMap<_, _> = _RUST_I18N_BACKEND
        .messages_for_locale(&locale)
        .into_iter()
        .flatten()
        .collect();
    let languages: Vec<_> = rust_i18n::available_locales!()
        .iter()
        .map(|locale| {
            json!({
                "locale": locale,
                "name": t!("language.name", locale = locale),
                "switch": t!("language.switch", locale = locale),
            })
        })
        .collect();
    Json(json!({"locale": locale, "languages": languages, "messages": messages}))
}

pub(super) fn routes() -> Router<App> {
    Router::new().route("/locale.json", get(locale))
}
