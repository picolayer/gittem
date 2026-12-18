#!/bin/bash
# Run inside gm-newdev after every start.
# 1. Block the Mac host (the Lima gateway 192.168.5.2): every packet to it is rejected.
# 2. DNS: the VM's resolver is the host's DNS proxy on 192.168.5.2, which (1) blocks, so DNS
#    queries addressed to it are rewritten (nat OUTPUT, before the filter) to a public resolver.
#    Nothing reaches the host. Neither rule persists across a reboot.
set -e
sudo iptables -t nat -C OUTPUT -d 192.168.5.2 -p udp --dport 53 -j DNAT --to-destination 1.1.1.1:53 2>/dev/null || sudo iptables -t nat -I OUTPUT -d 192.168.5.2 -p udp --dport 53 -j DNAT --to-destination 1.1.1.1:53
sudo iptables -t nat -C OUTPUT -d 192.168.5.2 -p tcp --dport 53 -j DNAT --to-destination 1.1.1.1:53 2>/dev/null || sudo iptables -t nat -I OUTPUT -d 192.168.5.2 -p tcp --dport 53 -j DNAT --to-destination 1.1.1.1:53
sudo iptables -C OUTPUT -d 192.168.5.2 -j REJECT 2>/dev/null || sudo iptables -I OUTPUT -d 192.168.5.2 -j REJECT
sudo iptables -S OUTPUT | grep -q -- "-d 192.168.5.2/32 -j REJECT" && echo "host block: in place"
timeout 3 bash -c 'echo > /dev/tcp/192.168.5.2/22' 2>/dev/null && { echo "HOST REACHABLE: abort"; exit 1; } || echo "host 192.168.5.2:22 unreachable (ok)"
timeout 3 bash -c 'echo > /dev/tcp/192.168.5.2/5432' 2>/dev/null && { echo "HOST REACHABLE: abort"; exit 1; } || echo "host 192.168.5.2:5432 unreachable (ok)"
getent hosts github.com >/dev/null && echo "dns: ok"
