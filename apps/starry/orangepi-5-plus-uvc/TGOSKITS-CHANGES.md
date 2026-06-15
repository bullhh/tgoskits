# 当前 tgoskits 最小修改说明

本文记录 Orange Pi 5 Plus LeKiwi/StarryOS 实机验证后，在 `tgoskits` 工程内最终保留的最小修改。
用户态 `aka-rk3588` 的脚本、libusb CDC 后端和机械臂动作调整记录见同目录下的
`LEKIWI-LIBUSB-CDC-PLAN.md`。

## 当前保留原则

只保留经过实机测试证明当前 StarryOS 运行 LeKiwi 必须保留，或只影响本测试用例配置的修改。
调试日志、泛化稳健性增强、NPU 多核实验性修改，如果当前单核真实夹球流程不依赖，均已回退。

## 最终保留修改

### 1. xHCI EP0 context 更新修正

文件：

```text
drivers/usb/usb-host/src/backend/kmod/xhci/device.rs
```

修改：

```rust
input.control_mut().set_add_context_flag(1);
```

替代原来的：

```rust
let _ = input.control_mut().add_context_flag(1);
```

原因：

实测回退为原实现后，飞特 CDC 控制板在 StarryOS 下会枚举成：

```text
vid=0000 pid=0000 configs=0
```

用户态 libusb 因此找不到 CDC ACM data interface，完整启动失败：

```text
no USB CDC ACM device with bulk in/out endpoints found
```

恢复 `set_add_context_flag(1)` 后，CDC 控制板可正常枚举为 `1a86:55d3`，LeKiwi 安全追球流程可进入
`STOP_AFTER_CHASE`。

结论：

这是当前 StarryOS 下 userspace libusb CDC 必须保留的 USB 修复。

### 2. xHCI FS/LS 设备 TT port 继承修正

文件：

```text
drivers/usb/usb-host/src/backend/kmod/xhci/device.rs
```

修改：

在为 HS hub 后面的 LS/FS 设备设置 TT 信息时，只在继续向上查找父 hub 时更新 `tt_port`，
避免在遇到 root hub 或 HS parent 时覆盖为错误端口。

原因：

实测回退为原实现后，StarryOS 启动后出现：

```text
usbfs: refresh probe failed on bus 1: TransferError(Other(XHCI error: UsbTransactionError))
```

随后用户态 libusb 只能看到 root hub：

```text
libusb device count=1
device[0] bus=1 addr=1 vid=1d6b pid=0003 class=09/00/03 configs=1
```

UVC 摄像头和飞特 CDC 控制板都无法枚举，LeKiwi 启动失败。

恢复该修正后，StarryOS 可看到 hub 下游 UVC 摄像头和 CDC 控制板，安全追球流程通过。

结论：

这是当前 Orange Pi 5 Plus USB 拓扑下必须保留的 xHCI 修复。

### 3. Starry board runner 配置

文件：

```text
apps/starry/orangepi-5-plus-uvc/board-orangepi-5-plus.toml
```

修改：

- 删除 `timeout = 300`。
- 将失败匹配从 `(?i)(uvc-fps|sh): .*not found` 收窄为 `(?i)uvc-fps: .*not found`。

原因：

本用例需要进入 Starry shell 后手工反复运行真实用户态程序，固定 300 秒超时会中断调试。
串口终端鼠标事件会产生 `^[[<...` 转义序列，shell 可能输出 `/bin/sh: ... not found`；
这不是测试程序缺失，不应触发 board runner 失败。

影响范围：

只影响 `orangepi-5-plus-uvc` 这个 board 配置，不影响内核和其他 Starry 程序。

### 4. Orange Pi 5 Plus StarryOS 日志级别

文件：

```text
os/StarryOS/configs/board/orangepi-5-plus.toml
```

修改：

```toml
log = "Warn"
```

原因：

真实 UVC/RKNN/CDC/LeKiwi 联调时，默认 `Info` 日志会淹没用户态状态机输出。
当前保留 `Warn` 便于实机操作。

影响范围：

会影响 Orange Pi 5 Plus 这个板级配置下所有 StarryOS 程序的默认日志可见性。
如果后续需要普通开发日志，可以单独改回 `Info` 或在运行时使用更高日志级别配置。

### 5. 文档

文件：

```text
apps/starry/orangepi-5-plus-uvc/README.md
apps/starry/orangepi-5-plus-uvc/LEKIWI-LIBUSB-CDC-PLAN.md
apps/starry/orangepi-5-plus-uvc/TGOSKITS-CHANGES.md
```

作用：

- 记录 Linux 和 StarryOS 共用 rootfs 的启动方式。
- 记录当前推荐的 StarryOS 单核 NPU 验证命令。
- 记录本轮最小化测试结论，避免后续误以为调试阶段的临时 USB/NPU 改动仍然保留。

## 已测试并回退的改动

以下改动曾用于定位问题，但在当前真实硬件和当前用户态程序上，回退后仍能通过
`test-yolo` 和 LeKiwi `--stop-after-chase`，因此不作为当前最小必要改动保留：

- USB host 枚举单个设备失败后继续扫描其他端口。
- usbfs 初始化阶段初始 probe retry。
- xHCI control transfer setup stage `length = data_len`。
- xHCI 设备初始化阶段额外错误上下文日志。
- usbfs bulk/URB 正常路径调试日志。
- RKNPU submit active subcore 重构、超时轮询和 `/dev/card1` submit 错误返回。

其中 NPU 多核输出错误仍是已知问题，但当前稳定运行方式是用户态显式设置：

```bash
RKNN_CORE_MASK=0
```

因此本轮为了最小改动，没有保留 NPU 多核实验性修改。

## 当前实机验证结论

最终最小 tgoskits 修改下，已在 StarryOS 中验证：

```bash
cd /home/orangepi/robot/aka-rk3588
RKNN_CORE_MASK=0 ./build/tennis test-yolo models/tennis.rknn 0
RKNN_CORE_MASK=0 ./build/tennis models/tennis.rknn auto 0 auto lekiwi --stop-after-chase
```

结果：

- UVC 摄像头可打开并采集 640x480 图像。
- 单核 RKNN/NPU 真实推理可检测到球。
- userspace libusb CDC 可打开飞特控制板。
- LeKiwi 安全流程进入 `LEKIWI_CHASE` 并在 `STOP_AFTER_CHASE` 停车退出。

当前最终保留的内核代码修改集中在 xHCI 枚举路径，不再改动 RKNPU、usbfs manager、usbfs URB 路径或
USB host 通用枚举容错逻辑。
