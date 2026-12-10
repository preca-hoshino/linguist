//! SSRF-checked `linguist.http` execution and singleflight cache integration.

use std::error::Error as StdError;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use bytes::{Bytes, BytesMut};
use futures::{Stream, StreamExt};
use serde_json::{Value, json};

use super::http_cache::{InflightRequest, MAX_CACHE_KEY_BYTES};
use super::{HttpContext, JsHttpOptions};

/// Maximum response body size accepted by `linguist.http` (1 MiB).
const MAX_HTTP_BODY_BYTES: usize = 1024 * 1024;
/// Lowercase hex alphabet for cache digests.
const CACHE_DIGEST_HEX: &[u8; 16] = b"0123456789abcdef";

/// Executes an SSRF-checked HTTP request with optional Singleflight + TTL memory caching.
pub(super) async fn execute_http_fetch(
    http: HttpContext,
    cache_scope: Arc<[u64]>,
    url: String,
    opts: JsHttpOptions,
    default_timeout_ms: u64,
) -> Result<Arc<str>> {
    http.counters.http_calls.fetch_add(1, Ordering::Relaxed);
    let cache_key = opts
        .cache_key
        .as_deref()
        .and_then(|caller_key| cache_identity(&cache_scope, caller_key, &url, &opts));
    if let Some(cache_key) = &cache_key
        && let Some(cached) = http.cache.get(cache_key)
    {
        http.counters
            .http_cache_hits
            .fetch_add(1, Ordering::Relaxed);
        return Ok(cached);
    }

    if let Some(cache_key) = cache_key {
        match http.cache.begin_or_join(cache_key.clone()) {
            Some(InflightRequest::Follower(mut rx)) => {
                http.counters
                    .http_singleflight_coalesced
                    .fetch_add(1, Ordering::Relaxed);
                let wait_res = tokio::time::timeout(
                    Duration::from_millis(opts.timeout_ms.unwrap_or(default_timeout_ms).max(100)),
                    async {
                        loop {
                            if let Some(res) = rx.borrow().clone() {
                                return res;
                            }
                            if rx.changed().await.is_err() {
                                return Err("inflight request cancelled".to_string());
                            }
                        }
                    },
                )
                .await;
                match wait_res {
                    Ok(Ok(val)) => Ok(val),
                    Ok(Err(msg)) => bail!("{msg}"),
                    Err(_) => bail!("timed out waiting for singleflight cache"),
                }
            }
            Some(InflightRequest::Leader(leader)) => {
                let res = perform_raw_http(&http, &url, &opts, default_timeout_ms).await;
                match res {
                    Ok(payload) => {
                        let payload: Arc<str> = Arc::from(payload);
                        http.cache.insert(
                            cache_key,
                            Arc::clone(&payload),
                            opts.cache_ttl_secs.unwrap_or(60),
                        );
                        leader.finish(Ok(Arc::clone(&payload)));
                        Ok(payload)
                    }
                    Err(err) => {
                        http.counters.http_errors.fetch_add(1, Ordering::Relaxed);
                        let msg = err.to_string();
                        leader.finish(Err(msg.clone()));
                        bail!("{msg}")
                    }
                }
            }
            None => {
                // If the bounded registry is unavailable, preserve the direct-fetch behavior.
                let res = perform_raw_http(&http, &url, &opts, default_timeout_ms)
                    .await
                    .map(Arc::from);
                if res.is_err() {
                    http.counters.http_errors.fetch_add(1, Ordering::Relaxed);
                }
                res
            }
        }
    } else {
        let res = perform_raw_http(&http, &url, &opts, default_timeout_ms)
            .await
            .map(Arc::from);
        if res.is_err() {
            http.counters.http_errors.fetch_add(1, Ordering::Relaxed);
        }
        res
    }
}

