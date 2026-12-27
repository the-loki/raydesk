#!/bin/sh
# Shape only the disposable test container. Drop network administration before running Raydesk.
set -eu
cd "$(dirname "$0")/.."
mkdir -p target/qa
network=raydesk-perf-$$
docker network create --internal "$network" >/dev/null
trap 'docker network rm "$network" >/dev/null' EXIT
case " $* " in
    *" --cpu "*) gpu= ;;
    *) gpu="--gpus=all" ;;
esac
docker run ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --rm --init --network "$network" --shm-size=1g --cap-add NET_ADMIN $gpu \
    -e NVIDIA_DRIVER_CAPABILITIES=compute,video,utility,graphics,display \
    -e HOME=/tmp -e TEST_UID="$(id -u)" -e TEST_GID="$(id -g)" \
    -e RAYDESK_RESULT -e RAYDESK_DECODER -e VIDEO_SIZE -e SOURCE_HZ -e MIN_SSIM_Y -e MIN_FPS -e MAX_P95_MS -e FPS -e MBPS -e SAMPLES="${SAMPLES:-100}" \
    -e RATE="${RATE:-60mbit}" -e LOSS="${LOSS:-0.1%}" -e DELAY="${DELAY:-10ms}" -e TRANSFER_MIB \
    -v "$PWD:/src:ro" -v "$PWD/target/qa:/src/target/qa" -w /src "${RAYDESK_IMAGE:-raydesk-test}" \
    sh -ec '
        tc qdisc replace dev lo root netem delay "$DELAY" loss "$LOSS" rate "$RATE" limit 256
        tc qdisc show dev lo
        case " $* " in *" --outage "*|*" --data-outage "*)
            # Only this container and its own loopback. The unprivileged
            # measurement can trigger one fixed interruption.
            OUTAGE_GATE=$(mktemp -d)
            export OUTAGE_GATE
            chmod 755 "$OUTAGE_GATE"
            mkfifo -m 622 "$OUTAGE_GATE/start"
            (
                read -r signal <"$OUTAGE_GATE/start"
                case " $* " in
                    *" --data-outage "*)
                        # Pause DTLS application data on the isolated IPv4 loopback.
                        # Leave video, media feedback, ICE and signaling untouched.
                        tc qdisc add dev lo clsact
                        tc filter add dev lo egress protocol ip u32 match ip protocol 17 0xff \
                            match u8 0x17 0xff at 28 action drop
                        touch "$OUTAGE_GATE/down"
                        sleep 1.20
                        tc -s filter show dev lo egress >"$OUTAGE_GATE/counters"
                        tc qdisc del dev lo clsact ;;
                    *)
                        tc qdisc change dev lo root netem loss 100%
                        touch "$OUTAGE_GATE/down"
                        sleep .50
                        tc qdisc change dev lo root netem delay "$DELAY" loss "$LOSS" rate "$RATE" limit 256 ;;
                esac
                touch "$OUTAGE_GATE/up"
            ) &
            ;;
        esac
        exec setpriv --reuid "$TEST_UID" --regid "$TEST_GID" --clear-groups --bounding-set=-all \
            --no-new-privs tests/perf.sh "$@"
    ' -- "$@"
