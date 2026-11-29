//! Network adapters: received and sent bytes per second from the interface table (GetIfTable2), link speed, Wi-Fi or
//! Ethernet, connected or not, name and description; the IP addresses of one adapter only on demand
//! ([`adapter_addresses`], for the adapter page; nothing here logs them or reads them during [`NetState::read`]).
//!
//! Listed: every physical adapter (hardware with a connector), connected or not; a virtual adapter only while it is
//! connected and carries IP (so the system's hidden miniports stay out); never loopback, filter layers, ghosts or the
//! system's transition tunnels.
use crate::disk::MAX_GAP_MS;
use crate::le::{u32_at, u64_at, u8_at, utf16_at};
use crate::SysmonError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

// MIB_IF_ROW2, 64-bit Windows. The physical addresses are never read.
pub const IF_ROW2_LEN: usize = 1352;
const O_LUID: usize = 0;
const O_INDEX: usize = 8;
const O_ALIAS: usize = 28;
const O_DESCRIPTION: usize = 542;
const STRING_UNITS: usize = 257;
const O_TYPE: usize = 1128;
const O_TUNNEL_TYPE: usize = 1132;
const O_PHYSICAL_MEDIUM: usize = 1140;
const O_FLAGS: usize = 1152;
const O_OPER_STATUS: usize = 1156;
const O_ADMIN_STATUS: usize = 1160;
const O_MEDIA_CONNECT: usize = 1164;
const O_TX_LINK: usize = 1192;
const O_RX_LINK: usize = 1200;
const O_IN_OCTETS: usize = 1208;
const O_OUT_OCTETS: usize = 1280;

// InterfaceAndOperStatusFlags bits.
pub const FLAG_HARDWARE: u8 = 0x01;
pub const FLAG_FILTER: u8 = 0x02;
pub const FLAG_CONNECTOR: u8 = 0x04;

pub const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
pub const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
pub const IF_TYPE_IEEE80211: u32 = 71;
pub const IF_TYPE_TUNNEL: u32 = 131;
pub const IF_TYPE_WWANPP: u32 = 243;
pub const IF_TYPE_WWANPP2: u32 = 244;
/// The system's transition tunnels (6to4, ISATAP, Teredo, IP-HTTPS): never listed.
pub const TRANSITION_TUNNELS: [u32; 4] = [11, 13, 14, 15];
const MEDIUM_WIRELESS_LAN: u32 = 1;
const MEDIUM_WIRELESS_WAN: u32 = 8;
const MEDIUM_NATIVE_802_11: u32 = 9;
const MEDIUM_BLUETOOTH: u32 = 10;
const OPER_UP: u32 = 1;
const OPER_NOT_PRESENT: u32 = 6;
const ADMIN_UP: u32 = 1;
const MEDIA_DISCONNECTED: u32 = 2;

/// Rows of an interface table above this many are not read.
pub const MAX_ROWS: usize = 4096;

/// The fields of one MIB_IF_ROW2 the reader uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfRow {
    pub luid: u64,
    pub index: u32,
    pub alias: String,
    pub description: String,
    pub if_type: u32,
    pub tunnel_type: u32,
    pub physical_medium: u32,
    pub flags: u8,
    pub oper_status: u32,
    pub admin_status: u32,
    pub media_connect: u32,
    pub tx_link_bits_per_s: u64,
    pub rx_link_bits_per_s: u64,
    pub in_octets: u64,
    pub out_octets: u64,
}

