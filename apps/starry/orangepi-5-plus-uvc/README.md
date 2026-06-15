# Orange Pi 5 Plus UVC Example

This case boots StarryOS on Orange Pi 5 Plus and runs a small Rust std program
that uses libuvc through manual FFI. The program opens the first UVC camera,
streams MJPEG frames, and prints frame-rate and throughput statistics once per
reporting interval. The Starry example command streams for 10 seconds, saves
only the final captured MJPEG frame to `/root/uvc-frames/frame-000001.jpg`, then
runs `sync` before returning.

The board rootfs must already contain:

- `/usr/bin/uvc-fps`
- access to the UVC camera through `/dev/bus/usb`

Run the board example:

```bash
cargo xtask starry app board -t orangepi-5-plus-uvc
```

The runner succeeds when `uvc-fps` reports at least one non-zero statistics line,
for example:

```text
uvc-fps: frames=30 fps=30.00 bytes=1124960 saved=0 save_errors=0 throughput_mib_s=1.07 elapsed_sec=1.0
uvc-fps: final frame saved id=1 path=/root/uvc-frames/frame-000001.jpg bytes=12389 frame_id=300 sequence=300 size=320x240
uvc-fps: done duration_sec=10.0 frames=300 avg_fps=30.00 bytes=11249600 saved=1 save_errors=0 avg_throughput_mib_s=1.07
```

The `uvc-fps/` directory is a standalone Rust project with its own workspace.
Build and install it into the board rootfs separately before running the Starry
example; the example runner does not deploy rootfs assets.

## Prepare the Board Rootfs

The simplest way to prepare the Orange Pi rootfs is to reserve the board, let it
boot Linux, build the helper natively, and install it into `/usr/bin`.

Keep the serial session open while preparing the board. This reserves the board
lease so another run cannot take it in the middle of the copy/build flow:

```bash
cargo board connect --board-type OrangePi-5-Plus
```

Wait for the Orange Pi Linux login shell. The login banner prints the IP address,
for example:

```text
IP: 10.3.10.219
```

If the banner scrolls away, query it from the serial shell:

```bash
ip -br addr
```

Use that address from another host terminal. The examples below use
`BOARD_IP=10.3.10.219`; replace it with the address printed by your board.

If passwordless SSH is not already configured, install a temporary host key into
the Linux user from the serial shell:

```bash
mkdir -p ~/.ssh
chmod 700 ~/.ssh
cat >> ~/.ssh/authorized_keys
```

Paste your host public key, press Enter, then Ctrl-D. Finish with:

```bash
chmod 600 ~/.ssh/authorized_keys
```

Copy the helper source from the host to the board:

```bash
export BOARD_IP=10.3.10.219

ssh orangepi@${BOARD_IP} 'rm -rf ~/tgoskits-uvc-fps && mkdir -p ~/tgoskits-uvc-fps'
rsync -az --delete \
  apps/starry/orangepi-5-plus-uvc/uvc-fps/ \
  orangepi@${BOARD_IP}:~/tgoskits-uvc-fps/
```

Build it on the board Linux system:

```bash
ssh orangepi@${BOARD_IP} '
  cd ~/tgoskits-uvc-fps &&
  rm -f Cargo.lock &&
  cargo build --release
'
```

`rm -f Cargo.lock` is intentional for older board images whose Cargo cannot read
lockfile version 4. The helper only needs the `pkg-config` build dependency, so
the board can regenerate a compatible lockfile locally.

Install the binary into the rootfs used by StarryOS:

```bash
ssh orangepi@${BOARD_IP} '
  sudo install -m 0755 \
    ~/tgoskits-uvc-fps/target/release/uvc-fps \
    /usr/bin/uvc-fps &&
  /usr/bin/uvc-fps --help | head
'
```

If the board requires a sudo password in non-interactive SSH, pass it through
stdin:

```bash
ssh orangepi@${BOARD_IP} "
  printf '%s\n' orangepi | sudo -S install -m 0755 \
    ~/tgoskits-uvc-fps/target/release/uvc-fps \
    /usr/bin/uvc-fps
"
```

Run a short Linux-side smoke test before booting StarryOS. Root is usually needed
because `/dev/bus/usb` is not writable by the default `orangepi` user:

```bash
ssh orangepi@${BOARD_IP} "
  rm -rf /tmp/uvc-frames &&
  mkdir -p /tmp/uvc-frames &&
  printf '%s\n' orangepi | sudo -S \
    /usr/bin/uvc-fps \
      --device 0 \
      --format mjpeg \
      --width 320 \
      --height 240 \
      --fps 30 \
      --interval-sec 1 \
      --duration-sec 3 \
      --save-dir /tmp/uvc-frames \
      --save-last \
      --max-saved 1 &&
  ls -lh /tmp/uvc-frames
"
```

Expected Linux-side output includes a final success line:

```text
uvc-fps: done duration_sec=3.0 frames=80 avg_fps=26.67 bytes=1078708 saved=1 save_errors=0 avg_throughput_mib_s=0.34
```

After the helper is installed, close the `cargo board connect` serial session so
the board lease is released. Then run the Starry example from the repository
root:

```bash
cargo xtask starry app board -t orangepi-5-plus-uvc
```

## LeKiwi Tennis 验证记录，2026-06-11

