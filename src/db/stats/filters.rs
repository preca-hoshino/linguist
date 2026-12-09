//! Catalog display filters and pagination normalization.

use std::collections::BTreeSet;

use crate::catalog::RuntimeCatalog;
use crate::models::FilterEntityItem;

/// Builds catalog filter options `(projects, providers, models)` for telemetry pages.
#[must_use]
pub fn catalog_filter_options(
    catalog: &RuntimeCatalog,
) -> (
    Vec<FilterEntityItem>,
    Vec<FilterEntityItem>,
    Vec<FilterEntityItem>,
) {
    let projects = catalog
        .projects
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();
    let providers = catalog
        .providers
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();
    let mut seen_models = BTreeSet::new();
    let mut models = Vec::new();
    for provider in &catalog.providers {
        for model in &provider.models {
            if seen_models.insert(model.id.clone()) {
                models.push(FilterEntityItem {
                    id: model.id.clone(),
                    slug: model.slug.clone(),
                    name: model.name.clone(),
                    icon: model.icon.clone(),
                    is_deleted: false,
                });
            }
        }
    }
    (projects, providers, models)
}

/// Computes `(page, page_size, total_pages)` with safe bounds.
#[must_use]
pub fn normalize_pagination(page: u32, page_size: u32, total: i64) -> (u32, u32, u32) {
    let clamped_size = page_size.clamp(1, 100);
    let safe_total = total.max(0);
    let pages_i64 = if safe_total == 0 {
        1
    } else {
        (safe_total - 1) / i64::from(clamped_size) + 1
    };
    let total_pages = u32::try_from(pages_i64).unwrap_or(u32::MAX);
    let clamped_page = page.max(1);
    (clamped_page, clamped_size, total_pages)
}