/// MIB_IF_ROW2: None when the bytes are short.
pub fn parse_if_row(b: &[u8]) -> Option<IfRow> {
    if b.len() < IF_ROW2_LEN {
        return None;
    }
    Some(IfRow {
        luid: u64_at(b, O_LUID)?,
        index: u32_at(b, O_INDEX)?,
        alias: utf16_at(b, O_ALIAS, STRING_UNITS)?,
        description: utf16_at(b, O_DESCRIPTION, STRING_UNITS)?,
        if_type: u32_at(b, O_TYPE)?,
        tunnel_type: u32_at(b, O_TUNNEL_TYPE)?,
        physical_medium: u32_at(b, O_PHYSICAL_MEDIUM)?,
        flags: u8_at(b, O_FLAGS)?,
        oper_status: u32_at(b, O_OPER_STATUS)?,
        admin_status: u32_at(b, O_ADMIN_STATUS)?,
        media_connect: u32_at(b, O_MEDIA_CONNECT)?,
        tx_link_bits_per_s: u64_at(b, O_TX_LINK)?,
        rx_link_bits_per_s: u64_at(b, O_RX_LINK)?,
        in_octets: u64_at(b, O_IN_OCTETS)?,
        out_octets: u64_at(b, O_OUT_OCTETS)?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterKind {
    Ethernet,
    WiFi,
    Mobile,
    Bluetooth,
    Other,
}

impl IfRow {
    pub fn kind(&self) -> AdapterKind {
        match (self.physical_medium, self.if_type) {
            (MEDIUM_BLUETOOTH, _) => AdapterKind::Bluetooth,
            (MEDIUM_NATIVE_802_11 | MEDIUM_WIRELESS_LAN, _) | (_, IF_TYPE_IEEE80211) => AdapterKind::WiFi,
            (MEDIUM_WIRELESS_WAN, _) | (_, IF_TYPE_WWANPP | IF_TYPE_WWANPP2) => AdapterKind::Mobile,
            (_, IF_TYPE_ETHERNET_CSMACD) => AdapterKind::Ethernet,
            _ => AdapterKind::Other,
        }
    }

    /// A hardware adapter with a connector.
    pub fn physical(&self) -> bool {
        self.flags & (FLAG_HARDWARE | FLAG_CONNECTOR) == FLAG_HARDWARE | FLAG_CONNECTOR
    }

    /// Up and not reporting its medium disconnected.
    pub fn connected(&self) -> bool {
        self.oper_status == OPER_UP && self.media_connect != MEDIA_DISCONNECTED
    }

    /// Whether the adapter list shows this row: physical adapters always (when enabled), virtual ones only while
    /// connected and bound to IP (`bound`: the row has an IP interface); loopback, filter layers, rows not present and
    /// transition tunnels never.
    pub fn listed(&self, bound: bool) -> bool {
        if self.flags & FLAG_FILTER != 0
            || self.if_type == IF_TYPE_SOFTWARE_LOOPBACK
            || self.oper_status == OPER_NOT_PRESENT
            || (self.if_type == IF_TYPE_TUNNEL && TRANSITION_TUNNELS.contains(&self.tunnel_type))
        {
            return false;
        }
        if self.physical() {
            self.connected() || self.admin_status == ADMIN_UP
        } else {
            self.connected() && bound
        }
    }
}

/// The step of an octet counter between two reads. A step back from a value that fits in 32 bits is taken as a
/// 32-bit wrap (some drivers keep 32-bit counters) when the wrapped step is at most 2^31; any other step back is a
/// reset and gives None, so no rate is invented.
pub fn counter_delta(prev: u64, now: u64) -> Option<u64> {
    if now >= prev {
        return Some(now - prev);
    }
    if prev <= u64::from(u32::MAX) {
        let wrapped = (1u64 << 32) - prev + now;
        return (wrapped <= 1u64 << 31).then_some(wrapped);
    }
    None
}

/// What changed between two reads of one adapter, in bytes per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetRates {
    pub received_bytes_per_s: f64,
    pub sent_bytes_per_s: f64,
}

/// One adapter as a read reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    /// The interface LUID: stable while the adapter exists, the key for [`adapter_addresses`].
    pub id: u64,
    pub index: u32,
    /// The connection name ("Wi-Fi", "Ethernet 2").
    pub name: String,
    /// The adapter's description (its model).
    pub description: String,
    pub kind: AdapterKind,
    pub physical: bool,
    pub connected: bool,
    /// None when the system gives 0 or an unknown value.
    pub link_tx_bits_per_s: Option<u64>,
    pub link_rx_bits_per_s: Option<u64>,
    /// None on the first read after the adapter appears and after a counter reset.
    pub rates: Option<NetRates>,
}

fn link(v: u64) -> Option<u64> {
    (v != 0 && v != u64::MAX).then_some(v)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetReport {
    /// False when the interface table could not be read (then no adapters).
    pub available: bool,
    /// Connected first, then in interface-index order.
    pub adapters: Vec<Adapter>,
}

impl NetReport {
    /// Received by all connected adapters with rates.
    pub fn received_bytes_per_s(&self) -> Option<f64> {
        self.connected_rates().map(|r| r.received_bytes_per_s).reduce(|a, b| a + b)
    }

    /// Sent by all connected adapters with rates.
    pub fn sent_bytes_per_s(&self) -> Option<f64> {
        self.connected_rates().map(|r| r.sent_bytes_per_s).reduce(|a, b| a + b)
    }

    fn connected_rates(&self) -> impl Iterator<Item = NetRates> + '_ {
        self.adapters.iter().filter(|a| a.connected).filter_map(|a| a.rates)
    }
}

/// The unicast addresses of one adapter. Its Debug output gives the counts only, so a log line cannot carry them.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AdapterAddresses {
    pub ipv4: Vec<Ipv4Addr>,
    /// Global and unique-local addresses first, link-local ones after.
    pub ipv6: Vec<Ipv6Addr>,
}

