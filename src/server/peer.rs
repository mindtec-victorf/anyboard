use std::net::SocketAddr;

/// Who is at the other end of a connection to this server: a program of the account that opened it (or, on Linux, of root), one of another account, one that is not there any more, or one the system does not tell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Peer {
    Same,
    Other,
    Gone,
    Unknown,
}

/// One end of a TCP connection as the system lists it: its address, the address it talks to, whether the connection is open both ways, and the id of who owns it (the process on Windows, the account on Linux), None when no program holds it any more.
#[derive(Clone, Copy, Debug)]
struct End {
    at: SocketAddr,
    to: SocketAddr,
    open: bool,
    owner: Option<u32>,
}

impl Peer {
    /// Returns who opened the connection from `from` to `here`, an address of this server, as the system tells it at this moment; `Unknown` on a system other than Windows and Linux and when the list of connections cannot be read.
    pub(super) fn of(from: SocketAddr, here: SocketAddr) -> Peer {
        system::ends().map_or(Peer::Unknown, |ends| judge(&ends, from, here, system::whose))
    }

    /// Returns whether the server answers this peer with 403: one of another account, and one that left before it could be known, which waits for no answer. One the system does not tell is served.
    pub(super) fn refused(self) -> bool {
        matches!(self, Peer::Other | Peer::Gone)
    }
}

/// Returns who opened the connection from `from` to `here` by the list `ends`, `whose` telling the owner of an end: `Gone` when nobody holds the far end any more, `Unknown` when the list is empty or has only this server's end, still open, as for a program outside this system.
fn judge(ends: &[End], from: SocketAddr, here: SocketAddr, whose: impl Fn(u32) -> Peer) -> Peer {
    let end = |at, to| ends.iter().find(|e| e.at == at && e.to == to);
    match (end(from, here), end(here, from)) {
        _ if ends.is_empty() => Peer::Unknown,
        (Some(End { owner: Some(id), .. }), _) => whose(*id),
        (None, Some(own)) if own.open => Peer::Unknown,
        _ => Peer::Gone,
    }
}

