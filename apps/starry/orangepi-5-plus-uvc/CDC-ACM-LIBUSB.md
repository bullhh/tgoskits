# CDC ACM 与 libusb 访问方式说明

## 背景

机器人上的飞特舵机控制器通过 USB 接入 RK3588 开发板。该控制器在 USB 层表现为 CDC ACM 设备，也就是常见的 USB 虚拟串口设备。

在 Linux 下，内核通常会自动加载 `cdc_acm` 驱动，并把该设备注册成 `/dev/ttyACM0`。用户态程序可以像操作普通串口一样，通过 `read/write` 发送和接收飞特舵机协议数据。

在 StarryOS 下，当前已经具备 xHCI Host、usbfs 和 libusb 访问 USB 设备的能力，但还没有完整的 CDC ACM tty 驱动。因此 StarryOS 当前不依赖 `/dev/ttyACM0`，而是让用户态程序直接通过 libusb 访问 CDC ACM 设备的数据端点。

## 概念说明

### CDC

CDC 是 USB Communications Device Class，即 USB 通信设备类。它是一组 USB 标准协议，用于描述通信类设备，例如虚拟串口、调制解调器、部分 USB 网络设备等。

在本工程中，CDC 指飞特舵机控制器暴露出来的 USB 通信类接口。

### ACM

ACM 是 CDC 的一个子类，全称 Abstract Control Model。它最常见的用途是实现 USB 虚拟串口。

Linux 中的 `/dev/ttyACM0` 通常就是 CDC ACM 设备被内核 `cdc_acm` 驱动绑定后生成的 tty 设备节点。

在本工程中，ACM 指飞特舵机控制器提供的虚拟串口模型。它的数据面可以通过 bulk OUT 和 bulk IN endpoint 收发字节流。

### Hub

Hub 是 USB 集线器。一个上游 USB 口连接到 RK3588，Hub 下游可以继续连接多个 USB 设备，例如 UVC 摄像头和 CDC ACM 舵机控制器。

在本工程中，Hub 指机器人 USB 拓扑中的 USB 集线器。StarryOS 的 xHCI 驱动需要正确枚举 Hub 以及 Hub 后面的设备，用户态程序才能同时访问摄像头和舵机控制器。

### UVC

UVC 是 USB Video Class，即 USB 视频设备类。常见免驱 USB 摄像头通常是 UVC 设备。

在本工程中，UVC 指用于识别网球的 USB 摄像头。用户态程序通过 UVC 摄像头获取图像，再送入 RKNN/NPU 做目标检测。

## 两种访问路径

同一个 CDC ACM 物理设备可以有两种访问路径。

Linux 常见路径：

```text
USB CDC ACM 设备
  -> Linux cdc_acm 内核驱动
  -> tty 子系统
  -> /dev/ttyACM0
  -> 用户态程序 read/write
```

StarryOS 当前路径：

```text
USB CDC ACM 设备
  -> StarryOS xHCI Host
  -> usbfs/libusb
  -> 用户态程序 claim CDC ACM interface
  -> bulk OUT / bulk IN 收发字节流
```

这两条路径访问的是同一个 USB 设备。区别在于 Linux 路径由内核把 CDC ACM 包装成 tty 设备，StarryOS 当前路径由用户态程序直接操作 USB endpoint。

## 为什么 libusb CDC 可以工作

飞特舵机协议本质上是字节流协议。只要程序能把协议帧写到 CDC ACM 的 bulk OUT endpoint，并从 bulk IN endpoint 读取回应，就可以完成舵机控制。

因此，用户态程序并不严格依赖 `/dev/ttyACM0` 这个设备节点。`/dev/ttyACM0` 是 Linux 内核 tty 子系统提供的包装层，而不是飞特舵机协议本身的必要条件。

当前用户态程序使用 `auto` 模式时，访问策略是：

```text
优先尝试 libusb CDC ACM
失败后 fallback 到 /dev/ttyACM0
```

这样可以兼容 Linux 和 StarryOS：

```text
Linux:
  可以走 /dev/ttyACM0；
  也可以在权限和接口占用条件允许时走 libusb CDC。

StarryOS:
  当前没有 /dev/ttyACM0；
  依赖 libusb CDC 直接访问 CDC ACM endpoint。
```

## Linux 下是否可以使用 libusb CDC

Linux 下也可以使用 libusb CDC 访问同一个 CDC ACM 设备。这是一种通用 USB 用户态访问方式，不是 StarryOS 专用 hack。

需要注意的是，Linux 内核通常会自动用 `cdc_acm` 驱动绑定该设备，并创建 `/dev/ttyACM0`。如果用户态 libusb 程序要直接 claim 对应 interface，可能需要先 detach kernel driver，并且需要 root 权限或正确的 udev 权限。否则可能出现：

```text
LIBUSB_ERROR_BUSY
```

因此 Linux 下保留 `/dev/ttyACM0` fallback 是有必要的。它可以保证在标准 Linux 环境中，即使 libusb claim 接口失败，程序仍然可以通过 tty 设备节点运行。

## 与完整 CDC ACM tty 驱动的区别

libusb CDC 方案只实现当前机器人应用需要的数据通路：

```text
枚举 CDC ACM 设备
找到 bulk OUT / bulk IN endpoint
发送和接收飞特舵机协议字节流
```

它不等价于完整的 CDC ACM tty 驱动。当前方案不提供：

- `/dev/ttyACM0` 设备节点
- 完整 termios 语义
- tty 行规程
- 通用串口终端程序兼容性
- 完整 DTR/RTS/控制线语义

如果目标是让 StarryOS 支持通用串口程序，应实现完整 CDC ACM tty 驱动。如果目标是让当前 LeKiwi 用户态程序在 Linux 和 StarryOS 下使用同一套代码运行，libusb CDC 是更小、更直接、更容易验证的方案。

## 当前工程中的结论

当前方案没有改变设备类型：

```text
设备仍然是 USB CDC ACM 设备。
Linux 下可以通过 /dev/ttyACM0 访问。
StarryOS 下当前通过 libusb CDC 访问。
用户态程序通过 auto 模式统一两边启动方式。
```

StarryOS 侧 xHCI 修复解决的是 USB 设备能否稳定枚举的问题。设备枚举稳定后，libusb CDC 才能找到 CDC ACM 设备及其 bulk endpoint。该修复不等于 StarryOS 已经拥有 `/dev/ttyACM0`，因为 `/dev/ttyACM0` 还需要额外的 CDC ACM tty 驱动和字符设备注册逻辑。
