//! Security submodule — URL validation and filename sanitation.

pub mod filename;
pub mod url;

pub use filename::{
    build_download_filename, ensure_inside, ensure_unique, safe_join, sanitize_component,
};
pub use url::{extract_url_from_text, is_direct_media_url, normalize_url, MAX_URL_LEN};
