# LeKiwi userspace libusb CDC 实现约束与计划

本文档记录在 Orange Pi 5 Plus 机器人开发板上，让同一套 LeKiwi
tennis 用户态程序同时运行于 Linux 和 StarryOS 的实现约束、实现方法、
调试规则和变更记录要求。

当前选定方案是：在 `aka-rk3588` 用户态程序中新增 userspace libusb CDC
后端，而不是优先在 StarryOS 内核中实现完整的 `/dev/ttyACM0` CDC ACM
TTY 驱动。Linux 和 StarryOS 必须使用同一套代码和同一种启动方式。

## 当前可用结论，2026-06-11 09:40

当前已经得到一个可稳定验证 StarryOS 真实 RKNN/NPU、UVC、userspace libusb CDC
和 LeKiwi 控制链路的版本。StarryOS 当前必须使用单核 NPU 模式：

```bash
cd /home/orangepi/robot/aka-rk3588
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

该命令在 StarryOS 下已验证通过：

```text
[FeetechBus] selected CDC device bus=1 addr=4 vid=1a86 pid=55d3 control_if=0 data_if=1
[UvcCapture] streaming 640x480 @ 30 fps
[NPU] Using core mask RKNN_NPU_CORE_0
[STATE] LEKIWI_CHASE label=BALL_FINE_LEFT area=0.062 off=-22 size=143 L= -8 R=  8 ready=0
[SAFETY] STOP_AFTER_CHASE confirmed=3 label=BALL_FINE_LEFT L=-8 R=8 ready=0
```

含义：

- StarryOS USB host/usbfs 已能枚举 hub 下游设备。
- UVC 摄像头已能在 StarryOS 下取流。
- userspace libusb CDC 已能在 StarryOS 下打开 `1a86:55d3` 控制板，并向 Feetech
  总线发送轮速命令。
- RK3588 RKNPU 在 StarryOS 单核 `RKNN_NPU_CORE_0` 模式下能运行真实 RKNN 模型，
  bbox 与 Linux 三核基准一致。
- StarryOS 三核 `RKNN_NPU_CORE_0_1_2` 目前能跑完但输出错误，典型 bbox 为
  `bbox=(640,480,*,0)`，会导致 LeKiwi 一直 `BALL_RIGHT` 旋转；该问题仍需继续修
  RKNPU 多核输出/同步路径。
- LeKiwi 状态机已能进入追球控制并通过 `--stop-after-chase` 主动停车退出。
- `LEKIWI_FAKE_BALL=1` 只作为历史诊断开关保留，不再是当前默认 StarryOS 验证路径。

## tgoskits 最小化回退结论，2026-06-11 17:13

按“只保留当前真实夹球流程必须修改”的原则，已对 tgoskits 侧不确定改动逐项实测回退。
最终 tgoskits 内核代码只保留两处 xHCI 修正：

- `drivers/usb/usb-host/src/backend/kmod/xhci/device.rs`
  - `EvaluateContext` 更新 EP0 max packet size 时使用 `set_add_context_flag(1)`。
  - 修正 HS hub 后 LS/FS 设备的 TT port 继承逻辑。

已实测回退且不再作为当前最小必要改动保留：

- USB host 枚举失败后继续扫描其他端口。
- usbfs 初始化 probe retry。
- xHCI control setup stage `length = data_len`。
- xHCI 设备初始化阶段额外错误上下文日志。
- usbfs bulk/URB 正常路径调试日志。
- RKNPU submit active subcore 重构、超时轮询和 `/dev/card1` submit 错误返回。

回退后的最小 tgoskits 修改仍通过：

```bash
RKNN_CORE_MASK=0 ./build/tennis test-yolo models/tennis.rknn 0
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

其中两处 xHCI 修正的必要性也已通过反向测试确认：

- 回退 `set_add_context_flag(1)` 后，CDC 设备变为 `vid=0000 pid=0000 configs=0`，
  userspace libusb 找不到 CDC ACM 接口。
- 回退 TT port 修正后，usbfs 只看到 root hub，UVC 摄像头和 CDC 控制板均不可见。

当前仍需注意的部分：

- 机器人当前按架空模式验收，只确认真实检测进入追球/靠近球控制并立即退出，不进入找桶。
- StarryOS `PowerOn/PowerOff/SetProcNice` 仍是兼容 stub，但不阻塞当前真实 RKNN 运行。
- Linux 默认三核真实检测路径通过；StarryOS 推荐显式单核，命令是：

  ```bash
  RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
  ```

## 目标

从开发板共享 rootfs 中运行 LeKiwi tennis 程序，并在 Linux 和 StarryOS
下使用同一条命令形态：

```bash
cd /home/orangepi/robot/aka-rk3588
./run_lekiwi_test.sh
```

安全测试和完整流程必须分开入口：

- `run_lekiwi_test.sh`：架空安全测试，只验证检测到球并进入追球控制，然后停车退出。
- `run_lekiwi_full.sh`：完整捡球放桶流程，会继续进入抓球、找桶、放桶。
- `run_lekiwi_loop.sh`：兼容旧入口，等价于 `run_lekiwi_test.sh`，不能用于完整流程。

脚本在两侧的构建职责不同：

- Linux 下负责先调用 `build_rk3588.sh` 编译，再运行 `build/tennis`。
- StarryOS 下禁止编译，只运行共享 rootfs 中 Linux 已经编译好的 `build/tennis`。
- 如果 StarryOS 下缺少 `build/tennis`，脚本应直接报错提示回到 Linux 编译。
- `run_lekiwi_full.sh` 按用户要求不再交互确认，执行后直接进入完整流程。
- 脚本必须兼容 `/bin/sh`，不能使用 `bash` 专属语法，因为 StarryOS 下
  `/usr/bin/env bash` 和 `set -o pipefail` 不保证可用。
- StarryOS 判断不能只依赖 `uname -s`。若 `hostname` 为 `starry`，也必须按
  StarryOS 处理，跳过编译并自动设置 `RKNN_CORE_MASK=0`。

StarryOS 下脚本最终运行的命令形态等价于：

```bash
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

StarryOS RKNN/NPU 已在单核模式下完成真实打通，当前默认验证命令不再使用
`LEKIWI_FAKE_BALL=1`。该环境变量只保留给未来隔离 USB/CDC/底盘控制链路时诊断使用。

后续验证时机器人会被架起来，底盘不能接触地面移动。轮子空转尝试追球或靠近球是
预期现象；只要程序检测到球并输出追球/靠近球的轮速控制状态，即认为当前阶段通过。
Linux 和 StarryOS 都采用这个架空验证标准。

## 开发板与启动约束

board server 信息：

```text
server: 10.3.10.60
port: 2999
board type: orangepi-5p-robot
```

启动开发板 Linux：

```bash
cargo board connect \
  --board-type orangepi-5p-robot \
  --server 10.3.10.60 \
  --port 2999
