//! The VM's network next to the Mac's own networks.
//!
//! macOS routes one network through one interface. When the VM's network is also a
//! network of the Mac (seen on macOS 26 inside another VM: both use 192.168.64.0/24), the
//! Mac sends the answers for the VM out of its own interface, and the VM cannot reach the
//! internet although its DNS answers. Before a start, [`plan`] moves the VM to a free
//! subnet where macOS allows it (26 and later); after it, [`Mac::conflict`] says whether
//! the Mac routes the VM's address to the VM.

use crate::vm::network::{GuestNetwork, mask};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

/// `shared`, or a network like `192.168.80.0/24`, for the VM's network.
pub const VARIABLE: &str = "PODBAG_VM_SUBNET";

/// The first network macOS gives its VMs, and its address there.
const SHARED: (Ipv4Addr, u8) = (Ipv4Addr::new(192, 168, 64, 0), 24);
const SHARED_GATEWAY: Ipv4Addr = Ipv4Addr::new(192, 168, 64, 1);

/// An address only the default route reaches (TEST-NET-1).
const ELSEWHERE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

/// An IPv4 address of one of the Mac's interfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub address: Ipv4Addr,
    pub prefix: u8,
}

impl Interface {
    fn has(&self, address: Ipv4Addr) -> bool {
        let mask = mask(self.prefix);
        u32::from(self.address) & mask == u32::from(address) & mask
    }
}

/// The VM's network is also one of the Mac's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// The VM's network, like `192.168.64.0/24`.
    pub network: String,
    /// Where the Mac sends that network instead, like `en0, 192.168.64.4/24`.
    pub via: String,
    /// What ends it.
    pub fix: String,
}

impl Conflict {
    /// One line for `podbag check` and the logs.
    pub fn detail(&self) -> String {
        format!(
            "{} is also a network of the Mac ({}): the VM cannot reach the internet",
            self.network, self.via
        )
    }

    /// The message of a command, after `podbag: `.
    pub fn message(&self) -> String {
        format!(
            "the VM cannot reach the internet\n  cause: its network {} is also a network of the Mac ({})\n  fix:   {}",
            self.network, self.via, self.fix
        )
    }
}

/// How the VM gets its network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The network macOS shares between VMs (a NAT attachment).
    Shared,
    /// A network of the VM's own on this subnet.
    Own(Ipv4Addr, u8),
}

/// The choice for the next start, and what to write in the log about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub choice: Choice,
    pub note: Option<String>,
    /// The user asked for the shared network: a conflict is theirs to end.
    pub forced: bool,
    /// podbag chose the subnet itself: when vmnet refuses it, another one will do.
    pub moved: bool,
}

impl Plan {
    /// The subnet of the VM's own network, when it gets one.
    pub fn subnet(&self) -> Option<(Ipv4Addr, u8)> {
        match self.choice {
            Choice::Shared => None,
            Choice::Own(subnet, prefix) => Some((subnet, prefix)),
        }
    }

    /// What ends a conflict on the network this plan gave.
    pub fn fix(&self) -> String {
        if self.forced {
            format!("unset {VARIABLE}, then podbag vm restart")
        } else {
            "podbag vm restart".into()
        }
    }
}

/// What the Mac's routing says: its interfaces, and the local address it sends from to
/// reach an address (None when it has no route).
pub struct Mac<'a> {
    pub interfaces: Vec<Interface>,
    pub source: Box<dyn Fn(Ipv4Addr) -> Option<Ipv4Addr> + 'a>,
}

