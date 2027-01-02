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
        ["3fff::", "3fff:fff:ffff:ffff:ffff:ffff:ffff:ffff"],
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

/// The relay starts with a secret that somebody made, and with no other. Its start script
/// runs here in front of a program that says what it was started with.
#[cfg(unix)]
#[test]
fn the_relay_starts_with_a_secret_that_was_made() {
    use std::os::unix::fs::PermissionsExt as _;
    for line in [
        r#"entrypoint: ["/bin/sh", "/start-turn.sh"]"#,
        "- ./start-turn.sh:/start-turn.sh:ro",
    ] {
        assert!(COMPOSE.lines().any(|l| l.trim() == line), "{line}");
    }
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../deploy/start-turn.sh");
    let bin = std::env::temp_dir().join(format!("rustynes-start-turn-{}", std::process::id()));
    std::fs::create_dir_all(&bin).expect("a folder");
    let entry = bin.join("docker-entrypoint.sh");
    std::fs::write(&entry, "#!/bin/sh\nprintf 'started %s' \"$*\"\n").expect("write");
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let start = |args: &[&str]| {
        let out = std::process::Command::new("/bin/sh")
            .arg(script)
            .args(args)
            .env("PATH", &path)
            .output()
            .expect("a shell");
        let text = |b: Vec<u8>| String::from_utf8(b).expect("text");
        (out.status.code(), text(out.stdout), text(out.stderr))
    };
    // As `openssl rand` makes them, and one of 24 characters.
    let made = "3f9a0c7be1d24586";
    for good in [
        made.repeat(2),
        made.repeat(4),
        "k7+Q/x9ZbT2=mW4vR8nL5cYd".into(),
    ] {
        for option in ["--user=me:", "--static-auth-secret="] {
            let secret = format!("{option}{good}");
            let (code, out, _) = start(&["-c", "/conf", &secret, "--realm=r"]);
            assert_eq!(code, Some(0), "{good}");
            assert_eq!(out, format!("started -c /conf {secret} --realm=r"));
        }
    }
    for bad in [
        "",
        "changeme",
        "secret",
        "3f9a0c7be1d24586abcdef0",
        "ChangeMe-ChangeMe-ChangeMe",
        "please_CHANGE_ME_before_you_start",
        "<your-strong-secret-goes-here>",
        "Pass-Word-for-the-relay-0123456789",
        "PLACEHOLDER.0123456789.abcdef",
        "abababababababababababababababab",
        "3f9a0c7be1d24586$HOME3f9a0c7be1d24586",
        "3f9a0c7be1d24586 3f9a0c7be1d24586",
    ] {
        for option in ["--user=me:", "--static-auth-secret="] {
            let (code, out, why) = start(&["-c", "/conf", &format!("{option}{bad}")]);
            assert_eq!((code, out.as_str()), (Some(78), ""), "{bad:?} was taken");
            assert!(why.contains("openssl rand -hex 32"), "{why}");
            assert!(bad.len() < 9 || !why.contains(bad), "it is printed: {why}");
        }
    }
    let good = made.repeat(2);
    for (user, realm) in [("me$HOME", "r"), ("me", "a b"), ("me", "`x`")] {
        let args = [format!("--user={user}:{good}"), format!("--realm={realm}")];
        let (code, out, _) = start(&[&args[0], &args[1]]);
        assert_eq!((code, out.as_str()), (Some(78), ""), "{user} {realm}");
    }
    let user = format!("--user=me:{good}");
    for (option, taken) in [
        ("--external-ip=192.0.2.1/10.0.0.1", true),
        ("--log-file=$HOME", false),
    ] {
        let (code, _, why) = start(&[&user, option]);
        assert_eq!(code, Some(if taken { 0 } else { 78 }), "{option}: {why}");
        assert!(taken || why.contains("--log-file"), "{why}");
    }
    let (code, _, why) = start(&[&format!("--user=:{good}")]);
    assert_eq!(code, Some(78), "a secret of nobody");
    assert!(why.contains("TURN_USER"), "{why}");
    let (code, ..) = start(&["-c", "/conf"]);
    assert_eq!(code, Some(78), "no secret at all");
    let _ = std::fs::remove_dir_all(&bin);
}