```

关闭串口会让开发板自动断电并释放租约。串口退出按键：

```text
Ctrl-A x
```

启动 StarryOS：

```bash
cargo xtask starry board \
  -c os/StarryOS/configs/board/orangepi-5-plus.toml \
  --board-config apps/starry/orangepi-5-plus-uvc/board-orangepi-5-plus.toml \
  -b orangepi-5p-robot \
  --server 10.3.10.60 \
  --port 2999
```

Linux 和 StarryOS 使用同一份物理 rootfs。在 Linux 下构建出的二进制或
修改过的文件，重启进入 StarryOS 后应仍然可见。

## 源码同步约束

当前有两个 `aka-rk3588` 目录：

```text
本地主源码: /home/szy/work/robot/tripod/aka-rk3588
开发板 rootfs: /home/orangepi/robot/aka-rk3588
```

本地主源码目录是代码基准。开发板 rootfs 目录是构建和运行目录。

所有源码修改必须先改本地主源码，然后同步到开发板 Linux rootfs 后再构建。
开发板目录不能和本地主源码长期不一致。如果为了诊断临时在开发板上改了代码，
必须立刻把相同修改同步回本地主源码，并在本文档的变更记录中说明。

本地主源码修改后的推荐同步方式：

```bash
rsync -az --delete \
  /home/szy/work/robot/tripod/aka-rk3588/ \
  orangepi@${BOARD_IP}:/home/orangepi/robot/aka-rk3588/
```

不要把宿主机构建产物同步到开发板。AArch64 程序应在开发板 Linux 系统上构建。

## 已知运行事实

本计划前，Linux 下已经可工作的旧命令是：

```bash
./build/tennis models/tennis.rknn /dev/ttyACM0 0 /dev/ttyACM0 lekiwi
```

本轮实现后的 Linux 验证结果：

- `test-feetech auto scan` 扫到电机 `1 2 3 4 5 6 7 8 9`。
- `test-new-arm /dev/ttyACM0 calib-check` 通过。
- `test-yolo models/tennis.rknn 0` 能加载 RKNN 模型并检测到目标。
- `./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase`
  输出 `LEKIWI_CHASE` 和 `STOP_AFTER_CHASE`，没有进入找桶流程。

本轮实现后的 StarryOS 验证结果：

- `test-feetech auto scan` 通过，扫到电机 `1 2 3 4 5 6 7 8 9`。
- `test-yolo models/tennis.rknn 0` 能打开 UVC 摄像头、执行真实 RKNN/NPU 推理并保存
  `result.jpg`。
- `./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase` 已通过，
  说明 UVC、RKNN/NPU、CDC 和 LeKiwi 追球控制链路均可用。

## 实现方向

在 `aka-rk3588` 内部为 Feetech/控制总线增加抽象字节传输层。程序至少应支持
两个后端：

```text
TTY 后端:
  已有 Linux 串口路径，用于 /dev/ttyACM0 或 /dev/ttyS*。

libusb CDC 后端:
  新增路径。用户态通过 libusb control/bulk transfer 直接访问 USB CDC ACM 控制板。
```

`auto` 设备值在 Linux 和 StarryOS 下应选择同一套逻辑：

1. 优先尝试 libusb CDC 后端。
2. 如果找不到 USB CDC 控制板，或接口无法 claim，再 fallback 到 TTY 后端。
3. 日志必须打印最终选择的后端，以及 bus/address 或设备路径。

新增后端不能依赖 Linux 专有行为。StarryOS 修好 USB 枚举和 usbfs 后，该后端应能通过
StarryOS 的 libusb 路径工作。

## libusb CDC 后端要求

userspace CDC 后端需要实现：

1. 使用 libusb 枚举 USB 设备。
2. 通过描述符识别 CDC ACM 候选设备：
   - communication/control interface class `0x02`
   - data interface class `0x0a`
   - bulk IN endpoint
   - bulk OUT endpoint
3. 如果已知 VID/PID，优先使用 VID/PID 匹配；同时保留描述符匹配作为 fallback。
4. Linux 下 claim interface 前调用：

   ```text
   libusb_set_auto_detach_kernel_driver(handle, 1)
   ```

5. claim data interface，以及必要的 control interface。
6. 发送 CDC ACM setup request：
   - `SET_LINE_CODING`
   - `SET_CONTROL_LINE_STATE`
7. 实现与已有串口后端等价的 read/write：
   - write 使用 bulk OUT
   - read 使用 bulk IN
   - 超时必须显式设置并打印日志
8. Feetech 协议包格式保持在传输层之上，不应因为后端变化而改变。

任何 StarryOS 特定限制、绕法或临时 hack 都必须记录在本文档的变更记录中。

## 统一启动接口

当前架空验证阶段的目标命令形态：

```bash
./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

含义：

```text
模型路径: models/tennis.rknn
控制总线: auto
UVC device index: 0
机械臂总线: auto
平台: lekiwi
安全模式: 架空状态下检测到追球/靠近球轮速控制后立即退出
```

如果当前 CLI 解析器不方便马上支持可选 flag，第一阶段允许使用环境变量：

```bash
LEKIWI_STOP_AFTER_CHASE=1 \
./build/tennis models/tennis.rknn auto 0 auto lekiwi
```

最终确定的启动方式必须同步记录在本文档和 `aka-rk3588` README 中。

## 架空测试与安全要求

后续 Linux 和 StarryOS 的共同测试方式是架空机器人：

- 机器人底盘离地，不能实际移动。
- 轮子可以空转，这是追球/靠近球控制输出的验证信号。
- 当前阶段不要求真实靠近球、夹球成功或进入 `PICK_BALL`。
- 只要视觉检测到球，并且程序输出 LeKiwi 追球/靠近球状态和非零轮速，就认为 Linux
  或 StarryOS 在该阶段运行成功。
- 程序不得进入找桶或对桶流程。
- 若程序后续仍进入 `PICK_BALL`，必须在成功夹球或达到本阶段验收点后由代码主动退出，
  不能依赖人工把握 Ctrl-C 时机。

建议新增一个架空验证模式，例如：

