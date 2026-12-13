#!/usr/bin/env bash
# Test the Podbag Engine API as a SwarmKit executor with a real Docker peer.
set -euo pipefail
# shellcheck source=dev/ci/pull-image.sh
source "$(dirname "$0")/pull-image.sh"

if [[ ${1:-} != --inside ]]; then
    podbag=$(realpath "${1:?usage: swarmkit-peers.sh PODBAG}")
    # containerd creates nested Unix socket paths under this directory.
    work=$(mktemp -d /tmp/pb-swarm.XXXXXXXX)
    files=$(mktemp -d "${RUNNER_TEMP:-$PWD}/pb-swarm-data.XXXXXXXX")
    trap 'sudo rm -rf -- "$work" "$files"' EXIT
    export PODBAG_DATA_DIR="$files/fixture" PODBAG_RUNTIME_DIR="$work/run" PODBAG_CONFIG_DIR="$work/config"
    swarm_flags() {
        sed -nE 's/^[[:space:]]*(-[a-z], )?(--[a-z][a-z0-9-]*).*/\2/p' | sed '/^--help$/d' | sort -u
    }
    for subcommand in ca init join join-token leave unlock unlock-key update; do
        docker swarm "$subcommand" --help | swarm_flags > "$work/docker-options"
        "$podbag" swarm "$subcommand" --help | swarm_flags > "$work/podbag-options"
        diff -u "$work/docker-options" "$work/podbag-options"
    done
    echo "All eight Swarm commands expose the Docker CLI options."
    while read -r group commands; do
        for subcommand in $commands; do
            docker "$group" "$subcommand" --help | swarm_flags > "$work/docker-options"
            "$podbag" "$group" "$subcommand" --help | swarm_flags > "$work/podbag-options"
            missing=$(comm -23 "$work/docker-options" "$work/podbag-options")
            if [[ -n $missing ]]; then
                printf 'Missing options for %s %s: %s\n' "$group" "$subcommand" "$missing" >&2
                exit 1
            fi
        done
    done <<'COMMANDS'
service create inspect logs ls ps rm rollback scale update
node demote inspect ls promote ps rm update
stack config deploy ls ps rm services
secret create inspect ls rm
config create inspect ls rm
COMMANDS
    echo "Docker service, node, stack, secret and config command options are present."
    image=$(pull_test_image "${PODBAG_TEST_NGINX_IMAGE:-nginx:alpine}" "$podbag")
    if [[ $image != docker.io/library/nginx:alpine ]]; then "$podbag" tag "$image" nginx:alpine; fi
    "$podbag" save -o "$files/nginx.tar" nginx:alpine
    rm -rf -- "$PODBAG_DATA_DIR" "$PODBAG_CONFIG_DIR" "$PODBAG_RUNTIME_DIR"
    for manager in docker podbag; do
        sudo --preserve-env=PODBAG_SWARM_LEGACY_IPV4_SPI unshare --mount --net --pid --fork --mount-proc --kill-child \
            bash "$0" --inside "$work" "$manager" "$podbag" "$files"
        sudo rm -rf -- "$work/$manager" "$files/$manager"
    done
    sudo --preserve-env=PODBAG_SWARM_LEGACY_IPV4_SPI unshare --mount --net --pid --fork --mount-proc --kill-child \
        bash "$(dirname "$0")/swarm-management.sh" "$work/management" "$podbag" "$files/nginx.tar" "$files/management"
    sudo rm -rf -- "$work/management" "$files/management"
    for mode in plain encrypted podbag-encrypted; do
        mkdir "$work/$mode"
        sudo --preserve-env=PODBAG_SWARM_LEGACY_IPV4_SPI unshare --mount --net --pid --fork --mount-proc --kill-child \
            bash "$(dirname "$0")/swarm-overlay.sh" "$work/$mode" "$podbag" "$files/nginx.tar" "$files/$mode" "$mode"
        sudo rm -rf -- "$work/$mode" "$files/$mode"
    done
    exit
fi