#[cfg(windows)]
mod system {
    use super::{End, Peer};
    use std::net::{Ipv4Addr, SocketAddr};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, HANDLE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, TCP_TABLE_OWNER_PID_ALL};
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    use windows_sys::Win32::Security::{GetLengthSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

    /// Returns the IPv4 connections of this computer with the process of each end, which include those an IPv6 socket opens to an IPv4 address; None when Windows does not give them.
    pub(super) fn ends() -> Option<Vec<End>> {
        let mut table = vec![0u32; 16_384];
        loop {
            let mut size = (table.len() * 4) as u32;
            match unsafe { GetExtendedTcpTable(table.as_mut_ptr().cast(), &mut size, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0) } {
                0 => break,
                ERROR_INSUFFICIENT_BUFFER => table = vec![0; size as usize / 4 * 2],
                _ => return None,
            }
        }
        let addr = |ip: u32, port: u32| SocketAddr::from((Ipv4Addr::from(ip.to_ne_bytes()), u16::from_be(port as u16)));
        let row = |r: &[u32]| End { at: addr(r[1], r[2]), to: addr(r[3], r[4]), open: r[0] == MIB_TCP_STATE_ESTAB as u32, owner: Some(r[5]).filter(|pid| *pid != 0) };
        Some(table[1..].chunks_exact(6).take(table[0] as usize).map(row).collect())
    }

    /// Returns whose process `pid` is. Windows lets a program ask this of every process of its own account, with administrator rights or not, so one it may not ask about is of another account.
    pub(super) fn whose(pid: u32) -> Peer {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        let theirs = if process.is_null() { Err(unsafe { GetLastError() }) } else { account(process) };
        if !process.is_null() {
            unsafe { CloseHandle(process) };
        }
        match (theirs, account(unsafe { GetCurrentProcess() })) {
            (Ok(theirs), Ok(own)) => if theirs == own { Peer::Same } else { Peer::Other },
            (Err(ERROR_ACCESS_DENIED), _) => Peer::Other,
            (Err(ERROR_INVALID_PARAMETER), _) => Peer::Gone,
            _ => Peer::Unknown,
        }
    }

    /// Returns the SID of the account `process` runs as, or the error of Windows.
    fn account(process: HANDLE) -> Result<Vec<u8>, u32> {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(unsafe { GetLastError() });
        }
        let (mut user, mut size) = ([0u64; 32], 0);
        let sid = if unsafe { GetTokenInformation(token, TokenUser, user.as_mut_ptr().cast(), size_of_val(&user) as u32, &mut size) } == 0 {
            Err(unsafe { GetLastError() })
        } else {
            let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
            Ok(unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize) }.to_vec())
        };
        unsafe { CloseHandle(token) };
        sid
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::{listed, End, Peer};
    use std::os::unix::fs::MetadataExt;

    /// Returns the TCP connections of this computer with the account of each end, those of IPv6 sockets included; None when /proc does not give them.
    pub(super) fn ends() -> Option<Vec<End>> {
        let text = std::fs::read_to_string("/proc/net/tcp").ok()?;
        Some(listed(&(text + &std::fs::read_to_string("/proc/net/tcp6").unwrap_or_default())))
    }

    /// Returns whose account `uid` is. Root counts as the same one: it reads every file anyway, and it is who `sudo` and the relay of WSL connect as.
    pub(super) fn whose(uid: u32) -> Peer {
        match std::fs::metadata("/proc/self") {
            Ok(own) => if uid == own.uid() || uid == 0 { Peer::Same } else { Peer::Other },
            Err(_) => Peer::Unknown,
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    use super::{End, Peer};

    /// Returns None: this system has no list of connections with their accounts that is read here.
    pub(super) fn ends() -> Option<Vec<End>> {
        None
    }

    /// Returns `Unknown`, as nothing is known of `_id` on this system.
    pub(super) fn whose(_id: u32) -> Peer {
        Peer::Unknown
    }
}

/// Returns the ends of the connections listed in `text`, lines of /proc/net/tcp and /proc/net/tcp6, an IPv4 address inside an IPv6 one as IPv4; an end whose inode is 0 is held by no program. A line that is not one, such as the heading, is left out.
#[cfg(any(target_os = "linux", test))]
fn listed(text: &str) -> Vec<End> {
    let addr = |s: &str| -> Option<SocketAddr> {
        let (ip, port) = s.split_once(':')?;
        let words = ip.as_bytes().chunks(8).map(|w| u32::from_str_radix(std::str::from_utf8(w).ok()?, 16).ok().map(u32::to_ne_bytes)).collect::<Option<Vec<_>>>()?.concat();
        let ip = match <[u8; 4]>::try_from(words.as_slice()) {
            Ok(v4) => std::net::IpAddr::from(v4),
            Err(_) => std::net::IpAddr::from(<[u8; 16]>::try_from(words).ok()?).to_canonical(),
        };
        Some(SocketAddr::from((ip, u16::from_str_radix(port, 16).ok()?)))
    };
    let end = |line: &str| -> Option<End> {
        let f: Vec<&str> = line.split_whitespace().collect();
        let uid = f.get(7)?.parse().ok()?;
        Some(End { at: addr(f[1])?, to: addr(f[2])?, open: f[3] == "01", owner: (*f.get(9)? != "0").then_some(uid) })
    };
    text.lines().filter_map(end).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    const FROM: u16 = 50_000;
    const HERE: u16 = 8_765;

    /// Returns the address of `port` on this computer.
    fn local(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    #[test]
    fn only_a_peer_of_another_account_or_gone_is_refused() {
        let far = |owner| End { at: local(FROM), to: local(HERE), open: true, owner };
        let own = |open| End { at: local(HERE), to: local(FROM), open, owner: Some(1) };
        let who = |ends: &[End]| judge(ends, local(FROM), local(HERE), |id| if id == 1 { Peer::Same } else { Peer::Other });
        for (ends, peer, refused) in [
            (vec![own(true), far(Some(1))], Peer::Same, false),
            (vec![own(true), far(Some(2))], Peer::Other, true),
            (vec![own(false), far(None)], Peer::Gone, true),
            (vec![own(false)], Peer::Gone, true),
            (vec![End { at: local(HERE), to: local(0), open: false, owner: Some(1) }], Peer::Gone, true),
            (vec![own(true)], Peer::Unknown, false),
            (vec![], Peer::Unknown, false),
        ] {
            assert_eq!((who(&ends), who(&ends).refused()), (peer, refused), "{ends:?}");
        }
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn the_list_of_linux_tells_the_account_of_each_end() {
        let ends = listed(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
             \x20  0: 0100007F:223D 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 31337 1 0000000000000000 20 4 30 10 -1\n\
             \x20  1: 0100007F:C351 0100007F:223D 06 00000000:00000000 03:00001000 00000000     0        0 0 3 0000000000000000\n\
             \x20  0: 0000000000000000FFFF00000100007F:C350 0000000000000000FFFF00000100007F:223D 01 00000000:00000000 00:00000000 00000000  1001        0 31338 1 0000000000000000 20 4 30 10 -1\n",
        );
        let told: Vec<_> = ends.iter().map(|e| (e.at, e.to, e.open, e.owner)).collect();
        assert_eq!(told, [(local(HERE), local(FROM), true, Some(1000)), (local(50_001), local(HERE), false, None), (local(FROM), local(HERE), true, Some(1001))]);
    }

    #[test]
    #[cfg(any(windows, target_os = "linux"))]
    fn a_program_of_this_account_is_known_by_its_connection() {
        let server = TcpListener::bind(local(0)).unwrap();
        let here = server.local_addr().unwrap();
        let _client = TcpStream::connect(here).unwrap();
        let (_kept, from) = server.accept().unwrap();
        assert_eq!(Peer::of(from, here), Peer::Same);
        let mut times: Vec<_> = (0..200).map(|_| std::time::Instant::now()).map(|t| (Peer::of(from, here), t.elapsed()).1).collect();
        times.sort();
        println!("{} ends, half in {:?}, 95% in {:?}, all in {:?}", system::ends().unwrap().len(), times[100], times[190], times[199]);
    }

    #[test]
    #[cfg(windows)]
    fn a_process_of_the_system_is_of_another_account() {
        let list = std::process::Command::new("tasklist").args(["/fo", "csv", "/nh", "/fi", "imagename eq services.exe"]).output().unwrap();
        let pid = String::from_utf8_lossy(&list.stdout).split('"').nth(3).unwrap().parse().unwrap();
        assert_eq!((system::whose(pid), system::whose(std::process::id())), (Peer::Other, Peer::Same));
    }
}