impl AdapterAddresses {
    pub fn from_ips(ips: impl IntoIterator<Item = IpAddr>) -> AdapterAddresses {
        let mut out = AdapterAddresses::default();
        for ip in ips {
            match ip {
                IpAddr::V4(a) if !out.ipv4.contains(&a) => out.ipv4.push(a),
                IpAddr::V6(a) if !out.ipv6.contains(&a) => out.ipv6.push(a),
                _ => {}
            }
        }
        out.ipv6.sort_by_key(|a| (a.segments()[0] & 0xFFC0) == 0xFE80);
        out
    }
}

impl std::fmt::Debug for AdapterAddresses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AdapterAddresses {{ ipv4: {} hidden, ipv6: {} hidden }}", self.ipv4.len(), self.ipv6.len())
    }
}

/// A SOCKADDR_IN or SOCKADDR_IN6.
pub fn parse_sockaddr(b: &[u8]) -> Option<IpAddr> {
    match crate::le::u16_at(b, 0)? {
        2 => {
            let a: [u8; 4] = b.get(4..8)?.try_into().ok()?;
            Some(IpAddr::V4(Ipv4Addr::from(a)))
        }
        23 => {
            let a: [u8; 16] = b.get(8..24)?.try_into().ok()?;
            Some(IpAddr::V6(Ipv6Addr::from(a)))
        }
        _ => None,
    }
}

/// The system calls behind the adapter reader, so tests can play a recorded machine.
pub trait NetOs {
    /// The rows of GetIfTable2 copied into out, IF_ROW2_LEN bytes each; returns the number of rows.
    fn if_table(&mut self, out: &mut Vec<u8>) -> Result<usize, SysmonError>;
    /// The LUIDs of the interfaces with an IPv4 or IPv6 interface (GetIpInterfaceTable), into out.
    fn ip_interfaces(&mut self, out: &mut Vec<u64>) -> Result<(), SysmonError>;
    /// A monotonic clock in milliseconds.
    fn now_ms(&mut self) -> u64;
    /// The unicast addresses of the adapter with this LUID (GetAdaptersAddresses); asked only on demand.
    fn addresses(&mut self, luid: u64) -> Result<Vec<IpAddr>, SysmonError>;
}

#[derive(Clone, Copy, Debug)]
struct Prev {
    luid: u64,
    rx: u64,
    tx: u64,
    at_ms: u64,
}

/// The adapter reader's state: the last counters of each listed adapter.
pub struct NetState<O: NetOs = WinNet> {
    os: O,
    rows: Vec<u8>,
    bound: Vec<u64>,
    prev: Vec<Prev>,
}

impl NetState<WinNet> {
    pub fn new() -> Self {
        Self::with_os(WinNet::new())
    }
}

impl Default for NetState<WinNet> {
    fn default() -> Self {
        Self::new()
    }
}

impl<O: NetOs> NetState<O> {
    pub fn with_os(os: O) -> Self {
        NetState { os, rows: Vec::new(), bound: Vec::new(), prev: Vec::new() }
    }

