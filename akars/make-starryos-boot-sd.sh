#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

ITS="${SCRIPT_DIR}/starryos-boot-sd.its"
OUT="${SCRIPT_DIR}/boot.sd"
RENDERED_ITS="${SCRIPT_DIR}/.starryos-boot-sd.rendered.its"
KERNEL="${REPO_ROOT}/target/riscv64gc-unknown-linux-musl/release/starryos.bin"
DTB="${REPO_ROOT}/os/StarryOS/configs/board/licheerv-nano-sg2002.dtb"

if ! command -v mkimage >/dev/null 2>&1; then
    echo "error: mkimage not found; install u-boot-tools first" >&2
    exit 1
fi

if [ ! -f "${KERNEL}" ]; then
    echo "error: missing ${KERNEL}" >&2
    echo "hint: run: cargo xtask starry build -c os/StarryOS/configs/board/licheerv-nano-sg2002-wifi.toml" >&2
    exit 1
fi

if [ ! -f "${DTB}" ]; then
    echo "error: missing ${DTB}" >&2
    exit 1
fi

sed \
    -e "s|\${kernel_bin}|${KERNEL}|g" \
    -e "s|\${dtb_file}|${DTB}|g" \
    "${ITS}" > "${RENDERED_ITS}"

trap 'rm -f "${RENDERED_ITS}"' EXIT

mkimage -f "${RENDERED_ITS}" "${OUT}"

echo
echo "generated: ${OUT}"
sha256sum "${OUT}"
echo
dumpimage -l "${OUT}" | sed -n '1,120p'