```bash
./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

如果当前 CLI 解析器不方便马上支持该 flag，第一阶段允许使用环境变量：

```bash
LEKIWI_STOP_AFTER_CHASE=1 \
./build/tennis models/tennis.rknn auto 0 auto lekiwi
```

架空验证模式的退出条件建议为：

```text
连续 N 帧检测到球，并至少一次输出非零 LeKiwi 轮速控制。
```

日志必须清楚打印：

- 检测到球的状态，例如 `LEKIWI_CHASE`。
- 当前轮速或控制标签，例如 `L=... R=...`。
- 因架空验证模式达到条件而退出。

运行架空验证流程前，必须先跑最小检查：

```bash
./build/tennis test-feetech auto scan
./build/tennis test-new-arm auto calib-check
./build/tennis test-yolo models/tennis.rknn 0
```

## 调试规则

遇到复杂问题时不能一直猜测。必须添加有针对性的日志，并把问题收敛到最小复现命令。

libusb CDC 后端必须打印以下日志：

- libusb 初始化结果。
- 枚举到的 USB 设备数量。
- 每个候选设备的 bus、address、VID、PID、class/subclass/protocol 和匹配原因。
- 选中的 control interface 和 data interface。
- 选中的 bulk IN 和 bulk OUT endpoint。
- Linux 下 auto detach 的结果。
- 每次 `claim_interface` 的结果。
- `SET_LINE_CODING` 和 `SET_CONTROL_LINE_STATE` 的结果。
- 每次传输超时的方向、endpoint、请求长度和耗时。
- `auto` 最终选择的后端。

修改 StarryOS USB 内核代码前，必须先执行这些 StarryOS 侧最小检查：

```bash
ls -l /dev/bus/usb /dev/bus/usb/001
find /sys/bus/usb -maxdepth 4
./build/tennis test-yolo models/tennis.rknn 0
./build/tennis test-feetech auto scan
```

如果 StarryOS 仍然只暴露 USB root hub，不要盲目调 userspace CDC 代码。应先给
StarryOS USB host 枚举路径加日志、定位并修复。

## 软件安装与临时绕法记录要求

任何软件安装、二进制拷贝、rootfs 修改、udev 风格绕法、手工软链接、临时权限修改
或 hack 都必须在本文档中记录：

- 日期
- 精确命令
- 原因
- 是永久依赖还是诊断用临时操作
- 如何撤销

已知 rootfs 软件变更：

```text
2026-06-10
开发板 Linux 已安装: libturbojpeg0-dev
原因: aka-rk3588 CMake 构建需要 libturbojpeg.pc。
状态: 开发板原生重新构建 aka-rk3588 时需要保留。
撤销: sudo apt-get remove libturbojpeg0-dev
```

后续工作中不允许出现未记录的软件安装或临时 hack。

## 变更记录

每一处修改都必须记录在这里。每条记录必须包含文件或 rootfs 路径、修改内容、
修改原因和验证方式。

### tgoskits

```text
2026-06-11
文件: apps/starry/orangepi-5-plus-uvc/board-orangepi-5-plus.toml
修改: fail_regex 中的 `(?i)(uvc-fps|sh): .*not found` 收窄为
      `(?i)uvc-fps: .*not found`。
原因: 手工 Starry shell 调试时，如果终端发送鼠标上报转义序列，shell 会把
      `^[[<...` 片段当命令执行并打印 `/bin/sh: ... not found`。这属于交互噪声，
      不应触发 board runner 退出；真正需要保留的是 UVC 示例程序 `uvc-fps` 缺失。
验证: git diff --check；后续手工调试中鼠标乱码不会再因为 `sh: .*not found`
      触发 fail pattern。
```

```text
2026-06-10
文件: apps/starry/orangepi-5-plus-uvc/board-orangepi-5-plus.toml
修改: 删除 timeout = 300
原因: 手工 Starry shell 调试需要保持会话，方便反复探测设备。
验证: cargo xtask starry board 能进入 root@starry shell，并能手工执行命令。
```

```text
2026-06-10
文件: apps/starry/orangepi-5-plus-uvc/README.md
修改: 增加并更新 LeKiwi Linux/Starry 验证记录，记录 StarryOS 当前可用的
      LEKIWI_FAKE_BALL=1 架空验证命令。
原因: 让后续使用者知道当前可稳定验证的命令、输出和 NPU 剩余限制。
验证: StarryOS 复测输出 LEKIWI_CHASE 和 STOP_AFTER_CHASE；git diff --check 待最终执行。
```

```text
2026-06-10
文件: apps/starry/orangepi-5-plus-uvc/LEKIWI-LIBUSB-CDC-PLAN.md
修改: 新增本文档，并持续更新 USB 修复、NPU 边界、Linux/Starry 验证结果。
原因: 在改代码前明确 userspace libusb CDC 方案、同步约束、调试规则和变更记录格式；
      在实现后保证每处修改和测试结论可追溯。
验证: StarryOS 复测输出 LEKIWI_CHASE 和 STOP_AFTER_CHASE；git diff --check 待最终执行。
```

```text
2026-06-10
文件: drivers/usb/usb-host/src/backend/kmod/xhci/endpoint.rs
修改: 控制传输 SETUP TRB 的 wLength 改为真实 data stage 长度；bulk submit/complete
      诊断日志保留为 trace。
原因: 原实现对带 data stage 的 class/vendor control OUT 请求写入 0，导致 CDC
      SET_LINE_CODING 等请求无法正确传输；bulk 日志只用于必要时追踪，不应污染 warn 输出。
验证: StarryOS 下 libusb CDC SET_LINE_CODING 返回 7，SET_CONTROL_LINE_STATE 返回 0；
      test-feetech auto scan 扫到 9 个电机。
```

```text
2026-06-10
文件: drivers/usb/usb-host/src/backend/kmod/xhci/device.rs
修改: EvaluateContext 时使用 set_add_context_flag(1) 更新 EP0 max packet size；
      修正 FS/LS 设备在 HS hub 后面的 TT port 继承逻辑；为枚举阶段增加阶段化日志。
原因: CH340X/CDC 设备是 full-speed，EP0 bMaxPacketSize0=8；如果 EP0 MPS 未真正更新，
      读取完整 device descriptor 会失败。TT port 错误会影响 HS hub 后的 FS 传输。
验证: StarryOS 启动后能读取 CDC `1a86:55d3` 和 UVC `0ac8:0346` 完整描述符。
```

```text
2026-06-10
文件: drivers/usb/usb-host/src/backend/kmod/kcore.rs
修改: hub 下游某个设备枚举失败时记录日志并继续枚举其他端口。
原因: 一个外设失败不应导致整条 USB bus refresh 失败，否则 UVC 或 CDC 互相影响。
验证: StarryOS 启动后同时可见 UVC 摄像头和 CDC 控制板。
```

```text
2026-06-10
文件: drivers/usb/usb-host/src/backend/kmod/hub/device.rs,
      drivers/usb/usb-host/src/backend/kmod/xhci/hub.rs
修改: 端口状态细节日志降为 trace。
原因: 调试枚举时需要保留细节，但稳定版本默认 Warn 不应刷屏。
验证: StarryOS 复测时终端不再被 hub 端口日志淹没。
```

```text
2026-06-10
文件: os/StarryOS/kernel/src/pseudofs/usbfs/manager.rs
修改: usbfs 初始化时对初始 probe 增加短暂重试；UsbStableId 派生 Debug；
      live bulk IN/OUT 正常路径日志降为 trace。
原因: USB hub 下游设备在 host 初始化后需要一点时间完成枚举；同时稳定版本不应把
      每个 bulk 包打印为 warn。