/// Builds a cache key from the script namespace and request identity.
fn cache_identity(
    scope: &[u64],
    caller_key: &str,
    url: &str,
    options: &JsHttpOptions,
) -> Option<String> {
    if caller_key.len() > MAX_CACHE_KEY_BYTES {
        return None;
    }
    let method = options
        .method
        .as_deref()
        .unwrap_or("GET")
        .trim()
        .to_ascii_uppercase();
    let mut digest = CacheDigest(ring::digest::Context::new(&ring::digest::SHA256));
    // Preserve header spelling and iteration order so repeated names with different
    // casing cannot be merged into a request that sends their values in another order.
    serde_json::to_writer(
        &mut digest,
        &(
            scope,
            caller_key,
            url,
            method,
            &options.headers,
            &options.body,
        ),
    )
    .ok()?;
    let digest = digest.0.finish();
    let mut key = String::with_capacity(64);
    for byte in digest.as_ref() {
        key.push(char::from(CACHE_DIGEST_HEX[usize::from(byte >> 4)]));
        key.push(char::from(CACHE_DIGEST_HEX[usize::from(byte & 0x0f)]));
    }
    Some(key)
}

/// Streams the serialized request identity into SHA-256 without buffering it.
struct CacheDigest(ring::digest::Context);

impl Write for CacheDigest {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Validates target URL against SSRF rules and performs the bounded HTTP request.
pub(super) async fn perform_raw_http(
    http: &HttpContext,
    url_str: &str,
    opts: &JsHttpOptions,
    default_timeout_ms: u64,
) -> Result<String> {
    let parsed = reqwest::Url::parse(url_str).context("invalid URL")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("unsupported URL scheme '{}'", parsed.scheme());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("URL missing host"))?;
    let port = parsed.port_or_known_default().unwrap_or(443);

    let explicitly_allowed = http.config.allowed_hosts.iter().any(|allowed| {
        let a = allowed.trim().to_ascii_lowercase();
        !a.is_empty()
            && (host.eq_ignore_ascii_case(&a)
                || host.to_ascii_lowercase().ends_with(&format!(".{a}")))
    });

    if !http.config.allow_private_network && !explicitly_allowed {
        if let Ok(ip) = IpAddr::from_str(host) {
            if is_private_or_reserved_ip(ip) {
                bail!("blocked private/reserved IP address '{ip}' (set allowed_hosts to permit)");
            }
        } else {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
                .await
                .with_context(|| format!("DNS lookup failed for '{host}'"))?
                .collect();
            if addrs.is_empty() {
                bail!("DNS returned no addresses for '{host}'");
            }
            for addr in addrs {
                if is_private_or_reserved_ip(addr.ip()) {
                    bail!(
                        "blocked private/reserved IP '{}' resolved from '{host}'",
                        addr.ip()
                    );
                }
            }
        }
    }

    let method_str = opts
        .method
        .as_deref()
        .unwrap_or("GET")
        .trim()
        .to_ascii_uppercase();
    let method = match method_str.as_str() {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "DELETE" => reqwest::Method::DELETE,
        other => bail!("unsupported HTTP method '{other}'"),
    };

    let timeout = Duration::from_millis(opts.timeout_ms.unwrap_or(default_timeout_ms).max(100));
    let mut req = http.client.request(method, parsed).timeout(timeout);
    for (k, v) in &opts.headers {
        req = req.header(k, v);
    }
    if let Some(body) = &opts.body {
        match body {
            Value::String(s) => req = req.body(s.clone()),
            other => req = req.json(other),
        }
    }

    let resp = req.send().await.context("HTTP request failed")?;
    let status = resp.status().as_u16();
    if resp
        .content_length()
        .is_some_and(|length| length > MAX_HTTP_BODY_BYTES as u64)
    {
        bail!("HTTP response exceeded 1 MiB limit");
    }
    let initial_capacity = resp
        .content_length()
        .unwrap_or_default()
        .min(MAX_HTTP_BODY_BYTES as u64);
    let initial_capacity = usize::try_from(initial_capacity).unwrap_or(MAX_HTTP_BODY_BYTES);
    let bytes = read_bounded_body(resp.bytes_stream(), initial_capacity).await?;
    let body_text = String::from_utf8_lossy(&bytes).to_string();
    Ok(json!({ "status": status, "body": body_text }).to_string())
}

