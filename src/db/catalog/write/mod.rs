//! PostgreSQL catalog write facade.

use super::PgCatalogProvider;

mod actions;
mod project;
mod project_model;
mod provider;
mod provider_model;
mod route;
mod seed;
mod shared;
mod types;

pub use types::{
    BatchAction, ProjectModelWriteInput, ProjectWriteInput, ProviderModelWriteInput,
    ProviderWriteInput, RouteWriteInput,
};