验证: StarryOS 启动后 libusb device count=4；复测追球命令时输出干净。
```

```text
2026-06-10
文件: os/StarryOS/kernel/src/pseudofs/usbfs/mod.rs
修改: USBDEVFS bulk URB submit/queued/complete/discard 正常路径日志降为 trace/debug。
原因: UVC 摄像头会持续提交大批 URB，warn 级别日志会淹没用户态状态输出。
验证: StarryOS 复测追球命令时只看到程序状态、少量 NPU stub 告警和安全退出日志。
```

```text
2026-06-10
文件: drivers/npu/rockchip-npu/src/ioctrl.rs
修改: submit 时只遍历实际存在的 NPU core；超出 core 数量的 subcore task 记录 warn；
      等待中断完成增加固定轮询 timeout 和 spin_loop；逐 job submit 日志降为 debug，
      timeout 时打印 core、task_start、task_number、raw_status、task_status、regcmd、
      task_base 和 regcfg_amount。
原因: 当前 RK3588 NPU 驱动只有实际映射 core 数，旧循环会访问越界并 panic；之后又会
      无限等待未到达的中断，导致 StarryOS 真实 RKNN 推理卡死。固定短 timeout 让
      test-yolo 可返回，便于持续定位真实 NPU 问题。
验证: cargo xtask clippy --package rockchip-npu 通过；StarryOS test-yolo 不再卡死，
      失败点清晰记录为 `core=0 task_start=887 task_number=2 ... raw_status=0xc0000000`。
```

```text
2026-06-11
文件: drivers/npu/rockchip-npu/src/ioctrl.rs
修改: RKNPU submit 从“逐 subcore 提交并等待完成”改为“每轮先提交所有 active
      subcore，再逐个等待完成”；保留固定 timeout 和 timeout 诊断日志；超出实际
      core 数量的 subcore 3/4 兼容忽略日志降为 debug。
原因: RKNN 在 RK3588 三核模式下会把同一个算子拆到多个 NPU core。旧实现先提交
      core0 并立即等待，core1/core2 尚未启动时 core0 可能等待跨核依赖，导致
      第 40 个 op `Conv:/model.9/cv1/conv/Conv` timeout。改为同轮 kick 所有
      active core 后，硬件能按 RKNN runtime 的三核任务图并行推进。
验证: cargo xtask clippy --package rockchip-npu 通过；StarryOS
      ./build/tennis test-yolo models/tennis.rknn 0 通过，保存 result.jpg；
      StarryOS ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
      通过，真实 RKNN + 三核 NPU 输出 LEKIWI_CHASE 和 STOP_AFTER_CHASE。
```

```text
2026-06-10
文件: os/StarryOS/kernel/src/pseudofs/dev/card1.rs
修改: rknpu submit ioctl 将驱动错误返回给用户态，而不是 warn 后伪装成功。
原因: NPU 未完成时用户态需要得到明确错误，避免错误传播成假成功或长时间无响应。
验证: cargo xtask clippy --package starry-kernel 通过。
```

```text
2026-06-10
文件: os/StarryOS/configs/board/orangepi-5-plus.toml
修改: log 从 Info 调整为 Warn。
原因: 真实板卡交互时需要优先观察用户态程序输出；USB 细节已经转为 debug/trace。
验证: StarryOS 复测时终端输出不再被正常 USB URB 日志淹没。
```

### aka-rk3588 本地主源码

```text
2026-06-11
文件: 3rd/yolov8_src/rknpu2/yolov8.cc
修改: 新增 RKNN_CORE_MASK 环境变量，可选 `0/core0`、`1/core1`、`2/core2`、
      `01/0_1`、`012/0_1_2/all`；默认仍为三核 `RKNN_NPU_CORE_0_1_2`。
原因: 对比发现 Linux 三核 bbox 正常，StarryOS 三核能跑完但 bbox 错误；
      需要同一套二进制可在 StarryOS 下切到单核验证和稳定运行。
验证: Linux 默认三核 `test-yolo` 输出 `bbox=(293,357,133,139)`；
      StarryOS 默认三核输出错误 `bbox=(640,480,154,0)`；
      StarryOS `RKNN_CORE_MASK=0 test-yolo` 输出 `bbox=(298,357,133,139)`。
```

```text
2026-06-11
文件: run_lekiwi_common.sh, run_lekiwi_test.sh, run_lekiwi_full.sh, run_lekiwi_loop.sh
修改: 将 LeKiwi 启动入口拆分为安全测试和完整流程。公共逻辑放入
      `run_lekiwi_common.sh`；`run_lekiwi_test.sh` 固定启用 `--stop-after-chase`；
      `run_lekiwi_full.sh` 固定关闭 `--stop-after-chase`，按用户要求直接运行，
      不再要求输入 `RUN_FULL_LEKIWI`；`run_lekiwi_loop.sh` 改为兼容安全测试入口。
      公共逻辑在 `uname -s` 为 `Starry` 或 `hostname` 为 `starry`，且用户未显式
      设置 RKNN_CORE_MASK 时自动导出 `RKNN_CORE_MASK=0`；StarryOS 下跳过
      `build_rk3588.sh` 编译，只检查并运行共享 rootfs 中已有的 `build/tennis`。
      脚本统一改为 `#!/bin/sh`，去掉 `pipefail`、`source`、bash 数组和 `[[ ... ]]`。
原因: StarryOS 三核输出 bbox 错误会导致车一直 `BALL_RIGHT` 原地旋转；单核输出
      与 Linux 对齐，是当前稳定可用方案。StarryOS 不具备当前 Linux 编译环境，
      统一入口不能在 StarryOS 下触发 CMake/交叉依赖编译。用户需要同时保留架空
      安全测试和完整捡球放桶能力，但两者必须通过不同脚本区分。用户已明确要求
      完整流程无需额外交互确认。
验证: StarryOS `RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi
      --stop-after-chase` 输出 `BALL_FINE_LEFT off=-22/-28` 并安全退出；
      `/bin/sh -n run_lekiwi_common.sh run_lekiwi_test.sh run_lekiwi_full.sh
      run_lekiwi_loop.sh` 通过。用户实测旧 bash 版本在 StarryOS 下报
      `set: Illegal option -o pipefail`，该问题由本次改动修复。
```

```text
2026-06-11
文件: README.md
修改: 将 StarryOS 验证说明从旧的 `LEKIWI_FAKE_BALL=1` 改为真实 RKNN 单核
      `RKNN_CORE_MASK=0`；说明 StarryOS 三核 bbox 错误现象和 Linux 默认三核行为。
原因: fake ball 已不再是当前推荐路径；用户需要明确知道 StarryOS 当前必须单核。
验证: 文档与 2026-06-11 Linux/Starry 对比测试结果一致。
```

```text
2026-06-10
文件: feetech/feetech_bus.hpp
修改: 为 FeetechBus 增加 Backend 状态、libusb CDC 句柄、接口号、bulk endpoint、
      userspace CDC 打开/关闭/读写/flush 方法声明，并把 is_open() 改为按后端判断。
