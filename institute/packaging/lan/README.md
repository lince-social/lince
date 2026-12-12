# Run a local network from a Lince machine

Use a dedicated Ethernet port connected to an isolated switch or a Wi-Fi access point in bridge mode. Only one DHCP server should serve this segment. Keep the machine's existing management connection on another interface. Check for other DNS servers bound to all addresses before starting.

The Linux app generates configuration. [Hickory DNS](https://github.com/hickory-dns/hickory-dns) serves a local zone and [Dora](https://github.com/bluecatengineering/dora) leases IPv4 addresses. The services can stay up while Lince is closed. They run as separate system users and have no reason to read your Lince data.

## Prepare offline

Download the Lince binary and the two service artifacts from the **Rust LAN services** workflow while online. Keep their license and source notices. Replace `lan0` with the dedicated port. Choose a private /24 that does not overlap other networks on the machine.

```sh
lince lan create plan --interface lan0 --address 10.42.0.1 --host library=10.42.0.2
./hickory-dns --validate -c plan/hickory.toml -z "$PWD/plan"
```

The command creates a new directory and leaves the network alone. Review all seven files. Addresses .100 through .199 are dynamic. Configure any named servers such as the library with static addresses outside this pool. Clients receive the Lince machine as their DNS server and router. They can reach `lince.home.arpa` and `library.home.arpa` offline. Only configured servers get names. The local zone also supports reverse lookups. Use `--domain` with a subdomain you control on a nonresidential network.

## Deploy on Linux with systemd-networkd

These steps assume networkd already manages the dedicated port. On other systems set the same static address using the host network manager and omit the .network file and networkctl steps. The firewall needs to accept DNS over UDP and TCP port 53 and DHCP over UDP port 67 on the LAN only. Keep the DHCP management API on loopback. If you want clients to reach Lince itself, configure its listener and access policy separately.

After reviewing the plan, install binaries and configuration as the system administrator. The service paths below match the generated unit files.

```sh
install -d /usr/local/libexec/lince-lan /etc/lince-lan /etc/systemd/network
install -m755 hickory-dns dora /usr/local/libexec/lince-lan/
install -m644 plan/*.zone plan/hickory.toml plan/dora.yaml /etc/lince-lan/
install -m644 plan/*.service /etc/systemd/system/
install -m644 plan/20-lince-lan.network /etc/systemd/network/
networkctl reload
networkctl reconfigure lan0
systemctl daemon-reload
systemctl enable --now lince-dns.service lince-dhcp.service
```

Connect a client, renew its DHCP lease, then query `lince.home.arpa` and the library address using the offered DNS server. Repeat after unplugging the upstream connection. A client that overrides its DNS server may need to select network DNS for the private domain.

## Optional uplink and rollback

External names are refused by default. A working uplink is necessary for internet access. On a dedicated gateway, add `--share-uplink DNS_IP` at creation time to forward external DNS queries to that resolver and enable [networkd IPv4 masquerading](https://www.freedesktop.org/software/systemd/man/257/systemd.network.html). Review forwarding and firewall policy first, especially where multiple uplinks or private networks are present. On other network managers, configure routing separately. Disabling masquerading in a new plan does not disable any existing host forwarding rules.

To retire this network, stop and disable both units, restore the previous dedicated port configuration and firewall rules, and reconfigure that port. Keep the lease database in /var/lib/lince-dhcp if restarting with the same pool. Avoid replacing a running DHCP service until its clients can renew safely.

## Reproduce the isolated test

The test uses two disposable Linux network namespaces. Give it the downloaded app (or the standalone lince-lan command) and a directory containing both service executables. It checks a DHCP offer and acknowledgement, forward and reverse DNS, refusal of external queries, and optional forwarding to a second DNS server inside the isolated test.

```sh
unshare --map-root-user --net --fork python3 institute/packaging/lan/test.py /path/to/lince /path/to/services
```
