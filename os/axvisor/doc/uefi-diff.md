---

## 一、不同架构下的差异

### 1. vCPU 复位状态不同

每架构 CPU 上电后各寄存器的初始值都不一样——这由硬件规范定义，不是由 UEFI 或 OS 决定。Axvisor 必须按各架构的"裸 CPU 上电状态"来初始化 vCPU。

| | aarch64 | loongarch64 | x86_64 |
|------|---------|-------------|--------|
| **MMU 状态** | SCTLR_EL1.M=0（MMU 关） | CRMD.PG=0（MMU 关） | CR0.PG=0（分页关） |
| **异常级别** | EL3/EL2/EL1（取决于实现） | PLV=0（最高特权级） | 实模式 16-bit |
| **中断** | DAIF=全屏蔽 | CRMD.IE=0 | IF=0（关中断） |
| **复位向量** | 实现定义（通常是 `0x0` 或 `0xffff0000`） | `0x1c00_0000`（QEMU virt） | `0xFFFF_FFF0`（第一条指令） |
| **给 EDK2 的初始参数** | mpidr_el1=CPU ID | 无特殊参数 | CS:EIP=复位向量 |

**Axvisor 需要做的**：
- aarch64：`aarch64_vcpu` 增加 `firmware_boot` 字段，入口时 SCTLR_EL1=0（MMU 关），DAIF 全屏蔽。这比 LoongArch 简单——ARM 的 reset 状态本身就接近"零初始化"（无分页、无中断、直接地址模式）
- riscv64：类似，需在 `riscv_vcpu` 增加 `firmware_boot`，hart 从 `0x80000000`（或 M-mode reset vector）开始执行
- x86_64：最特殊。实模式 16-bit 从 `0xFFFF_FFF0` 开始，CS:IP=0xF000:0xFFF0。当前 Axvisor 的 x86 vCPU 不一定支持实模式进入

### 2. EDK2 固件不同

每个架构有自己专用的 EDK2 虚拟平台包：

| 架构 | EDK2 包 | 固件大小 | 成熟度 |
|------|---------|:--:|:--:|
| x86_64 | `OvmfPkg/OvmfPkgX64.dsc` | ~4MB | ✅ 最成熟 |
| aarch64 | `ArmVirtPkg/ArmVirtQemu.dsc` | ~4MB | ✅ 成熟 |
| riscv64 | `RiscVVirtPkg/RiscVVirt.dsc` | ~4MB | ⚠️ 较新 |
| loongarch64 | `LoongArchQemuPkg` | ~16MB | ⚠️ 实验阶段 |

**关键**：每个架构的 EDK2 固件内硬编码的虚拟平台设备地址是**架构特定的**——固件里已经写死了它期望 fw_cfg 在哪个地址、串口在哪。Axvisor 编写虚拟平台 DTB 和 TOML 时要与 EDK2 固件内置的设备地址一致。

### 3. Linux EFI stub 的实现不同

架构间的 EFI handoff 约定有差异：

```
aarch64:
  UEFI → EFI image: x0=EFI_HANDLE, x1=EFI_SYSTEM_TABLE
  Linux stub → Linux: x0=DTB 指针（如果走 DTB）
                      或 FDT pointer + EFI_SYSTEM_TABLE（如果走 ACPI）

loongarch64:
  UEFI → EFI image: a0=EFI_HANDLE, a1=EFI_SYSTEM_TABLE
  Linux stub → Linux: a0=efi_boot, a1=cmdline, a2=system_table

x86_64:
  UEFI → EFI image: rcx=EFI_HANDLE, rdx=EFI_SYSTEM_TABLE（Microsoft x64 调用约定）
  Linux stub → Linux: boot_params 结构 + EFI_SYSTEM_TABLE
```

LoongArch 是三者里最特殊的——EFI handoff 参数约定与传统 Linux entry 参数完全不同。Axvisor 的 vCPU 代码必须不做预设，留给 EDK2 处理。

### 4. ACPI 表模板不同

每个架构的虚拟机最简 ACPI 表也不一样：

| 架构 | DSDT 里必须描述 |
|------|----------------|
| aarch64 | ARM GIC、Generic Timer、PL011 串口 |
| loongarch64 | LS7A IOAPIC、LS7A RTC、LS7A Timer |
| x86_64 | 南北桥、i8259 PIC、IOAPIC、PIT、HPET |

---

## 二、不同平台（QEMU vs 物理板）的差异

### 核心差异：固件是否需要板卡适配

| | QEMU virt | OrangePi 5 Plus (RK3588S) |
|------|----------|---------------------------|
| **EDK2 固件来源** | QEMU 自带或从 EDK2 源码编译选择虚拟平台（如 `ArmVirtQemu-aarch64.dsc`） | 需要从 EDK2 源码编译 **虚拟平台固件**（不是板卡固件） |
| **虚拟平台 DTB** | 手写，描述虚拟硬件 | 手写，描述虚拟硬件（**不能用真实板卡的 DTB**） |
| **固件入口地址** | `0x1c00_0000`（QEMU pflash 窗口） | 自己设定一个虚拟固件起始地址 |
| **fw_cfg** | EDK2 已经内置支持（QEMU virt 平台） | EDK2 也支持（如果编译时选了 ArmVirtPkg） |
| **串口地址** | 虚拟平台的固定地址 | 与 QEMU virt **相同**——guest 不应看到真实串口 `0xfe660000` |