原因: 让 Feetech 协议层不再绑定 Linux TTY 文件描述符，使同一套用户态程序能优先通过
      libusb CDC 访问 USB CDC ACM 控制板。
验证: 本地 cmake --build build -j$(nproc) 通过。
```

```text
2026-06-10
文件: feetech/feetech_bus.cpp
修改: 新增 auto/usb/libusb/cdc 后端选择；auto 优先尝试 userspace libusb CDC，
      失败后回退 /dev/ttyACM0；新增 libusb 设备枚举、CDC interface/endpoint
      匹配、auto detach、claim interface、SET_LINE_CODING、SET_CONTROL_LINE_STATE、
      bulk IN/OUT 读写和输入 flush；auto/libusb 路径默认打印诊断日志；USB_CDC 下
      flush_input 只清本地缓存，不再用短超时 bulk IN 主动 drain。
原因: Linux 和 StarryOS 必须使用同一启动方式。StarryOS 侧没有 /dev/ttyACM0 时，
      应通过 usbfs/libusb 直接访问 CDC bulk endpoint，而不是依赖内核 TTY 驱动。
      StarryOS 的短超时 IN drain 会取消/丢弃后续真实回复，改为按包读取后 scan 稳定。
验证: 开发板 Linux 构建通过；Linux/Starry `./build/tennis test-feetech auto scan`
      均扫到 `1 2 3 4 5 6 7 8 9`。
```

```text
2026-06-10
文件: tennis.cpp
修改: 主命令新增 --stop-after-chase，且支持 LEKIWI_STOP_AFTER_CHASE 环境变量；
      LeKiwi 追球分支中连续 3 帧检测到球并输出非零轮速或 ready 后，主动 standby、
      打印 [SAFETY] STOP_AFTER_CHASE 并退出；丢球时清零确认计数；新增
      LEKIWI_FAKE_BALL=1 诊断开关，在 StarryOS NPU 未完成前注入一帧假球验证
      UVC/CDC/底盘控制链路。
原因: 当前机器人将架起来测试，验收标准是检测到球并进入追球/靠近球轮速控制。
      必须避免继续进入 PICK_BALL、FIND_BUCKET 或找桶流程，防止线束被长时间旋转弄乱。
验证: Linux 真实检测命令输出 LEKIWI_CHASE 和 STOP_AFTER_CHASE；StarryOS
      `LEKIWI_FAKE_BALL=1 ... --stop-after-chase` 输出 LEKIWI_CHASE 和 STOP_AFTER_CHASE。
```

```text
2026-06-10
文件: run_lekiwi_loop.sh
修改: 默认 Feetech 设备从 /dev/ttyACM0 改为 auto；默认 LEKIWI_STOP_AFTER_CHASE=1；
      根据环境变量决定是否追加 --stop-after-chase。
原因: 让脚本默认符合 Linux/Starry 统一入口和架空安全验证约束，同时保留
      LEKIWI_STOP_AFTER_CHASE=0 恢复完整闭环。
验证: 开发板 Linux 构建通过；命令行参数与 README 中安全验证入口一致。
```

```text
2026-06-10
文件: README.md
修改: 增加 Feetech auto 测试命令、架空安全验证入口、--stop-after-chase 行为、
      完整闭环恢复方法，以及 TTY/libusb CDC 后端说明。
原因: 用户要求以后文档使用中文，并能通过文档知道本次脚本和 aka-rk3588 修改。
验证: 文档随源码同步；git diff --check 待最终执行。
```

### aka-rk3588 开发板 rootfs

```text
2026-06-10
路径: /home/orangepi/robot/aka-rk3588/build/tennis
修改: 在开发板 Linux 下原生重新构建，包含 userspace libusb CDC 后端和
      --stop-after-chase 安全退出。
原因: StarryOS 应直接运行共享 rootfs 中的预构建二进制，而不是在 StarryOS 下跑 CMake。
验证: 2026-06-10 在开发板 Linux 中执行 ./build_rk3588.sh -b Release -l INFO 通过。
```

```text
2026-06-10
路径: /home/orangepi/robot/aka-rk3588
修改: 从本地主源码 rsync 同步到开发板 rootfs，命令排除了 build/ 和 .git/。
原因: 保证开发板 rootfs 中源码、脚本、README 与本地主源码一致，同时避免把宿主机
      x86 构建产物同步到 AArch64 rootfs。
验证: 开发板 Linux 原生构建通过，随后 Linux smoke test 和架空追球验证通过。
```

```text
2026-06-10
路径: /home/orangepi/robot/aka-rk3588/config/lekiwi_pick_config.txt
修改: Linux 成功夹球运行后由程序自动更新。
原因: 程序保存了成功夹球位置。
验证: StarryOS 能从共享 rootfs 读取同一文件。
```

```text
2026-06-11
文件: /home/szy/work/robot/tripod/aka-rk3588/config/lekiwi_pick_config.txt
      /home/szy/work/robot/tripod/aka-rk3588/README.md
修改: 将 ball_size_tolerance 从 5 调到 15，ball_center_tolerance 从 12
      调到 30，stable_frames 从 10 调到 2，并在 README 中记录当前视觉伺服
      停车窗口。
原因: StarryOS 完整流程日志显示 UVC、RKNN、CDC 和追球均可用，且多次进入
      `BALL_READY`，但 `ready=0` 一直无法切到 `PICK_BALL`。原配置要求
      `size=150..160`、`abs(off)<=12` 连续至少 11 帧；StarryOS 当前约
      2.3fps，实际检测在 `off=-46..67`、`size=154/162` 间抖动，任何
      `BALL_FINE_LEFT/RIGHT` 或 `BALL_BACKWARD` 都会清空稳定计数。
验证: 本次为配置和文档修改，不需要重新编译。后续 StarryOS 完整流程应重点
      观察是否出现 `ready=1` 和 `[GAME] -> PICK_BALL`。
```

```text
2026-06-11
文件: /home/szy/work/robot/tripod/aka-rk3588/feetech/feetech_bus.cpp
      /home/szy/work/robot/tripod/aka-rk3588/tennis.cpp
修改: Feetech WRITE 指令改为发送后不等待状态包，READ/PING 仍等待返回；
      完整 tennis 流程在 LeKiwi 初始化失败、UVC/model/OOM 失败时显式执行
      cleanup_and_exit，并在 cleanup 中关闭 FeetechBus。
原因: StarryOS 完整流程中底盘初始化阶段出现 12 次
      `rx timeout waiting for header`，数量正好对应 3 个底盘电机的
      torque-off/mode/acceleration/torque-on 写配置。`test-feetech scan`
      可扫到 1..9，说明总线和读返回正常；失败更符合部分电机写指令不返回
      status packet。该失败路径直接 return 1 时还会留下 usbfs 接口租约，导致
      下一次启动出现 `LIBUSB_ERROR_BUSY`。
