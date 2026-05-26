# Axvisor UEFI 启动支持分析

本文档全面分析 Axvisor 中直接启动 Linux 与 UEFI 启动的区别，说明为何通用虚拟化平台需要 UEFI，以及实现所需的完整工作清单。

---

## 目录

1. [Axvisor 自身的启动方式](#一axvisor-自身的启动方式)
2. [直接启动 vs UEFI 启动：概念差异](#二直接启动-vs-uefi-启动概念差异)
3. [CRMD 寄存器：为什么两种模式需要不同的初始状态](#三crmd-寄存器为什么两种模式需要不同的初始状态)
4. [UEFI 关键组件说明](#四uefi-关键组件说明)
5. [UEFI 如何获取硬件信息（不用 DTB）](#五uefi-如何获取硬件信息不用-dtb)
6. [UEFI 启动的 Linux 如何获取 DTB/硬件信息](#六uefi-启动的-linux-如何获取-dtb硬件信息)
7. [Axvisor 宿主机 DTB 与 Guest DTB 的分离](#七axvisor-宿主机-dtb-与-guest-dtb-的分离)
8. [适配投入对比](#八适配投入对比)
9. [能力对比](#九能力对比)
10. [Guest 视角差异](#十guest-视角差异)
11. [代码复杂度分析](#十一代码复杂度分析)
12. [运行时行为对比](#十二运行时行为对比)
13. [行业对标：为什么主流 Hypervisor 都选 UEFI](#十三行业对标为什么主流-hypervisor-都选-uefi)
14. [当前代码状态与完整工作清单](#十四当前代码状态与完整工作清单)
15. [结论与建议路线](#十五结论与建议路线)

---

## 一、Axvisor 自身的启动方式

### 直接启动（bare-metal ELF）

Axvisor 本体是一个 `#![no_std]` bare-metal ELF 二进制，被 QEMU 或 U-Boot 当成"内核"直接加载执行：

```
QEMU:
  qemu-system-aarch64 -kernel axvisor -m 2G ...
                          ↑
                     直接加载 ELF，跳到入口

物理板 (OrangePi):
  U-Boot → tftp 加载 axvisor → bootelf axvisor
                                    ↑
                               直接加载 ELF
```

平台 crate（如 `ax-plat-aarch64-qemu-virt`）提供 CPU 入口 `_start`：从 QEMU/U-Boot 接收 DTB 地址（`x0` 寄存器），切到 EL1/EL2，建立早期页表，开 MMU，最终调用 `main()` 进入 Axvisor 初始化流程。

### 为什么 Axvisor 不用 UEFI 启动自身

| 原因 | 说明 |
|------|------|
| Axvisor 是 hypervisor，不是 OS | 不依赖 UEFI 的 Boot Services、文件系统访问等 |
| 需要完全硬件控制 | 走 UEFI 要先 `ExitBootServices()`，多此一举 |
| 减少启动链复杂度 | QEMU → UEFI → Axvisor 比 QEMU → Axvisor 多一个故障点 |
| 业界通例 | KVM/QEMU、Xen 等 hypervisor 自身都不用 UEFI 启动 |

**关键层次分离**：Axvisor 自身不用 UEFI 启动，和它用 UEFI 启动 guest，是完全独立的两件事。

```
QEMU / U-Boot
  ↓  (直接加载 ELF)
Axvisor (type-1 hypervisor)
  ↓  (作为 hypervisor，启动 guest)
┌──────────────────────────────────────┐
│ EDK2 → Linux / Windows / BSD         │  ← guest 启动可能走 UEFI
└──────────────────────────────────────┘
```

这个模式与 KVM/QEMU 一致——KVM/QEMU 是 Linux 用户态程序（不需要 UEFI 启动自身），但它用 OVMF 来启动 guest。

---

## 二、直接启动 vs UEFI 启动：概念差异

### 整体架构

```
直接 Linux 路径：
  Axvisor → Linux kernel → initramfs → shell

UEFI 路径：
  Axvisor → EDK2 UEFI firmware → (UEFI Boot Manager) →
  Linux EFI stub → Linux kernel → initramfs → shell
```

最根本的区别：在 UEFI 路径中，Axvisor 不再直接对 Linux 负责，而是对 UEFI firmware 负责。UEFI 再负责初始化平台、发现硬件、加载 OS loader。

### Axvisor 内部流程对比

```
直接启动 Linux                    UEFI 启动 Linux
═══════════════                   ═══════════════

1. 解析 TOML                      1. 解析 TOML (boot_protocol="uefi")
   entry_point = 0x8020_0000         entry_point = 0x1c00_0000 (CPU reset)
   dtb_load_addr = 0x8000_0000
   
2. 加载镜像                        2. 加载镜像
   kernel  → kernel_load_addr       固件 → kernel_load_addr (= flash窗口)
   ramdisk → ramdisk_load_addr      固件 DTB → dtb_load_addr (给EDK2用)
   
3. 生成 Guest DTB                  3. 跳过 DTB 生成
   从 host DTB 裁剪                 EDK2 使用手写的虚拟平台 DTB

4. vCPU setup                      4. vCPU setup
   crmd = 0x5 (MMU开,中断开)         crmd = 0x8 (MMU关,中断关) ← CPU reset
   a0 = dtb_addr                    a0 = 未设置 (EDK2 不需要)
   
5. vCPU run                        5. vCPU run
   → Linux kernel entry            → EDK2 SEC entry
                                     → PEI → DXE → BDS
                                     → 读 fw_cfg 获取 kernel/cmdline/initrd
                                     → 加载 Linux EFI stub
                                     → ExitBootServices
                                     → Linux kernel entry
```

### 一样和不一样的部分

**一样的部分（Axvisor 本职工作，不论启动什么 guest）**：

| 虚拟化能力 | 说明 |
|-----------|------|
| Stage-2 MMU (GPT/EPT) | GPA→HPA 翻译，Axvisor 控制，guest 不可见 |
| vCPU 调度 | VM-Entry/VM-Exit 循环 |
| MMIO 捕获 | guest 访问设备寄存器时 trap 到 Axvisor |
| 设备直通 | `passthrough_addresses` 透传 |
| Timer 虚拟化 | LoongArch CSR 定时器捕获逻辑完全一样 |
| 物理 CPU 虚拟化 | GPR、系统寄存器保存/恢复 |

**不一样的部分（仅在 vCPU 入口状态和启动参数传递）**：

| 差异点 | 直接启动 | UEFI 启动 |
|--------|---------|----------|
| CRMD 寄存器 | 0x5 (MMU 开, 中断开) | 0x8 (MMU 关, 中断关) |
| vCPU a0 寄存器 | DTB 地址 | 不设置 |
| kernel 镜像 | Linux Image/bzImage | EDK2 固件 |
| ramdisk 传递 | 直接放 guest RAM | 通过 fw_cfg 注入 |
| cmdline 传递 | DTB /chosen 节点 | 通过 fw_cfg 注入 |
| DTB 生成 | 从 host DTB 裁剪 | 跳过，用手写虚拟平台 DTB |

**Axvisor 的虚拟化核心（Stage-2 MMU、调度、trap）完全不变。** UEFI 启动只需要改 guest 的"入场姿势"——从"OS 就绪状态"改为"CPU 上电状态"。

---

## 三、CRMD 寄存器：为什么两种模式需要不同的初始状态

### CRMD 寄存器各位

```
CRMD (Control Mode Register):
┌──────────────────────────────────────────────────┐
│ bit 4  │ bit 3  │ bit 2  │ bit 1-0 │            │
│ PG     │ DA     │ IE     │ PLV     │            │
│ 分页使能│ 直接地址│ 中断使能│ 特权级  │            │
└──────────────────────────────────────────────────┘

0x5 = 0b0101:  PG=1, DA=0, IE=1, PLV=0
0x8 = 0b1000:  PG=0, DA=1, IE=0, PLV=0
```

### 为什么直接启动用 CRMD=0x5

直接启动时，Axvisor 扮演的是 bootloader 的角色。真实的 ARM/LoongArch Linux 启动约定中，bootloader 已经把 MMU 打开了，内核只需要切换自己的页表（Stage-1），不需要从零开 MMU。Axvisor 模拟了这个约定：

```
guest Linux 进来 → MMU 已经是开着的 → 中断也开着
→ Linux 直接进入保护模式启动流程
```

如果把 Linux 放进 CRMD=0x8（MMU 关），Linux 内核代码预期的是虚拟地址，在 MMU 关闭状态下所有地址访问失败，直接崩溃。

### 为什么 UEFI 用 CRMD=0x8

EDK2 固件的 SEC（Security）阶段模拟的是真实的 CPU 上电复位状态：

```
CPU 上电 → PG=0 (MMU 关) → DA=1 (直接地址模式) → IE=0 (中断关)

EDK2 SEC 代码按顺序：
  1. 初始化 Cache-As-RAM（栈）
  2. 切换到保护模式
  3. 建立临时页表
  4. 开 MMU（设 PG=1）
  5. 开中断（设 IE=1）
```

如果把 EDK2 放进 CRMD=0x5，EDK2 SEC 代码检测到非预期的 reset 状态，初始化流程被打乱，卡死。

### 关键洞察：Stage-2 MMU 仍然保护着 Axvisor

```
CRMD.PG=0 只是让 guest 觉得 MMU 关了，不是让 Axvisor 的 MMU 关了

guest 视角（CRMD.PG=0）:
  "我访问 GPA 0x1c00_0000，我以为这就是物理地址"
  
Axvisor 视角（Stage-2 GPT 始终生效）:
  GPA 0x1c00_0000 → Stage-2 翻译 → HPA 0x...（真实的物理页）
  
  guest 永远访问不到真正的物理 0x1c00_0000
  即使 CRMD.PG=0，Stage-2 隔离仍然有效
```

### 本质原因

| | Linux 内核 | EDK2 固件 |
|------|-----------|----------|
| 定位 | OS 代码，bootloader 准备好环境 | 最早运行的代码，从 reset 状态初始化一切 |
| CRMD | 0x5：MMU 开、中断开 | 0x8：MMU 关、中断关 |
| 规范 | Linux 启动协议 | UEFI PI 规范 |

这不是 Axvisor 的设计选择，而是 Linux 启动协议 vs UEFI PI 规范的根本差异。

---

## 四、UEFI 关键组件说明

### fw_cfg（Firmware Configuration）

fw_cfg 是 QEMU 特有的固件-宿主机通信接口，通过 MMIO 暴露。它供固件使用：

```
QEMU/Hypervisor                    EDK2 固件
─────────────                      ─────────
"内存是 256MB"        fw_cfg       EDK2 读到这个信息
"CPU 有 1 核"     ──────────→      用于初始化
"ACPI 表模板给你"                   不用硬编码
"kernel 镜像地址 0x..."            BDS 阶段加载 OS
```

**为什么需要它**：EDK2 固件在编译时不知道运行时有多少内存、几个 CPU、kernel 在哪。fw_cfg 让 hypervisor 在运行时注入这些动态信息。在 Axvisor 场景下，fw_cfg 是向 EDK2 传递 ACPI 表模板、内核镜像、initrd、cmdline 的主要通道。

Axvisor 的 fw_cfg 实现需要模拟 selector 寄存器（IO 端口或 MMIO）和 data 寄存器的读写，EDK2 写入 selector 选择 key，读取 data 获取值。

### Timer（计时器）

LoongArch virt 平台使用 LS7A Chip 的常规定时器。EDK2 的多个阶段依赖 timer：

| EDK2 阶段 | Timer 需求 |
|-----------|-----------|
| SEC | 通常不需要（轮询） |
| PEI | 通常不需要 |
| DXE | **需要** — Event/Timer 驱动、超时检测 |
| BDS | **需要** — 启动超时、Watchdog |

DXE 阶段 `CoreInitializeTimerServices()` 会初始化 timer 架构协议。如果 timer 中断不工作，EDK2 卡在 DXE 阶段无法进入 BDS。

### ACPI（Advanced Configuration and Power Interface）

ACPI 是用 AML 字节码 + 静态表描述硬件的方式。在 UEFI 路径下，EDK2 通过 fw_cfg 接收 ACPI 表模板，安装到 UEFI Configuration Table，Linux 通过 EFI System Table 获取。

最小虚拟平台需要的 ACPI 表：

| 表 | 全称 | 作用 |
|----|------|------|
| RSDP | Root System Description Pointer | 总入口，指向 XSDT |
| XSDT | Extended System Description Table | 列出所有其他表 |
| SPCR | Serial Port Console Redirection | 串口地址，Linux 早期输出靠这个 |
| MCFG | PCI Express Memory-mapped Configuration | PCI ECAM 基址和 bus 范围 |
| DSDT | Differentiated System Description Table | 设备定义（PCI、IOAPIC、RTC 等） |
| FACP | Fixed ACPI Description Table | 硬件特性标志、寄存器地址 |
| MADT/APIC | Multiple APIC Description Table | CPU 数量和中断控制器信息 |

### IOAPIC（I/O Advanced Programmable Interrupt Controller）

LS7A 是 LoongArch 的南桥芯片。IOAPIC 管理所有外部中断：

```
CPU 核 (la464)
  │
  ├── 核内中断：CSR.ESTAT (定时器、IPI 等)
  │
  └── 外部中断 
        │
        IOAPIC (0x1000_0000 区域)
          │
          ├── IRQ 4:  串口 (0x1fe0_01e0)
          ├── IRQ 20: 串口（Linux SPCR 表指向）
          └── MSI:  PCI 设备
```

EDK2 DXE/BDS 阶段依赖 IOAPIC 提供 timer event 和驱动中断分发。

### 四者关系总结

```
EDK2 固件启动流程中的依赖：

阶段        fw_cfg    Timer    ACPI    IOAPIC
──────────────────────────────────────────────
SEC 入口    读DTB？   ✗        ✗       ✗
PEI 初始化  读取      ✗        ✗       ✗
            (内存)     
DXE 驱动    读取      需要!    生成表  需要!
            (ACPI模板)         安装到    (timer事件
            (启动项)           Config    驱动中断)
                              Table
BDS 选启动  读取     需要!    已安装   需要!
            项        
Linux EFI   读取     ✗       通过      用到
stub        (initrd)          EFI ST
                              传给内核
Linux 内核  ✗        自己     使用     使用
                    接管      ACPI     中断
```

**四个缺任何一个 EDK2 都无法走完 SEC→PEI→DXE→BDS→Linux 的完整链路。**

---

## 五、UEFI 如何获取硬件信息（不用 DTB）

### 核心问题

直接启动中，Axvisor 从宿主机 DTB 裁剪生成 guest DTB，guest Linux 读取。UEFI 路径下没有这个 DTB，那么 EDK2 如何知道硬件在哪？

答案是：EDK2 通过**多种渠道**获取，不依赖 DTB。

### 渠道 1：固件内置的平台知识

EDK2 固件在编译时就绑定了目标平台。例如 `edk2-loongarch64-code.fd` 是为 QEMU virt 平台构建的，固件内部硬编码了关键设备地址：

| 设备 | 地址 | 来源 |
|------|------|------|
| 串口 16550A | `0x1fe0_01e0` | EDK2 LoongArchQemuPkg 内置 |
| PCI ECAM | `0x2000_0000` | EDK2 内置 |
| fw_cfg MMIO | `0x1e02_0000` | EDK2 内置 |
| Timer 控制器 | LS7A 寄存器地址 | EDK2 内置 |

### 渠道 2：fw_cfg（动态信息）

编译时未知的信息（内存大小、CPU 核数）通过 fw_cfg 在运行时传递：

```
Axvisor  ←→  fw_cfg MMIO  ←→  EDK2
  "内存 256MB"    → selector=0x03, data=0x10000000
  "CPU 1 核"     → ...
  "ACPI 模板"    → ...
```

### 渠道 3：ACPI 表

EDK2 的 DXE 阶段从 fw_cfg 读取 ACPI 表模板（或从固件内部生成），安装到 UEFI Configuration Table。ACPI 表是最完整的硬件描述方式，后续 Linux 也通过它获取硬件信息。

### 渠道 4：虚拟平台 DTB（仅早期）

LoongArch EDK2 在 SEC 阶段非常早期（还没有 fw_cfg、没有 ACPI 之前）需要一个最小 DTB 来发现串口——否则无法打印第一条日志。这个 DTB 通过 `dtb_path`/`dtb_load_addr` 配置注入 guest 内存，**不是给 Linux 的**，仅给 EDK2 早期使用。

### 等效对比

```
DTB 路径（直接启动）:
  bootloader/固件 → 解析 DTB → 得到硬件信息

ACPI 路径（UEFI 启动）:
  UEFI 固件 → 内置平台知识 + fw_cfg → 生成 ACPI → Configuration Table
```

---

## 六、UEFI 启动的 Linux 如何获取 DTB/硬件信息

### 方式 1：通过 ACPI（主流，LoongArch 实测走这个）

```
Linux → EFI_SYSTEM_TABLE → ConfigurationTable → ACPI (RSDP) → XSDT → SPCR/MCFG/DSDT...
```

裸 QEMU 基线日志证实了 LoongArch UEFI Linux 走的是 ACPI：

```
efi: EFI v2.7 by EDK II
ACPI: SPCR: console: uart,mmio,0x1fe001e0,115200
ACPI: PCI Root Bridge [PCI0]
```

**Linux 完全不需要 DTB 就能在 UEFI 路径下完整启动。** ACPI 提供了串口、PCI、中断控制器、内存布局等所有硬件信息。

### 方式 2：通过 UEFI Configuration Table 传递 DTB（ARM/RISC-V 常用）

UEFI 规范定义了 `DEVICE_TREE_GUID`，允许 UEFI 固件在 Configuration Table 中放入一个 DTB：

```
EFI_SYSTEM_TABLE → ConfigurationTable → entry with DEVICE_TREE_GUID → DTB
```

这在 ARM 和 RISC-V 上较常见。Linux EFI stub 根据架构选择使用 ACPI 还是 DTB。

### 方式 3：LoongArch 特殊约定

LoongArch Linux 内核约定在 UEFI 启动时：

```
UEFI 调 EFI image（vmlinuz.efi）:
  a0 = EFI_HANDLE
  a1 = EFI_SYSTEM_TABLE *

Linux EFI stub → Linux kernel:
  a0 = efi_boot
  a1 = cmdline
  a2 = EFI system table
```

Axvisor 不应直接伪造 Linux kernel 参数。Axvisor 让 UEFI 固件正常运行，由 UEFI 和 Linux EFI stub 完成 EFI handoff。

### 方式 4：DTB 通过 fw_cfg 传递

EDK2 LOONGARCH64 支持从 fw_cfg 读取 `-kernel` 指定的 kernel 镜像和 initrd，与 QEMU 行为保持一致。Linux 启动后如果同时有 ACPI 和 DTB 可用，优先使用 ACPI。

---

## 七、Axvisor 宿主机 DTB 与 Guest DTB 的分离

一个常见的困惑是：Axvisor 自身通过 DTB 启动（QEMU `-kernel` 传入），为什么 UEFI guest 不需要 DTB？会冲突吗？

### 这是两个完全独立的 DTB

```
宿主机 DTB（Axvisor 自身启动用）
  │
  │  QEMU 通过 -kernel 启动 Axvisor，x0 寄存器传入 DTB 物理地址
  │  dtb::init(arg) 保存
  │  get_host_fdt() 返回宿主机 DTB
  │
  ├── [Linux 直启 guest] ─────────────────────
  │   setup_guest_fdt_from_vmm(host_fdt, vm_cfg)
  │   从宿主机 DTB 裁剪生成 guest DTB
  │   注入 guest 内存，传入 vCPU 寄存器 (a0)
  │
  └── [UEFI guest] ──────────────────────────
      handle_fdt_operations() 检测到 boot_protocol="uefi"
      直接 return，不生成 guest DTB
      guest 固件自己搞定硬件描述（ACPI + 固件内置知识 + fw_cfg）
```

### 代码层面

[`os/axvisor/src/vmm/fdt/mod.rs`](os/axvisor/src/vmm/fdt/mod.rs#L67-L82)：

```rust
pub fn handle_fdt_operations(vm_config: &mut AxVMConfig, vm_create_config: &mut AxVMCrateConfig) {
    if vm_create_config.kernel.boot_protocol.as_deref() == Some("uefi") {
        if let Some(provided_dtb) = get_developer_provided_dtb(...) {
            crate_guest_fdt_with_cache(provided_dtb, vm_create_config);  // 加载开发者 DTB
        } else {
            info!("UEFI boot protocol, skipping DTB generation.");
        }
        return;  // ← 直接返回，下面所有宿主机 DTB 相关代码不执行
    }
    // ... 直接启动的 DTB 生成代码
}
```

1. UEFI 路径下 `get_host_fdt()` 不会（也不需要）被调用
2. `set_phys_cpu_sets`、`setup_guest_fdt_from_vmm` 等功能对 UEFI guest 不执行
3. 如果开发者提供了 DTB（通过 `dtb_path`），它会被加载到 guest 内存但**不传给 vCPU**（`firmware_boot=true` 时不设置 a0），仅给 EDK2 早期阶段使用

### 分离是干净的

Axvisor 自身启动用的宿主机 DTB 与 guest 使用的 DTB/ACPI 毫无关系。这是 Axvisor 设计中的关键解耦点。

---

## 八、适配投入对比

以新增一块 ARM SoC 板卡为例：

| 步骤 | 直接启动 | UEFI 启动 |
|------|---------|----------|
| **创建 VM 配置** | 写一个 TOML（入口地址、内存布局、设备地址） | 同左 |
| **准备 Guest DTB** | 从宿主机 DTB 裁剪/Axvisor 自动生成，或手写 | 为虚拟平台手写一个 DTB（描述 guest 看到的虚拟硬件，非真实硬件） |
| **准备 Kernel** | 编译 Linux `Image`/`bzImage`，放 rootfs | **无需** — EDK2 内部处理 |
| **准备 EDK2** | 不需要 | 编译对应架构虚拟平台固件（如 `ArmVirtQemu-aarch64.fd`） |
| **设备直通** | TOML `passthrough_addresses` | 同左 |
| **中断控制器** | DTB 描述 + GIC 虚拟化 | DTB 描述 + GIC 虚拟化（固件初始化阶段需要） |
| **验证启动** | 启动，看串口 | 启动，先看 EDK2 日志，再看 OS 启动 |

**直接启动适配一块新板：约 30 分钟 → 2 小时。UEFI 适配同一块板：额外需要固件编译 + 调试，约半天到一天（首次），后续复用同一固件则与直接启动无异。**

关键事实：**虚拟平台固件是复用的**。ArmVirtPkg 固件在同一架构下对所有板卡通用。Axvisor 提供的是一台**虚拟机器**，不是真实板卡。EDK2 已经有成熟的虚拟平台实现：

| Axvisor 目标架构 | 可复用的 EDK2 包 |
|-----------------|-----------------|
| x86_64 | `OvmfPkg/OvmfPkgX64.dsc`（QEMU/KVM 的标准 UEFI 固件） |
| aarch64 | `ArmVirtPkg/ArmVirtQemu.dsc`（ARM 虚拟化标准固件） |
| riscv64 | `RiscVVirtPkg/RiscVVirt.dsc` |
| loongarch64 | `LoongArchQemuPkg`（EDK2 上游正在实验） |

**你不需要为每块板卡写新的 EDK2 固件。你只需要一套虚拟平台固件，所有 guest 都用一样的。**

### 物理板的 UEFI 固件获取策略

与 QEMU 虚拟平台不同，物理板上没有自带的 EDK2 固件。以 OrangePi 5 Plus (RK3588S) 为例：

**方案 A：编译 EDK2 板级固件（推荐）**

EDK2 上游已经支持 RK3588：

```
edk2-platforms/Platform/Rockchip/
├── OrangePi5/    # OrangePi 5 (RK3588S)
├── Rock5B/       # Radxa ROCK 5B (RK3588)
```

编译产物 `RK3588_EFI.fd` 内置了 OrangePi 的串口地址（`0xfe660000`）、GIC 地址（`0xfe600000`）等硬件知识。但在 Axvisor 场景下，guest 看到的不是真实 RK3588——所以这个固件**不适合直接用于 guest**。

**方案 B：虚拟平台固件（Axvisor 场景下正确做法）**

使用与 QEMU 相同的虚拟平台固件（如 `ArmVirtQemu-aarch64.fd`），配合手写的虚拟平台 DTB 描述 guest 看到的虚拟硬件。固件复用，跨所有物理板卡通用。

**方案 C：混合方案**

对于已经有成熟 Linux 直接启动路径的板卡，不急切换。等 UEFI 虚拟平台方案在 QEMU 上完整验证后，再推广到物理板。

---

## 九、能力对比

| 启动目标 | 直接启动 | UEFI 启动 |
|---------|:--:|:--:|
| 自编译 Linux 内核 | ✅ | ✅ |
| Ubuntu/Debian/Fedora 发行版 ISO 镜像 | ❌ 需手动提取 vmlinuz+initrd | ✅ 直接 `-cdrom ubuntu.iso` |
| 预装好的 Linux rootfs 磁盘镜像 | ❌ 需 vmlinuz 配合 | ✅ EDK2 从 ESP 分区加载 |
| Windows | ❌ | ✅ (OVMF) |
| FreeBSD/OpenBSD | ❌ 每种 OS 需单独适配 | ✅ (EFI loader) |
| 没有内核符号的自定义 RTOS | ✅ (直接跳 entry) | ✅ (EFI 可加载任意 PE/COFF) |

---

## 十、Guest 视角差异

### 直接启动

```
Guest Linux 启动参数:
  DTB → "/memory@80000000" 位于 0x80000000, size 0x80000000
         "/uart@28001000"   位于 0x28001000
         "/gic@29000000"    位于 0x29000000

Guest 看到的 "平台" = 真实物理板卡的部分透明片段
  问题: guest 能识别出自己跑在什么 SoC 上（DTB 的 compatible 字段）
       不同板卡上 guest 看到的硬件布局不同
       被动依赖宿主机硬件
```

### UEFI 启动

```
Guest Linux 启动参数:
  EFI System Table → ACPI (RSDP) →
    SPCR: console=uart,mmio,0x09000000  ← 虚拟平台固定串口地址
    MCFG: PCI ECAM 0x10000000
    DSDT: 虚拟平台设备

Guest 看到的 "平台" = axvisor-virt（一致的虚拟平台，类似 QEMU virt）
  优势: 任何物理板卡上，guest 都看到相同的虚拟硬件布局
       guest 不知道自己跑在 OrangePi 还是 E2000 上
       Ubuntu 只需要一套 ACPI 描述就能跨板卡运行
```

**这是通用虚拟化平台的关键属性：虚拟硬件与物理硬件解耦。直接启动无法做到。**

---

## 十一、代码复杂度分析

### 当前直接启动相关代码

| 模块 | 功能 | 行数（估） |
|------|------|-----------|
| `fdt/create.rs` | 从宿主机 DTB 裁剪生成 guest DTB | ~700 |
| `fdt/device.rs` | 从宿主机 DTB 查找直通设备 | ~300 |
| `fdt/parser.rs` | 解析宿主机 DTB、reserved memory | ~200 |
| `fdt/mod.rs` | DTB 缓存、FDT 操作路由 | ~150 |
| `fdt/print.rs` | DTB 打印（调试用） | ~100 |
| `fdt/vm_fdt.rs` | 运行时 DTB 修补 | ~150 |
| `images/linux.rs` | 解析 Linux 内核头部 | ~200 |
| `images/x86_boot.rs` | x86 特定 BIOS/MBI | ~100 |
| **合计** | | **~1900 行** |

### UEFI 路径后 Axvisor 中可删除/简化的代码

| 模块 | 变化 |
|------|------|
| `fdt/create.rs` | 删除（不再生成 guest DTB） |
| `fdt/device.rs` | 删除（设备信息来自 TOML，不需从宿主机 DTB 搜索） |
| `fdt/parser.rs` | 删除（不再解析宿主机 DTB 用于 guest） |
| `fdt/print.rs` | 删除 |
| `fdt/vm_fdt.rs` | 删除 |
| `images/linux.rs` | 删除（不再解析 Linux 头） |
| `images/x86_boot.rs` | 可保留（x86 内置 BIOS 在短期内兼容） |
| `fdt/mod.rs` | 大幅简化（仅需加载开发者提供的 DTB 给固件用） |

**净减少 ~1500 行 Axvisor 核心代码。**

### 代价转移到哪里

| 转移到 | 内容 |
|--------|------|
| EDK2 固件（复用已有） | Linux/windows/bsd 的启动差异处理 |
| 虚拟平台 DTB | 手写约 50-100 行，描述 guest 看到的固定虚拟平台 |
| TOML 配置 | `passthrough_addresses` 仍然需要，不增不减 |
| 编译流程 | 每个架构一版固件，约 2-4MB，嵌入 Axvisor 或放 rootfs |

## 九、运行时行为对比

| | 直接启动 | UEFI 启动 |
|------|---------|----------|
| **vCPU 入口状态** | MMU 已开，中断已开，a0=DTB | MMU 关闭，中断关闭，无参数（CPU reset） |
| **启动链** | Axvisor → Linux | Axvisor → EDK2 (SEC→PEI→DXE→BDS) → Linux EFI stub → Linux |
| **到 Linux shell 耗时** | ~2-3 秒 | ~5-8 秒（EDK2 初始化 ~3-5 秒） |
| **内存占用** | 无额外开销 | EDK2 固件 ~4MB（flash 空间）+ 运行时 ~2MB |
| **PCI 枚举** | DTB 静态设备 | 由 EDK2 DXE 阶段枚举（或通过 fw_cfg） |
| **ACPI** | 不支持 | EDK2 提供完整 ACPI 表 |
| **efivars** | 不支持 | EDK2 管理 |
| **ExitBootServices** | 不适用 | Linux 接管前调用，切换 memory map 和 runtime |

---

## 十、当前代码状态与完整工作清单

### 已完成的代码（LoongArch UEFI 探针）

```
✅ 已完成:
──────────────────────────────────────────────────────
1. boot_protocol = "uefi" 配置字段
2. vCPU reset 状态 (CRMD=0x8: MMU 关, 中断关, 无 DTB 参数)
3. 跳过 DTB 自动生成
4. 加载 EDK2 固件到 guest flash 窗口
5. 加载虚拟平台 DTB 给 EDK2 早期使用
6. fw_cfg 设备框架 (EmulatedDeviceType::FwCfg)
7. 部分 MMIO 直通 (UART, RTC, fw_cfg, MSI doorbell)
8. cmdline/initrd 通过 fw_cfg 传递 (内存路径)
```

### 完整工作清单

**阶段 1：UEFI Shell（最小固件启动）— LoongArch**

| 编号 | 工作 | 当前状态 | 说明 |
|------|------|:--:|------|
| 1.1 | 串口 MMIO 直通 | ✅ | `0x1fe0_01e0` 已配置 passthrough |
| 1.2 | 虚拟平台 DTB | ✅ | 已提供给 EDK2 用于早期串口发现 |
| 1.3 | fw_cfg 模拟器完整实现 | ⚠️ | 框架有，需实现 selector/data MMIO 读写 |
| 1.4 | Timer/中断基础 | ❌ | EDK2 PEI 阶段可能依赖 timer interrupt |
| 1.5 | vCPU 异常处理验证 | ⚠️ | MMIO decode 已有，需在 UEFI 场景测试 |

**目标产物：串口看到 `EDK II` 或 `UEFI Interactive Shell`**

**阶段 2：UEFI → Linux 完整链路 — LoongArch**

| 编号 | 工作 | 说明 |
|------|------|------|
| 2.1 | fw_cfg 注入内核 | `add_fw_cfg_device()` 框架已有，需实现 EDK2 读取 vmlinuz.efi |
| 2.2 | fw_cfg 注入 cmdline | fw_cfg key 路径处理 |
| 2.3 | ACPI 表 | 虚拟平台至少需 SPCR、MCFG、DSDT、FACP、MADT |
| 2.4 | IOAPIC 模拟 | 中断控制器，EDK2 BDS 阶段需要 |
| 2.5 | PCI ECAM 直通 | `0x2000_0000-0x27ff_ffff`，EDK2 DXE 阶段 PCI 枚举 |
| 2.6 | ExitBootServices 处理 | Linux EFI stub 调用后，正确处理内存 map 切换 |
| 2.7 | Linux EFI handoff | EDK2 将 EFI System Table 指针传内核 |

**目标产物：`/ #` shell（与裸 QEMU 基线一致）**

**阶段 3：推广到其他架构**

| 编号 | 架构 | 工作 |
|------|------|------|
| 3.1 | aarch64 | `aarch64_vcpu` 增加 firmware_boot 支持，编译 ArmVirtPkg |
| 3.2 | riscv64 | `riscv_vcpu` 增加 firmware_boot 支持，编译 RiscVVirtPkg |
| 3.3 | x86_64 | OvmfPkg 已成熟，vCPU 入口改为 x86 reset vector |
| 3.4 | 虚拟平台 DTB | 每架构一份，描述 guest 看到的固定虚拟平台 |

**工作量估算**：

| 阶段 | 内容 | 工作人天（估） | 风险 |
|------|------|:--:|------|
| 阶段 1 | fw_cfg 完整实现 + timer + UEFI Shell | 3-5 天 | 中 |
| 阶段 2 | UEFI → Linux 完整链路 | 5-10 天 | 中 |
| 阶段 3 | 推广到其他架构 | 3-5 天/架构 | 低 |

---

## 十一、结论与建议路线

### 什么场景选什么

```
┌─────────────────────────────────────────────────────────┐
│  如果需要以下任何一个能力：                               │
│    □ 启动未修改的 Linux 发行版镜像                        │
│    □ 启动 Windows                                        │
│    □ Guest 看到一致的虚拟平台（而非真实板卡片段）         │
│    □ 用户只需提供镜像、不需要知道内核/DTB 细节            │
│    □ ACPI / NUMA / 热插拔 / PCIe                         │
│    □ 长期代码维护性                                      │
│  → 应该用 UEFI                                           │
├─────────────────────────────────────────────────────────┤
│  如果以下条件都成立：                                     │
│    □ 所有 guest 都是你自己编译的内核                      │
│    □ 只需要 Linux guest                                  │
│    □ 不关心与 KVM/QEMU 生态对齐                          │
│    □ 追求极简的代码路径和最快的启动                       │
│  → 直接用直接启动够了                                    │
└─────────────────────────────────────────────────────────┘
```

### 建议路线

```
┌──────────────────────────────────────────────┐
│  阶段 1（当前）: 直接启动是主力               │
│  - 好用，继续用                                │
│  - boot_protocol 字段已预留                    │
├──────────────────────────────────────────────┤
│  阶段 2（短期）: 一个架构一个架构验证 UEFI     │
│  - 先用 loongarch64 探针跑通                   │
│  - 再 aarch64 ArmVirtPkg                      │
│  - 再 riscv64 RiscVVirtPkg                    │
│  - x86_64 OvmfPkg                             │
├──────────────────────────────────────────────┤
│  阶段 3（中期）: UEFI 成为推荐启动方式         │
│  - 新 VM 默认用 UEFI                          │
│  - 直接启动作为轻量选项保留                    │
├──────────────────────────────────────────────┤
│  阶段 4（长期）: UEFI 是唯一面向用户的方式     │
│  - 直接启动仅在 CI/调试等内部场景使用          │
└──────────────────────────────────────────────┘
```

### 核心判断

基于"通用虚拟化平台 + 多 OS + 多平台"这个目标，UEFI 是正确方向。直接启动的"简单"是以放弃通用性换来的——每增加一种 guest OS、一个启动方式，直接启动的复杂度会持续增加，而 UEFI 路径下这些都被 EDK2 吸收。

UEFI 的真实代价：
1. **一次性的固件工程**：每架构编译一份 EDK2 固件，约 1-3 天工作
2. **启动慢 3-5 秒**：EDK2 DXE 阶段初始化需要时间
3. **调试门槛**：需要理解 SEC→PEI→DXE→BDS 阶段
4. **固件体积**：~4MB 嵌入 Axvisor 二进制是可接受的

UEFI 的代价是一次性且可复用的，收益是持续且结构化的。虚拟平台固件复用策略（一套固件所有板卡共享）使得适配新物理板卡不需要改动固件——只需要处理 Axvisor 自身的硬件驱动。

---

## 一、适配一个新平台需要什么（投入对比）

以新增一块 ARM SoC 板卡为例，假设 Axvisor 已在类似架构上跑通：

| 步骤 | 直接启动 | UEFI 启动 |
|------|---------|----------|
| **创建 VM 配置** | 写一个 TOML（入口地址、内存布局、设备地址） | 同左 |
| **准备 Guest DTB** | 从宿主机 DTB 裁剪/Axvisor 自动生成，或手写 | 为虚拟平台手写一个 DTB（描述 guest 看到的虚拟硬件，非真实硬件） |
| **准备 Kernel** | 编译 Linux `Image`/`bzImage`，放 rootfs | **无需** — EDK2 内部处理 |
| **准备 EDK2** | 不需要 | 编译对应架构虚拟平台固件（如 `ArmVirtQemu-aarch64.fd`） |
| **设备直通** | TOML `passthrough_addresses` | 同左 |
| **中断控制器** | DTB 描述 + GIC 虚拟化 | DTB 描述 + GIC 虚拟化（固件初始化阶段需要） |
| **验证启动** | 启动，看串口 | 启动，先看 EDK2 日志，再看 OS 启动 |

**直接启动适配一块新板：约 30 分钟 → 2 小时。UEFI 适配同一块板：额外需要固件编译 + 调试，约半天到一天（首次），后续复用同一固件则与直接启动无异。**

关键事实：**虚拟平台固件是复用的**。ArmVirtPkg 固件在同一架构下对所有板卡通用。只有当你需要支持一个 EDK2 尚未覆盖的架构时才需要新编译。目前 EDK2 已覆盖 x86_64、aarch64、riscv64、loongarch64。

---

## 二、能启动什么（能力对比）

| 启动目标 | 直接启动 | UEFI 启动 |
|---------|:--:|:--:|
| 自编译 Linux 内核 | ✅ | ✅ |
| Ubuntu/Debian/Fedora 发行版 ISO 镜像 | ❌ 需手动提取 vmlinuz+initrd | ✅ 直接 `-cdrom ubuntu.iso` |
| 预装好的 Linux rootfs 磁盘镜像 | ❌ 需 vmlinuz 配合 | ✅ EDK2 从 ESP 分区加载 |
| Windows | ❌ | ✅ (OVMF) |
| FreeBSD/OpenBSD | ❌ 每种 OS 需单独适配 | ✅ (EFI loader) |
| 没有内核符号的自定义 RTOS | ✅ (直接跳 entry) | ✅ (EFI 可加载任意 PE/COFF) |

---

## 三、Guest 看到什么（用户视角对比）

### 直接启动

```
Guest Linux 启动参数:
  DTB → "/memory@80000000" 位于 0x80000000, size 0x80000000
         "/uart@28001000"   位于 0x28001000
         "/gic@29000000"    位于 0x29000000

Guest 看到的 "平台" = 真实物理板卡的部分透明片段
  问题: guest 能识别出自己跑在什么 SoC 上（DTB 的 compatible 字段）
       不同板卡上 guest 看到的硬件布局不同
       被动依赖宿主机硬件
```

### UEFI 启动

```
Guest Linux 启动参数:
  EFI System Table → ACPI (RSDP) →
    SPCR: console=uart,mmio,0x09000000  ← 虚拟平台固定串口地址
    MCFG: PCI ECAM 0x10000000
    DSDT: 虚拟平台设备

Guest 看到的 "平台" = axvisor-virt（一致的虚拟平台，类似 QEMU virt）
  优势: 任何物理板卡上，guest 都看到相同的虚拟硬件布局
       guest 不知道自己跑在 OrangePi 还是 E2000 上
       Ubuntu 只需要一套 ACPI 描述就能跨板卡运行
```

**这是通用虚拟化平台的关键属性：虚拟硬件与物理硬件解耦。直接启动无法做到。**

---

## 四、代码复杂度（Axvisor 自身）

### 当前直接启动相关代码

| 模块 | 功能 | 行数（估） |
|------|------|-----------|
| `fdt/create.rs` | 从宿主机 DTB 裁剪生成 guest DTB | ~700 |
| `fdt/device.rs` | 从宿主机 DTB 查找直通设备 | ~300 |
| `fdt/parser.rs` | 解析宿主机 DTB、reserved memory | ~200 |
| `fdt/mod.rs` | DTB 缓存、FDT 操作路由 | ~150 |
| `fdt/print.rs` | DTB 打印（调试用） | ~100 |
| `fdt/vm_fdt.rs` | 运行时 DTB 修补 | ~150 |
| `images/linux.rs` | 解析 Linux 内核头部 | ~200 |
| `images/x86_boot.rs` | x86 特定 BIOS/MBI | ~100 |
| **合计** | | **~1900 行** |

### UEFI 路径后 Axvisor 中可删除/简化的代码

| 模块 | 变化 |
|------|------|
| `fdt/create.rs` | 删除（不再生成 guest DTB） |
| `fdt/device.rs` | 删除（设备信息来自 TOML，不需从宿主机 DTB 搜索） |
| `fdt/parser.rs` | 删除（不再解析宿主机 DTB 用于 guest） |
| `fdt/print.rs` | 删除 |
| `fdt/vm_fdt.rs` | 删除 |
| `images/linux.rs` | 删除（不再解析 Linux 头） |
| `images/x86_boot.rs` | 可保留（x86 内置 BIOS 在短期内兼容） |
| `fdt/mod.rs` | 大幅简化（仅需加载开发者提供的 DTB 给固件用） |

**净减少 ~1500 行 Axvisor 核心代码。**

### 但代价转移到哪里？

| 转移到 | 内容 |
|--------|------|
| EDK2 固件（复用已有） | Linux/windows/bsd 的启动差异处理 |
| 虚拟平台 DTB | 手写约 50-100 行，描述 guest 看到的固定虚拟平台 |
| TOML 配置 | `passthrough_addresses` 仍然需要，不增不减 |
| 编译流程 | 每个架构一版固件，约 2-4MB，嵌入 Axvisor 或放 rootfs |

---

## 五、运行时行为对比

| | 直接启动 | UEFI 启动 |
|------|---------|----------|
| **vCPU 入口状态** | MMU 已开，中断已开，a0=DTB | MMU 关闭，中断关闭，无参数（CPU reset） |
| **启动链** | Axvisor → Linux | Axvisor → EDK2 (SEC→PEI→DXE→BDS) → Linux EFI stub → Linux |
| **到 Linux shell 耗时** | ~2-3 秒 | ~5-8 秒（EDK2 初始化 ~3-5 秒） |
| **内存占用** | 无额外开销 | EDK2 固件 ~4MB（flash 空间）+ 运行时 ~2MB |
| **PCI 枚举** | DTB 静态设备 | 由 EDK2 DXE 阶段枚举（或通过 fw_cfg） |
| **ACPI** | 不支持 | EDK2 提供完整 ACPI 表 |
| **efivars** | 不支持 | EDK2 管理 |
| **ExitBootServices** | 不适用 | Linux 接管前调用，切换 memory map 和 runtime |

---

## 六、为什么不直接启动更简单却还要 UEFI（真实理由）

### 直接启动解决不了的问题

1. **发行版内核启动**：Ubuntu 等发行版的 `vmlinuz` 可能依赖特定的 cmdline 格式、initrd 位置约定、或内核编译选项，直接启动需要你深入了解每个发行版的启动细节

2. **Secure Boot 生态**：如果未来要做安全虚拟化（verified boot、attestation），UEFI Secure Boot 是标准路径

3. **用户预期**：用户期望的启动方式是 "给一个 ISO/磁盘镜像就能跑"，而不是 "自己提取内核 + 手写 DTB"。KVM/QEMU 设定了这个预期

4. **跨 OS 启动**：如果一天需要支持 Windows（哪怕只是评估），直接启动这条路完全走不通

### UEFI 的真实代价

1. **一次性的固件工程**：每架构编译一份 EDK2 固件，约 1-3 天工作（取决于架构成熟度）
2. **启动慢 3-5 秒**：EDK2 DXE 阶段初始化需要时间，对某些场景（如快速启动容器化负载）是负担
3. **调试门槛**：EDK2 内部出问题比直接启动难调（需要理解 SEC→PEI→DXE→BDS 阶段）
4. **固件体积**：~4MB 嵌入 Axvisor 二进制是可接受的，但在极端受限环境（< 8MB flash）可能有问题

---

## 七、结论：什么场景选什么

```
┌─────────────────────────────────────────────────────────┐
│  如果需要以下任何一个能力：                               │
│    □ 启动未修改的 Linux 发行版镜像                        │
│    □ 启动 Windows                                        │
│    □ Guest 看到一致的虚拟平台（而非真实板卡片段）         │
│    □ 用户只需提供镜像、不需要知道内核/DTB 细节            │
│    □ ACPI / NUMA / 热插拔 / PCIe                         │
│    □ 长期代码维护性                                      │
│  → 应该用 UEFI                                           │
├─────────────────────────────────────────────────────────┤
│  如果以下条件都成立：                                     │
│    □ 所有 guest 都是你自己编译的内核                      │
│    □ 只需要 Linux guest                                  │
│    □ 不关心与 KVM/QEMU 生态对齐                          │
│    □ 追求极简的代码路径和最快的启动                       │
│  → 直接用直接启动够了                                    │
└─────────────────────────────────────────────────────────┘
```

**我的判断**：基于"通用虚拟化平台 + 多 OS + 多平台"这个目标，UEFI 是正确方向。直接启动的"简单"是以放弃通用性换来的——每增加一种 guest OS、一个启动方式，直接启动的复杂度会持续增加，而 UEFI 路径下这些都被 EDK2 吸收。UEFI 的代价是**一次性且可复用**的，收益是**持续且结构化**的。

建议路线：当前继续用直接启动作为主力，但启动 UEFI 的工作（LoongArch 探针）作为并行探索。等 UEFI 路径在一个架构上完整跑通（UEFI Shell → UEFI Linux），再评估投入产出比决定是否推广到其他架构。