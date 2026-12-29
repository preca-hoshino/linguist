//! Validated, immutable user-uploaded catalog icons.

use std::io::Cursor;

use axum::http::StatusCode;
use image::{GenericImageView, ImageFormat, ImageReader, Limits};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::service::api_error::ApiError;

/// Maximum encoded icon size accepted and stored.
pub(crate) const MAX_ICON_BYTES: usize = 65_536;

/// Validates the custom icon identifier shared by writes and reads.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Decodes and re-encodes a small static WebP, stripping metadata and extra frames.
fn sanitize_webp(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), ApiError> {
    let invalid = || {
        ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_icon",
            "Expected a valid WebP image no larger than 128 × 128 pixels",
        )
    };
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return Err(invalid());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::WebP);
    let mut limits = Limits::default();
    limits.max_image_width = Some(128);
    limits.max_image_height = Some(128);
    limits.max_alloc = Some(1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| invalid())?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err(invalid());
    }
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, ImageFormat::WebP)
        .map_err(|_| invalid())?;
    let encoded = output.into_inner();
    if encoded.len() > MAX_ICON_BYTES {
        return Err(invalid());
    }
    Ok((encoded, width, height))
}

/// Stores a new custom icon without replacing an existing ID.
pub(crate) async fn create(pool: &PgPool, id: &str, bytes: &[u8]) -> Result<(), ApiError> {
    if !valid_id(id) {
        return Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_icon_id",
            "Icon ID must contain lowercase letters, numbers and single hyphens",
        )
        .with_param("id")
        .with_detail(
            crate::service::api_error::ErrorDetail::new("invalid_format")
                .with_field("id")
                .with_message("expected lowercase letters, numbers and single hyphens"),
        ));
    }
    let (data, width, height) = sanitize_webp(bytes)?;
    let result = sqlx::query("INSERT INTO catalog_custom_icons (id, content, width, height) VALUES ($1, $2, $3, $4) ON CONFLICT (id) DO NOTHING")
        .bind(id)
        .bind(data)
        .bind(i32::try_from(width).unwrap_or(128))
        .bind(i32::try_from(height).unwrap_or(128))
        .execute(pool)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "custom icon insert failed");
            ApiError::with_message(
                StatusCode::INTERNAL_SERVER_ERROR,
                "database_error",
                "Internal server error",
            )
        })?;
    if result.rows_affected() == 0 {
        return Err(ApiError::with_message(
            StatusCode::CONFLICT,
            "icon_exists",
            "Icon ID already exists",
        ));
    }
    Ok(())
}

/// Adds the custom pack to the icon catalog without including image bytes.
pub(crate) async fn catalog(pool: Option<&PgPool>) -> Result<Value, ApiError> {
    let mut result = crate::service::catalog::query_catalog_icons_value();
    let ids: Vec<String> = if let Some(pool) = pool {
        sqlx::query_scalar("SELECT id FROM catalog_custom_icons ORDER BY id")
            .fetch_all(pool)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "custom icon catalog query failed");
                ApiError::with_message(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database_error",
                    "Internal server error",
                )
            })?
    } else {
        Vec::new()
    };
    let icons: Vec<Value> = ids.iter().map(|id| json!({"slug": format!("custom:{id}"), "name": id, "baseName": id, "variant": "color"})).collect();
    if let Some(packs) = result.get_mut("packs").and_then(Value::as_array_mut) {
        packs.push(json!({"id": "custom", "label": "Custom", "icons": icons}));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_id_rejects_paths_and_noncanonical_names() {
        assert!(valid_id("my-provider-2"));
        for id in ["", "../secret", "UPPER", "-bad", "bad-", "a--b", "a_b"] {
            assert!(!valid_id(id), "{id}");
        }
        assert!(!valid_id(&"a".repeat(65)));
    }

    #[test]
    fn valid_webp_is_reencoded_and_keeps_dimensions() {
        let mut output = Cursor::new(Vec::new());
        let image = image::DynamicImage::new_rgba8(12, 8);
        assert!(image.write_to(&mut output, ImageFormat::WebP).is_ok());
        let result = sanitize_webp(&output.into_inner());
        assert!(result.is_ok());
        if let Ok((encoded, width, height)) = result {
            assert_eq!((width, height), (12, 8));
            assert!(encoded.starts_with(b"RIFF"));
            assert_eq!(&encoded[8..12], b"WEBP");
        }
    }

    #[test]
    fn rejects_invalid_and_oversized_images() {
        assert!(sanitize_webp(b"<svg onload='alert(1)'>").is_err());
        assert!(sanitize_webp(&vec![0; MAX_ICON_BYTES + 1]).is_err());
        let mut output = Cursor::new(Vec::new());
        let image = image::DynamicImage::new_rgba8(129, 2);
        assert!(image.write_to(&mut output, ImageFormat::WebP).is_ok());
        assert!(sanitize_webp(&output.into_inner()).is_err());
    }
}