验证: 待在开发板 Linux 重新构建后，于 StarryOS 执行 `test-feetech auto scan`、
      `test-base auto stop` 和 `run_lekiwi_full.sh` 验证。
```

```text
2026-06-11
文件: /home/szy/work/robot/tripod/aka-rk3588/robot/feetech_arm.hpp
      /home/szy/work/robot/tripod/aka-rk3588/robot/feetech_arm.cpp
      /home/szy/work/robot/tripod/aka-rk3588/robot/lekiwi_task_controller.hpp
      /home/szy/work/robot/tripod/aka-rk3588/robot/lekiwi_task_controller.cpp
      /home/szy/work/robot/tripod/aka-rk3588/tennis.cpp
修改: 为 FeetechArm 和 LeKiwiArmController 增加 last_error 传播；
      主流程检查 begin_pick 返回值，并在 PICK_BALL begin/tick 失败时打印具体
      原因；SIGINT/SIGTERM 改为只置 stop flag，由主循环统一 cleanup 退出。
原因: StarryOS 完整流程已经能完成 CDC、平台初始化、UVC、RKNN 识别和
      `ready=1 -> PICK_BALL`，但机械臂阶段只打印
      `PICK_BALL controller failed`，无法判断是哪个关节读写失败。Ctrl-C 后
      还会持续打印 frame timeout，说明 signal handler 内直接 cleanup 会留下
      主循环继续运行。
验证: 待在开发板 Linux 重新构建后，于 StarryOS 重新运行完整流程，观察
      PICK_BALL 失败原因是否明确，且 Ctrl-C 能干净退出。
```

## 本轮验证记录

### Linux

2026-06-10 在开发板 Linux 中执行：

```bash
./build/tennis test-feetech auto scan
./build/tennis test-new-arm auto calib-check
./build/tennis test-yolo models/tennis.rknn 0
./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

结果：

- `test-feetech auto scan` 通过，扫到 `1 2 3 4 5 6 7 8 9`。
- `test-new-arm auto calib-check` 通过，输出 `calibration ok`。
- `test-yolo models/tennis.rknn 0` 通过，检测到 1 个目标并保存 `result.jpg`。
- 架空追球验证通过，连续 3 帧输出：

  ```text
  [STATE] LEKIWI_CHASE label=BALL_LEFT ... L=-12 R=12 ready=0
  [SAFETY] STOP_AFTER_CHASE confirmed=3 label=BALL_LEFT L=-12 R=12 ready=0
  ```

Linux `auto` 后端细节：

- libusb 能枚举到 CDC 控制板 `vid=1a86 pid=55d3`，接口为 control `0`、
  data `1`，bulk OUT `0x02`，bulk IN `0x82`。
- 普通 `orangepi` 用户打开 `/dev/bus/usb/001/004` 失败：

  ```text
  libusb_open bus=1 addr=4 failed: LIBUSB_ERROR_ACCESS
  ```

- `/dev/bus/usb/001/004` 权限为 `root:root 664`，当前没有 root SSH/免密 sudo，
  所以未强行验证 Linux root 下的 libusb CDC 传输。
- `auto` 因权限失败按设计回退到 `/dev/ttyACM0`，Linux 统一命令仍能运行成功。

### StarryOS

2026-06-11 在 StarryOS 中执行：