    /// One read of the interface table: the listed adapters with the rates since the previous read.
    pub fn read(&mut self) -> NetReport {
        let now = self.os.now_ms();
        let count = match self.os.if_table(&mut self.rows) {
            Ok(n) => n.min(MAX_ROWS),
            Err(_) => {
                self.prev.clear();
                return NetReport { available: false, adapters: Vec::new() };
            }
        };
        let rows = || self.rows.chunks_exact(IF_ROW2_LEN).take(count).filter_map(parse_if_row);
        // The IP interfaces are asked only when a connected virtual adapter needs them; if that fails, none is hidden.
        let ask = rows().any(|r| !r.physical() && r.listed(true));
        let bound = ask && self.os.ip_interfaces(&mut self.bound).is_ok();
        let mut adapters = Vec::new();
        let mut next = Vec::new();
        for row in rows() {
            let has_ip = !bound || self.bound.contains(&row.luid);
            if !row.listed(has_ip) || next.iter().any(|p: &Prev| p.luid == row.luid) {
                continue;
            }
            let rates = self.prev.iter().find(|p| p.luid == row.luid).and_then(|p| {
                let ms = now.checked_sub(p.at_ms).filter(|d| (1..=MAX_GAP_MS).contains(d))?;
                let rx = counter_delta(p.rx, row.in_octets)?;
                let tx = counter_delta(p.tx, row.out_octets)?;
                let secs = ms as f64 / 1000.0;
                Some(NetRates { received_bytes_per_s: rx as f64 / secs, sent_bytes_per_s: tx as f64 / secs })
            });
            next.push(Prev { luid: row.luid, rx: row.in_octets, tx: row.out_octets, at_ms: now });
            adapters.push(Adapter {
                id: row.luid,
                index: row.index,
                kind: row.kind(),
                physical: row.physical(),
                connected: row.connected(),
                link_tx_bits_per_s: link(row.tx_link_bits_per_s),
                link_rx_bits_per_s: link(row.rx_link_bits_per_s),
                rates,
                name: row.alias,
                description: row.description,
            });
        }
        self.prev = next;
        adapters.sort_by_key(|a| (!a.connected, a.index));
        NetReport { available: true, adapters }
    }

    /// The addresses of one adapter through this reader's system calls (the adapter page only).
    pub fn addresses(&mut self, id: u64) -> Option<AdapterAddresses> {
        self.os.addresses(id).ok().map(AdapterAddresses::from_ips)
    }
}

/// The addresses of one adapter, read now from the system, for the adapter page only; None when the adapter is gone
/// or the call fails.
pub fn adapter_addresses(id: u64) -> Option<AdapterAddresses> {
    WinNet::new().addresses(id).ok().map(AdapterAddresses::from_ips)
}

pub use win::WinNet;

