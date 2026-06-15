# xHCI EP0 Context 与 TT Port 修正说明

## 背景

本次修改用于修复 RK3588 / Orange Pi 5 Plus 上 StarryOS 启动后，xHCI Host 下游 USB 设备枚举不稳定的问题。测试环境中 USB 拓扑包含 USB Hub、UVC 摄像头，以及用于飞特舵机总线的 CDC ACM USB 串口设备。用户态程序通过同一份根文件系统在 Linux 和 StarryOS 下运行，StarryOS 侧依赖 usbfs/libusb 访问 UVC 与 CDC ACM 设备。

最终保留的内核侧修复仅位于：

- `drivers/usb/usb-host/src/backend/kmod/xhci/device.rs`

此前为了定位问题曾加入过枚举阶段日志、失败后继续扫描、usbfs 探测重试、NPU 相关试验修改等。这些都不是最终根因修复，已经按最小修改原则移除或不纳入本次修复说明。

## 问题现象

在修复前，StarryOS 下可能出现以下现象：

1. CDC ACM 设备描述符读取异常，libusb 看到的设备为 `vid=0000 pid=0000 configs=0`，用户态程序无法找到带 bulk in/out 端点的 CDC ACM 设备。
2. USB Hub 后的 UVC/CDC 设备不可见，usbfs 刷新时出现 `XHCI error: UsbTransactionError`，libusb 只能看到 root hub。
3. LeKiwi 用户态程序启动后无法打开飞特舵机总线，报错类似 `no USB CDC ACM device with bulk in/out endpoints found` 或 `/dev/ttyACM0` 不存在。

这些现象最终分别定位到 xHCI 枚举流程中的两个问题：EP0 Context 更新没有真正提交给控制器，以及 Full-Speed/Low-Speed 设备经 High-Speed Hub 连接时 TT Port 选择错误。

## 修正一：正确设置 EP0 Add Context Flag

### 原因

xHCI 设备枚举早期会先读取 8 字节设备描述符，从中获得 EP0 的 `bMaxPacketSize0`，随后通过 Evaluate Context 更新 Endpoint 0 Context 的最大包长。

在 xHCI Input Control Context 中，Add Context Flag 用于告诉控制器哪些 Context 是本次命令的有效输入。Endpoint 0 Context 对应的 Add Context Flag 必须被设置，否则虽然软件侧写入了新的 EP0 max packet size，控制器也可能不会按预期应用该 Endpoint 0 Context。

原代码调用的是：

```rust
let _ = input.control_mut().add_context_flag(1);
```

`add_context_flag` 是读取标志位的 getter，只会返回当前 bit 状态，不会修改 Input Control Context。返回值又被丢弃，因此这行代码实际上没有设置 Endpoint 0 Context 的 Add Context Flag。

### 修正

修改为：

```rust
input.control_mut().set_add_context_flag(1);
```

这样 Evaluate Context 命令执行时，xHCI 控制器能够明确知道 Endpoint 0 Context 是本次需要应用的输入 Context，EP0 max packet size 更新才会真正生效。

### 验证结果

单独回退该修改后，在 StarryOS 下 CDC ACM 设备会枚举为异常描述符：

```text
device[0] bus=1 addr=4 vid=0000 pid=0000 class=02/00/00 configs=0
device bus=1 addr=4 config failed: LIBUSB_ERROR_NOT_FOUND
no USB CDC ACM device with bulk in/out endpoints found
```

恢复该修改后，CDC ACM 设备可被正常识别，libusb 能看到有效的 vendor/product id、配置描述符和 bulk in/out 端点。

## 修正二：正确保留 TT Port

### 原因

对于挂在 High-Speed Hub 后面的 Full-Speed/Low-Speed 设备，xHCI Slot Context 需要记录 Transaction Translator 相关信息，包括：

- Parent Hub Slot ID
- Parent Port Number

这里的 Parent Port Number 应该是目标设备连接到 High-Speed Hub 的下游端口号，也就是当前设备相对直接父 Hub 的端口。

原逻辑在向上查找父 Hub 时，进入循环后立刻执行：

```rust
tt_port = parent_hub.port_id;
```

这会在直接父设备已经是 High-Speed Hub 的情况下，把原本正确的子设备端口号覆盖成父 Hub 自己连接到上游 Hub 的端口号。结果是 Slot Context 中的 TT Port 不再指向目标设备所在的 High-Speed Hub 下游端口，控制传输容易失败，Hub 后设备无法稳定枚举。

