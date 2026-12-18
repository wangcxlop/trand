#!/bin/bash
# One side of a Windows <-> Mac trial. Compatible with the system Bash on macOS.
set -euo pipefail
if [[ $# -lt 3 || $# -gt 4 ]]; then
    echo 'Usage: [RECEIVER_TICKET=1] bench-macos.sh sendme|trand send|receive FILE [LOCAL_IP]' >&2
    exit 2
fi
tool=$1
role=$2
file=$3
ip=${4:-}
receiver_ticket=${RECEIVER_TICKET:-0}
if [[ $receiver_ticket != 0 && ( $receiver_ticket != 1 || $tool != trand ) ]]; then
    echo 'RECEIVER_TICKET=1 requires trand' >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
export PATH="$root/target/release:$PATH"
case "$tool" in
    trand) opts=()
        if [[ -n $ip ]]; then opts+=(--bind "$ip"); fi ;;
    sendme) opts=(--relay disabled)
        if [[ -n $ip ]]; then opts+=(--magic-ipv4-addr "$ip:0"); fi
        [[ $(sendme --version) == 'sendme 0.37.2' ]] || { echo 'Expected sendme 0.37.2' >&2; exit 2; } ;;
    *) echo 'Unknown tool' >&2; exit 2 ;;
esac
case "$role" in
    send|receive) ;;
    *) echo 'Unknown role' >&2; exit 2 ;;
esac
[[ $(uname -s) == Darwin ]] || { echo 'Requires macOS /usr/bin/time -l' >&2; exit 2; }
"$tool" --version
b3sum --version
dir=$(cd "$(dirname "$file")" && pwd)
file="$dir/$(basename "$file")"
printf 'role=%s tun=%s network=%s receiver_ticket=%s\n' "$role" "${TUN:-unknown}" "${NETWORK:-unknown}" "$receiver_ticket"
read_ticket() {
    read -r -s -p 'Ticket (value only): ' ticket
    printf '\n' >&2
}
measure() {
    stat -f 'bytes=%z' "$file"
    b3sum --no-names "$file"
}
if [[ $role == send ]]; then
    [[ -f $file ]] || { echo 'Missing source file' >&2; exit 1; }
    measure
    if [[ $receiver_ticket == 1 ]]; then
        read_ticket
        opts+=(--to "$ticket")
    fi
    if [[ $tool == sendme ]]; then
        opts+=(--ticket-type addresses)
        mkdir -p "$root/target/bench"
        cd "$root/target/bench"
        if [[ ${STOP_ON_EOF:-0} == 1 ]]; then
            # A paired trial owns this sender. SSH EOF or a lost controller must stop it.
            work=$(mktemp -d "$root/target/bench/sendme.XXXXXXXX")
            cd "$work"
            /usr/bin/time -l sh -c 'echo $$ > sender.pid; exec "$@"' sh "$tool" send "$file" "${opts[@]}" &
            timer=$!
            read -r -t 360 _ || true
            if [[ -s sender.pid ]] && kill -0 "$timer" 2>/dev/null; then
                kill -TERM "$(cat sender.pid)" || true
            fi
            wait "$timer" || true
            exit 0
        fi
        echo 'After the other host has verified the file, stop Sendme with Ctrl+C.' >&2
    fi
    /usr/bin/time -l "$tool" send "$file" ${opts[@]+"${opts[@]}"}
else
    [[ ! -e $file && ! -L $file ]] || { echo 'Destination exists' >&2; exit 1; }
    if [[ $receiver_ticket == 1 ]]; then
        action=--listen
    else
        read_ticket
        action=$ticket
    fi
    if [[ $tool == sendme ]]; then
        # Sendme chooses the output basename. Use a fresh directory to avoid collisions.
        [[ -z $(ls -A "$dir") ]] || { echo 'Use an empty receive directory' >&2; exit 1; }
        cd "$dir"
        opts+=(-v)
    else
        opts+=(--out "$file")
    fi
    /usr/bin/time -l "$tool" receive "$action" "${opts[@]}"
    measure
fi
