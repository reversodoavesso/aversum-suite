//! Live TCP/UDP connections and listening ports with owning PIDs (`resmon.exe` parity).

use std::net::{Ipv4Addr, Ipv6Addr};

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
    MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID,
    MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketState {
    Listen,
    Established,
    TimeWait,
    CloseWait,
    SynSent,
    SynReceived,
    FinWait,
    Closing,
    LastAck,
    Other,
    Udp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub proto: Proto,
    pub local_addr: String,
    pub local_port: u16,
    pub remote_addr: Option<String>,
    pub remote_port: Option<u16>,
    pub state: SocketState,
    pub pid: u32,
}

pub(crate) fn port_of(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

pub(crate) fn ipv4_of(raw: u32) -> Ipv4Addr {
    Ipv4Addr::from(raw.to_ne_bytes())
}

pub(crate) fn tcp_state_of(raw: u32) -> SocketState {
    match raw {
        2 => SocketState::Listen,
        3 => SocketState::SynSent,
        4 => SocketState::SynReceived,
        5 => SocketState::Established,
        6 | 7 => SocketState::FinWait,
        8 => SocketState::CloseWait,
        9 => SocketState::Closing,
        10 => SocketState::LastAck,
        11 => SocketState::TimeWait,
        _ => SocketState::Other,
    }
}

fn read_tcp_v4(out: &mut Vec<Connection>) {
    let mut size = 32 * 1024u32;
    let mut buf: Vec<u64>;
    for _ in 0..4 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let code = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                false,
                AF_INET.0 as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if code == NO_ERROR.0 {
            // SAFETY: GetExtendedTcpTable wrote a MIB_TCPTABLE_OWNER_PID header followed by `dwNumEntries` rows within `buf`.
            unsafe {
                let table = &*(buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>());
                let count = table.dwNumEntries as usize;
                let max = ((buf.len() * 8).saturating_sub(size_of::<u32>())) / size_of::<MIB_TCPROW_OWNER_PID>();
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), count.min(max));
                for r in rows {
                    let state = tcp_state_of(r.dwState);
                    let (remote_addr, remote_port) = if state == SocketState::Listen {
                        (None, None)
                    } else {
                        (Some(ipv4_of(r.dwRemoteAddr).to_string()), Some(port_of(r.dwRemotePort)))
                    };
                    out.push(Connection {
                        proto: Proto::Tcp,
                        local_addr: ipv4_of(r.dwLocalAddr).to_string(),
                        local_port: port_of(r.dwLocalPort),
                        remote_addr,
                        remote_port,
                        state,
                        pid: r.dwOwningPid,
                    });
                }
            }
            return;
        }
        if code != ERROR_INSUFFICIENT_BUFFER.0 {
            return;
        }
    }
}

fn read_tcp_v6(out: &mut Vec<Connection>) {
    let mut size = 32 * 1024u32;
    let mut buf: Vec<u64>;
    for _ in 0..4 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let code = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                false,
                AF_INET6.0 as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if code == NO_ERROR.0 {
            // SAFETY: GetExtendedTcpTable wrote a MIB_TCP6TABLE_OWNER_PID header followed by `dwNumEntries` rows within `buf`.
            unsafe {
                let table = &*(buf.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>());
                let count = table.dwNumEntries as usize;
                let max = ((buf.len() * 8).saturating_sub(size_of::<u32>())) / size_of::<MIB_TCP6ROW_OWNER_PID>();
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), count.min(max));
                for r in rows {
                    let state = tcp_state_of(r.dwState);
                    let (remote_addr, remote_port) = if state == SocketState::Listen {
                        (None, None)
                    } else {
                        (Some(Ipv6Addr::from(r.ucRemoteAddr).to_string()), Some(port_of(r.dwRemotePort)))
                    };
                    out.push(Connection {
                        proto: Proto::Tcp,
                        local_addr: Ipv6Addr::from(r.ucLocalAddr).to_string(),
                        local_port: port_of(r.dwLocalPort),
                        remote_addr,
                        remote_port,
                        state,
                        pid: r.dwOwningPid,
                    });
                }
            }
            return;
        }
        if code != ERROR_INSUFFICIENT_BUFFER.0 {
            return;
        }
    }
}