impl Mac<'_> {
    /// This Mac, as it is now.
    pub fn this() -> Mac<'static> {
        Mac {
            interfaces: interfaces(),
            source: Box::new(source),
        }
    }

    fn named(&self, address: Ipv4Addr) -> String {
        match self.interfaces.iter().find(|i| i.address == address) {
            Some(i) => format!("{}, {}/{}", i.name, i.address, i.prefix),
            None => address.to_string(),
        }
    }

    /// Where the Mac sends `address` when it has a route of its own for it: an interface
    /// on that network, or a route other than the default one (a VPN's).
    fn own_route(&self, address: Ipv4Addr) -> Option<String> {
        let from = (self.source)(address)?;
        let on_link = self
            .interfaces
            .iter()
            .any(|i| i.address == from && i.has(address));
        (on_link || (self.source)(ELSEWHERE) != Some(from)).then(|| self.named(from))
    }

    /// Whether the Mac already has the network macOS would share with the VM.
    fn shared_taken(&self) -> Option<String> {
        let guest = Ipv4Addr::from(u32::from(SHARED.0) + 2);
        // The Mac's own address on the shared network: the network is up, and it works.
        if (self.source)(guest) == Some(SHARED_GATEWAY) {
            return None;
        }
        self.own_route(guest)
    }

    /// The first 192.168.N.0/24 after `subnet` that the Mac does not route itself.
    pub fn free_subnet_after(&self, subnet: Ipv4Addr) -> Option<(Ipv4Addr, u8)> {
        let after = match subnet.octets() {
            [192, 168, n, _] => n,
            _ => SHARED.0.octets()[2],
        };
        (after.saturating_add(1)..=254)
            .map(|n| Ipv4Addr::new(192, 168, n, 0))
            .find(|subnet| {
                let guest = Ipv4Addr::from(u32::from(*subnet) + 2);
                !self.interfaces.iter().any(|i| i.has(guest)) && self.own_route(guest).is_none()
            })
            .map(|subnet| (subnet, 24))
    }

    /// Whether the Mac sends the running VM's address somewhere else than to the VM.
    pub fn conflict(&self, guest: &GuestNetwork, fix: String) -> Option<Conflict> {
        let from = (self.source)(guest.address)?;
        (from != guest.gateway).then(|| Conflict {
            network: guest.cidr(),
            via: self.named(from),
            fix,
        })
    }
}

/// How the next VM gets its network: what `PODBAG_VM_SUBNET` says, or the shared network
/// unless the Mac has it already and this macOS can give the VM another.
pub fn plan(setting: Option<&str>, mac: &Mac<'_>, own_networks: bool) -> Result<Plan, String> {
    let shared = |note, forced| Plan {
        choice: Choice::Shared,
        note,
        forced,
        moved: false,
    };
    match setting.map(str::trim).filter(|s| !s.is_empty()) {
        Some("shared") => Ok(shared(None, true)),
        Some(text) => {
            let (subnet, prefix) = crate::network::parse_cidr(text).map_err(|_| {
                format!(
                    "{VARIABLE} must be `shared` or a network like 192.168.80.0/24, not {text:?}"
                )
            })?;
            if !own_networks {
                return Err(format!(
                    "{VARIABLE} needs macOS 26 or later: this macOS chooses the VM's network itself"
                ));
            }
            Ok(Plan {
                choice: Choice::Own(subnet, prefix),
                note: Some(format!(
                    "the VM's network is {subnet}/{prefix} ({VARIABLE})"
                )),
                forced: false,
                moved: false,
            })
        }
        None => {
            let Some(via) = mac.shared_taken() else {
                return Ok(shared(None, false));
            };
            let taken = format!(
                "{}/{} is also a network of the Mac ({via})",
                SHARED.0, SHARED.1
            );
            match mac.free_subnet_after(SHARED.0).filter(|_| own_networks) {
                Some((subnet, prefix)) => Ok(Plan {
                    choice: Choice::Own(subnet, prefix),
                    note: Some(format!("{taken}: the VM's network is {subnet}/{prefix}")),
                    forced: false,
                    moved: true,
                }),
                None => Ok(shared(
                    Some(format!("{taken}, and the VM cannot get another")),
                    false,
                )),
            }
        }
    }
}

/// The IPv4 addresses of this Mac's interfaces.
fn interfaces() -> Vec<Interface> {
    let mut found = Vec::new();
    // SAFETY: getifaddrs gives a list that stays valid until freeifaddrs; each entry's
    // pointers are checked before use, and only AF_INET addresses are read as sockaddr_in.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return found;
        }
        let mut next = list;
        while let Some(entry) = next.as_ref() {
            next = entry.ifa_next;
            let ipv4 = |address: *const libc::sockaddr| {
                (!address.is_null() && i32::from((*address).sa_family) == libc::AF_INET).then(
                    || {
                        let bits = (*address.cast::<libc::sockaddr_in>()).sin_addr.s_addr;
                        Ipv4Addr::from(u32::from_be(bits))
                    },
                )
            };
            let Some(address) = ipv4(entry.ifa_addr) else {
                continue;
            };
            // A netmask's family is not always set: its address is read all the same.
            let netmask = (!entry.ifa_netmask.is_null()).then(|| {
                u32::from_be(
                    (*entry.ifa_netmask.cast::<libc::sockaddr_in>())
                        .sin_addr
                        .s_addr,
                )
            });
            found.push(Interface {
                name: std::ffi::CStr::from_ptr(entry.ifa_name)
                    .to_string_lossy()
                    .into_owned(),
                address,
                prefix: netmask.map_or(32, |m| m.count_ones() as u8),
            });
        }
        libc::freeifaddrs(list);
    }
    found
}