本板卡 rootfs 还包含 LeKiwi tennis 用户态程序：

```text
/home/orangepi/robot/aka-rk3588
```

Linux 和 StarryOS 使用同一份物理 rootfs。详细实现约束、修改记录和本轮测试日志见：

```text
apps/starry/orangepi-5-plus-uvc/LEKIWI-LIBUSB-CDC-PLAN.md
```

本轮实现后的 Linux 真实检测安全验证命令是：

```bash
cd /home/orangepi/robot/aka-rk3588
./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

`auto` 会优先尝试 userspace libusb CDC，失败后回退 `/dev/ttyACM0`。`--stop-after-chase`
用于架空测试：连续确认检测到球并输出 LeKiwi 追球轮速后主动停车退出，不进入抓球或找桶流程。

StarryOS 当前真实检测安全验证命令需要显式使用单核 NPU：

```bash
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

`LEKIWI_FAKE_BALL=1` 只作为隔离 USB/CDC/底盘控制链路时的历史诊断开关保留。
当前不再作为推荐验证路径。

Linux 启动命令：

```bash
cargo board connect   --board-type orangepi-5p-robot   --server 10.3.10.60   --port 2999
```

在开发板 Linux 中原生构建：

```bash
cd /home/orangepi/robot/aka-rk3588
PKG_CONFIG_PATH=/home/orangepi/miniforge3/envs/rknn/lib/pkgconfig LD_LIBRARY_PATH=/home/orangepi/miniforge3/envs/rknn/lib:$LD_LIBRARY_PATH ./build_rk3588.sh -b Release -l INFO
```

Linux 最小检查和架空追球验证均已通过：

```bash
./build/tennis test-feetech auto scan
./build/tennis test-new-arm auto calib-check
./build/tennis test-yolo models/tennis.rknn 0
./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

结果摘要：

```text
test-feetech auto scan: found 9 motor(s): 1 2 3 4 5 6 7 8 9
test-new-arm auto calib-check: calibration ok
test-yolo: Detections: 1
LEKIWI_CHASE: label=BALL_LEFT L=-12 R=12
[SAFETY] STOP_AFTER_CHASE confirmed=3 label=BALL_LEFT L=-12 R=12 ready=0
```

Linux 中 `auto` 的 libusb CDC 尝试能枚举到 Feetech 控制板 `1a86:55d3`。普通
`orangepi` 用户没有 USB 设备节点权限时，会按设计回退到 `/dev/ttyACM0`。

StarryOS 启动命令：

```bash
cargo xtask starry board   -c os/StarryOS/configs/board/orangepi-5-plus.toml   --board-config apps/starry/orangepi-5-plus-uvc/board-orangepi-5-plus.toml   -b orangepi-5p-robot   --server 10.3.10.60   --port 2999
```

`board-orangepi-5-plus.toml` 在手工调试阶段不设置 `timeout`，避免 shell 自动退出。
如果串口中出现 `^[[<...` 或 `/bin/sh: ... not found`，通常是终端鼠标上报序列被
shell 当成命令执行，属于交互噪声；测试时尽量只用键盘输入命令。

StarryOS 当前结果：USB host/usbfs 已能枚举 hub 下游 UVC 摄像头和 CDC 控制板，
共享 rootfs 中的 `build/tennis`、模型和 RKNN runtime 可见。StarryOS 单核
`RKNN_NPU_CORE_0` 模式可以得到与 Linux 三核一致的 bbox；StarryOS 三核当前输出仍不稳定，
会导致检测框错误并使车持续向错误方向调整。

```bash
./build/tennis test-feetech auto scan
RKNN_CORE_MASK=0 ./build/tennis test-yolo models/tennis.rknn 0
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

关键输出：

```text
test-feetech auto scan: found 9 motor(s): 1 2 3 4 5 6 7 8 9
[NPU] Using core mask RKNN_NPU_CORE_0
test-yolo: bbox=(298,357,133,139)
[STATE] LEKIWI_CHASE label=BALL_FINE_LEFT area=0.062 off=-22 size=143 L=-8 R=8 ready=0
[SAFETY] STOP_AFTER_CHASE confirmed=3 label=BALL_FINE_LEFT L=-8 R=8 ready=0
```

结论：StarryOS 下 UVC 取流、单核 RKNN/NPU 真实推理、userspace libusb CDC 和
LeKiwi 追球控制输出已打通。按最小修改原则，当前 tgoskits 侧没有保留 RKNPU 多核实验性修改；
在多核输出正确性修复前，StarryOS 请使用 `RKNN_CORE_MASK=0`。

## Optional Cross Build

The native board build above produces an AArch64 glibc binary. That is the most
direct path for the shared Orange Pi rootfs. If you need a static helper for a
different rootfs, build in musl mode on the host:

```bash
PKG_CONFIG_ALLOW_CROSS=1 \
PKG_CONFIG_ALL_STATIC=1 \
PKG_CONFIG_PATH=/path/to/aarch64-musl-sysroot/lib/pkgconfig \
PKG_CONFIG_LIBDIR=/path/to/aarch64-musl-sysroot/lib/pkgconfig \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=aarch64-linux-musl-gcc \
RUSTFLAGS="-C target-feature=+crt-static" \
cargo build --manifest-path uvc-fps/Cargo.toml \
  --release \
  --target aarch64-unknown-linux-musl
```