[[ $$ == 1 ]]
work=$2 manager=$3 podbag=$4 files=$5
lab="$work/$manager"
mkdir -m 700 "$lab"
# shellcheck source=dev/ci/swarm-namespace.sh
source "$(dirname "$0")/swarm-namespace.sh"
ip netns add dockerlab
ip link add podpeer type veth peer name dockerpeer
ip link set dockerpeer netns dockerlab
ip link add clusterlan type bridge
ip link set clusterlan up
ip link set podpeer master clusterlan
ip addr add 192.0.2.11/24 dev clusterlan
ip link set podpeer up
ip -n dockerlab link set lo up
ip -n dockerlab addr add 192.0.2.10/24 dev dockerpeer
ip -n dockerlab link set dockerpeer up

export DOCKER_HOST="unix://$lab/docker.sock" DOCKER_CONFIG="$lab/docker-config"
export PODBAG_DATA_DIR="$files/$manager/podbag-data" PODBAG_RUNTIME_DIR="$lab/run" PODBAG_CONFIG_DIR="$lab/config"

mkdir -p "$PODBAG_RUNTIME_DIR"
pids=()
stop_peers() {
    local pid
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
}
trap stop_peers EXIT
nsenter --net=/run/netns/dockerlab dockerd -H "$DOCKER_HOST" --pidfile "$lab/docker.pid" --data-root "$files/$manager/docker-data" \
    --exec-root "$lab/exec" --bridge=none --iptables=false --ip6tables=false \
    --ip-forward=false --ip-masq=false --storage-driver=vfs >"$lab/docker.log" 2>&1 &
pids+=("$!")
"$podbag" system service --timeout 0 >"$lab/podbag.log" 2>&1 &
pids+=("$!")

wait_for() {
    local i
    for ((i=0; i<100; i++)); do
        if "$@"; then return 0; fi
        sleep 0.4
    done
    echo "Timed out waiting for $1" >&2
    return 1
}