/// The local address this Mac sends from to reach `to`: what its routing table says,
/// without a packet (a UDP socket only looks the route up when it connects).
fn source(to: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((to, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(address) if !address.is_unspecified() => Some(address),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(name: &str, address: [u8; 4], prefix: u8) -> Interface {
        Interface {
            name: name.into(),
            address: address.into(),
            prefix,
        }
    }

    /// A Mac whose routes are `(network, prefix, source)`, most specific first, then the
    /// default route from `default`.
    fn mac<'a>(
        interfaces: Vec<Interface>,
        routes: &'a [([u8; 4], u8, [u8; 4])],
        default: Option<[u8; 4]>,
    ) -> Mac<'a> {
        Mac {
            interfaces,
            source: Box::new(move |to| {
                routes
                    .iter()
                    .find(|(network, prefix, _)| {
                        u32::from(Ipv4Addr::from(*network)) & mask(*prefix)
                            == u32::from(to) & mask(*prefix)
                    })
                    .map(|(_, _, from)| Ipv4Addr::from(*from))
                    .or(default.map(Ipv4Addr::from))
            }),
        }
    }

    const GUEST: GuestNetwork = GuestNetwork {
        address: Ipv4Addr::new(192, 168, 64, 2),
        prefix: 24,
        gateway: Ipv4Addr::new(192, 168, 64, 1),
    };

    /// The macOS 26 host in issue 224: itself a VM on 192.168.64.0/24.
    fn nested<'a>(routes: &'a [([u8; 4], u8, [u8; 4])]) -> Mac<'a> {
        mac(
            vec![interface("en0", [192, 168, 64, 4], 24)],
            routes,
            Some([192, 168, 64, 4]),
        )
    }

    #[test]
    fn a_mac_on_the_shared_network_moves_the_vm_to_a_free_one() {
        let routes = [([192, 168, 64, 0], 24, [192, 168, 64, 4])];
        let plan = plan(None, &nested(&routes), true).unwrap();
        assert_eq!(plan.choice, Choice::Own(Ipv4Addr::new(192, 168, 65, 0), 24));
        assert_eq!(
            plan.note.as_deref(),
            Some(
                "192.168.64.0/24 is also a network of the Mac (en0, 192.168.64.4/24): \
                 the VM's network is 192.168.65.0/24"
            )
        );
        assert_eq!(plan.fix(), "podbag vm restart");
    }

    #[test]
    fn an_older_macos_keeps_the_shared_network_and_says_so() {
        let routes = [([192, 168, 64, 0], 24, [192, 168, 64, 4])];
        let plan = plan(None, &nested(&routes), false).unwrap();
        assert_eq!(plan.choice, Choice::Shared);
        assert!(plan.note.unwrap().ends_with("the VM cannot get another"));
    }

    #[test]
    fn a_mac_elsewhere_keeps_the_shared_network() {
        // No VM network yet: only the default route reaches 192.168.64.2.
        let home = mac(
            vec![interface("en0", [192, 168, 219, 104], 24)],
            &[([192, 168, 219, 0], 24, [192, 168, 219, 104])],
            Some([192, 168, 219, 104]),
        );
        let quiet = Plan {
            choice: Choice::Shared,
            note: None,
            forced: false,
            moved: false,
        };
        assert_eq!(plan(None, &home, true).unwrap(), quiet);
        // Another VM has the shared network up: the Mac's address there is the gateway.
        let routes = [
            ([192, 168, 64, 0], 24, [192, 168, 64, 1]),
            ([192, 168, 219, 0], 24, [192, 168, 219, 104]),
        ];
        let with_bridge = mac(
            vec![
                interface("en0", [192, 168, 219, 104], 24),
                interface("bridge100", [192, 168, 64, 1], 24),
            ],
            &routes,
            Some([192, 168, 219, 104]),
        );
        assert_eq!(plan(None, &with_bridge, true).unwrap(), quiet);
        // A Mac without any route keeps it too.
        assert_eq!(
            plan(None, &mac(Vec::new(), &[], None), true).unwrap(),
            quiet
        );
    }

    #[test]
    fn a_free_subnet_is_not_an_interfaces_or_a_vpns() {
        // en0 has 192.168.64.0/23 (so 192.168.65.0/24 too); a VPN routes 192.168.66.0/24.
        let routes = [
            ([192, 168, 64, 0], 23, [192, 168, 64, 4]),
            ([192, 168, 66, 0], 24, [10, 8, 0, 2]),
        ];
        let wide = mac(
            vec![
                interface("en0", [192, 168, 64, 4], 23),
                interface("utun3", [10, 8, 0, 2], 32),
            ],
            &routes,
            Some([192, 168, 64, 4]),
        );
        assert_eq!(
            plan(None, &wide, true).unwrap().choice,
            Choice::Own(Ipv4Addr::new(192, 168, 67, 0), 24)
        );
    }

    #[test]
    fn a_vpn_route_for_the_shared_network_is_taken_too() {
        let routes = [([192, 168, 64, 0], 24, [10, 8, 0, 2])];
        let vpn = mac(
            vec![
                interface("en0", [10, 0, 0, 5], 24),
                interface("utun3", [10, 8, 0, 2], 32),
            ],
            &routes,
            Some([10, 0, 0, 5]),
        );
        let plan = plan(None, &vpn, true).unwrap();
        assert_eq!(plan.choice, Choice::Own(Ipv4Addr::new(192, 168, 65, 0), 24));
        assert!(plan.note.unwrap().contains("(utun3, 10.8.0.2/32)"));
    }

    #[test]
    fn the_setting_chooses_the_network() {
        let home = mac(Vec::new(), &[], None);
        let own = plan(Some("192.168.80.0/24"), &home, true).unwrap();
        assert_eq!(own.choice, Choice::Own(Ipv4Addr::new(192, 168, 80, 0), 24));
        let routes = [([192, 168, 64, 0], 24, [192, 168, 64, 4])];
        let shared = plan(Some("shared"), &nested(&routes), true).unwrap();
        assert_eq!(shared.choice, Choice::Shared);
        assert_eq!(
            shared.fix(),
            "unset PODBAG_VM_SUBNET, then podbag vm restart"
        );
        assert!(
            plan(Some("192.168.80.1/24"), &home, true)
                .unwrap_err()
                .contains("192.168.80.0/24")
        );
        assert!(
            plan(Some("192.168.80.0/24"), &home, false)
                .unwrap_err()
                .contains("macOS 26")
        );
        assert_eq!(plan(Some(" "), &home, true).unwrap().choice, Choice::Shared);
    }

    #[test]
    fn answers_that_leave_through_the_macs_interface_are_a_conflict() {
        // As recorded on the runner: 192.168.64/24 belongs to en0, not to bridge100.
        let routes = [([192, 168, 64, 0], 24, [192, 168, 64, 4])];
        let conflict = nested(&routes)
            .conflict(&GUEST, "podbag vm restart".into())
            .unwrap();
        assert_eq!(conflict.network, "192.168.64.0/24");
        assert_eq!(conflict.via, "en0, 192.168.64.4/24");
        assert_eq!(
            conflict.detail(),
            "192.168.64.0/24 is also a network of the Mac (en0, 192.168.64.4/24): \
             the VM cannot reach the internet"
        );
        assert_eq!(
            conflict.message(),
            "the VM cannot reach the internet\n  \
             cause: its network 192.168.64.0/24 is also a network of the Mac (en0, 192.168.64.4/24)\n  \
             fix:   podbag vm restart"
        );
    }

    #[test]
    fn a_vm_the_mac_reaches_through_its_gateway_has_no_conflict() {
        let routes = [
            ([192, 168, 64, 0], 24, [192, 168, 64, 1]),
            ([192, 168, 219, 0], 24, [192, 168, 219, 104]),
        ];
        let healthy = mac(
            vec![
                interface("en0", [192, 168, 219, 104], 24),
                interface("bridge100", [192, 168, 64, 1], 24),
            ],
            &routes,
            Some([192, 168, 219, 104]),
        );
        assert_eq!(healthy.conflict(&GUEST, String::new()), None);
        // No route at all says nothing.
        assert_eq!(
            mac(Vec::new(), &[], None).conflict(&GUEST, String::new()),
            None
        );
    }

    #[test]
    fn this_mac_has_its_loopback_and_reaches_it() {
        let mac = Mac::this();
        let loopback = Ipv4Addr::LOCALHOST;
        assert!(
            mac.interfaces
                .iter()
                .any(|i| i.address == loopback && i.prefix == 8),
            "{:?}",
            mac.interfaces
        );
        assert_eq!((mac.source)(loopback), Some(loopback));
    }
}
