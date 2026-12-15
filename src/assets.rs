//! Compile-time embedded frontend and icon assets.

/// Inner module containing `RustEmbed` derives so generated items do not violate strict crate lints.
#[allow(
    missing_docs,
    clippy::all,
    clippy::pedantic,
    clippy::missing_docs_in_private_items
)]
mod embedded {
    use rust_embed::RustEmbed;

    /// Embedded production React frontend bundle.
    #[derive(RustEmbed)]
    #[folder = "frontend/dist"]
    pub(crate) struct FrontendDist;

    /// Official LobeHub SVG icon assets bundled with the executable.
    #[derive(RustEmbed)]
    #[folder = "icons/lobe"]
    #[include = "*.svg"]
    pub(crate) struct LobeIcons;

    /// Curated Simple Icons brand assets.
    #[derive(RustEmbed)]
    #[folder = "icons/simpleicons"]
    #[include = "*.svg"]
    pub(crate) struct SimpleIcons;

    /// Curated SVG Logos brand assets.
    #[derive(RustEmbed)]
    #[folder = "icons/svglogos"]
    #[include = "*.svg"]
    pub(crate) struct SvgLogos;
}

pub(crate) use embedded::{FrontendDist, LobeIcons, SimpleIcons, SvgLogos};
