// SPDX-License-Identifier: GPL-3.0-or-later
//! The relay of the self-hosting bundle (`deploy/`) serves players and nobody else: what it
//! refuses as a peer, and that it has no secret of its own (v3.8.4).
//!
//! What coturn makes of the file was tried with the program itself, by asking it for a
//! permission towards each of these addresses; this holds the file to it.

use std::net::IpAddr;

const CONF: &str = include_str!("../../../deploy/turnserver.conf");
const COMPOSE: &str = include_str!("../../../deploy/docker-compose.yml");

/// An address as coturn holds it against a range: one that has an IPv4 address in it, in
/// either of two forms, as that one.
fn held(ip: IpAddr) -> IpAddr {
    let IpAddr::V6(v6) = ip else { return ip };
    let [high @ .., a, b, c, d] = v6.octets();
    let within = high == [0; 12] || high == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF];
    if within && !v6.is_loopback() {
        IpAddr::from([a, b, c, d])
    } else {
        ip
    }
}

fn refused(ip: &str) -> bool {
    let ip = held(ip.parse().expect(ip));
    let ranges = CONF
        .lines()
        .filter_map(|l| l.strip_prefix("denied-peer-ip="));
    ranges.into_iter().any(|range| {
        let (first, last) = range.split_once('-').expect(range);
        let (first, last): (IpAddr, IpAddr) = (first.parse().unwrap(), last.parse().unwrap());
        assert!(
            first <= last && first.is_ipv4() == last.is_ipv4(),
            "{range}"
        );
        ip.is_ipv4() == first.is_ipv4() && first <= ip && ip <= last
    })
}

/// The first and the last address of every range that no player of another network has.
#[test]
fn the_relay_reaches_no_private_network() {
    for ends in [
        ["0.0.0.0", "0.255.255.255"],
        ["10.0.0.0", "10.255.255.255"],
        ["100.64.0.0", "100.127.255.255"],
        ["127.0.0.0", "127.255.255.255"],
        ["169.254.0.0", "169.254.255.255"],
        ["169.254.169.254", "fd00:ec2::254"],
        ["172.16.0.0", "172.31.255.255"],
        ["192.0.0.0", "192.0.0.255"],
        ["192.168.0.0", "192.168.255.255"],
        ["198.18.0.0", "198.19.255.255"],
        ["224.0.0.0", "255.255.255.255"],
        ["::ffff:10.0.0.0", "::ffff:192.168.255.255"],
        ["::10.0.0.1", "::ffff:169.254.169.254"],
        ["64:ff9b::", "64:ff9b::ffff:ffff"],
        ["64:ff9b:1::", "100::1"],
        ["2002:a00::", "2002:c0a8:ffff::1"],
        ["2001::1", "2001:db8::1"],
        ["fc00::", "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"],
        ["::1", "::1"],
        ["fe80::", "febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff"],
        ["fec0::1", "ff02::1"],
    ] {
        for ip in ends {
            assert!(refused(ip), "{ip} would be relayed to");
        }
    }
}

#[test]
fn the_relay_reaches_players() {
    for ip in [
        "1.1.1.1",
        "9.255.255.255",
        "11.0.0.0",
        "100.63.255.255",
        "100.128.0.0",
        "172.15.255.255",
        "172.32.0.0",
        "192.167.255.255",
        "198.17.255.255",
        "223.255.255.255",
        "::ffff:1.1.1.1",
        "2001:200::1",
        "2606:4700::1111",
        "3fff:ffff::1",
    ] {
        assert!(!refused(ip), "{ip} is a player's address");
    }
    // Every IPv4 address is held against the IPv6 ranges in this form too.
    for v6 in CONF
        .lines()
        .filter_map(|l| l.strip_prefix("denied-peer-ip="))
    {
        assert!(!v6.starts_with("::-"), "{v6} has every IPv4 address in it");
    }
}

#[test]
fn the_bundle_has_no_secret_of_its_own() {
    let user = COMPOSE.lines().find(|l| l.contains("--user=")).expect("it");
    assert!(user.contains("${TURN_SECRET:?"), "{user}");
}