fn read_udp_v4(out: &mut Vec<Connection>) {
    let mut size = 32 * 1024u32;
    let mut buf: Vec<u64>;
    for _ in 0..4 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let code = unsafe {
            GetExtendedUdpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                false,
                AF_INET.0 as u32,
                UDP_TABLE_OWNER_PID,
                0,
            )
        };
        if code == NO_ERROR.0 {
            // SAFETY: GetExtendedUdpTable wrote a MIB_UDPTABLE_OWNER_PID header followed by `dwNumEntries` rows within `buf`.
            unsafe {
                let table = &*(buf.as_ptr().cast::<MIB_UDPTABLE_OWNER_PID>());
                let count = table.dwNumEntries as usize;
                let max = ((buf.len() * 8).saturating_sub(size_of::<u32>())) / size_of::<MIB_UDPROW_OWNER_PID>();
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), count.min(max));
                for r in rows {
                    out.push(Connection {
                        proto: Proto::Udp,
                        local_addr: ipv4_of(r.dwLocalAddr).to_string(),
                        local_port: port_of(r.dwLocalPort),
                        remote_addr: None,
                        remote_port: None,
                        state: SocketState::Udp,
                        pid: r.dwOwningPid,
                    });
                }
            }
            return;
        }
        if code != ERROR_INSUFFICIENT_BUFFER.0 {
            return;
        }
    }
}

fn read_udp_v6(out: &mut Vec<Connection>) {
    let mut size = 32 * 1024u32;
    let mut buf: Vec<u64>;
    for _ in 0..4 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let code = unsafe {
            GetExtendedUdpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                false,
                AF_INET6.0 as u32,
                UDP_TABLE_OWNER_PID,
                0,
            )
        };
        if code == NO_ERROR.0 {
            // SAFETY: GetExtendedUdpTable wrote a MIB_UDP6TABLE_OWNER_PID header followed by `dwNumEntries` rows within `buf`.
            unsafe {
                let table = &*(buf.as_ptr().cast::<MIB_UDP6TABLE_OWNER_PID>());
                let count = table.dwNumEntries as usize;
                let max = ((buf.len() * 8).saturating_sub(size_of::<u32>())) / size_of::<MIB_UDP6ROW_OWNER_PID>();
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), count.min(max));
                for r in rows {
                    out.push(Connection {
                        proto: Proto::Udp,
                        local_addr: Ipv6Addr::from(r.ucLocalAddr).to_string(),
                        local_port: port_of(r.dwLocalPort),
                        remote_addr: None,
                        remote_port: None,
                        state: SocketState::Udp,
                        pid: r.dwOwningPid,
                    });
                }
            }
            return;
        }
        if code != ERROR_INSUFFICIENT_BUFFER.0 {
            return;
        }
    }
}

/// Lists all IPv4/IPv6 TCP and UDP sockets with owning PIDs.
/// Sorted with `Listen` and `Established` first, then `Udp`, then other TCP states.
pub fn connections() -> Vec<Connection> {
    let mut out = Vec::new();
    read_tcp_v4(&mut out);
    read_tcp_v6(&mut out);
    read_udp_v4(&mut out);
    read_udp_v6(&mut out);

    out.sort_by(|a, b| {
        let rank = |s: SocketState| match s {
            SocketState::Listen => 0u8,
            SocketState::Established => 1,
            SocketState::Udp => 2,
            _ => 3,
        };
        rank(a.state)
            .cmp(&rank(b.state))
            .then_with(|| a.local_port.cmp(&b.local_port))
            .then_with(|| a.pid.cmp(&b.pid))
            .then_with(|| a.local_addr.cmp(&b.local_addr))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_ipv4_and_state_decoding() {
        // Port 80 in network byte order (0x0050 -> LE u16 0x5000).
        assert_eq!(port_of(0x5000), 80);
        // Port 443 in network byte order (0x01BB -> LE u16 0xBB01).
        assert_eq!(port_of(0xBB01), 443);
        // 127.0.0.1 in network byte order stored in LE u32 = 0x0100007F.
        assert_eq!(ipv4_of(0x0100_007F), Ipv4Addr::new(127, 0, 0, 1));
        assert_eq!(tcp_state_of(2), SocketState::Listen);
        assert_eq!(tcp_state_of(5), SocketState::Established);
        assert_eq!(tcp_state_of(8), SocketState::CloseWait);
        assert_eq!(tcp_state_of(11), SocketState::TimeWait);
        assert_eq!(tcp_state_of(99), SocketState::Other);
    }

    #[test]
    fn connections_can_be_listed() {
        let list = connections();
        assert!(!list.is_empty(), "expected at least one TCP/UDP socket on Windows");
        for c in &list {
            assert!(!c.local_addr.is_empty());
            if c.state == SocketState::Listen || c.proto == Proto::Udp {
                assert!(c.remote_addr.is_none() && c.remote_port.is_none());
            }
        }
    }
}
