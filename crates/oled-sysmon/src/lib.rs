//! Process and system sampling shared by tasks and the dock's metrics module.
//! Readers (snapshot, cpu, mem, percore; disk, net and cpuinfo for the system pages) and pure maths (table, ema, heat,
//! fmt, ring). No UI, no words.
pub mod cpu;
pub mod cpuinfo;
pub mod disk;
pub mod ema;
pub mod error;
pub mod fmt;
pub mod heat;
pub mod mem;
pub mod net;
pub mod percore;
pub mod ring;
pub mod snapshot;
pub mod table;
pub use error::SysmonError;
pub use snapshot::SnapshotReader;
pub use table::{diff, NameArena, NameId, ProcKey, ProcRow, ProcTable};

/// Bounds-checked little-endian readers for the system structures that disk, net and cpuinfo parse: None past the end.
pub(crate) mod le {
    pub fn u8_at(b: &[u8], at: usize) -> Option<u8> {
        b.get(at).copied()
    }

    pub fn u16_at(b: &[u8], at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
    }

    pub fn u32_at(b: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
    }

    pub fn u64_at(b: &[u8], at: usize) -> Option<u64> {
        Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
    }

    /// A LARGE_INTEGER counter: None when it is negative.
    pub fn count_at(b: &[u8], at: usize) -> Option<u64> {
        u64::try_from(i64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?)).ok()
    }

    /// A NUL-terminated UTF-16 string of at most `units` code units.
    pub fn utf16_at(b: &[u8], at: usize, units: usize) -> Option<String> {
        let raw = b.get(at..at.checked_add(units.checked_mul(2)?)?)?;
        let wide: Vec<u16> =
            raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
        Some(String::from_utf16_lossy(&wide))
    }

    /// The Win32 code inside an HRESULT_FROM_WIN32 error, or the HRESULT itself.
    pub fn win32_of(e: &windows::core::Error) -> u32 {
        let h = e.code().0 as u32;
        if h & 0xFFFF_0000 == 0x8007_0000 {
            h & 0xFFFF
        } else {
            h
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn readers_stop_at_the_end() {
            let b = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
            assert_eq!(u8_at(&b, 8), Some(9));
            assert_eq!(u8_at(&b, 9), None);
            assert_eq!(u16_at(&b, 7), Some(0x0908));
            assert_eq!(u16_at(&b, 8), None);
            assert_eq!(u32_at(&b, 5), Some(0x0908_0706));
            assert_eq!(u32_at(&b, 6), None);
            assert_eq!(u64_at(&b, 1), Some(0x0908_0706_0504_0302));
            assert_eq!(u64_at(&b, 2), None);
            assert_eq!(u32_at(&b, usize::MAX), None);
            assert_eq!(count_at(&(-1i64).to_le_bytes(), 0), None);
            assert_eq!(count_at(&7i64.to_le_bytes(), 0), Some(7));
        }

        #[test]
        fn utf16_stops_at_nul_or_the_limit() {
            let mut b = Vec::new();
            for u in "Wi-Fi".encode_utf16().chain([0, 0x41]) {
                b.extend_from_slice(&u.to_le_bytes());
            }
            assert_eq!(utf16_at(&b, 0, 7).as_deref(), Some("Wi-Fi"));
            assert_eq!(utf16_at(&b, 0, 2).as_deref(), Some("Wi"));
            assert_eq!(utf16_at(&b, 0, 8), None);
        }

        #[test]
        fn win32_codes_come_out_of_hresults() {
            let e = windows::core::Error::from_hresult(windows::core::HRESULT(0x8007_05B4u32 as i32));
            assert_eq!(win32_of(&e), 1460);
            let e = windows::core::Error::from_hresult(windows::core::HRESULT(0xC000_0023u32 as i32));
            assert_eq!(win32_of(&e), 0xC000_0023);
        }
    }
}
