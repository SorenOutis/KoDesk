use std::path::{Path, PathBuf};

/// Validate that a user-provided folder path exists and is a directory (no traversal/arbitrary execution).
pub fn validate_directory_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Path cannot be empty.".to_string());
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return Err("Path must be absolute.".to_string());
    }
    if !path.exists() {
        return Err(format!("Path does not exist: {}", trimmed));
    }
    if !path.is_dir() {
        return Err(format!("Path is not a directory: {}", trimmed));
    }
    path.canonicalize().map_err(|e| e.to_string())
}

/// Validate a safe identifier (alphanumeric, dash, underscore).
pub fn validate_identifier(id: &str) -> Result<&str, String> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 80 {
        return Err("Invalid identifier length.".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Identifier contains invalid characters.".to_string());
    }
    Ok(trimmed)
}
