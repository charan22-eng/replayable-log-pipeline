#!/bin/sh
set -eu

# Rules apply inside this container's network namespace.
iptables -P OUTPUT DROP
iptables -A OUTPUT -o lo -j ACCEPT
iptables -A OUTPUT -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT
for network in $(ip -o -4 route show scope link | awk '$1 ~ /^[0-9]+\./ {print $1}'); do
    iptables -A OUTPUT -d "$network" -j ACCEPT
done

if [ -n "$(ip -6 route show default)" ]; then
    ip6tables -P OUTPUT DROP
    ip6tables -A OUTPUT -o lo -j ACCEPT
    ip6tables -A OUTPUT -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT
fi

# Drop the privileges used to install firewall rules before running the app.
exec setpriv --reuid=10001 --regid=10001 --clear-groups \
    --bounding-set=-all --inh-caps=-all --ambient-caps=-all --no-new-privs \
    ulpf "$@"
