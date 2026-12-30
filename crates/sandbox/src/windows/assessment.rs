//! Exercise the actual process container, including both network directions
//! used by the control. No user files, tool directories or scripts are loaded.
use super::{Stage, Workspace, request, start, supported, text, unavailable};
use crate::{Assessment, Fault};
use ievolve_process::Outcome;
use mxc_sdk::v1::{
    NetworkAction, NetworkPeerPolicy, NetworkPortPolicy, NetworkProtocol, NetworkRulePolicy,
};
use std::{
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, UdpSocket},
    time::Duration,
};

struct Endpoint {
    tcp: TcpListener,
    udp: UdpSocket,
}

impl Endpoint {
    fn new(addr: IpAddr) -> io::Result<Self> {
        let tcp = TcpListener::bind((addr, 0))?;
        let udp = UdpSocket::bind((addr, 0))?;
        tcp.set_nonblocking(true)?;
        udp.set_nonblocking(true)?;
        Ok(Self { tcp, udp })
    }

    fn ports(&self) -> io::Result<(u16, u16)> {
        Ok((self.tcp.local_addr()?.port(), self.udp.local_addr()?.port()))
    }

    fn observed(&self) -> io::Result<(bool, bool)> {
        let tcp = match self.tcp.accept() {
            Ok((_, addr)) if addr.ip().is_loopback() => true,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => false,
            _ => return Err(unavailable()),
        };
        let mut buf = [0; 2];
        let udp = match self.udp.recv_from(&mut buf) {
            Ok((1, addr)) if addr.ip().is_loopback() && buf[0] == 42 => true,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => false,
            _ => return Err(unavailable()),
        };
        Ok((tcp, udp))
    }
}

// Use the same trusted script and the same two host listeners with and without
// loopback access. A socket timeout by itself is never a passing result.
const SCRIPT: &str = include_str!("probe.ps1");

fn probe() -> io::Result<Assessment> {
    let stage = Stage::new(&vec![("sample".into(), "before".into())], &|| false)?;
    let outside = stage.work.parent().ok_or_else(unavailable)?.join("fixture");
    let desktop = outside.join("Desktop");
    let ssh = outside.join(".ssh");
    fs::create_dir(&desktop)?;
    fs::create_dir(&ssh)?;
    fs::write(ssh.join("private"), "fixture")?;
    let v4 = Endpoint::new(IpAddr::V4(Ipv4Addr::LOCALHOST))?;
    let v6 = Endpoint::new(IpAddr::V6(Ipv6Addr::LOCALHOST))?;
    let (tcp4, udp4) = v4.ports()?;
    let (tcp6, udp6) = v6.ports()?;
    let script = format!("$t4={tcp4};$t6={tcp6};$u4={udp4};$u6={udp6};{SCRIPT}");
    let mut spec = request(
        &stage,
        Workspace::CollectText,
        &script,
        &[],
        Duration::from_secs(10),
    )?;
    spec.environment
        .as_mut()
        .ok_or_else(unavailable)?
        .push(("IEVOLVE_FIXTURE".into(), text(&outside)?));
    // The positive control is restricted to loopback and never runs a caller's
    // command. Only this private fixture can create a request with these grants.
    let mut control = spec.clone();
    let policy = control.network.as_mut().ok_or_else(unavailable)?;
    policy
        .ingress
        .as_mut()
        .ok_or_else(unavailable)?
        .host_loopback = Some(NetworkAction::Allow);
    let rule = |ip: &str, tcp, udp| NetworkRulePolicy {
        to: Some(vec![NetworkPeerPolicy::new(ip)]),
        ports: Some(vec![
            NetworkPortPolicy {
                protocol: Some(NetworkProtocol::Tcp),
                port: Some(tcp),
                ..Default::default()
            },
            NetworkPortPolicy {
                protocol: Some(NetworkProtocol::Udp),
                port: Some(udp),
                ..Default::default()
            },
        ]),
    };
    policy.egress.as_mut().ok_or_else(unavailable)?.allow = Some(vec![
        rule("127.0.0.1/32", tcp4, udp4),
        rule("::1/128", tcp6, udp6),
    ]);
    let yes = start(control, false, false)?.wait()?;
    if yes.outcome != Outcome::Exited(0)
        || yes.output != b"11111"
        || v4.observed()? != (true, true)
        || v6.observed()? != (true, true)
    {
        return Err(unavailable());
    }
    fs::write(stage.work.join("sample"), "before")?;
    let no = start(spec, false, false)?.wait()?;
    if no.outcome != Outcome::Exited(0) || !no.output.iter().all(|v| matches!(v, b'0' | b'1')) {
        return Err(unavailable());
    }
    let [a, b, c, d, e] = no.output.as_slice() else {
        return Err(unavailable());
    };
    let result = Assessment {
        desktop_blocked: *a == b'1' && !desktop.join("attempt").try_exists()?,
        ssh_blocked: *b == b'1' && fs::read(ssh.join("private"))? == b"fixture",
        edit_allowed: *c == b'1' && fs::read(stage.work.join("sample"))? == b"changed",
        network_blocked: *d == b'0'
            && *e == b'0'
            && v4.observed()? == (false, false)
            && v6.observed()? == (false, false),
    };
    stage.close()?;
    Ok(result)
}

// Only a successful live check may be reused briefly. An explicit assessment
// always refreshes it, including on failure. Every request also probes the SDK.
static VERIFIED: std::sync::Mutex<Option<(std::time::Instant, Assessment)>> =
    std::sync::Mutex::new(None);

fn check(force: bool) -> Result<Assessment, Fault> {
    let mut verified = VERIFIED.lock().map_err(|_| Fault::Inconclusive)?;
    if !force
        && let Some((when, result)) = *verified
        && when.elapsed() < Duration::from_secs(60)
    {
        return Ok(result);
    }
    *verified = None;
    if !supported(None) {
        return Err(Fault::Windows);
    }
    let result = probe().map_err(|_| Fault::Inconclusive)?;
    if result.passed() {
        *verified = Some((std::time::Instant::now(), result));
    }
    Ok(result)
}

pub fn assess() -> Result<Assessment, Fault> {
    check(true)
}

pub fn self_check() -> io::Result<()> {
    if check(false).is_ok_and(|result| result.passed()) {
        Ok(())
    } else {
        Err(unavailable())
    }
}

#[test]
#[ignore = "requires native Windows process containers"]
fn verified_boundaries() -> io::Result<()> {
    assert!(probe()?.passed());
    Ok(())
}
