use std::path::{Component as PathComponent, Path, PathBuf};

use crate::abi::{self, TelemetryInitializeV1, TelemetryUtf8Span};

pub const MAX_TOKEN_BYTES: usize = 96;
pub const MAX_PATH_BYTES: usize = 4096;
pub const MAX_ENDPOINT_BYTES: usize = 2048;
pub const MAX_ROUTING_KEY_BYTES: usize = 256;

#[derive(Clone)]
pub struct Config {
    pub component: u32,
    pub application_version: String,
    pub build_id: String,
    pub build_configuration: String,
    pub launch_id: [u8; 16],
    pub parent_launch_id: Option<[u8; 16]>,
    pub storage_directory: PathBuf,
    pub collector_endpoint: Option<String>,
    pub routing_key: Option<String>,
    pub allow_insecure_loopback: bool,
    pub crash_reports_enabled: bool,
    pub performance_snapshots_enabled: bool,
}

impl Config {
    pub unsafe fn parse(value: *const TelemetryInitializeV1) -> Result<Self, u32> {
        if value.is_null() {
            return Err(abi::INVALID_ARGUMENT);
        }
        // SAFETY: The C contract requires a readable, correctly aligned V1 structure.
        let value = unsafe { &*value };
        if value.struct_size < size_of::<TelemetryInitializeV1>() as u32
            || value.abi_version != abi::ABI_V1
            || !abi::valid_component(value.component)
            || value.reserved != 0
        {
            return Err(abi::INVALID_ARGUMENT);
        }
        let crash_reports_enabled = parse_bool(value.crash_reports_enabled)?;
        let performance_snapshots_enabled = parse_bool(value.performance_snapshots_enabled)?;
        let has_parent = parse_bool(value.has_parent_launch_id)?;
        let allow_insecure_loopback = parse_bool(value.allow_insecure_loopback)?;
        // SAFETY: Each borrowed span comes from the caller-owned initialization structure.
        let application_version = unsafe { token(value.application_version, false)? };
        // SAFETY: Each borrowed span comes from the caller-owned initialization structure.
        let build_id = unsafe { token(value.build_id, false)? };
        // SAFETY: Each borrowed span comes from the caller-owned initialization structure.
        let build_configuration = unsafe { token(value.build_configuration, false)? };
        // SAFETY: Each borrowed span comes from the caller-owned initialization structure.
        let storage = unsafe { span(value.storage_directory, MAX_PATH_BYTES, false)? };
        let storage_directory = validate_absolute_storage(storage)?;
        // SAFETY: Each borrowed span comes from the caller-owned initialization structure.
        let endpoint = unsafe { span(value.collector_endpoint, MAX_ENDPOINT_BYTES, true)? };
        let collector_endpoint = validate_endpoint(endpoint, allow_insecure_loopback)?;
        // SAFETY: Each borrowed span comes from the caller-owned initialization structure.
        let routing_key =
            unsafe { token_with_limit(value.routing_key, true, MAX_ROUTING_KEY_BYTES)? };
        let routing_key = (!routing_key.is_empty()).then_some(routing_key);
        if value.launch_id == [0; 16] {
            return Err(abi::INVALID_ARGUMENT);
        }
        if has_parent && value.parent_launch_id == [0; 16] {
            return Err(abi::INVALID_ARGUMENT);
        }
        Ok(Self {
            component: value.component,
            application_version,
            build_id,
            build_configuration,
            launch_id: value.launch_id,
            parent_launch_id: has_parent.then_some(value.parent_launch_id),
            storage_directory,
            collector_endpoint,
            routing_key,
            allow_insecure_loopback,
            crash_reports_enabled,
            performance_snapshots_enabled,
        })
    }
}

fn parse_bool(value: u32) -> Result<bool, u32> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(abi::INVALID_ARGUMENT),
    }
}

unsafe fn span(value: TelemetryUtf8Span, maximum: usize, optional: bool) -> Result<String, u32> {
    let length = value.length as usize;
    if length == 0 {
        return if optional {
            Ok(String::new())
        } else {
            Err(abi::INVALID_ARGUMENT)
        };
    }
    if value.ptr.is_null() || length > maximum {
        return Err(abi::INVALID_ARGUMENT);
    }
    // SAFETY: The caller promises readable memory for the declared span; length is bounded above.
    let bytes = unsafe { std::slice::from_raw_parts(value.ptr, length) };
    let text = std::str::from_utf8(bytes).map_err(|_| abi::INVALID_ARGUMENT)?;
    if text.contains('\0') {
        return Err(abi::INVALID_ARGUMENT);
    }
    Ok(text.to_owned())
}

unsafe fn token(value: TelemetryUtf8Span, optional: bool) -> Result<String, u32> {
    // SAFETY: The caller of this function carries the same readable-span contract.
    unsafe { token_with_limit(value, optional, MAX_TOKEN_BYTES) }
}

unsafe fn token_with_limit(
    value: TelemetryUtf8Span,
    optional: bool,
    maximum: usize,
) -> Result<String, u32> {
    // SAFETY: The caller of this function carries the same readable-span contract.
    let text = unsafe { span(value, maximum, optional)? };
    if !text
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'))
    {
        return Err(abi::INVALID_ARGUMENT);
    }
    Ok(text)
}

fn validate_absolute_storage(value: String) -> Result<PathBuf, u32> {
    let path = Path::new(&value);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, PathComponent::ParentDir | PathComponent::CurDir))
    {
        return Err(abi::INVALID_ARGUMENT);
    }
    Ok(path.to_path_buf())
}

fn validate_endpoint(value: String, allow_insecure_loopback: bool) -> Result<Option<String>, u32> {
    if value.is_empty() {
        return Ok(None);
    }
    if value.starts_with("https://") {
        return Ok(Some(value));
    }
    #[cfg(feature = "developer-http")]
    if allow_insecure_loopback
        && (value.starts_with("http://127.0.0.1:") || value.starts_with("http://[::1]:"))
    {
        return Ok(Some(value));
    }
    let _ = allow_insecure_loopback;
    Err(abi::INVALID_ARGUMENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_must_be_absolute_without_parent_components() {
        assert!(validate_absolute_storage("relative".to_owned()).is_err());
        assert!(validate_absolute_storage("C:\\safe\\..\\escape".to_owned()).is_err());
        #[cfg(unix)]
        assert!(validate_absolute_storage("/safe/root".to_owned()).is_ok());
    }

    #[test]
    fn metadata_rejects_path_looking_values() {
        let bytes = b"C:/project/name";
        let value = TelemetryUtf8Span {
            ptr: bytes.as_ptr(),
            length: bytes.len() as u32,
        };
        // SAFETY: `value` points to the live `bytes` array for the declared length.
        assert_eq!(unsafe { token(value, false) }, Err(abi::INVALID_ARGUMENT));
    }
}