### QEMU vs 物理板的适配流程

**QEMU LoongArch virt**（已经在做）：
```
1. 已有 EDK2 虚拟平台固件 (edk2-loongarch64-code.fd)
2. 从 QEMU 源码知道虚拟平台设备地址
3. 手写虚拟平台 DTB（描述虚拟设备的 guest 视图）
4. TOML 里配置固件入口、设备直通地址
5. Axvisor 加载固件 → vCPU 入口 → fw_cfg → EDK2 启动
```

**OrangePi 5 Plus (RK3588S)**（设想流程）：
```
1. 编译 EDK2 ArmVirtPkg（虚拟平台固件）——不是编译 RK3588 板级固件
2. 手写虚拟平台 DTB：
   - 串口：虚拟地址 0x0900_0000（在 TOML 里映射到真实串口 0xfe660000）
   - GIC：使用 Axvisor 的 GIC 虚拟化
   - RAM：guest 可见的内存区域
   - 这个 DTB 与真实 RK3588 的 DTB 完全不同
3. TOML 配置虚拟平台：
   - memory_regions：guest RAM
   - passthrough_addresses：{虚拟串口 GPA → 真实串口 HPA}
   - 中断：GIC passthrough 或虚拟化
4. Axvisor 加载固件 → vCPU 入口 → 与 QEMU 上完全相同的 EDK2 行为
```

**关键原则**：同一架构下，QEMU 和物理板上 guest 看到的虚拟平台应该相同。物理板的区别仅在于：
- TOML 中的 `passthrough_addresses` 把虚拟设备映射到不同物理地址
- Axvisor 自身的设备驱动不同（Rockchip vs QEMU 平台）
- 固件本身相同

---

## 三、适配新开发板的具体工作

以 OrangePi 5 Plus 为例：

### 步骤 1：选择/编译虚拟平台固件（一次性，首次投入 1-2 天）

```
# aarch64 → 使用 ArmVirtPkg
build -a AARCH64 -t GCC5 -p ArmVirtPkg/ArmVirtQemu.dsc

产出：ArmVirtQemu-aarch64.fd (~4MB)
```

这块固件对 QEMU virt 和所有 aarch64 物理板**完全相同**。不需要为 RK3588 重新编译。

### 步骤 2：编写虚拟平台 DTB（一次性，首次 1 天）

描述 guest 看到的虚拟平台硬件布局。参照 ArmVirtPkg 固件内置的设备地址约定。这份 DTB 对同一架构所有物理板**完全相同**——只需要写一次。

### 步骤 3：编写 TOML 配置（每个板卡 30 分钟）

```toml
# linux-aarch64-orangepi5p-uefi.toml
[base]
id = 1
name = "orangepi5-uefi"
cpu_num = 1
phys_cpu_ids = [0x200]

[kernel]
entry_point = <ArmVirt 固件入口>
boot_protocol = "uefi"
image_location = "fs"
kernel_path = "/guest/firmware/ArmVirtQemu-aarch64.fd"
kernel_load_addr = <固件加载地址>

# 虚拟平台 DTB（描述 guest 看到的虚拟硬件）
dtb_path = "/guest/axvisor-virt-aarch64.dtb"
dtb_load_addr = <DTB 加载地址>

memory_regions = [
  [0x8000_0000, 0x8000_0000, 0x7, 1],  # 2GB guest RAM
]

[devices]
interrupt_mode = "passthrough"     # GIC 直通或虚拟化
passthrough_addresses = [
  [<虚拟串口 GPA>, 0x100],   # guest 看到的串口
  # PCI ECAM、timer 等
]
```

与直接启动模式不同，**直接启动是为每块板卡定制一个 DTB，UEFI 是为整个架构写一份 DTB，所有板卡共享。**

### 步骤 4：Axvisor 自身板卡驱动（每个板卡 2-5 天）

这是 UEFI 无关的工作——无论用什么启动方式，Axvisor 都需要板卡驱动：
- Rockchip SoC 驱动（已有 `rockchip-soc`）
- 串口驱动
- 中断控制器初始化
- PCIe 初始化（如需直通给 guest）

这部分在当前直接启动模式下已经做了大部分——UEFI 模式不需要额外改动。

### 步骤 5：板卡启动流程差异

QEMU 上：
```
qemu-system-aarch64 -kernel axvisor -m 2G ...
```

物理板上（OrangePi）：
```
U-Boot → tftp 加载 axvisor → bootelf → Axvisor 启动 → UEFI guest
```

U-Boot 加载 Axvisor 本身的过程不变——无论 guest 用什么启动方式。

---

## 四、一句话总结

```
同一架构下：
  - EDK2 固件：一份，跨所有平台共用
  - 虚拟平台 DTB：一份，跨所有平台共用
  - ACPI 表模板：一份，跨所有平台共用
  - Axvisor vCPU 代码改动：一次性（增加 firmware_boot 支持）
  
不同板卡之间：
  - TOML 配置：每板卡一份（内存大小不同、直通地址不同）
  - 串口/中断/PCI MMIO 映射：每板卡不同

新增板卡的成本：写一个 TOML 配置 + 确认板级驱动可用 = 约 2-5 天。
```