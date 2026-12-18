//! Asks the user's own router (UPnP) to forward the phone-link port, so a phone on another network can reach this
//! computer without a manual port forward. Only the router on the local network is contacted: no hosted service,
//! STUN or relay (docs/phone-link.md). Where the router refuses or is itself behind another NAT, the state says so.

use std::{
    net::{IpAddr, SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub const LEASE_SECONDS: u32 = 3600;

#[derive(Debug, Clone, PartialEq)]
pub enum Mapping {
    Off,
    Trying,
    Mapped { external: SocketAddr },
    /// `no_router` (nothing answered), `refused`, `no_address` (no LAN address) or `double_nat` (the router's own
    /// address is private/carrier-grade: forwarding on it cannot help).
    Unavailable(&'static str),
}

pub trait Router: Send {
    /// Forwards `port` (TCP) and returns the router's public IP address.
    fn map(&mut self, port: u16) -> Result<IpAddr, &'static str>;
    fn unmap(&mut self, port: u16);
}

/// Whether an address on the router's WAN side can be reached from the internet at all.
pub fn routable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || (o[0] == 100 && (64..128).contains(&o[1])))
        }
        IpAddr::V6(v6) => !(v6.is_loopback() || v6.is_unspecified()),
    }
}

pub struct Upnp {
    gateway: Option<igd_next::Gateway>,
}

impl Upnp {
    pub fn new() -> Self {
        Self { gateway: None }
    }
}

fn lan_v4() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

impl Router for Upnp {
    fn map(&mut self, port: u16) -> Result<IpAddr, &'static str> {
        let local = SocketAddr::new(lan_v4().ok_or("no_address")?, port);
        // `SearchOptions` is non-exhaustive: it is built from its default and changed.
        let mut options = igd_next::SearchOptions::default();
        options.timeout = Some(Duration::from_secs(3));
        let gateway = igd_next::search_gateway(options).map_err(|_| "no_router")?;
        gateway
            .add_port(igd_next::PortMappingProtocol::TCP, port, local, LEASE_SECONDS, "Zeren phone link")
            .map_err(|_| "refused")?;
        let external = gateway.get_external_ip().map_err(|_| "refused");
        self.gateway = Some(gateway);
        external
    }

    fn unmap(&mut self, port: u16) {
        if let Some(gateway) = self.gateway.take() {
            let _ = gateway.remove_port(igd_next::PortMappingProtocol::TCP, port);
        }
    }
}

/// Keeps one port forwarded while it exists: renews before the lease ends, retries when the router said no, and
/// removes the forward when stopped.
pub struct Mapper {
    state: Arc<Mutex<Mapping>>,
    stop: Arc<AtomicBool>,
}

impl Mapper {
    pub fn start(
        mut router: Box<dyn Router>,
        port: u16,
        renew: Duration,
        retry: Duration,
        changed: impl Fn() + Send + 'static,
    ) -> Self {
        let state = Arc::new(Mutex::new(Mapping::Trying));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, halt) = (Arc::clone(&state), Arc::clone(&stop));
        std::thread::spawn(move || {
            let set = |next: Mapping| {
                let mut now = shared.lock().unwrap_or_else(|e| e.into_inner());
                let differs = *now != next;
                *now = next;
                drop(now);
                if differs {
                    changed();
                }
            };
            while !halt.load(Ordering::Relaxed) {
                let wait = match router.map(port) {
                    Ok(ip) if routable(ip) => {
                        set(Mapping::Mapped { external: SocketAddr::new(ip, port) });
                        renew
                    }
                    Ok(_) => {
                        router.unmap(port);
                        set(Mapping::Unavailable("double_nat"));
                        retry
                    }
                    Err(why) => {
                        set(Mapping::Unavailable(why));
                        retry
                    }
                };
                let mut waited = Duration::ZERO;
                while waited < wait && !halt.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                    waited += Duration::from_millis(100);
                }
            }
            router.unmap(port);
        });
        Self { state, stop }
    }

    pub fn state(&self) -> Mapping {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Mapper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Fake {
        answers: Vec<Result<IpAddr, &'static str>>,
        unmapped: Arc<AtomicUsize>,
    }

    impl Router for Fake {
        fn map(&mut self, _: u16) -> Result<IpAddr, &'static str> {
            if self.answers.len() > 1 { self.answers.remove(0) } else { self.answers[0] }
        }
        fn unmap(&mut self, _: u16) {
            self.unmapped.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn until(mapper: &Mapper, want: impl Fn(&Mapping) -> bool) -> Mapping {
        for _ in 0..200 {
            let now = mapper.state();
            if want(&now) {
                return now;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        mapper.state()
    }

    fn start(answers: Vec<Result<IpAddr, &'static str>>) -> (Mapper, Arc<AtomicUsize>) {
        let unmapped = Arc::new(AtomicUsize::new(0));
        let router = Box::new(Fake { answers, unmapped: Arc::clone(&unmapped) });
        (Mapper::start(router, 4100, Duration::from_millis(50), Duration::from_millis(50), || {}), unmapped)
    }

    #[test]
    fn a_public_router_address_is_a_reachable_candidate() {
        let (mapper, _) = start(vec![Ok("203.0.113.9".parse().unwrap())]);
        assert_eq!(until(&mapper, |m| matches!(m, Mapping::Mapped { .. })), Mapping::Mapped { external: "203.0.113.9:4100".parse().unwrap() });
    }

    #[test]
    fn a_router_behind_another_nat_is_reported_not_trusted() {
        for ip in ["10.1.2.3", "192.168.0.9", "100.72.1.1"] {
            let (mapper, unmapped) = start(vec![Ok(ip.parse().unwrap())]);
            assert_eq!(until(&mapper, |m| matches!(m, Mapping::Unavailable(_))), Mapping::Unavailable("double_nat"), "{ip}");
            assert!(unmapped.load(Ordering::SeqCst) > 0, "the useless forward is removed");
        }
    }

    #[test]
    fn a_refusing_router_is_retried_and_can_recover() {
        let (mapper, _) = start(vec![Err("refused"), Ok("198.51.100.4".parse().unwrap())]);
        assert!(matches!(until(&mapper, |m| matches!(m, Mapping::Mapped { .. })), Mapping::Mapped { .. }));
    }

    #[test]
    fn stopping_removes_the_forward() {
        let (mapper, unmapped) = start(vec![Ok("203.0.113.9".parse().unwrap())]);
        until(&mapper, |m| matches!(m, Mapping::Mapped { .. }));
        drop(mapper);
        for _ in 0..100 {
            if unmapped.load(Ordering::SeqCst) > 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the forward was left on the router");
    }
}
