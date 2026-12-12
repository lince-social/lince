//! Prepare a LAN without touching a live interface, routing table, or resolver.
#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Error, ErrorKind::InvalidInput},
    net::Ipv4Addr,
    path::Path,
};

const HELP: &str = "lince lan create NEW_DIRECTORY --interface LAN --address PRIVATE_IP
    [--domain home.arpa] [--host NAME=IP]... [--share-uplink DNS_IP]

Prepare a dedicated IPv4 /24 with DHCP addresses .100 through .199.
Reserve other addresses for static hosts. Private DNS works offline by default.
Only --share-uplink enables DNS forwarding and networkd masquerading.
Review the output before deployment. This command never activates services.";

fn invalid(msg: &str) -> Error {
    Error::new(InvalidInput, msg)
}

fn label(value: &str) -> bool {
    (1..=63).contains(&value.len())
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

struct Plan {
    nic: String,
    ip: Ipv4Addr,
    domain: String,
    hosts: BTreeMap<String, Ipv4Addr>,
    upstream: Option<Ipv4Addr>,
}

impl Plan {
    fn parse(options: &[String]) -> io::Result<Self> {
        let mut nic = None;
        let mut ip = None;
        let mut domain = None;
        let mut upstream = None;
        let mut hosts = BTreeMap::new();
        let mut opts = options.iter();
        let address = |s: &str| {
            s.parse::<Ipv4Addr>()
                .map_err(|_| invalid("Expected an IPv4 address"))
        };
        while let Some(opt) = opts.next() {
            let v = opts.next().ok_or_else(|| invalid(HELP))?;
            match opt.as_str() {
                "--interface" if nic.is_none() => nic = Some(v.clone()),
                "--address" if ip.is_none() => ip = Some(address(v)?),
                "--domain" if domain.is_none() => domain = Some(v.to_ascii_lowercase()),
                "--share-uplink" if upstream.is_none() => upstream = Some(address(v)?),
                "--host" => {
                    let (name, addr) = v
                        .split_once('=')
                        .ok_or_else(|| invalid("Expected NAME=IP"))?;
                    if !label(name)
                        || hosts
                            .insert(name.to_ascii_lowercase(), address(addr)?)
                            .is_some()
                    {
                        return Err(invalid("Host names must be unique DNS labels"));
                    }
                }
                _ => return Err(invalid(HELP)),
            }
        }
        let nic = nic.ok_or_else(|| invalid(HELP))?;
        if nic.is_empty()
            || nic.len() > 15
            || nic == "lo"
            || !nic.as_bytes()[0].is_ascii_alphanumeric()
            || !nic
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
        {
            return Err(invalid("Choose a single dedicated LAN interface"));
        }
        let ip = ip.ok_or_else(|| invalid(HELP))?;
        if !ip.is_private() {
            return Err(invalid("Choose a private IPv4 address"));
        }
        let domain = domain.unwrap_or_else(|| "home.arpa".into());
        if domain.len() > 189
            || !domain.contains('.')
            || !domain.split('.').all(label)
            || domain.ends_with(".local")
            || domain.ends_with(".arpa") && domain != "home.arpa" && !domain.ends_with(".home.arpa")
        {
            return Err(invalid(
                "Use home.arpa or a DNS subdomain you control. .local is reserved for mDNS",
            ));
        }
        if hosts.insert("lince".into(), ip).is_some() {
            return Err(invalid("The name lince is reserved for this computer"));
        }
        let mut seen = [false; 256];
        for addr in hosts.values() {
            let last = addr.octets()[3];
            if addr.octets()[..3] != ip.octets()[..3]
                || matches!(last, 0 | 100..=199 | 255)
                || seen[last as usize]
            {
                return Err(invalid(
                    "Use unique static addresses in the same /24, outside .0, .100–.199 and .255",
                ));
            }
            seen[last as usize] = true;
        }
        if let Some(addr) = upstream
            && (addr.octets()[..3] == ip.octets()[..3]
                || addr.is_loopback()
                || addr.is_link_local()
                || matches!(addr.octets()[0], 0 | 224..=255))
        {
            return Err(invalid("Choose an upstream DNS server outside the LAN"));
        }
        Ok(Self {
            nic,
            ip,
            domain,
            hosts,
            upstream,
        })
    }

    fn files(&self) -> Vec<(&'static str, String)> {
        let Self {
            nic,
            ip,
            domain,
            hosts,
            upstream,
        } = self;
        let [a, b, c, _] = ip.octets();
        let net = format!("{a}.{b}.{c}");
        let reverse = format!("{c}.{b}.{a}.in-addr.arpa");
        let mut dns = format!(
            r#"listen_addrs_ipv4 = ["{ip}"]
listen_addrs_ipv6 = []
allow_networks = ["{net}.0/24"]

[[zones]]
zone = "{domain}"
zone_type = "Primary"
file = "lan.zone"

[[zones]]
zone = "{reverse}"
zone_type = "Primary"
file = "reverse.zone"
"#
        );
        if let Some(addr) = upstream {
            dns.push_str(&format!(
                r#"
[[zones]]
zone = "."
zone_type = "External"
[zones.stores]
type = "forward"
[[zones.stores.name_servers]]
ip = "{addr}"
connections = [{{ protocol = {{ type = "udp" }} }}, {{ protocol = {{ type = "tcp" }} }}]
"#
            ));
        }
        let zone = |origin: &str| {
            format!(
                "$ORIGIN {origin}.\n$TTL 300\n@ IN SOA lince.{domain}. hostmaster.{domain}. ( 1 3600 600 86400 300 )\n@ IN NS lince.{domain}.\n"
            )
        };
        let mut forward = zone(domain);
        let mut ptr = zone(&reverse);
        for (host, addr) in hosts {
            forward.push_str(&format!("{host} IN A {addr}\n"));
            ptr.push_str(&format!("{} IN PTR {host}.{domain}.\n", addr.octets()[3]));
        }
        let dhcp = format!(
            r#"interfaces: ["{nic}"]
bootp_enable: false
networks:
  {net}.0/24:
    server_id: {ip}
    authoritative: true
    ranges:
      - start: {net}.100
        end: {net}.199
        config:
          lease_time: {{default: 3600, min: 1200, max: 86400}}
        options:
          values:
            1: {{type: ip, value: 255.255.255.0}}
            3: {{type: ip, value: [{ip}]}}
            6: {{type: ip, value: [{ip}]}}
            15: {{type: str, value: "{domain}"}}
"#
        );
        let share = if upstream.is_some() { "ipv4" } else { "no" };
        let link = format!(
            "[Match]\nName={nic}\n\n[Network]\nAddress={ip}/24\nDHCP=no\nIPv6AcceptRA=no\nIPMasquerade={share}\nConfigureWithoutCarrier=yes\n"
        );
        vec![
            ("hickory.toml", dns),
            ("lan.zone", forward),
            ("reverse.zone", ptr),
            ("dora.yaml", dhcp),
            ("20-lince-lan.network", link),
            ("lince-dns.service", include_str!("dns.service").into()),
            ("lince-dhcp.service", include_str!("dhcp.service").into()),
        ]
    }
}

pub fn run(args: &[String]) -> io::Result<()> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!("{HELP}");
        return Ok(());
    }
    let [command, dir, options @ ..] = args else {
        return Err(invalid(HELP));
    };
    if command != "create" {
        return Err(invalid(HELP));
    }
    let plan = Plan::parse(options)?;
    let dir = Path::new(dir);
    fs::create_dir(dir)?;
    for (name, body) in plan.files() {
        use std::io::Write;
        fs::File::create_new(dir.join(name))?.write_all(body.as_bytes())?;
    }
    println!(
        "Prepared lince.{} at {}/24 on {} in {}. No services activated.",
        plan.domain,
        plan.ip,
        plan.nic,
        dir.display()
    );
    if plan.upstream.is_none() {
        println!("Local DNS only. Keep this segment isolated from other DHCP servers.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan(options: &str) -> io::Result<Plan> {
        Plan::parse(
            &format!("--interface lan0 --address 10.42.0.1 {options}")
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    }
    #[test]
    fn local_by_default() {
        let files: BTreeMap<_, _> = plan("--host library=10.42.0.2")
            .unwrap()
            .files()
            .into_iter()
            .collect();
        assert!(!files["hickory.toml"].contains("forward"));
        assert!(files["reverse.zone"].contains("2 IN PTR library.home.arpa."));
        assert!(files["dora.yaml"].contains("6: {type: ip, value: [10.42.0.1]}"));
        assert!(files["20-lince-lan.network"].contains("IPMasquerade=no"));
    }
    #[test]
    fn forwarding_is_explicit() {
        let files: BTreeMap<_, _> = plan("--share-uplink 192.168.1.1")
            .unwrap()
            .files()
            .into_iter()
            .collect();
        assert!(files["hickory.toml"].contains("192.168.1.1"));
        assert!(files["20-lince-lan.network"].contains("IPMasquerade=ipv4"));
    }
    #[test]
    fn rejects_conflicts_and_configuration_injection() {
        for option in [
            "--domain test.local",
            "--domain ..foo",
            "--domain a.b#",
            "--host lince=10.42.0.4",
            "--host x=10.42.0.120",
            "--host x=10.42.0.1",
            "--host x=10.42.1.2",
            "--host X=10.42.0.2 --host x=10.42.0.3",
            "--share-uplink 10.42.0.1",
        ] {
            assert!(plan(option).is_err(), "{option}");
        }
    }
}
