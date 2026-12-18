//! PARAM.SFO parser (PS3 system information file).
//!
//! Layout (all integers little-endian; observed in the GTA IV PS3 disc and
//! documented on psdevwiki):
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0x00 | 4 | magic `\0PSF` (bytes `00 50 53 46`) |
//! | 0x04 | 4 | version (`0x00000101`) |
//! | 0x08 | 4 | key table start |
//! | 0x0C | 4 | data table start |
//! | 0x10 | 4 | entry count |
//! | 0x14 | 16 * count | entries: key offset u16, format u16, length u32, max length u32, data offset u32 |
//!
//! Formats: `0x0204` = UTF-8 string (NUL-terminated; length includes the NUL),
//! `0x0404` = 32-bit unsigned integer.

use crate::{Error, Result};

pub const FORMAT_UTF8: u16 = 0x0204;
pub const FORMAT_U32: u16 = 0x0404;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SfoValue {
    Utf8(String),
    U32(u32),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone)]
pub struct SfoEntry {
    pub key: String,
    pub format: u16,
    pub len: u32,
    pub max_len: u32,
    pub data_offset: u32,
    pub value: SfoValue,
}

#[derive(Debug, Clone)]
pub struct ParamSfo {
    pub version: u32,
    pub entries: Vec<SfoEntry>,
}

