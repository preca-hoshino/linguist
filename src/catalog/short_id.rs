//! Immutable prefixed short-hash identifier generation and validation (`<prefix>_<8hex>`).

use anyhow::{Result, anyhow};
use ring::digest;
use ring::rand::{SecureRandom, SystemRandom};

/// Catalog and script entity kinds owning an immutable short-hash primary key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    /// Upstream provider (`prv_<8hex>`).
    Provider,
    /// Upstream provider model (`mdl_<8hex>`).
    ProviderModel,
    /// Client project (`prj_<8hex>`).
    Project,
    /// Client call model alias (`cml_<8hex>`).
    ProjectModel,
    /// Ordered routing rule (`rte_<8hex>`).
    RouteRule,
    /// Upstream MCP server (`msv_<8hex>`).
    McpServer,
    /// Optional MCP tool override (`mtl_<8hex>`).
    McpTool,
    /// Downstream MCP HTTP endpoint (`mep_<8hex>`).
    McpEndpoint,
    /// MCP endpoint-to-server forwarding binding (`meb_<8hex>`).
    McpEndpointBinding,
    /// Ordered script-driven MCP route rule (`mrt_<8hex>`).
    McpRoute,
    /// Individual script unit (`scr_<8hex>`).
    Script,
}

impl EntityKind {
    /// Returns the 3-letter canonical prefix for this entity kind.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Provider => "prv",
            Self::ProviderModel => "mdl",
            Self::Project => "prj",
            Self::ProjectModel => "cml",
            Self::RouteRule => "rte",
            Self::McpServer => "msv",
            Self::McpTool => "mtl",
            Self::McpEndpoint => "mep",
            Self::McpEndpointBinding => "meb",
            Self::McpRoute => "mrt",
            Self::Script => "scr",
        }
    }

    /// Returns the human-readable kind name used in deterministic hash domain separation.
    #[must_use]
    pub const fn domain_label(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::ProviderModel => "provider_model",
            Self::Project => "project",
            Self::ProjectModel => "project_model",
            Self::RouteRule => "route_rule",
            Self::McpServer => "mcp_server",
            Self::McpTool => "mcp_tool",
            Self::McpEndpoint => "mcp_endpoint",
            Self::McpEndpointBinding => "mcp_endpoint_binding",
            Self::McpRoute => "mcp_route",
            Self::Script => "script",
        }
    }
}

/// Generates a cryptographically random short-hash ID (`<prefix>_<8hex>`).
///
/// # Errors
/// Returns an error if the OS CSPRNG fails.
pub fn generate_random(kind: EntityKind) -> Result<String> {
    let mut bytes = [0u8; 4];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("CSPRNG failed while generating short-hash ID"))?;
    Ok(format_hex_id(kind, bytes))
}

/// Deterministically derives a short-hash ID from a canonical migration key (`<prefix>_<8hex>`).
#[must_use]
pub fn deterministic_for_migration(kind: EntityKind, canonical_key: &str) -> String {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(b"linguist:v3:");
    ctx.update(kind.domain_label().as_bytes());
    ctx.update(b":");
    ctx.update(canonical_key.as_bytes());
    let hash = ctx.finish();
    let bytes = hash.as_ref();
    format_hex_id(kind, [bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Validates that `id` matches `<prefix>_<8hex>` for the expected `kind`.
#[must_use]
pub fn is_valid_for_kind(id: &str, kind: EntityKind) -> bool {
    let Some((prefix, hex)) = id.split_once('_') else {
        return false;
    };
    prefix == kind.prefix()
        && hex.len() == 8
        && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Formats 4 bytes as `<prefix>_<8hex>`.
fn format_hex_id(kind: EntityKind, bytes: [u8; 4]) -> String {
    format!(
        "{}_{:02x}{:02x}{:02x}{:02x}",
        kind.prefix(),
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3]
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn random_and_deterministic_ids_match_format() {
        for kind in [
            EntityKind::Provider,
            EntityKind::ProviderModel,
            EntityKind::Project,
            EntityKind::ProjectModel,
            EntityKind::RouteRule,
            EntityKind::McpServer,
            EntityKind::McpTool,
            EntityKind::McpEndpoint,
            EntityKind::McpEndpointBinding,
            EntityKind::McpRoute,
            EntityKind::Script,
        ] {
            let rnd = generate_random(kind).unwrap();
            assert!(is_valid_for_kind(&rnd, kind), "invalid random id: {rnd}");

            let det = deterministic_for_migration(kind, "example-key");
            assert!(is_valid_for_kind(&det, kind), "invalid det id: {det}");
            assert_eq!(det, deterministic_for_migration(kind, "example-key"));
        }

        assert!(!is_valid_for_kind("prv_1234567", EntityKind::Provider));
        assert!(!is_valid_for_kind("prv_1234567G", EntityKind::Provider));
        assert!(!is_valid_for_kind("mdl_12345678", EntityKind::Provider));
    }
}
