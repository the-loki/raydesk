#!/bin/sh
# Orchestrate isolated runs serially. The workloads and analysis all run in Docker.
set -eu
cd "$(dirname "$0")/.."
output=target/qa/${RESULTS:-benchmarks}
samples=${SAMPLES:-160}
rounds=${REPEATS:-3}
if [ "$#" = 0 ]; then set -- cpu; fi

measure() {
    scenario=$1
    fps=$2
    mbps=$3
    shift 3
    if [ "$fps" -gt 60 ]; then hz=240; else hz=120; fi
    path=$output/$suite/$scenario/$i
    mkdir -p "$output/$suite/$scenario"
    echo "$suite/$scenario $i/$rounds"
    case "$suite" in
        network|limited|transfer|outage|pointer-network|pointer-outage|data-outage)
            delay=10ms
            if [ "$suite" = outage ] || [ "$suite" = pointer-outage ]; then delay=2ms; fi
            RAYDESK_RESULT=$path FPS=$fps MBPS=$mbps SAMPLES=$samples RATE=$rate LOSS=$loss DELAY=$delay \
                tests/netem.sh "$@" >"$path.log" 2>&1 || { tail -20 "$path.log"; exit 1; } ;;
        *)
            ./dev $adapter env "BIN=$bin" "RAYDESK_DECODER=${RAYDESK_DECODER:-auto}" "RAYDESK_RESULT=$path" "FPS=$fps" "MBPS=$mbps" "SAMPLES=$samples" \
                "VIDEO_SIZE=${VIDEO_SIZE:-1920x1080}" "SOURCE_HZ=${SOURCE_HZ:-$hz}" tests/perf.sh "$@" >"$path.log" 2>&1 || { tail -20 "$path.log"; exit 1; } ;;
    esac
}

