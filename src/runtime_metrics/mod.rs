//! In-process runtime telemetry and `/monitoring/runtime` support.

use std::time::Duration;
use tokio::time;

/// Fine-grained sampler interval in seconds.
pub(super) const FINE_INTERVAL_SECS: u64 = 5;
/// Maximum fine-grained samples retained (`720 * 5s = 1 hour`).
const FINE_CAPACITY: usize = 720;
/// Number of 5-second ticks aggregated into one coarse 60-second sample.
pub(super) const COARSE_STRIDE: usize = 12;
/// Maximum coarse samples retained (`1440 * 60s = 24 hours`).
const COARSE_CAPACITY: usize = 1440;

mod collector;
mod counters;
mod dto;
mod http;
mod process;
mod response;
mod sampler;

pub use counters::{RouteGroup, RuntimeCounters};
pub use dto::{HttpChannelRow, RuntimeMonitoringResponse, RuntimeSample, RuntimeSnapshot};
pub use http::inbound_http_middleware;
pub use sampler::RuntimeMetrics;

use crate::state::AppState;

/// Spawns the background 5-second runtime metrics sampler task.
pub fn start_sampler(state: &AppState) {
    let weak_state = state.clone();
    tokio::spawn(async move {
        let mut ticker = time::interval(Duration::from_secs(FINE_INTERVAL_SECS));
        loop {
            ticker.tick().await;
            weak_state.runtime.collect_sample(&weak_state);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_group_classifies_all_gateway_paths() {
        assert_eq!(
            RouteGroup::classify("/model/coding/v1/chat/completions"),
            RouteGroup::ProxyChat
        );
        assert_eq!(
            RouteGroup::classify("/model/coding/v1/models"),
            RouteGroup::ProxyModels
        );
        assert_eq!(
            RouteGroup::classify("/api/v1/stats/monitoring/runtime"),
            RouteGroup::StatsApi
        );
        assert_eq!(
            RouteGroup::classify("/api/v1/catalog/providers"),
            RouteGroup::AdminApi
        );
        assert_eq!(RouteGroup::classify("/api/v1/ws"), RouteGroup::WebSocket);
        assert_eq!(RouteGroup::classify("/auth/login"), RouteGroup::Auth);
        assert_eq!(RouteGroup::classify("/healthz"), RouteGroup::Healthz);
        assert_eq!(RouteGroup::classify("/assets/app.js"), RouteGroup::Static);
    }
}
