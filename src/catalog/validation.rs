//! Cross-entry structural and script validation shared by catalog writers and loaders.

use std::collections::HashSet;

use anyhow::{Result, ensure};

use super::RuntimeCatalog;
use crate::models::ScriptItem;

/// Validates unique identities, slugs, and script item invariants across the active catalog.
/// Empty catalogs are permitted for clean cold starts.
///
/// # Errors
/// Returns an error if duplicate/blank IDs, slugs, or invalid script items are found.
pub(super) fn validate(catalog: &RuntimeCatalog) -> Result<()> {
    unique_values(
        catalog.providers.iter().map(|p| p.id.as_str()),
        "provider id",
    )?;
    unique_values(
        catalog.providers.iter().map(|p| p.slug.as_str()),
        "provider slug",
    )?;
    unique_values(catalog.projects.iter().map(|p| p.id.as_str()), "project id")?;
    unique_values(
        catalog.projects.iter().map(|p| p.slug.as_str()),
        "project slug",
    )?;
    unique_values(catalog.routes.iter().map(|r| r.id.as_str()), "route id")?;
    unique_values(catalog.routes.iter().map(|r| r.slug.as_str()), "route slug")?;

    let mut all_model_ids = HashSet::new();
    for provider in &catalog.providers {
        validate_script_items(
            &provider.scripts,
            &format!("provider '{}'", provider.id),
            false,
        )?;
        for model in &provider.models {
            ensure!(
                !model.id.trim().is_empty(),
                "blank provider model id under '{}'",
                provider.id
            );
            ensure!(
                all_model_ids.insert(model.id.as_str()),
                "duplicate provider model id '{}'",
                model.id
            );
            ensure!(
                !model.slug.trim().is_empty(),
                "blank provider model slug under '{}'",
                provider.id
            );
            validate_script_items(
                &model.scripts,
                &format!("model '{}/{}'", provider.id, model.id),
                false,
            )?;
        }
    }

    let mut all_cm_ids = HashSet::new();
    for project in &catalog.projects {
        ensure!(
            !project.api_key.trim().is_empty(),
            "project '{}' must have a non-empty apiKey",
            project.id
        );
        validate_script_items(
            &project.scripts,
            &format!("project '{}'", project.id),
            false,
        )?;
        unique_values(
            project.call_models.iter().map(|m| m.slug.as_str()),
            "project callModel slug",
        )?;
        for cm in &project.call_models {
            ensure!(
                !cm.id.trim().is_empty(),
                "blank callModel id under '{}'",
                project.id
            );
            ensure!(
                all_cm_ids.insert(cm.id.as_str()),
                "duplicate callModel id '{}'",
                cm.id
            );
            ensure!(
                cm.slug.trim() != "*",
                "project '{}' callModel slug '*' is not allowed",
                project.id
            );
            validate_script_items(
                &cm.scripts,
                &format!("callModel '{}/{}'", project.id, cm.id),
                false,
            )?;
        }
    }

    for route in &catalog.routes {
        validate_script_items(&route.scripts, &format!("route '{}'", route.id), false)?;
    }

    Ok(())
}

/// Ensures script slugs (and IDs when `allow_empty_id` is false) inside an entity's `scripts[]` are non-empty and unique.
pub(crate) fn validate_script_items(
    scripts: &[ScriptItem],
    owner: &str,
    allow_empty_id: bool,
) -> Result<()> {
    let mut ids = HashSet::new();
    let mut slugs = HashSet::new();
    for item in scripts {
        let id = item.id.trim();
        if !allow_empty_id || !id.is_empty() {
            ensure!(!id.is_empty(), "blank script id inside {owner}");
            ensure!(ids.insert(id), "duplicate script id '{id}' inside {owner}");
        }
        let slug = item.slug.trim();
        ensure!(!slug.is_empty(), "blank script slug inside {owner}");
        ensure!(
            slugs.insert(slug),
            "duplicate script slug '{slug}' inside {owner}"
        );
    }
    Ok(())
}

/// Rejects blank and duplicate values within one namespace.
fn unique_values<'a>(vals: impl Iterator<Item = &'a str>, kind: &str) -> Result<()> {
    let mut unique = HashSet::new();
    for val in vals {
        let trimmed = val.trim();
        ensure!(!trimmed.is_empty(), "blank {kind}");
        ensure!(unique.insert(trimmed), "duplicate {kind} '{trimmed}'");
    }
    Ok(())
}