for suite do
    i=${FIRST_ROUND:-1}
    while [ "$i" -le "$rounds" ]; do
        adapter=gpu
        bin=target/release
        case "$suite" in
            portable)
                adapter=
                bin=target/portable/release
                measure native 60 30 --native --cpu --openh264
                measure chromium 60 30 --headed --cpu --openh264 ;;
            decoder)
                modes="cpu nvdec"
                if [ "$((i % 2))" -eq 0 ]; then modes="nvdec cpu"; fi
                for mode in $modes; do
                    RAYDESK_DECODER=$mode measure "native-$mode" 60 30 --native --stages
                    RAYDESK_DECODER=$mode measure "native120-$mode" 120 30 --native --stages
                    RAYDESK_DECODER=$mode SOURCE_HZ=60 VIDEO_SIZE=3840x2160 measure "native4k-$mode" 60 30 --native --stages
                    RAYDESK_DECODER=$mode SOURCE_HZ=60 VIDEO_SIZE=3840x2160 bin=target/portable/release measure "portable4k-$mode" 60 30 --native --stages
                done ;;
            nvenc-portable)
                bin=target/portable/release
                measure native 60 30 --native
                measure chromium 60 30 --headed
                measure native120 120 30 --native ;;
            cpu|vaapi|cpu-default|vaapi-default)
                case "$suite" in *-default) bitrate=15 ;; *) bitrate=30 ;; esac
                if [ "${suite%-default}" = cpu ]; then
                    adapter=
                    measure native 60 "$bitrate" --native --cpu
                    measure chromium 60 "$bitrate" --headed --cpu
                else
                    adapter=render
                    measure native 60 "$bitrate" --native
                    measure chromium 60 "$bitrate" --headed
                fi ;;
            nvenc)
                measure native 60 30 --native
                measure chromium 60 30 --headed
                measure native120 120 30 --native
                measure scaled120 120 30 --native --scaled ;;
            presets)
                for preset in 30/5 60/15 120/30; do
                    measure "native${preset%/*}" "${preset%/*}" "${preset#*/}" --native
                    measure "chromium${preset%/*}" "${preset%/*}" "${preset#*/}" --headed
                done ;;
            refresh)
                measure xvfb 120 30 --headed --stages --refresh
                measure xorg120 120 30 --headed --stages --xorg120 ;;
            refresh-default)
                if [ "$((i % 2))" -eq 1 ]; then
                    measure xvfb 60 15 --headed --stages --refresh
                    measure xorg120 60 15 --headed --stages --xorg120
                else
                    measure xorg120 60 15 --headed --stages --xorg120
                    measure xvfb 60 15 --headed --stages --refresh
                fi ;;
            panels)
                measure native 60 30 --native --panels --stages
                measure chromium 60 30 --headed --panels --stages
                measure native120 120 30 --native --panels --stages ;;
            recovery)
                measure native 60 1 --native --panels --settle --stages
                measure chromium 60 1 --headed --panels --settle --stages
                adapter=
                measure cpu 60 1 --native --cpu --panels --settle --stages ;;
            sway)
                SOURCE_HZ=60 measure native 60 30 --native --stages --sway
                SOURCE_HZ=60 measure chromium 60 30 --headed --stages --sway ;;
            sway-viewer)
                measure native 60 30 --native --stages --sway-viewer
                measure native120 120 30 --native --stages --sway-viewer ;;
            gnome-auto|kde-auto)
                bin=target/trixie/release
                if [ "$suite" = kde-auto ]; then adapter=render; fi
                SOURCE_HZ=60 measure native 60 15 --native --stages "--${suite%-auto}"
                SOURCE_HZ=60 measure chromium 60 15 --headed --stages "--${suite%-auto}"
                if [ "$suite" = gnome-auto ]; then
                    SOURCE_HZ=120 measure native120hz 60 15 --native --stages --gnome
                    SOURCE_HZ=120 measure chromium120hz 60 15 --headed --stages --gnome
                fi ;;
            gnome|kde)
                adapter=
                bin=target/trixie/release
                if [ "$suite" = kde ]; then adapter=render; fi
                SOURCE_HZ=60 measure native 60 30 --native --stages --cpu "--$suite"
                SOURCE_HZ=60 measure chromium 60 30 --headed --stages --cpu "--$suite"
                if [ "$suite" = gnome ]; then
                    SOURCE_HZ=120 measure native120hz 60 30 --native --cpu --stages --gnome
                    SOURCE_HZ=120 measure native120 120 30 --native --cpu --stages --gnome
                fi ;;
            window)
                measure native 60 30 --native --window --stages
                SOURCE_HZ=60 VIDEO_SIZE=3840x2160 measure native4k 60 30 --native --window --stages
                adapter=
                bin=target/portable/release
                measure portable 60 30 --native --window --stages --cpu --openh264
                SOURCE_HZ=60 VIDEO_SIZE=3840x2160 measure portable4k 60 30 --native --window --stages --cpu --openh264 ;;
            large)
                VIDEO_SIZE=2560x1440 measure native1440 60 30 --native --stages
                VIDEO_SIZE=3840x2160 measure native4k 60 30 --native --stages
                VIDEO_SIZE=3840x2160 measure scaled4k 60 30 --native --scaled --stages
                VIDEO_SIZE=3840x2160 measure chromium4k 60 30 --headed --stages
                SOURCE_HZ=60 VIDEO_SIZE=3840x2160 measure native4k60hz 60 30 --native --stages
                SOURCE_HZ=60 VIDEO_SIZE=3840x2160 measure chromium4k60hz 60 30 --headed --stages ;;
            relay)
                measure native 60 30 --native --relay
                measure chromium 60 30 --headed --relay ;;
            stages)
                measure native120 120 30 --native --stages
                measure chromium 60 30 --headed --stages
                measure callback 60 30 ;;
            pointer|pointer-network)
                rate=60mbit
                loss=0.5%
                measure native 60 30 --native --stages --pointer
                measure chromium 60 30 --headed --stages --pointer ;;
            pointer-outage)
                rate=160mbit
                loss=0%
                measure native 60 30 --native --stages --pointer --outage
                measure chromium 60 30 --headed --stages --pointer --outage ;;
            firefox)
                adapter=
                measure window 60 30 --firefox --cpu --headed
                measure callback 60 30 --firefox --cpu ;;
            network|limited)
                if [ "$suite" = network ]; then rate=60mbit; loss=0.5%; else rate=12mbit; loss=0.2%; fi
                measure native 60 30 --native
                measure chromium 60 30 --headed ;;
            outage)
                rate=160mbit
                loss=0%
                measure native 60 30 --native --stages --outage --panels
                measure chromium 60 30 --headed --stages --outage --panels
                measure callback 60 30 --outage --panels ;;
            data-outage)
                rate=20mbit
                loss=0.1%
                measure native-upload 60 15 --native --upload --stages --data-outage
                measure native-download 60 15 --native --download --stages --data-outage
                measure native-pointer 60 15 --native --pointer --stages --data-outage ;;
            transfer)
                rate=20mbit
                loss=0.1%
                for action in upload download; do
                    measure "native-$action" 60 15 --native "--$action"
                    measure "chromium-$action" 60 15 --headed "--$action"
                done ;;
            repaint)
                measure native 60 15 --native --repaint --stages
                measure chromium 60 15 --headed --repaint --stages
                VIDEO_SIZE=3840x2160 SOURCE_HZ=60 measure native4k 60 30 --native --repaint --stages
                VIDEO_SIZE=3840x2160 SOURCE_HZ=60 measure chromium4k 60 30 --headed --repaint --stages ;;
            idle)
                measure native 60 15 --idle --long --native
                measure chromium 60 15 --idle --long --headed ;;
            *)
                echo "Unknown benchmark suite $suite" >&2; exit 2 ;;
        esac
        i=$((i+1))
    done
done
./dev python tests/results.py "$output"