/// Reads a response stream while retaining no more than the configured response-body limit.
async fn read_bounded_body<S, E>(mut stream: S, initial_capacity: usize) -> Result<Bytes>
where
    S: Stream<Item = std::result::Result<Bytes, E>> + Unpin,
    E: StdError + Send + Sync + 'static,
{
    let mut bytes = BytesMut::with_capacity(initial_capacity.min(MAX_HTTP_BODY_BYTES));
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("failed to read HTTP response")?;
        if bytes.len().saturating_add(chunk.len()) > MAX_HTTP_BODY_BYTES {
            bail!("HTTP response exceeded 1 MiB limit");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes.freeze())
}

/// Checks whether an IP address is loopback, private, link-local, CGNAT, or multicast.
pub(super) fn is_private_or_reserved_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (o[0] == 100 && (o[1] & 0b1100_0000) == 0b0100_0000)
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| is_private_or_reserved_ip(IpAddr::V4(v4)))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{MAX_CACHE_KEY_BYTES, MAX_HTTP_BODY_BYTES, cache_identity, read_bounded_body};
    use crate::script_engine::runtime::JsHttpOptions;
    use bytes::Bytes;
    use futures::stream;

    #[test]
    fn cache_identity_is_scoped_to_script_and_full_request_semantics() {
        let mut options = JsHttpOptions {
            headers: BTreeMap::from([(
                String::from("Authorization"),
                String::from("Bearer tenant-a"),
            )]),
            ..JsHttpOptions::default()
        };
        let identity = cache_identity(&[10, 20], "catalog", "http://127.0.0.1/data", &options);
        assert!(identity.is_some());
        let Some(identity) = identity else { return };
        assert_eq!(identity.len(), 64);
        assert!(!identity.contains("tenant-a"));
        assert_ne!(
            cache_identity(&[10, 21], "catalog", "http://127.0.0.1/data", &options),
            Some(identity.clone())
        );
        assert_ne!(
            cache_identity(&[10, 20], "catalog", "http://127.0.0.1/other", &options),
            Some(identity.clone())
        );
        options.headers.insert(
            String::from("authorization"),
            String::from("Bearer tenant-b"),
        );
        assert_ne!(
            cache_identity(&[10, 20], "catalog", "http://127.0.0.1/data", &options),
            Some(identity)
        );
    }

    #[test]
    fn cache_identity_preserves_caller_key_size_limit() {
        let url = "http://127.0.0.1/data";
        let options = JsHttpOptions::default();
        let limit = "k".repeat(MAX_CACHE_KEY_BYTES);
        assert!(cache_identity(&[10], &limit, url, &options).is_some());
        assert!(cache_identity(&[10], &(limit + "k"), url, &options).is_none());
    }

    #[tokio::test]
    async fn bounded_reader_accepts_exact_limit_without_content_length() {
        let first = Bytes::from(vec![b'a'; MAX_HTTP_BODY_BYTES / 2]);
        let second = Bytes::from(vec![b'b'; MAX_HTTP_BODY_BYTES / 2]);
        let chunks = stream::iter([Ok::<_, std::io::Error>(first), Ok(second)]);
        let result = read_bounded_body(chunks, 0).await;
        assert!(result.is_ok());
        if let Ok(body) = result {
            assert_eq!(body.len(), MAX_HTTP_BODY_BYTES);
            assert_eq!(body[0], b'a');
            assert_eq!(body[MAX_HTTP_BODY_BYTES - 1], b'b');
        }
    }

    #[tokio::test]
    async fn bounded_reader_rejects_streamed_body_over_limit() {
        let first = Bytes::from(vec![b'a'; MAX_HTTP_BODY_BYTES]);
        let second = Bytes::from_static(b"b");
        let chunks = stream::iter([Ok::<_, std::io::Error>(first), Ok(second)]);
        let result = read_bounded_body(chunks, 0).await;
        assert!(result.is_err());
        assert!(
            result
                .err()
                .is_some_and(|error| error.to_string().contains("1 MiB"))
        );
    }

    #[tokio::test]
    async fn bounded_reader_rejects_stream_errors() {
        let chunks = stream::iter([Err::<Bytes, _>(std::io::Error::other("fixture error"))]);
        let result = read_bounded_body(chunks, 0).await;
        assert!(result.is_err());
        assert!(
            result
                .err()
                .is_some_and(|error| format!("{error:#}").contains("fixture error"))
        );
    }
}
