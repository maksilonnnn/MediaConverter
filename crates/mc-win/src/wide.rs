//! UTF-16 / UTF-8 helpers for Win32 and registry APIs.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};

/// Encodes an `OsStr` as UTF-16 code units without a terminating NUL.
pub fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().collect()
}

/// Encodes an `OsStr` as NUL-terminated UTF-16.
pub fn to_wide_null(s: &OsStr) -> Vec<u16> {
    let mut units = to_wide(s);
    units.push(0);
    units
}

/// Encodes a `str` as NUL-terminated UTF-16.
pub fn str_to_wide_null(s: &str) -> Vec<u16> {
    let mut units: Vec<u16> = s.encode_utf16().collect();
    units.push(0);
    units
}

/// Decodes UTF-16 units into an `OsString`, stopping at the first NUL unit.
pub fn from_wide(units: &[u16]) -> OsString {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    OsString::from_wide(&units[..end])
}

/// Decodes UTF-16 units into a lossy `String`, stopping at the first NUL unit.
pub fn from_wide_string(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Serializes a string as `REG_SZ` bytes: UTF-16LE plus a terminating NUL unit.
pub fn reg_sz_bytes(s: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((s.len() + 1) * 2);
    for unit in s.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes
}

/// Parses `REG_SZ` bytes (UTF-16LE, optional trailing NUL) into a `String`.
pub fn reg_sz_from_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let mut units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16(&units).ok()
}

/// Reads a NUL-terminated UTF-16 buffer (as returned by Win32 APIs) into a `String`.
/// If no NUL is present within `units`, decodes the whole slice.
pub fn from_wide_nul_terminated(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_roundtrip_with_cyrillic() {
        let s = "Конвертировать — file (1).mp4";
        let mut units = str_to_wide_null(s);
        assert_eq!(*units.last().unwrap(), 0);
        units.push(0x1234); // anything after NUL is ignored
        assert_eq!(from_wide_string(&units), s);
        let os = from_wide(&units);
        assert_eq!(os.to_string_lossy(), s);
    }

    #[test]
    fn reg_sz_roundtrip() {
        let s = "C:\\Users\\Пользователь\\MediaConverter.exe";
        let bytes = reg_sz_bytes(s);
        assert_eq!(bytes.len() % 2, 0);
        assert_eq!(bytes[bytes.len() - 2..], [0, 0]);
        assert_eq!(reg_sz_from_bytes(&bytes).as_deref(), Some(s));
        assert_eq!(reg_sz_from_bytes(&bytes[..bytes.len() - 2]).as_deref(), Some(s));
        // Multiple trailing NULs are tolerated.
        let mut extra = bytes.clone();
        extra.extend_from_slice(&[0, 0]);
        assert_eq!(reg_sz_from_bytes(&extra).as_deref(), Some(s));
        assert!(reg_sz_from_bytes(&[1, 2, 3]).is_none());
    }

    #[test]
    fn empty_reg_sz() {
        assert_eq!(reg_sz_from_bytes(&reg_sz_bytes("")).as_deref(), Some(""));
        assert_eq!(from_wide_string(&[0, b'a' as u16]), "");
    }
}