docker_ready() { docker info >/dev/null 2>&1; }
wait_for docker_ready || { tail -20 "$lab/docker.log" >&2; exit 1; }
node_id() {
    curl -fsS --unix-socket "$PODBAG_RUNTIME_DIR/docker.sock" http://localhost/info | jq -er '.Swarm.NodeID | select(length > 0)'
}
pb_api() { curl -fsS --unix-socket "$PODBAG_RUNTIME_DIR/docker.sock" "http://localhost/$1"; }
if [[ $manager == docker ]]; then
    docker swarm init --listen-addr 192.0.2.10:2377 --advertise-addr 192.0.2.10:2377 >/dev/null
    "$podbag" load -i "$files/nginx.tar"
    token=$(docker swarm join-token -q worker)
    "$podbag" swarm join --listen-addr 192.0.2.11:2377 --advertise-addr 192.0.2.11:2377 --token "$token" 192.0.2.10:2377
    id=$(node_id)
    worker_ready() { [[ $(docker node inspect "$id" --format '{{.Status.State}}') == ready ]]; }
    wait_for worker_ready
    secret=$(head -c 24 /dev/urandom | base64)
    printf '%s' "$secret" | docker secret create worker-secret - >/dev/null
    printf 'podbag-config' | docker config create worker-config - >/dev/null
    docker service create --detach=true --no-resolve-image --name web --constraint "node.id==$id" \
        --secret source=worker-secret,target=credential,uid=101,gid=101,mode=0400 \
        --config source=worker-config,target=/app-config nginx:alpine
    serving() { [[ $(docker service ls --format '{{.Replicas}}') == "$1/$1" ]]; }
    for count in 1 3 10; do
        if [[ $count != 1 ]]; then docker service scale --detach=true "web=$count"; fi
        wait_for serving "$count" || {
            docker service ps --no-trunc web --format '{{.CurrentState}} {{.Error}}' | head -8 >&2
            grep -Ei 'panic|fatal|executor:|failed to (start|open)|podbag:' "$PODBAG_RUNTIME_DIR/swarmkit/node.log" | head -10 >&2 || true
            exit 1
        }
        ids=$("$podbag" ps -q)
        mapfile -t tasks <<<"$ids"
        [[ ${#tasks[@]} == "$count" ]]
        for id in "${tasks[@]}"; do
            "$podbag" exec "$id" wget -qO- http://127.0.0.1/ | grep -q 'Welcome to nginx'
        done
        if [[ $count == 1 ]]; then
            [[ $("$podbag" exec "${tasks[0]}" cat /run/secrets/credential) == "$secret" ]]
            [[ $("$podbag" exec "${tasks[0]}" stat -c '%u:%g:%a' /run/secrets/credential) == "101:101:400" ]]
            [[ $("$podbag" exec "${tasks[0]}" cat /app-config) == podbag-config ]]
            echo "Podbag mounted the Docker service secret and config with the requested ownership and permissions."
        fi
        echo "Docker manager, Podbag executor: $count/$count Nginx replicas serving HTTP."
    done
    docker service rm web
    "$podbag" swarm leave
    token=$(docker swarm join-token -q manager)
    "$podbag" swarm join --listen-addr 192.0.2.11:2377 --advertise-addr 192.0.2.11:2377 --token "$token" 192.0.2.10:2377
    "$podbag" swarm update --task-history-limit 7
    [[ $(curl -fsS --unix-socket "$lab/docker.sock" http://localhost/v1.47/swarm | jq -r .Spec.Orchestration.TaskHistoryRetentionLimit) == 7 ]]
    echo "Podbag manager updated the Docker cluster."
else
    "$podbag" swarm init --listen-addr 192.0.2.11:2377 --advertise-addr 192.0.2.11:2377 --autolock \
        --default-addr-pool 10.90.0.0/16 --default-addr-pool-mask-length 26 > /dev/null
    pb_api swarm | jq -e '.DefaultAddrPool==["10.90.0.0/16"] and .SubnetSize==26' > /dev/null
    for role in worker manager; do
        old=$("$podbag" swarm join-token -q "$role")
        token=$("$podbag" swarm join-token --rotate -q "$role")
        [[ -n $token && $old != "$token" ]]
    done
    "$podbag" swarm update --task-history-limit 6 --dispatcher-heartbeat 4s --snapshot-interval 5000
    before=$(pb_api swarm | jq -er .ID)
    pb_api swarm | jq -e '.Spec.Orchestration.TaskHistoryRetentionLimit==6 and .Spec.Raft.SnapshotInterval==5000' > /dev/null
    "$podbag" swarm init --force-new-cluster --listen-addr 192.0.2.11:2377 --advertise-addr 192.0.2.11 --autolock > /dev/null
    [[ $(pb_api swarm | jq -er .ID) == "$before" ]]
    cert=$("$podbag" swarm ca)
    "$podbag" swarm ca --rotate -q
    [[ $cert != "$("$podbag" swarm ca)" ]]
    old=$("$podbag" swarm unlock-key -q)
    key=$("$podbag" swarm unlock-key --rotate -q)
    [[ -n $key && $old != "$key" ]]
    # Stop only this lab's node, then restore its encrypted Raft state.
    pid=$(cat "$PODBAG_RUNTIME_DIR/swarmkit/owner.pid")
    [[ $(readlink "/proc/$pid/exe") == *podbag-swarmkit* ]]
    kill -TERM "$pid"
    stopped() { [[ ! -e $PODBAG_RUNTIME_DIR/swarmkit/owner.pid ]]; }
    wait_for stopped
    if printf '%s\n' "$old" | "$podbag" swarm unlock 2>/dev/null; then exit 1; fi
    printf '%s\n' "$key" | "$podbag" swarm unlock
    echo "CA, worker token, manager token and unlock key rotated. The restarted manager unlocked."
    token=$("$podbag" swarm join-token -q worker)
    docker swarm join --listen-addr 192.0.2.10:2377 --advertise-addr 192.0.2.10:2377 --token "$token" 192.0.2.11:2377
    id=$(docker info --format '{{.Swarm.NodeID}}')
    docker_worker_ready() { pb_api "nodes/$id" | jq -e '.Status.State == "ready"' >/dev/null; }
    wait_for docker_worker_ready
    echo "Docker worker is ready on the Podbag manager."
    docker swarm leave
    token=$("$podbag" swarm join-token -q manager)
    docker swarm join --listen-addr 192.0.2.10:2377 --advertise-addr 192.0.2.10:2377 --token "$token" 192.0.2.11:2377
    docker swarm update --task-history-limit 9
    [[ $(pb_api swarm | jq -r .Spec.Orchestration.TaskHistoryRetentionLimit) == 9 ]]
    echo "Docker manager updated the Podbag cluster."

    # Give the third manager its own storage, gossip listener and network stack.
    ip netns add third
    ip link add thirdport type veth peer name thirdpeer netns third
    ip link set thirdport master clusterlan
    ip link set thirdport up
    ip -n third link set lo up
    ip -n third addr add 192.0.2.12/24 dev thirdpeer
    ip -n third link set thirdpeer up
    third_node() {
        nsenter --net=/run/netns/third env PODBAG_DATA_DIR="$files/$manager/third-data" \
            PODBAG_RUNTIME_DIR="$lab/third-run" PODBAG_CONFIG_DIR="$lab/third-config" "$podbag" "$@"
    }
    third_node swarm join --listen-addr 192.0.2.12:2377 --advertise-addr 192.0.2.12 \
        --token "$token" 192.0.2.11:2377
    three_managers() {
        [[ $(docker node ls --filter role=manager --format '{{.ManagerStatus}}' | grep -Ec '^(Leader|Reachable)$') == 3 ]]
    }
    wait_for three_managers
    leader=$(docker node ls --filter role=manager --format '{{.ID}} {{.ManagerStatus}}' | awk '$2=="Leader" {print $1}')
    leader_addr=$(docker node inspect "$leader" --format '{{.ManagerStatus.Addr}}')
    observer="$lab/docker.sock"
    third_socket="$lab/third-run/swarmkit/api.sock"
    writer=third_node
    writer_socket="$third_socket"
    case "$leader_addr" in
        192.0.2.10:2377)
            pid=$(cat "$lab/docker.pid")
            returning="$lab/docker.sock"
            observer="$PODBAG_RUNTIME_DIR/docker.sock"
            [[ $(readlink "/proc/$pid/exe") == */dockerd ]]
            ;;
        192.0.2.11:2377)
            pid=$(cat "$PODBAG_RUNTIME_DIR/swarmkit/owner.pid")
            returning="$PODBAG_RUNTIME_DIR/docker.sock"
            [[ $(readlink "/proc/$pid/exe") == *podbag-swarmkit* ]]
            ;;
        192.0.2.12:2377)
            pid=$(cat "$lab/third-run/swarmkit/owner.pid")
            returning="$third_socket"
            writer="$podbag"
            writer_socket="$PODBAG_RUNTIME_DIR/swarmkit/api.sock"
            [[ $(readlink "/proc/$pid/exe") == *podbag-swarmkit* ]]
            ;;
        *) echo "Unknown manager address: $leader_addr" >&2; exit 1 ;;
    esac
    kill -STOP "$pid"
    # The two surviving managers can learn about the election at different times.
    leader_id() {
        curl -fsS --max-time 2 --unix-socket "$1" http://localhost/v1.47/nodes 2>/dev/null |
            jq -er '[.[] | select(.ManagerStatus.Leader == true) | .ID] | select(length == 1) | .[0]'
    }
    elected() {
        local observed current
        observed=$(leader_id "$observer") || return 1
        current=$(leader_id "$writer_socket") || return 1
        [[ -n $observed && $observed != "$leader" && $observed == "$current" ]]
    }
    wait_for elected
    "$writer" swarm update --task-history-limit 12
    replicated() {
        curl -fsS --max-time 2 --unix-socket "$1" http://localhost/v1.47/swarm 2>/dev/null |
            jq -e '.Spec.Orchestration.TaskHistoryRetentionLimit == 12' >/dev/null
    }
    wait_for replicated "$observer"
    kill -CONT "$pid"
    wait_for replicated "$returning"
    echo "Three mixed managers elected a new leader, committed an update and synchronized the returning manager."
    third_node swarm leave --force
fi
