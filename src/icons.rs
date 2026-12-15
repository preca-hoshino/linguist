//! Official `LobeHub` SVG icons embedded in the application binary.

use std::borrow::Cow;
use std::sync::OnceLock;

use serde::Serialize;

use crate::assets::{LobeIcons, SimpleIcons, SvgLogos};

/// Visual variant of an embedded `LobeHub` icon asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IconVariant {
    /// Full-color SVG icon (`*-color.svg`).
    Color,
    /// Monochrome SVG icon (adapted to light/dark theme via CSS invert).
    Mono,
    /// Wide wordmark/text SVG logo (`*-text.svg`).
    Text,
}

/// Metadata entry describing one embedded `LobeHub` SVG icon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IconCatalogItem {
    /// Icon slug (filename without `.svg`), used in `/icons/{slug}.svg` and catalog `icon` fields.
    pub slug: String,
    /// Human-readable display label derived from the base brand name.
    pub name: String,
    /// Shared brand base slug with `-color` / `-text` suffix stripped.
    pub base_name: String,
    /// Visual variant (`color`, `mono`, or `text`).
    pub variant: IconVariant,
}

/// Returns the cached catalog of all embedded `LobeHub` icons sorted by slug.
#[must_use]
pub fn list_lobe_icons() -> &'static [IconCatalogItem] {
    static CATALOG: OnceLock<Vec<IconCatalogItem>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut items: Vec<IconCatalogItem> = LobeIcons::iter()
            .filter_map(|name| {
                let slug = name.strip_suffix(".svg")?.to_string();
                let (base_name, variant) = if let Some(base) = slug.strip_suffix("-color") {
                    (base.to_string(), IconVariant::Color)
                } else if let Some(base) = slug.strip_suffix("-text") {
                    (base.to_string(), IconVariant::Text)
                } else {
                    (slug.clone(), IconVariant::Mono)
                };
                let display_name = format_icon_display_name(&base_name);
                Some(IconCatalogItem {
                    slug,
                    name: display_name,
                    base_name,
                    variant,
                })
            })
            .collect();
        items.sort_by(|a, b| a.slug.cmp(&b.slug));
        items
    })
}

/// Returns embedded icons for an explicitly prefixed additional pack.
#[must_use]
pub fn list_pack_icons(pack: &str) -> Vec<IconCatalogItem> {
    let names = match pack {
        "simpleicons" => SimpleIcons::iter().collect::<Vec<_>>(),
        "svglogos" => SvgLogos::iter().collect::<Vec<_>>(),
        _ => return Vec::new(),
    };
    let mut items: Vec<_> = names
        .into_iter()
        .filter_map(|name| {
            let base = name.strip_suffix(".svg")?;
            Some(IconCatalogItem {
                slug: format!("{pack}:{base}"),
                name: format_icon_display_name(base),
                base_name: base.to_owned(),
                variant: if pack == "simpleicons" {
                    IconVariant::Mono
                } else {
                    IconVariant::Color
                },
            })
        })
        .collect();
    items.sort_by(|a, b| a.slug.cmp(&b.slug));
    items
}

/// Formats a kebab/snake-case icon base slug into a readable title label.
fn format_icon_display_name(base_name: &str) -> String {
    base_name
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut word = first.to_uppercase().to_string();
                    word.push_str(chars.as_str());
                    word
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Resolves an embedded SVG by slug, falling back to its monochrome icon when available.
#[must_use]
pub fn resolve_icon_svg(raw_name: &str) -> Option<Cow<'static, [u8]>> {
    let (pack, name) = raw_name.split_once(':').unwrap_or(("lobehub", raw_name));
    let slug = sanitize_icon_slug(name)?;
    let path = format!("{slug}.svg");
    match pack {
        "simpleicons" => return SimpleIcons::get(&path).map(|icon| icon.data),
        "svglogos" => return SvgLogos::get(&path).map(|icon| icon.data),
        "lobehub" => {}
        _ => return None,
    }
    let icon = LobeIcons::get(&path).or_else(|| {
        slug.strip_suffix("-color")
            .and_then(|base| LobeIcons::get(&format!("{base}.svg")))
    })?;
    Some(icon.data)
}

/// Validates and normalizes an icon slug to prevent path traversal.
#[must_use]
pub fn sanitize_icon_slug(raw_name: &str) -> Option<String> {
    let stripped = raw_name
        .trim()
        .strip_suffix(".svg")
        .unwrap_or(raw_name.trim());
    if stripped.is_empty()
        || stripped.contains("..")
        || stripped.contains('/')
        || stripped.contains('\\')
    {
        return None;
    }
    if !stripped
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(stripped.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_packs_resolve_without_cross_pack_fallback() {
        assert!(resolve_icon_svg("lobehub:deepseek-color.svg").is_some());
        assert!(resolve_icon_svg("simpleicons:cloudflare.svg").is_some());
        assert!(resolve_icon_svg("svglogos:cloudflare-icon.svg").is_some());
        assert!(resolve_icon_svg("unknown:cloudflare.svg").is_none());
        assert!(resolve_icon_svg("svglogos:../cloudflare.svg").is_none());
        assert!(
            list_pack_icons("simpleicons")
                .iter()
                .any(|i| i.slug == "simpleicons:cloudflare")
        );
    }

    #[test]
    fn slug_sanitization_rejects_traversal() {
        assert_eq!(
            sanitize_icon_slug("deepseek-color.svg"),
            Some("deepseek-color".to_string())
        );
        assert_eq!(sanitize_icon_slug("../secret"), None);
        assert_eq!(sanitize_icon_slug("a/b"), None);
        assert_eq!(sanitize_icon_slug(""), None);
    }

    #[test]
    fn bundled_svg_resolution_handles_common_icons_and_unknown_slugs() {
        for slug in ["deepseek-color", "doubao-color", "lobehub"] {
            let svg = resolve_icon_svg(&format!("{slug}.svg"));
            assert!(
                svg.is_some_and(|bytes| bytes.starts_with(b"<svg")),
                "{slug}"
            );
        }
        assert!(resolve_icon_svg("unknown-model-icon").is_none());
    }

    #[test]
    fn every_bundled_icon_is_a_valid_embedded_svg() {
        let icon_names: Vec<_> = LobeIcons::iter().collect();
        assert_eq!(icon_names.len(), 997);

        for icon_name in icon_names {
            assert!(icon_name.ends_with(".svg"), "unexpected asset: {icon_name}");
            assert!(
                LobeIcons::get(&icon_name).is_some_and(|icon| icon.data.starts_with(b"<svg")),
                "icon is missing or invalid in the embedded asset pack: {icon_name}"
            );
        }
    }

    #[test]
    fn missing_color_icon_falls_back_to_its_bundled_monochrome_icon() {
        assert_eq!(
            resolve_icon_svg("xiaomimimo-color.svg"),
            resolve_icon_svg("xiaomimimo.svg")
        );
    }

    #[test]
    fn icon_catalog_lists_all_bundled_icons_with_variants() {
        let items = list_lobe_icons();
        assert_eq!(items.len(), 997);
        assert!(
            items
                .iter()
                .any(|item| item.slug == "deepseek-color" && item.variant == IconVariant::Color)
        );
        assert!(
            items
                .iter()
                .any(|item| item.slug == "openai" && item.variant == IconVariant::Mono)
        );
        assert!(
            items
                .iter()
                .any(|item| item.slug == "openai-text" && item.variant == IconVariant::Text)
        );
    }
}