```bash
./build/tennis test-feetech auto scan
./build/tennis test-yolo models/tennis.rknn 0
RKNN_CORE_MASK=0 ./build/tennis test-yolo models/tennis.rknn 0
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

结果：

- `test-feetech auto scan` 通过，userspace libusb CDC 打开控制板：

  ```text
  [FeetechBus] selected CDC device bus=1 addr=4 vid=1a86 pid=55d3 control_if=0 data_if=1
  found 9 motor(s): 1 2 3 4 5 6 7 8 9
  ```

- 默认三核 `test-yolo models/tennis.rknn 0` 能打开 UVC 摄像头并完成 RKNN 运行，
  但输出 bbox 错误，不能作为闭环控制依据：

  ```text
  [UvcCapture] streaming 640x480 @ 30 fps
  [NPU] Using core mask RKNN_NPU_CORE_0_1_2
  [INFO]  Detections: 10
  [INFO]    [0] cls=0 score=0.853 bbox=(640,480,154,0)
  ```

- 单核 `RKNN_CORE_MASK=0 ./build/tennis test-yolo models/tennis.rknn 0`
  输出与 Linux 三核基准一致：

  ```text
  [NPU] Using core mask RKNN_NPU_CORE_0
  [INFO]  Detections: 1
  [INFO]    [0] cls=0 score=0.954 bbox=(298,357,133,139)
  ```

  2026-06-10 曾经的失败点如下，2026-06-11 已通过多核同轮提交修复：

  ```text
  rknpu submit_one: timeout core=0 task_start=887 task_number=2 \
  int_status=0x0 raw_status=0xc0000000 task_status=0x11000 \
  int_mask=0xc00 int_clear=0x300 regcmd=0x12178c0 task_base=0x0 \
  regcfg_amount=122 polled=5000000
  E RKNN: failed to submit!, op id: 40, op name: Conv:/model.9/cv1/conv/Conv
  [detect] rknn_run -1
  ```

- 架空追球安全验证通过，使用 StarryOS 单核真实 RKNN/NPU 推理，不再设置
  `LEKIWI_FAKE_BALL=1`：

  ```text
  [UvcCapture] streaming 640x480 @ 30 fps
  [NPU] Using core mask RKNN_NPU_CORE_0
  [STATE] LEKIWI_CHASE label=BALL_FINE_LEFT area=0.062 off=-22 size=143 L= -8 R=  8 ready=0
  [SAFETY] STOP_AFTER_CHASE confirmed=3 label=BALL_FINE_LEFT L=-8 R=8 ready=0
  ```

结论：

StarryOS 当前已打通 USB 枚举、UVC 取流、RK3588 单核 RKNPU/RKNN 真实推理、
userspace libusb CDC 和 LeKiwi 追球控制输出。默认稳定验证命令不再需要
`LEKIWI_FAKE_BALL=1`，但必须设置 `RKNN_CORE_MASK=0`，直到 StarryOS 三核输出
同步问题修复。

调试注意：

Starry 串口中一次性粘贴多行命令时，内核日志和回显会交错，曾导致命令被截断成
`rintf` 并触发 board 配置中的 fail pattern。后续 Starry 手工测试应一条一条发送命令。

## 验证矩阵

每个实现阶段都必须更新此表。

| 阶段 | Linux 结果 | StarryOS 结果 | 备注 |
| --- | --- | --- | --- |
| 构建 `build/tennis` | 通过 | 不适用 | 2026-06-10 在开发板 Linux rootfs 中构建通过。 |
| USB 设备枚举 | 通过 | 通过 | StarryOS 可枚举 UVC `0ac8:0346` 和 CDC `1a86:55d3`。 |
| UVC + RKNN/NPU smoke test | 三核通过 | 单核通过，三核输出错误 | StarryOS 三核 bbox 典型为 `(640,480,*,0)`；`RKNN_CORE_MASK=0` 后 bbox 与 Linux 对齐。 |
| 通过已有 TTY 扫 Feetech | 通过 | 不适用 | Linux 可 fallback 到 `/dev/ttyACM0`；StarryOS 目标路径不是内核 TTY。 |
| 通过 libusb CDC 扫 Feetech | 普通用户权限可能回退 TTY | 通过 | StarryOS `test-feetech auto scan` 通过，扫到 1-9。 |
| 架空追球/靠近球验证 | 三核通过 | 单核通过 | StarryOS 使用 `RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase`。 |
| stop-after-pick 完整夹球 | 人工 Ctrl-C 验证过 Linux 夹球成功 | 暂不作为当前验收 | 无桶场景避免进入找桶流程。 |

## 2026-06-11 完整 Starry 捡球流程迭代记录

本轮目标是在 StarryOS 中运行同一套 `/home/orangepi/robot/aka-rk3588` 用户态程序，
执行 `./run_lekiwi_full.sh`，且 Linux 只做编译和安全检查，不运行完整捡球流程。

### 构建与落盘保护

- 修改 `aka-rk3588/build_rk3588.sh`：
  - 构建前删除 `build` 中 0 字节的 `tennis`、`*.o`、`*.a` 产物。
  - 构建后强制校验 `build/tennis` 非空，并打印大小。
- 原因：板端曾出现 `build/tennis` 和 `tennis.cpp.o` 为 0 字节，但 CMake 误判目标
  时间戳较新而跳过重链，导致 Starry 执行空文件直接返回 0。
- 验证方式：
  - Linux 构建后执行 `sync`。
  - Starry 启动后先执行 `stat build/tennis` 和 `sha256sum build/tennis`，
    确认与 Linux 侧一致后才运行程序。

### Feetech userspace CDC 稳定性

- 修改 `aka-rk3588/feetech/feetech_bus.cpp/.hpp`：
  - 增加 USB CDC 输入 drain，`flush_input()` 不只清用户态缓存，还短超时读取并丢弃
    端点上残留旧包。
  - `rx_status()` 遇到非目标 id 的状态包时记录 `expected/got`，并丢弃后继续等待。
- 原因：完整流程开始抓取时曾在读取 5 号关节位置时收到非 5 号状态包，
  表明半双工总线存在残留响应。

### 机械臂抓取控制

- 修改 `aka-rk3588/robot/feetech_arm.cpp/.hpp`：
  - `get_joint_deg()` 增加 4 次重试和 20ms 间隔。
  - 增加 `joint_names()`，供控制器逐关节读取并做兜底。
- 修改 `aka-rk3588/robot/lekiwi_task_controller.cpp`：
  - `load_current_positions()` 逐关节读取；若某关节读取失败且已有目标值，
    用目标值作为 observed，并打印 warning。
  - `send_current_targets()` 在动作循环中不再每 tick 连续读取 6 个关节，
    而是基于当前目标/估计姿态写下一步目标，避免 Starry USB CDC 读路径在
    UVC/NPU 同时运行时长时间阻塞。
  - `verify_grab()` 读取夹爪失败时可使用目标值兜底。
  - 夹爪反馈恢复为 `pos > 25.0` 才作为“可能夹住”的候选条件。
    原因是 `arm_gripper 0` 是完全关闭，空夹时通常会闭到小值；夹住球时夹爪被球撑住，
    反馈值应明显大于空夹值。
  - 最终持球判定不能只依赖夹爪反馈。`tennis.cpp` 在 `PICK_BALL` 动作完成后会重新取
    一帧图像并跑一次 RKNN：
    `holding = gripper_hold && !ball_visible`。
    如果球仍在视野内，即使夹爪反馈异常，也不能进入找桶。
  - 如果抓取失败且球仍在视野内：
    - 后验视觉仍为 `BALL_READY` 时，立即进入下一组偏移的 `PICK_BALL`。
    - 后验视觉不是 `BALL_READY` 时，回到 `CHASE_BALL` 重新对准。
    - 如果视觉和夹爪都不能确认持球，也回到 `CHASE_BALL`。

### 当前实测结论

- StarryOS 中 `./run_lekiwi_full.sh` 已能完成：
  - userspace libusb CDC 打开 Feetech 控制板。
  - UVC 摄像头取流。
  - RKNN/RKNPU 单核真实推理。
  - 视觉判断 `BALL_READY`。
  - 进入并执行 `PICK_BALL` IK 抓取序列。
- 最近一次 Starry 测试日志显示抓取序列已完整跑到：

  ```text
  [GAME] PICK_BALL start IK catch sequence attempt=1/10 ...
  [GAME] PICK_BALL step=3/11 joint_delta
  [GAME] PICK_BALL step=5/11 move_to
  [GAME] PICK_BALL step=8/11 joint_delta
  [GAME] PICK_BALL step=10/11 move_to
  [GAME] PICK_BALL done gripper=10.0 holding=no
  ```

- 上述 `holding=no` 曾被临时判断为夹爪闭合判定方向错误，但后续现场现象显示：
  抓取失败后球仍在视野内，不能只靠 `gripper=10.0` 就认为持球成功。
- 2026-06-11 已改为夹爪反馈加抓取后视觉复核，避免空夹后直接进入找桶。
- 修复前曾重新在 Linux 编译落盘，并在 StarryOS 中观察到：

  ```text
  build/tennis 637920 ...
  379aec9bfdf1779c2d7a2e5396019c7f67252a815c8cb0f280cc91089e0f5ecc  build/tennis
  [GAME] PICK_BALL done gripper=10.0 holding=yes
  [GAME] -> FIND_BUCKET
  [GAME] LEKIWI_BUCKET visible=0 label=BUCKET_SEARCH ...
  ```

- 因现场没有桶，进入 `FIND_BUCKET` 并确认找桶旋转日志后立即 `Ctrl-C` 停止程序，
  避免长时间旋转影响线束。

### 2026-06-11 抓取失败后视觉复核

- 现象：一次夹取动作结束后，球仍在摄像头视野内，但程序没有再次尝试夹球。
- 根因：
  - `PICK_BALL` 分支在主循环中早于常规 `detect_run()`，夹取结束时没有使用最新视觉结果。
  - 只靠夹爪角度判定持球不可靠；空夹时夹爪可能完全闭合为小角度，抓到球时反而可能因为球撑住而角度较大。
- 修改：
  - `aka-rk3588/tennis.cpp`
    - 新增 `BallView` 和 `best_ball_view()`，统一提取最大球框的面积、中心偏移和尺寸。
    - 在 `PICK_BALL done` 后额外 `capture.getFrame()`，重新 `decode_mjpeg()` 并 `detect_run()`。
    - 新日志格式：

      ```text
      [GAME] PICK_BALL done gripper=... gripper_hold=... ball_visible=... area=... off=... size=... label=... holding=... post_fps=...
      ```

    - 只有 `gripper_hold=yes && ball_visible=no` 才进入 `FIND_BUCKET`。
    - 若 `ball_visible=yes && label=BALL_READY`，直接用下一组偏移立即重试 `PICK_BALL`。
    - 若球仍可见但不是 `BALL_READY`，回到 `CHASE_BALL` 重新视觉伺服。
  - `aka-rk3588/robot/lekiwi_task_controller.cpp`
    - `verify_grab()` 恢复为 `pos > 25.0` 表示夹爪反馈像是夹到球。
  - `aka-rk3588/README.md`
    - 更新抓取失败重试说明和日志含义。
  - `aka-rk3588/docs/lekiwi_cpp_closed_loop_migration.md`
    - 更新夹爪反馈和视觉复核策略。
  - `aka-rk3588/docs/lekiwi_user_manual.md`
    - 更新用户侧运行日志和自动重试说明。
- 验证要求：
  - Linux 侧只编译和安全命令，不运行完整捡球找桶流程。
  - Starry 侧运行 `bash run_lekiwi_full.sh`，观察抓取失败时是否出现
    `grab failed -> PICK_BALL immediate retry` 或
    `grab failed -> CHASE_BALL visual realign`。
  - 如果进入 `FIND_BUCKET`，必须确认日志中 `holding=yes` 且
    `ball_visible=no`，否则不能认为抓取成功。

### 2026-06-11 机械臂轨迹自然度优化

- 现象：新版 Starry 完整流程已能夹球成功，但机械臂夹取和回收轨迹角度突兀，
  Linux 源 rootfs 中 `/home/orangepi/Code/Desktop-Wanderer` 的 Python 版本动作更自然。
- 对比结论：
  - `Desktop-Wanderer/src/main.py` 的 `CATCH_ACTION` 在夹爪闭合后包含
    `shoulder_pan +12`，先把抓取前的肩部水平偏转回正，再 `move_to(-0.1, 0.2)` 抬起。
  - 当前 C++ 配置 `return_shoulder_pan = 0`，少了这一步，回收轨迹会偏扭。
  - Python `p_control_loop()` 每帧用当前关节位置做
    `new_position = current_pos + kp * (target - current_pos)`。
  - 之前 C++ 为避免 Starry USB CDC 高频读阻塞，把 `observed_` 直接设成 `targets_`，
    导致下一 tick 认为已经到目标，动作表现接近“目标点突变”。
- 修改：
  - `aka-rk3588/robot/lekiwi_task_controller.hpp/.cpp`
    - `LeKiwiPickConfig::return_shoulder_pan` 默认改为 `1`。
    - 增加 `commanded_` 内部命令状态。
    - `load_current_positions()` 动作开始时读取一次真实关节位置，并应用与 Python 相同的
      `apply_joint_calibration()` 后初始化 `observed_` 和 `commanded_`。
    - `send_current_targets()` 不再把内部当前位置直接跳到目标，而是基于 `commanded_`
      做 P 控制渐进收敛：
      - 大关节 `kp = 0.55`，轨迹更柔和。
      - 夹爪 `kp = 0.8`，保持闭合响应速度。
    - `step_reached()` 使用 `commanded_` 判断直接关节动作是否接近目标。
  - `aka-rk3588/config/lekiwi_pick_config.txt`
    - `return_shoulder_pan = 1`，默认恢复 Desktop-Wanderer 的肩部回正动作。
  - `aka-rk3588/README.md`
  - `aka-rk3588/docs/lekiwi_cpp_closed_loop_migration.md`
  - `aka-rk3588/docs/lekiwi_user_manual.md`
    - 同步记录新的默认动作和实现取舍。
- 设计约束：
  - 不恢复每 tick 读取 6 个关节，避免 Starry userspace CDC 在 UVC/NPU 同时运行时再次出现读阻塞。
  - 最终抓取位置 `grab_x/grab_y` 暂不改，因为现场反馈“夹球成功”；本轮只优化中间轨迹和回收动作。
- 验证要求：
  - 先在 Linux/Starry 根文件系统编译出同一份 `build/tennis`。
  - 优先运行机械臂单项 `test-new-arm auto ik-pick` 或完整流程的抓取阶段观察轨迹。
  - 若动作仍奇怪，再对照 Desktop-Wanderer 原 Python 日志增加逐步 joint target 日志，不靠猜测继续调参。
- 已验证：
  - Linux 根文件系统内原生编译成功：

    ```text
    5adc9d1d5f641274c3894cd51dfdda1b854ba425ab8c998c0739a193b20ea7ac  build/tennis
    ```

  - Linux 下执行：

    ```text
    ./build/tennis test-new-arm auto ik-pick
    ik-pick step=12/12 wrist_flex
    ik-pick done=1 failed=0 ...
    test-new-arm ok
    ```

  - StarryOS 下执行同一二进制：

    ```text
    sha256sum build/tennis
    5adc9d1d5f641274c3894cd51dfdda1b854ba425ab8c998c0739a193b20ea7ac  build/tennis
    ./build/tennis test-new-arm auto ik-pick
    ik-pick step=12/12 wrist_flex
    ik-pick done=1 failed=0 ...
    test-new-arm ok
    ```

  - StarryOS 单项测试中，动作开始时读取部分关节仍可能出现 `rx timeout waiting for header`，
    当前控制器会用目标值兜底继续执行。因此若机械臂实际不在 home 附近，第一段回 home 的自然度仍可能受影响；
    完整程序初始化阶段会先执行 `grab_pos()`，应尽量让抓取开始前姿态靠近 home。

## 下一步

1. 继续定位 StarryOS RKNPU 三核输出错误：
   - 当前多核同轮提交已经解决 op40 timeout，但三核输出 bbox 会塌到右下角。
   - 单核 `RKNN_CORE_MASK=0` 输出正确，说明 UVC、模型、后处理和基础 NPU 路径是好的。
   - 下一步应围绕三核任务完成顺序、输出 buffer cache 同步、每 core interrupt/status
     写回和 RKNN runtime 的 subcore_task 语义继续加日志定位。
2. 维持 USB 路径当前的稳定状态：
   - 常规运行保持 `log = "Warn"`。
   - 需要 USB 细节时再临时调高日志级别查看 trace/debug。
3. 每次修改后重新执行：
   - `cargo fmt`
   - `cargo xtask clippy --package crab-usb`
   - `cargo xtask clippy --package starry-kernel`
   - `cargo xtask clippy --package rockchip-npu`
   - StarryOS `./build/tennis test-feetech auto scan`
   - StarryOS `RKNN_CORE_MASK=0 ./build/tennis test-yolo models/tennis.rknn 0`
   - StarryOS `RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase`
