//! Batched read-only HTTP API with optional progressive NDJSON streaming.
//!
//! `POST /api/v1/batch:read` accepts 1..=12 allowlisted read operations and returns either
//! a buffered `{responses, partial}` document or, with `mode: "stream"`, one NDJSON line per
//! completed operation so a data-heavy page can render progressively instead of waiting for
//! its slowest query.

use std::convert::Infallible;
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use bytes::Bytes;
use futures::StreamExt;

use crate::service::api_error::{
    ApiError, REQUEST_ID_HEADER, new_request_id, request_id_header_value,
};
use crate::service::batch::{
    BatchReadRequest, DEFAULT_DEADLINE_MS, execute_batch_buffered, execute_batch_stream,
    validate_batch,
};
use crate::state::AppState;

/// Lower bound for a caller-supplied batch deadline.
const MIN_DEADLINE_MS: u64 = 1_000;
/// Upper bound for a caller-supplied batch deadline.
const MAX_DEADLINE_MS: u64 = 60_000;

/// Registers the session-protected batch read endpoint.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/batch:read", post(batch_read_handler))
}

/// Handles `POST /api/v1/batch:read` in buffered or progressive NDJSON stream mode.
async fn batch_read_handler(
    State(state): State<AppState>,
    payload: Result<Json<BatchReadRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            return ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_payload",
                rejection.body_text(),
            )
            .into_response();
        }
    };
    if let Err(err) = validate_batch(&request) {
        return err.into_response();
    }
    let request_id = new_request_id();
    if request.mode.as_deref() == Some("stream") {
        return stream_batch_response(&state, request, &request_id);
    }
    match execute_batch_buffered(&state, request, &request_id).await {
        Ok(body) => {
            let mut response = Json(body).into_response();
            attach_request_id(&mut response, &request_id);
            response
        }
        Err(err) => err.into_response(),
    }
}

/// Builds the progressive NDJSON response for `mode: "stream"`.
fn stream_batch_response(
    state: &AppState,
    request: BatchReadRequest,
    request_id: &str,
) -> Response {
    let deadline_ms = request
        .deadline_ms
        .unwrap_or(DEFAULT_DEADLINE_MS)
        .clamp(MIN_DEADLINE_MS, MAX_DEADLINE_MS);
    let deadline = Instant::now() + Duration::from_millis(deadline_ms);
    let stream = execute_batch_stream(state, request.requests, deadline, request_id)
        .map(|(_, item)| {
            let line = serde_json::to_string(&item).map_or_else(
                |_| String::from("{\"id\":\"\",\"status\":500,\"body\":{}}\n"),
                |mut serialized| {
                    serialized.push('\n');
                    serialized
                },
            );
            Ok::<Bytes, Infallible>(Bytes::from(line))
        })
        .chain(futures::stream::once(async {
            Ok::<Bytes, Infallible>(Bytes::from_static(b"{\"done\":true}\n"))
        }));
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    if let Some(value) = request_id_header_value(request_id) {
        headers.insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }
    response
}

/// Attaches the correlation header to a buffered success response.
fn attach_request_id(response: &mut Response, request_id: &str) {
    if let Some(value) = request_id_header_value(request_id) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }
}