### 修正

将 `tt_port = parent_hub.port_id` 移到判断 root hub 和 High-Speed hub 之后：

```rust
if parent_hub.hub_depth == -1 {
    break;
}
if parent_hub.speed == Speed::High {
    hs_parent = Some(p);
    break;
}
tt_port = parent_hub.port_id;
parent_id = parent_hub.parent;
```

这样在直接父 Hub 是 High-Speed Hub 时，会保留最初的 `info.port_id`，即目标设备接入该 High-Speed Hub 的真实下游端口。只有继续向上跨过中间 Hub 时，才更新 `tt_port`。

### 验证结果

单独回退该修改后，StarryOS 下 usbfs 探测会出现传输错误，libusb 只能看到 root hub：

```text
usbfs: refresh probe failed on bus 1: TransferError(Other(XHCI error: UsbTransactionError))
libusb device count=1
device[0] bus=1 addr=1 vid=1d6b pid=0003 class=09/00/03 configs=1
```

恢复该修改后，Hub 后的 UVC 摄像头和 CDC ACM 设备都可以被枚举，用户态程序能继续通过 libusb 打开设备。

## 最终验证

在最终最小修改版本上完成过以下验证：

```bash
cargo fmt
cargo xtask clippy --package crab-usb
cargo xtask clippy --package starry-kernel
git diff --check
```

板端 StarryOS 实测命令：

```bash
cargo xtask starry board \
  -c os/StarryOS/configs/board/orangepi-5-plus.toml \
  --board-config apps/starry/orangepi-5-plus-uvc/board-orangepi-5-plus.toml \
  -b orangepi-5p-robot \
  --server 10.3.10.60 \
  --port 2999
```

进入 StarryOS 后，在同一份根文件系统中的用户态程序目录执行过：

```bash
cd /home/orangepi/robot/aka-rk3588
RKNN_CORE_MASK=0 ./build/tennis test-yolo models/tennis.rknn 0
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

验证结果：

- UVC 摄像头可被用户态程序打开并完成 RKNN 推理测试。
- CDC ACM 舵机控制器可通过 libusb userspace CDC 路径打开。
- LeKiwi 夹球流程可进入追球/夹球阶段，不再因为 StarryOS USB 枚举失败而提前退出。

## 影响范围

本次修复影响范围集中在 xHCI kmod 后端的设备枚举流程：

- 正向影响：修正 EP0 Context 更新语义，使控制器正确应用 Endpoint 0 max packet size。
- 正向影响：修正经 High-Speed Hub 连接的 Full-Speed/Low-Speed 设备 TT Port 选择。
- 不改变 usbfs/libusb 用户态 ABI。
- 不改变 UVC、CDC ACM 用户态程序启动方式。
- 不引入额外调试日志或枚举重试策略。
- 不修改 NPU/RKNN 相关逻辑。

该修改属于 xHCI Host 驱动枚举正确性修复，不是 LeKiwi 用户态程序的专用 hack。其他依赖 xHCI 枚举 USB Hub 后设备的场景也会受益。

## PR 描述草稿

建议 PR 标题：

```text
fix(crab-usb): correct xHCI EP0 update and TT port selection
```

PR 内容可概括为：

```text
本 PR 修复 RK3588 / Orange Pi 5 Plus 上 StarryOS xHCI Host 枚举 USB Hub 后设备不稳定的问题。

问题一是 Evaluate Context 更新 EP0 max packet size 时，原代码调用了只读的 add_context_flag getter，并没有真正设置 Endpoint 0 Context 的 Add Context Flag，导致控制器可能没有应用更新后的 EP0 Context。本 PR 改为调用 set_add_context_flag(1)。

问题二是 Full-Speed/Low-Speed 设备挂在 High-Speed Hub 后时，TT Port 计算会在遇到直接 High-Speed 父 Hub 前提前覆盖为父 Hub 的上游端口，导致 Slot Context 中 Parent Port Number 错误。本 PR 调整更新 tt_port 的位置，使直接 High-Speed 父 Hub 场景保留目标设备接入 Hub 的真实下游端口。

验证中分别单独回退两个修改，能稳定复现 CDC ACM 描述符异常或 Hub 后设备不可见；恢复后 UVC 摄像头与 CDC ACM 舵机控制器均可在 StarryOS 下通过 usbfs/libusb 正常访问，LeKiwi 用户态程序可以进入实际追球/夹球流程。
```
