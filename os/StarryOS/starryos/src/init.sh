#!/bin/sh

export HOME=/root
export USER=root
export HOSTNAME=starry
export TERM=xterm-256color
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

printf "Welcome to \033[96m\033[1mStarry OS\033[0m!\n"
env
echo

printf "Use \033[1m\033[3mapk\033[0m to install packages.\n"
echo

# Do your initialization here!

if [ -f /usr/bin/starry-run-case-tests ]; then
    echo "STARRY_GROUPED_AUTORUN_INIT"
    export AXBUILD_GROUPED_AUTORUN_DONE=1
    sh /usr/bin/starry-run-case-tests
fi

# Pre-populate /run/udev/data/ so libudev considers our devices
# "initialized" (otherwise libinput silently skips every input device
# with "skip unconfigured input device").  Linux populates this at udevd
# startup after rule processing; we don't run udevd.  One empty file per
# known device node — libudev flips is_initialized=true as soon as the
# file is openable, regardless of contents.
mkdir /run 2>/dev/null
mkdir /run/udev 2>/dev/null
mkdir /run/udev/data 2>/dev/null
# Use touch instead of : > redirect — POSIX shell exits on redirect failure
touch /run/udev/data/c226:0 2>/dev/null || true    # /dev/dri/card0
touch /run/udev/data/c29:0 2>/dev/null || true     # /dev/fb0 (if present)
for i in 0 1 2 3 4 5 6 7; do
    touch "/run/udev/data/c13:$((64 + i))" 2>/dev/null || true
done

# Visual-CI hook: when run_scenario.sh injects /test_runner.sh into the
# rootfs, fire it asynchronously before dropping to the login shell.
# Absence of /test_runner.sh in normal/interactive boots leaves this a
# true no-op, so this hook is harmless on user images.
#
# setsid detaches from the controlling tty so weston's children don't
# get SIGHUP when init re-execs the login shell; /dev/console captures
# the runner's progress prints into the serial log used by the harness
# to assert that the scenario actually launched.
if [ -x /test_runner.sh ]; then
    echo "[init] /test_runner.sh detected, launching visual scenario"
    setsid /test_runner.sh </dev/null >/dev/console 2>&1 &
    echo "[init] /test_runner.sh started pid=$!"
fi

start_ssh_service() {
    mkdir -p /run /var/run 2>/dev/null || true

    if command -v dropbear >/dev/null 2>&1; then
        dropbear -R -E -p 0.0.0.0:22 >/dev/console 2>&1 &
        echo "[init] dropbear ssh started pid=$!"
        return
    fi

    echo "[init] error: dropbear not found, skip ssh"
}

start_akars_web() {
    AKARS_BIN=/root/akars/akars
    if [ ! -x "$AKARS_BIN" ]; then
        echo "[init] error: $AKARS_BIN not found or not executable, skip web control"
        return
    fi

    (
        export LD_LIBRARY_PATH="/root/AKA-00/lib:/root/akars/lib:/usr/local/lib:/usr/lib:/lib:${LD_LIBRARY_PATH:-}"

        i=0
        while [ "$i" -lt 30 ]; do
            if [ -e /dev/ttyS1 ] && [ -e /dev/ttyS2 ]; then
                break
            fi
            sleep 1
            i=$((i + 1))
        done

        cd "$(dirname "$AKARS_BIN")" || cd /root || cd /
        exec "$AKARS_BIN" serve \
            --listen 0.0.0.0:8080 \
            --motor /dev/ttyS1 \
            --arm /dev/ttyS2 \
            --camera /dev/cvi-usb-camera0
    ) >/tmp/akars-web.log 2>&1 &
    echo "[init] akars web started pid=$! log=/tmp/akars-web.log"
}

if [ -e /etc/starry-disable-autostart ]; then
    echo "[init] autostart disabled by /etc/starry-disable-autostart"
else
    start_ssh_service
    start_akars_web
fi

cd "$HOME" || cd /

cat > /tmp/starry-shrc <<'EOF'
export PS1='${USER}@${HOSTNAME}:${PWD} # '
EOF
export ENV=/tmp/starry-shrc
exec /bin/sh -l -i
