//! SSRF-checked `linguist.http` execution and singleflight cache integration.

use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{HttpContext, JsHttpOptions};

/// Maximum response body size accepted by `linguist.http` (1 MiB).
const MAX_HTTP_BODY_BYTES: usize = 1024 * 1024;

/// Executes an SSRF-checked HTTP request with optional Singleflight + TTL memory caching.
pub(super) async fn execute_http_fetch(
    http: HttpContext,
    url: String,
    opts: JsHttpOptions,
    default_timeout_ms: u64,
) -> Result<String> {
    http.counters.http_calls.fetch_add(1, Ordering::Relaxed);
    if let Some(cache_key) = &opts.cache_key
        && let Some(cached) = http.cache.get(cache_key)
    {
        http.counters
            .http_cache_hits
            .fetch_add(1, Ordering::Relaxed);
        return Ok(cached);
    }

    if let Some(cache_key) = opts.cache_key.clone() {
        let mut inflight_rx: Option<watch::Receiver<Option<Result<String, String>>>> = None;
        let mut leader_tx: Option<watch::Sender<Option<Result<String, String>>>> = None;

        if let Ok(mut guard) = http.cache.inflight.lock() {
            if let Some(existing_rx) = guard.get(&cache_key) {
                inflight_rx = Some(existing_rx.clone());
            } else {
                let (tx, rx) = watch::channel(None);
                guard.insert(cache_key.clone(), rx);
                leader_tx = Some(tx);
            }
        }

        if let Some(mut rx) = inflight_rx {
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
            return match wait_res {
                Ok(Ok(val)) => Ok(val),
                Ok(Err(msg)) => bail!("{msg}"),
                Err(_) => bail!("timed out waiting for singleflight cache"),
            };
        }

        let res = perform_raw_http(&http, &url, &opts, default_timeout_ms).await;
        if let Ok(mut guard) = http.cache.inflight.lock() {
            guard.remove(&cache_key);
        }
        match res {
            Ok(payload) => {
                http.cache.insert(
                    cache_key,
                    payload.clone(),
                    opts.cache_ttl_secs.unwrap_or(60),
                );
                if let Some(tx) = leader_tx {
                    let _ = tx.send(Some(Ok(payload.clone())));
                }
                Ok(payload)
            }
            Err(err) => {
                http.counters.http_errors.fetch_add(1, Ordering::Relaxed);
                let msg = err.to_string();
                if let Some(tx) = leader_tx {
                    let _ = tx.send(Some(Err(msg.clone())));
                }
                bail!("{msg}")
            }
        }
    } else {
        let res = perform_raw_http(&http, &url, &opts, default_timeout_ms).await;
        if res.is_err() {
            http.counters.http_errors.fetch_add(1, Ordering::Relaxed);
        }
        res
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
    let bytes = resp.bytes().await.context("failed to read HTTP response")?;
    if bytes.len() > MAX_HTTP_BODY_BYTES {
        bail!("HTTP response exceeded 1 MiB limit ({} bytes)", bytes.len());
    }
    let body_text = String::from_utf8_lossy(&bytes).to_string();
    Ok(json!({ "status": status, "body": body_text }).to_string())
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