fn le16(b: &[u8], o: usize) -> Result<u16> {
    let s = b.get(o..o + 2).ok_or_else(|| {
        Error::Format(format!(
            "PARAM.SFO truncated: need 2 bytes at {o:#x}, have {:#x}",
            b.len()
        ))
    })?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn le32(b: &[u8], o: usize) -> Result<u32> {
    let s = b.get(o..o + 4).ok_or_else(|| {
        Error::Format(format!(
            "PARAM.SFO truncated: need 4 bytes at {o:#x}, have {:#x}",
            b.len()
        ))
    })?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

impl ParamSfo {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 20 {
            return Err(Error::Format(format!(
                "PARAM.SFO truncated: {} bytes, need at least 20",
                data.len()
            )));
        }
        if &data[0..4] != b"\0PSF" {
            return Err(Error::Format(format!(
                "not a PARAM.SFO: magic {:02x?} (expected 00 50 53 46)",
                &data[0..4]
            )));
        }
        let version = le32(data, 4)?;
        let key_start = le32(data, 8)? as usize;
        let data_start = le32(data, 12)? as usize;
        let count = le32(data, 16)? as usize;
        let table_end = count
            .checked_mul(16)
            .and_then(|n| n.checked_add(20))
            .ok_or_else(|| Error::Format("PARAM.SFO entry table size overflow".into()))?;
        if table_end > data.len() {
            return Err(Error::Format(format!(
                "PARAM.SFO entry table ({count} entries) ends at {table_end:#x}, past end of file ({:#x} bytes)",
                data.len()
            )));
        }
        if key_start > data.len() || data_start > data.len() {
            return Err(Error::Format(format!(
                "PARAM.SFO key/data table starts past end of file (key_start {key_start:#x}, data_start {data_start:#x}, file {:#x})",
                data.len()
            )));
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let e = 20 + i * 16;
            let key_off = le16(data, e)? as usize;
            let format = le16(data, e + 2)?;
            let len = le32(data, e + 4)?;
            let max_len = le32(data, e + 8)?;
            let data_off = le32(data, e + 12)?;
            let ks = key_start
                .checked_add(key_off)
                .ok_or_else(|| Error::Format("PARAM.SFO key offset overflow".into()))?;
            if ks >= data.len() {
                return Err(Error::Format(format!(
                    "PARAM.SFO entry {i}: key offset {ks:#x} past end of file"
                )));
            }
            let klen = data[ks..]
                .iter()
                .position(|&c| c == 0)
                .ok_or_else(|| Error::Format(format!("PARAM.SFO entry {i}: key is not NUL-terminated")))?;
            let key = String::from_utf8(data[ks..ks + klen].to_vec())
                .map_err(|_| Error::Format(format!("PARAM.SFO entry {i}: key is not valid UTF-8")))?;
            let ds = data_start
                .checked_add(data_off as usize)
                .ok_or_else(|| Error::Format("PARAM.SFO data offset overflow".into()))?;
            let dlen = len as usize;
            let dend = ds
                .checked_add(dlen)
                .ok_or_else(|| Error::Format("PARAM.SFO data length overflow".into()))?;
            let raw = data.get(ds..dend).ok_or_else(|| {
                Error::Format(format!(
                    "PARAM.SFO entry {i} ({key}): data {ds:#x}..+{dlen:#x} past end of file ({:#x})",
                    data.len()
                ))
            })?;
            let value = match format {
                FORMAT_UTF8 => {
                    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
                    let s = std::str::from_utf8(&raw[..end]).map_err(|_| {
                        Error::Format(format!("PARAM.SFO entry {i} ({key}): string is not valid UTF-8"))
                    })?;
                    SfoValue::Utf8(s.to_string())
                }
                FORMAT_U32 => {
                    if raw.len() < 4 {
                        return Err(Error::Format(format!(
                            "PARAM.SFO entry {i} ({key}): u32 value is {} bytes",
                            raw.len()
                        )));
                    }
                    SfoValue::U32(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
                }
                _ => SfoValue::Bytes(raw.to_vec()),
            };
            entries.push(SfoEntry {
                key,
                format,
                len,
                max_len,
                data_offset: data_off,
                value,
            });
        }
        Ok(ParamSfo { version, entries })
    }

    pub fn get(&self, key: &str) -> Option<&SfoEntry> {
        self.entries.iter().find(|e| e.key == key)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        match &self.get(key)?.value {
            SfoValue::Utf8(s) => Some(s),
            _ => None,
        }
    }

    pub fn get_u32(&self, key: &str) -> Option<u32> {
        match &self.get(key)?.value {
            SfoValue::U32(v) => Some(*v),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_sfo(entries: &[(&str, u16, Vec<u8>)]) -> Vec<u8> {
        let mut key_table = Vec::new();
        let mut data_table = Vec::new();
        let mut index = Vec::new();
        for (key, format, value) in entries {
            let key_off = key_table.len() as u16;
            key_table.extend_from_slice(key.as_bytes());
            key_table.push(0);
            while data_table.len() % 4 != 0 {
                data_table.push(0);
            }
            let data_off = data_table.len() as u32;
            let len = value.len() as u32;
            data_table.extend_from_slice(value);
            while data_table.len() % 4 != 0 {
                data_table.push(0);
            }
            let max_len = data_table.len() as u32 - data_off;
            index.extend_from_slice(&key_off.to_le_bytes());
            index.extend_from_slice(&format.to_le_bytes());
            index.extend_from_slice(&len.to_le_bytes());
            index.extend_from_slice(&max_len.to_le_bytes());
            index.extend_from_slice(&data_off.to_le_bytes());
        }
        let key_start = 20 + index.len();
        let data_start = key_start + key_table.len();
        let mut out = Vec::new();
        out.extend_from_slice(b"\0PSF");
        out.extend_from_slice(&0x0000_0101u32.to_le_bytes());
        out.extend_from_slice(&(key_start as u32).to_le_bytes());
        out.extend_from_slice(&(data_start as u32).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        out.extend_from_slice(&index);
        out.extend_from_slice(&key_table);
        out.extend_from_slice(&data_table);
        out
    }

    #[test]
    fn parses_string_and_u32_entries() {
        let mut title = b"Test Game\0".to_vec();
        title.resize(20, 0);
        let bytes = build_sfo(&[
            ("BOOTABLE", FORMAT_U32, 1u32.to_le_bytes().to_vec()),
            ("TITLE", FORMAT_UTF8, title),
            ("TITLE_ID", FORMAT_UTF8, b"BLUS99999\0".to_vec()),
        ]);
        let sfo = ParamSfo::parse(&bytes).unwrap();
        assert_eq!(sfo.version, 0x0000_0101);
        assert_eq!(sfo.entries.len(), 3);
        assert_eq!(sfo.get_u32("BOOTABLE"), Some(1));
        assert_eq!(sfo.get_str("TITLE"), Some("Test Game"));
        assert_eq!(sfo.get_str("TITLE_ID"), Some("BLUS99999"));
        assert_eq!(sfo.get_str("BOOTABLE"), None);
        assert_eq!(sfo.get_u32("TITLE"), None);
    }

    #[test]
    fn rejects_bad_magic_and_truncation() {
        let mut bytes = build_sfo(&[("TITLE", FORMAT_UTF8, b"X\0".to_vec())]);
        bytes[0] = b'X';
        assert!(ParamSfo::parse(&bytes).is_err());
        let bytes = build_sfo(&[("TITLE", FORMAT_UTF8, b"X\0".to_vec())]);
        assert!(ParamSfo::parse(&bytes[..10]).is_err());
        // The last byte is alignment padding; cutting into the value must fail.
        assert!(ParamSfo::parse(&bytes[..bytes.len() - 3]).is_err());
    }

    #[test]
    fn rejects_entry_count_past_end() {
        let mut bytes = build_sfo(&[("TITLE", FORMAT_UTF8, b"X\0".to_vec())]);
        bytes[16..20].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        assert!(ParamSfo::parse(&bytes).is_err());
    }
}
