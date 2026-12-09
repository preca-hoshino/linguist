//! Compatibility re-exports for the PostgreSQL catalog persistence implementation.

pub use crate::db::catalog::PgCatalogProvider;

/// PostgreSQL catalog write inputs and operations.
pub mod write {
    pub use crate::db::catalog::write::{
        BatchAction, ProjectModelWriteInput, ProjectWriteInput, ProviderModelWriteInput,
        ProviderWriteInput, RouteWriteInput,
    };
}
