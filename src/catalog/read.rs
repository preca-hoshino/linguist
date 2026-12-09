//! Compatibility re-exports for PostgreSQL catalog read projections.

pub use crate::db::catalog::read::Resource;
pub(crate) use crate::db::catalog::read::{Filters, fetch};