mod win {
    use super::{parse_sockaddr, NetOs, IF_ROW2_LEN, MAX_ROWS};
    use crate::SysmonError;
    use std::net::IpAddr;
    use std::time::Instant;
    use windows::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetAdaptersAddresses, GetIfTable2, GetIpInterfaceTable, GAA_FLAG_SKIP_ANYCAST,
        GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_FRIENDLY_NAME, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
        MIB_IF_ROW2, MIB_IF_TABLE2, MIB_IPINTERFACE_ROW, MIB_IPINTERFACE_TABLE,
    };
    use windows::Win32::Networking::WinSock::AF_UNSPEC;

    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const ERROR_NOT_FOUND: u32 = 1168;
    /// Walk limits against a damaged list.
    const MAX_ADAPTERS: usize = 1024;
    const MAX_UNICAST: usize = 256;

    /// The real system calls.
    pub struct WinNet {
        start: Instant,
    }

    impl WinNet {
        pub fn new() -> WinNet {
            WinNet { start: Instant::now() }
        }
    }

    impl Default for WinNet {
        fn default() -> Self {
            Self::new()
        }
    }

    impl NetOs for WinNet {
        fn if_table(&mut self, out: &mut Vec<u8>) -> Result<usize, SysmonError> {
            const _: () = assert!(std::mem::size_of::<MIB_IF_ROW2>() == IF_ROW2_LEN);
            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            // SAFETY: the system allocates the table and writes its address into the local pointer.
            let status = unsafe { GetIfTable2(&mut table) };
            if status.0 != 0 {
                return Err(SysmonError::Win32(status.0));
            }
            if table.is_null() {
                return Err(SysmonError::Win32(ERROR_NOT_FOUND));
            }
            // SAFETY: a successful GetIfTable2 returns a table of NumEntries rows; it is read here and freed once.
            let rows = unsafe {
                let n = ((*table).NumEntries as usize).min(MAX_ROWS);
                let first = std::ptr::addr_of!((*table).Table).cast::<u8>();
                out.clear();
                out.extend_from_slice(std::slice::from_raw_parts(first, n * IF_ROW2_LEN));
                n
            };
            // SAFETY: the table GetIfTable2 allocated above, freed once.
            unsafe { FreeMibTable(table as *const core::ffi::c_void) };
            Ok(rows)
        }

        fn ip_interfaces(&mut self, out: &mut Vec<u64>) -> Result<(), SysmonError> {
            let mut table: *mut MIB_IPINTERFACE_TABLE = std::ptr::null_mut();
            // SAFETY: the system allocates the table and writes its address into the local pointer.
            let status = unsafe { GetIpInterfaceTable(AF_UNSPEC, &mut table) };
            if status.0 != 0 {
                return Err(SysmonError::Win32(status.0));
            }
            if table.is_null() {
                return Err(SysmonError::Win32(ERROR_NOT_FOUND));
            }
            out.clear();
            // SAFETY: a successful GetIpInterfaceTable returns a table of NumEntries rows; it is read here and freed
            // once.
            unsafe {
                let n = ((*table).NumEntries as usize).min(2 * MAX_ROWS);
                let first = std::ptr::addr_of!((*table).Table).cast::<MIB_IPINTERFACE_ROW>();
                for i in 0..n {
                    let luid = (*first.add(i)).InterfaceLuid.Value;
                    if !out.contains(&luid) {
                        out.push(luid);
                    }
                }
                FreeMibTable(table as *const core::ffi::c_void);
            }
            Ok(())
        }

        fn now_ms(&mut self) -> u64 {
            self.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
        }

        fn addresses(&mut self, luid: u64) -> Result<Vec<IpAddr>, SysmonError> {
            let flags = GAA_FLAG_SKIP_ANYCAST
                | GAA_FLAG_SKIP_MULTICAST
                | GAA_FLAG_SKIP_DNS_SERVER
                | GAA_FLAG_SKIP_FRIENDLY_NAME;
            let mut size: u32 = 16 * 1024;
            for _ in 0..3 {
                // u64 words keep the list aligned for IP_ADAPTER_ADDRESSES_LH.
                let mut buf = vec![0u64; (size as usize).div_ceil(8)];
                let mut len = (buf.len() * 8) as u32;
                let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
                // SAFETY: buf is writable for len bytes and aligned; the system fills a linked list inside it.
                let r = unsafe { GetAdaptersAddresses(0, flags, None, Some(first), &mut len) };
                if r == ERROR_BUFFER_OVERFLOW {
                    size = len.max(size.saturating_mul(2));
                    continue;
                }
                if r != 0 {
                    return Err(SysmonError::Win32(r));
                }
                let mut ips = Vec::new();
                let mut found = false;
                let mut a = first.cast_const();
                // SAFETY: the list lies inside buf, which outlives the walk; each Next is null or points inside buf,
                // and each socket address is iSockaddrLength bytes long.
                unsafe {
                    for _ in 0..MAX_ADAPTERS {
                        if a.is_null() {
                            break;
                        }
                        if (*a).Luid.Value == luid {
                            found = true;
                            let mut u = (*a).FirstUnicastAddress.cast_const();
                            for _ in 0..MAX_UNICAST {
                                if u.is_null() {
                                    break;
                                }
                                let sa = (*u).Address;
                                if !sa.lpSockaddr.is_null() && sa.iSockaddrLength > 0 {
                                    let bytes = std::slice::from_raw_parts(
                                        sa.lpSockaddr.cast::<u8>(),
                                        sa.iSockaddrLength as usize,
                                    );
                                    ips.extend(parse_sockaddr(bytes));
                                }
                                u = (*u).Next.cast_const();
                            }
                            break;
                        }
                        a = (*a).Next.cast_const();
                    }
                }
                return if found { Ok(ips) } else { Err(SysmonError::Win32(ERROR_NOT_FOUND)) };
            }
            Err(SysmonError::Win32(ERROR_BUFFER_OVERFLOW))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;
    use windows::Win32::NetworkManagement::IpHelper as ip;
    use windows::Win32::NetworkManagement::Ndis as ndis;
    use windows::Win32::Networking::WinSock as ws;

    #[test]
    fn offsets_match_the_system_layout() {
        assert_eq!(std::mem::size_of::<ip::MIB_IF_ROW2>(), IF_ROW2_LEN);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, InterfaceLuid), O_LUID);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, InterfaceIndex), O_INDEX);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, Alias), O_ALIAS);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, Description), O_DESCRIPTION);
        assert_eq!(std::mem::size_of::<[u16; STRING_UNITS]>(), O_DESCRIPTION - O_ALIAS);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, Type), O_TYPE);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, TunnelType), O_TUNNEL_TYPE);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, PhysicalMediumType), O_PHYSICAL_MEDIUM);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, InterfaceAndOperStatusFlags), O_FLAGS);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, OperStatus), O_OPER_STATUS);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, AdminStatus), O_ADMIN_STATUS);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, MediaConnectState), O_MEDIA_CONNECT);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, TransmitLinkSpeed), O_TX_LINK);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, ReceiveLinkSpeed), O_RX_LINK);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, InOctets), O_IN_OCTETS);
        assert_eq!(offset_of!(ip::MIB_IF_ROW2, OutOctets), O_OUT_OCTETS);
        assert_eq!(offset_of!(ip::MIB_IF_TABLE2, Table), 8);
        assert_eq!(offset_of!(ws::SOCKADDR_IN, sin_addr), 4);
        assert_eq!(offset_of!(ws::SOCKADDR_IN6, sin6_addr), 8);
    }

    #[test]
    fn codes_match_the_system() {
        assert_eq!(ip::IF_TYPE_ETHERNET_CSMACD, IF_TYPE_ETHERNET_CSMACD);
        assert_eq!(ip::IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_SOFTWARE_LOOPBACK);
        assert_eq!(ip::IF_TYPE_IEEE80211, IF_TYPE_IEEE80211);
        assert_eq!(ip::IF_TYPE_TUNNEL, IF_TYPE_TUNNEL);
        assert_eq!(ip::IF_TYPE_WWANPP, IF_TYPE_WWANPP);
        assert_eq!(ip::IF_TYPE_WWANPP2, IF_TYPE_WWANPP2);
        let tunnels =
            [ndis::TUNNEL_TYPE_6TO4, ndis::TUNNEL_TYPE_ISATAP, ndis::TUNNEL_TYPE_TEREDO, ndis::TUNNEL_TYPE_IPHTTPS];
        assert_eq!(tunnels.map(|t| t.0 as u32), TRANSITION_TUNNELS);
        assert_eq!(ndis::NdisPhysicalMediumWirelessLan.0 as u32, MEDIUM_WIRELESS_LAN);
        assert_eq!(ndis::NdisPhysicalMediumWirelessWan.0 as u32, MEDIUM_WIRELESS_WAN);
        assert_eq!(ndis::NdisPhysicalMediumNative802_11.0 as u32, MEDIUM_NATIVE_802_11);
        assert_eq!(ndis::NdisPhysicalMediumBluetooth.0 as u32, MEDIUM_BLUETOOTH);
        assert_eq!(ndis::IfOperStatusUp.0 as u32, OPER_UP);
        assert_eq!(ndis::IfOperStatusNotPresent.0 as u32, OPER_NOT_PRESENT);
        assert_eq!(ndis::NET_IF_ADMIN_STATUS_UP.0 as u32, ADMIN_UP);
        assert_eq!(ndis::MediaConnectStateDisconnected.0 as u32, MEDIA_DISCONNECTED);
        assert_eq!(ws::AF_INET.0, 2);
        assert_eq!(ws::AF_INET6.0, 23);
    }

    #[test]
    fn deltas_wrap_at_32_bits_and_reset_otherwise() {
        assert_eq!(counter_delta(10, 25), Some(15));
        assert_eq!(counter_delta(7, 7), Some(0));
        assert_eq!(counter_delta(0xFFFF_FF00, 0x100), Some(0x200));
        assert_eq!(counter_delta(u64::from(u32::MAX), 0), Some(1));
        assert_eq!(counter_delta(5_000, 100), None, "a reset of a small counter is no wrap");
        assert_eq!(counter_delta(1 << 40, 3), None, "a 64-bit counter going back is a reset");
    }

    #[test]
    fn address_debug_hides_the_addresses() {
        let a = AdapterAddresses::from_ips([
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)),
            IpAddr::V6("fe80::1".parse().unwrap()),
            IpAddr::V6("2001:db8::7".parse().unwrap()),
        ]);
        let text = format!("{a:?}");
        assert!(!text.contains("192") && !text.contains("2001") && !text.contains("fe80"), "{text}");
        assert!(text.contains("ipv4: 1") && text.contains("ipv6: 2"), "{text}");
        assert_eq!(a.ipv6[0], "2001:db8::7".parse::<Ipv6Addr>().unwrap(), "link-local after global");
    }
}
