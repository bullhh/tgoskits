// Copyright 2025 The Axvisor Team
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use alloc::{boxed::Box, format, string::String, sync::Arc, vec::Vec};
use core::{alloc::Layout, fmt};

use ax_cpumask::CpuMask;
use ax_errno::{AxError, AxResult, ax_err, ax_err_type};
#[cfg(target_arch = "loongarch64")]
use ax_memory_addr::PAGE_SIZE_4K;
use ax_memory_addr::{align_down_4k, align_up_4k};
use axaddrspace::{
    AddrSpace, GuestPhysAddr, HostPhysAddr, HostVirtAddr, MappingFlags, device::AccessWidth,
};
#[cfg(target_arch = "aarch64")]
use axdevice::FwCfgRamRegion;
use axdevice::{
    AxVmDeviceConfig, AxVmDevices, FwCfg, FwCfgPlatformConfig, VirtioBlk, VirtioDmaOps,
};
use axdevice_base::map_device_of_type;
use axvcpu::{AxArchVCpu, AxVCpu, AxVCpuExitReason};
use axvisor_api::vmm::InterruptVector;
use spin::{Mutex, Once};

#[cfg(not(target_arch = "x86_64"))]
use crate::vcpu::AxVCpuCreateConfig;
#[cfg(target_arch = "aarch64")]
use crate::vcpu::get_sysreg_device;
use crate::{
    config::{AxVMConfig, PhysCpuList},
    hal::PagingHandlerImpl,
    has_hardware_support,
    vcpu::AxArchVCpuImpl,
};

const VM_ASPACE_BASE: usize = 0x0;
const VM_ASPACE_SIZE: usize = 0x7fff_ffff_f000;

#[cfg(target_arch = "loongarch64")]
const LOONGARCH_TLBENTRY_VALID: usize = 1 << 0;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_TLBENTRY_DIRTY: usize = 1 << 1;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_TLBENTRY_PLV_ANY: usize = 0b11 << 2;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_TLBENTRY_MAT_CC: usize = 0b01 << 4;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_TLBENTRY_GLOBAL: usize = 1 << 6;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_TLBENTRY_PHYS_MASK: usize = 0x0000_ffff_ffff_f000;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_TLBREHI_PS_4K: usize = 12;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_UART_BASE: usize = 0x1fe0_01e0;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_UART_SIZE: usize = 0x100;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_EXTIOI_VECTOR: usize = 2;

/// A vCPU with architecture-independent interface.
type VCpu = AxVCpu<AxArchVCpuImpl>;
/// A reference to a vCPU.
pub type AxVCpuRef = Arc<VCpu>;
/// A reference to a VM.
pub type AxVMRef = Arc<AxVM>;

#[cfg(target_arch = "loongarch64")]
fn loongarch_tlb_entry(hpa: HostPhysAddr) -> usize {
    (hpa.as_usize() & LOONGARCH_TLBENTRY_PHYS_MASK)
        | LOONGARCH_TLBENTRY_VALID
        | LOONGARCH_TLBENTRY_DIRTY
        | LOONGARCH_TLBENTRY_PLV_ANY
        | LOONGARCH_TLBENTRY_MAT_CC
        | LOONGARCH_TLBENTRY_GLOBAL
}

#[cfg(target_arch = "loongarch64")]
unsafe fn loongarch_fill_stage2_tlb(pair_gpa: GuestPhysAddr, entry0: usize, entry1: usize) {
    let tlbrehi = (pair_gpa.as_usize() & !(PAGE_SIZE_4K * 2 - 1)) | LOONGARCH_TLBREHI_PS_4K;
    let tlbrehi_reg = tlbrehi;
    let entry0_reg = entry0;
    let entry1_reg = entry1;

    unsafe {
        core::arch::asm!(
            "csrwr {tlbidx}, 0x10",
            "csrwr {tlbehi}, 0x11",
            "csrwr {tlbelo0}, 0x12",
            "csrwr {tlbelo1}, 0x13",
            "csrwr {tlbrehi}, 0x8e",
            "csrwr {entry0}, 0x8c",
            "csrwr {entry1}, 0x8d",
            "tlbfill",
            "dbar 0",
            tlbidx = inout(reg) (LOONGARCH_TLBREHI_PS_4K << 24) => _,
            tlbehi = inout(reg) pair_gpa.as_usize() => _,
            tlbelo0 = inout(reg) entry0 => _,
            tlbelo1 = inout(reg) entry1 => _,
            tlbrehi = inout(reg) tlbrehi_reg => _,
            entry0 = inout(reg) entry0_reg => _,
            entry1 = inout(reg) entry1_reg => _,
            options(nostack)
        );
    }
}

struct AxVMInnerConst {
    phys_cpu_ls: PhysCpuList,
    vcpu_list: Box<[AxVCpuRef]>,
    devices: AxVmDevices,
}

unsafe impl Send for AxVMInnerConst {}
unsafe impl Sync for AxVMInnerConst {}

struct PendingFwCfg {
    base: GuestPhysAddr,
    size: usize,
    kernel: &'static [u8],
    initrd: Option<&'static [u8]>,
    cmdline: Option<String>,
    cpu_num: u16,
    platform: FwCfgPlatformConfig,
}

struct PendingCfiFlashImage {
    base: GuestPhysAddr,
    image: &'static [u8],
}

struct PendingVirtioBlkImage {
    base: GuestPhysAddr,
    image: Vec<u8>,
}

/// Represents a memory region in a virtual machine.
#[derive(Debug, Clone)]
pub struct VMMemoryRegion {
    /// Guest physical address.
    pub gpa: GuestPhysAddr,
    /// Host virtual address.
    pub hva: HostVirtAddr,
    /// Memory layout of the region.
    pub layout: Layout,
    /// Whether this region was allocated by the allocator and needs to be deallocated
    pub needs_dealloc: bool,
}

impl VMMemoryRegion {
    /// Returns the size of the memory region.
    pub fn size(&self) -> usize {
        self.layout.size()
    }

    /// Returns the host physical address backing this guest memory region.
    pub fn host_paddr(&self) -> HostPhysAddr {
        axvisor_api::memory::virt_to_phys(self.hva)
    }

    /// Returns `true` if the guest physical address is identical to the host physical address.
    pub fn is_identical(&self) -> bool {
        self.gpa.as_usize() == self.host_paddr().as_usize()
    }
}

struct AxVMInnerMut {
    // Todo: use more efficient lock.
    address_space: AddrSpace<PagingHandlerImpl>,
    memory_regions: Vec<VMMemoryRegion>,
    config: AxVMConfig,
    vm_status: VMStatus,
}

/// VM status enumeration representing the lifecycle states of a virtual machine
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VMStatus {
    /// VM is being created/loaded
    Loading,
    /// VM is loaded but not yet started
    Loaded,
    /// VM is currently running
    Running,
    /// VM is suspended (paused but can be resumed)
    Suspended,
    /// VM is in the process of shutting down
    Stopping,
    /// VM is stopped
    Stopped,
}

impl VMStatus {
    /// Get status as a string (lowercase)
    pub fn as_str(&self) -> &'static str {
        match self {
            VMStatus::Loading => "loading",
            VMStatus::Loaded => "loaded",
            VMStatus::Running => "running",
            VMStatus::Suspended => "suspended",
            VMStatus::Stopping => "stopping",
            VMStatus::Stopped => "stopped",
        }
    }

    /// Get status with emoji icon
    pub fn as_str_with_icon(&self) -> &'static str {
        match self {
            VMStatus::Loading => "🔄 loading",
            VMStatus::Loaded => "📦 loaded",
            VMStatus::Running => "🚀 running",
            VMStatus::Suspended => "🛑 suspended",
            VMStatus::Stopping => "⏹️ stopping",
            VMStatus::Stopped => "💤 stopped",
        }
    }
}

impl fmt::Display for VMStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

const TEMP_MAX_VCPU_NUM: usize = 64;

/// A Virtual Machine.
pub struct AxVM {
    id: usize,
    inner_const: Once<AxVMInnerConst>,
    inner_mut: Mutex<AxVMInnerMut>,
    pending_fw_cfg: Mutex<Option<PendingFwCfg>>,
    pending_cfi_flash_images: Mutex<Vec<PendingCfiFlashImage>>,
    pending_virtio_blk_images: Mutex<Vec<PendingVirtioBlkImage>>,
}

struct VmVirtioDma {
    vm: AxVMRef,
}

impl VirtioDmaOps for VmVirtioDma {
    fn read_from_guest(&self, gpa: GuestPhysAddr, data: &mut [u8]) -> AxResult {
        self.vm.read_from_guest(gpa, data)
    }

    fn write_to_guest(&self, gpa: GuestPhysAddr, data: &[u8]) -> AxResult {
        self.vm.write_to_guest(gpa, data)
    }

    fn inject_irq(&self, irq: usize) -> AxResult {
        if let Some(vcpu) = self.vm.vcpu(0) {
            vcpu.inject_interrupt(irq)?;
        }
        Ok(())
    }
}

impl AxVM {
    /// Creates a new VM with the given configuration.
    /// Returns an error if the configuration is invalid.
    /// The VM is not started until `boot` is called.
    pub fn new(config: AxVMConfig) -> AxResult<AxVMRef> {
        let address_space = AddrSpace::new_empty(
            crate::vcpu::max_guest_page_table_levels(),
            GuestPhysAddr::from(VM_ASPACE_BASE),
            VM_ASPACE_SIZE,
        )?;

        let result = Arc::new(Self {
            id: config.id(),
            inner_const: Once::new(),
            inner_mut: Mutex::new(AxVMInnerMut {
                address_space,
                config,
                memory_regions: Vec::new(),
                vm_status: VMStatus::Loading,
            }),
            pending_fw_cfg: Mutex::new(None),
            pending_cfi_flash_images: Mutex::new(Vec::new()),
            pending_virtio_blk_images: Mutex::new(Vec::new()),
        });

        info!("VM created: id={}", result.id());

        Ok(result)
    }

    /// Returns the VM id.
    #[inline]
    pub fn id(&self) -> usize {
        self.id
    }

    /// Sets up the VM before booting.
    pub fn init(self: &Arc<Self>) -> AxResult {
        let mut inner_mut = self.inner_mut.lock();

        let dtb_addr = inner_mut.config.image_config().dtb_load_gpa;
        let vcpu_id_pcpu_sets = inner_mut.config.phys_cpu_ls.get_vcpu_affinities_pcpu_ids();

        info!("dtb_load_gpa: {dtb_addr:?}");
        debug!("id: {}, VCpuIdPCpuSets: {vcpu_id_pcpu_sets:#x?}", self.id());

        let mut vcpu_list = Vec::with_capacity(vcpu_id_pcpu_sets.len());
        for (vcpu_id, phys_cpu_set, _pcpu_id) in vcpu_id_pcpu_sets {
            #[cfg(target_arch = "aarch64")]
            let arch_config = AxVCpuCreateConfig {
                mpidr_el1: _pcpu_id as _,
                dtb_addr: dtb_addr.unwrap_or_default().as_usize(),
                firmware_boot: inner_mut.config.cpu_config.firmware_boot,
            };
            #[cfg(target_arch = "riscv64")]
            let arch_config = AxVCpuCreateConfig {
                hart_id: vcpu_id as _,
                dtb_addr: dtb_addr.unwrap_or_default().as_usize(),
            };
            #[cfg(target_arch = "loongarch64")]
            let arch_config = AxVCpuCreateConfig {
                cpu_id: vcpu_id,
                dtb_addr: dtb_addr.unwrap_or_default().as_usize(),
                firmware_boot: inner_mut.config.cpu_config.firmware_boot,
            };

            // FIXME: VCpu is neither `Send` nor `Sync` by design, check whether
            // 1. we should make it `Send` and `Sync`, or
            // 2. we can guarantee that no cross-thread access is performed
            #[allow(clippy::arc_with_non_send_sync)]
            vcpu_list.push(Arc::new(VCpu::new(
                self.id(),
                vcpu_id,
                0, // Currently not used.
                phys_cpu_set,
                #[cfg(target_arch = "aarch64")]
                arch_config,
                #[cfg(target_arch = "loongarch64")]
                arch_config,
                #[cfg(target_arch = "riscv64")]
                arch_config,
                #[cfg(target_arch = "x86_64")]
                (),
            )?));
        }

        let mut pt_dev_region = Vec::new();
        for pt_device in inner_mut.config.pass_through_devices() {
            trace!(
                "PT dev {:?} region: [{:#x}~{:#x}] -> [{:#x}~{:#x}]",
                pt_device.name,
                pt_device.base_gpa,
                pt_device.base_gpa + pt_device.length,
                pt_device.base_hpa,
                pt_device.base_hpa + pt_device.length
            );
            // Align the base address and length to 4K boundaries.
            pt_dev_region.push((
                align_down_4k(pt_device.base_gpa),
                align_up_4k(pt_device.length),
            ));
        }

        for pt_addr in inner_mut.config.pass_through_addresses() {
            debug!(
                "PT addr region: [{:#x}~{:#x}]",
                pt_addr.base_gpa,
                pt_addr.base_gpa + pt_addr.length,
            );
            // Align the base address and length to 4K boundaries.
            pt_dev_region.push((align_down_4k(pt_addr.base_gpa), align_up_4k(pt_addr.length)));
        }

        pt_dev_region.sort_by_key(|(gpa, _)| *gpa);

        // Merge overlapping regions.
        let pt_dev_region =
            pt_dev_region
                .into_iter()
                .fold(Vec::<(usize, usize)>::new(), |mut acc, (gpa, len)| {
                    if let Some(last) = acc.last_mut() {
                        if last.0 + last.1 >= gpa {
                            // Merge with the last region.
                            last.1 = (last.0 + last.1).max(gpa + len) - last.0;
                        } else {
                            acc.push((gpa, len));
                        }
                    } else {
                        acc.push((gpa, len));
                    }
                    acc
                });

        for (gpa, len) in &pt_dev_region {
            inner_mut.address_space.map_linear(
                GuestPhysAddr::from(*gpa),
                HostPhysAddr::from(*gpa),
                *len,
                MappingFlags::DEVICE
                    | MappingFlags::READ
                    | MappingFlags::WRITE
                    | MappingFlags::USER,
            )?;
        }

        let mut devices = axdevice::AxVmDevices::new(AxVmDeviceConfig {
            emu_configs: inner_mut.config.emu_devices().to_vec(),
        });
        self.add_special_emulated_devices(&mut devices);

        #[cfg(target_arch = "aarch64")]
        {
            let passthrough =
                inner_mut.config.interrupt_mode() == axvmconfig::VMInterruptMode::Passthrough;
            if passthrough {
                let spis = inner_mut.config.pass_through_spis();
                let cpu_id = self.id() - 1; // FIXME: get the real CPU id.
                let mut gicd_found = false;

                for device in devices.iter_mmio_dev() {
                    if let Some(result) = axdevice_base::map_device_of_type(
                        device,
                        |gicd: &arm_vgic::v3::vgicd::VGicD| {
                            debug!("VGicD found, assigning SPIs...");

                            for spi in spis {
                                gicd.assign_irq(*spi + 32, cpu_id, (0, 0, 0, cpu_id as _))
                            }

                            AxResult::Ok(())
                        },
                    ) {
                        result?;
                        gicd_found = true;
                        break;
                    }
                }

                if !gicd_found {
                    warn!("Failed to assign SPIs: No VGicD found in device list");
                }
            } else {
                // non-passthrough mode, we need to set up the virtual timer.
                //
                // FIXME: maybe let `axdevice` handle this automatically?
                // how to let `axdevice` know whether the VM is in passthrough mode or not?
                for dev in get_sysreg_device() {
                    devices.add_sys_reg_dev(dev);
                }
            }
        }

        devices.install_virtio_blk_irq_ops();
        self.install_virtio_dma_ops(&devices, Arc::clone(self));
        self.load_pending_virtio_blk_images(&devices)?;
        self.load_pending_cfi_flash_images(&devices)?;

        self.inner_const.call_once(|| AxVMInnerConst {
            phys_cpu_ls: inner_mut.config.phys_cpu_ls.clone(),
            vcpu_list: vcpu_list.into_boxed_slice(),
            devices,
        });

        // Setup VCpus.
        for vcpu in self.vcpu_list() {
            #[cfg(target_arch = "aarch64")]
            let setup_config = {
                let passthrough =
                    inner_mut.config.interrupt_mode() == axvmconfig::VMInterruptMode::Passthrough;
                crate::vcpu::AxVCpuSetupConfig {
                    passthrough_interrupt: passthrough,
                    passthrough_timer: passthrough,
                }
            };
            #[cfg(not(target_arch = "aarch64"))]
            #[allow(clippy::let_unit_value)]
            let setup_config = <AxArchVCpuImpl as axvcpu::AxArchVCpu>::SetupConfig::default();

            let entry = if vcpu.id() == 0 {
                inner_mut.config.bsp_entry()
            } else {
                inner_mut.config.ap_entry()
            };

            debug!("Setting up vCPU[{}] entry at {:#x}", vcpu.id(), entry);

            vcpu.setup(
                entry,
                inner_mut.address_space.page_table_root(),
                setup_config,
            )?;
        }
        info!("VM setup: id={}", self.id());
        Ok(())
    }

    fn add_special_emulated_devices(&self, devices: &mut AxVmDevices) {
        if let Some(pending) = self.pending_fw_cfg.lock().take() {
            let cmdline = pending.cmdline.as_deref();
            info!(
                "Adding fw_cfg device at GPA {:#x}, size {:#x}",
                pending.base.as_usize(),
                pending.size
            );
            devices.add_mmio_dev(Arc::new(axdevice::FwCfg::new(
                pending.base,
                pending.size,
                pending.kernel,
                pending.initrd,
                cmdline,
                pending.cpu_num,
                pending.platform,
            )));
        }
    }

    fn install_virtio_dma_ops(&self, devices: &AxVmDevices, vm: AxVMRef) {
        let dma = Arc::new(VmVirtioDma { vm });
        for device in devices.iter_mmio_dev() {
            map_device_of_type(device, |blk: &VirtioBlk| {
                blk.set_dma_ops(dma.clone());
            });
        }
    }

    fn load_pending_virtio_blk_images(&self, devices: &AxVmDevices) -> AxResult {
        for pending in self.pending_virtio_blk_images.lock().drain(..) {
            info!(
                "Loading virtio block image at GPA {:#x}, size {:#x}",
                pending.base.as_usize(),
                pending.image.len()
            );
            devices.load_virtio_blk_image(pending.base, pending.image)?;
        }

        Ok(())
    }

    fn load_pending_cfi_flash_images(&self, devices: &AxVmDevices) -> AxResult {
        for pending in self.pending_cfi_flash_images.lock().drain(..) {
            info!(
                "Loading CFI flash image at GPA {:#x}, size {:#x}",
                pending.base.as_usize(),
                pending.image.len()
            );
            devices.load_cfi_flash_image(pending.base, pending.image)?;
        }

        Ok(())
    }

    /// Queues an image for a CFI flash device that will be created during VM setup.
    pub fn add_cfi_flash_image(&self, base: GuestPhysAddr, image: &'static [u8]) {
        self.pending_cfi_flash_images
            .lock()
            .push(PendingCfiFlashImage { base, image });
    }

    /// Queues a disk image for an emulated virtio block device created during VM setup.
    pub fn add_virtio_blk_image(&self, base: GuestPhysAddr, image: Vec<u8>) {
        self.pending_virtio_blk_images
            .lock()
            .push(PendingVirtioBlkImage { base, image });
    }

    /// Adds a QEMU-compatible fw_cfg MMIO device to this VM.
    pub fn add_fw_cfg_device(
        &self,
        base: GuestPhysAddr,
        size: usize,
        kernel: &'static [u8],
        initrd: Option<&'static [u8]>,
        cmdline: Option<&str>,
    ) -> AxResult {
        let cpu_num = self.with_config(|config| config.phys_cpu_ls.cpu_num() as u16);
        self.with_config(|config| {
            config.add_emu_device(axvmconfig::EmulatedDeviceConfig {
                name: format!("fw_cfg@{:x}", base.as_usize()),
                base_gpa: base.as_usize(),
                length: size,
                irq_id: 0,
                emu_type: axvmconfig::EmulatedDeviceType::FwCfg,
                cfg_list: Vec::new(),
            });
        });
        self.pending_fw_cfg.lock().replace(PendingFwCfg {
            base,
            size,
            kernel,
            initrd,
            cmdline: cmdline.map(String::from),
            cpu_num,
            platform: self.fw_cfg_platform_config(),
        });
        Ok(())
    }

    fn fw_cfg_platform_config(&self) -> FwCfgPlatformConfig {
        #[cfg(target_arch = "aarch64")]
        static AARCH64_QEMU_VIRT_RAM: [FwCfgRamRegion; 1] = [FwCfgRamRegion {
            base: 0x4000_0000,
            size: 0x4000_0000,
        }];

        #[cfg(target_arch = "aarch64")]
        {
            FwCfgPlatformConfig {
                ram_regions: &AARCH64_QEMU_VIRT_RAM,
                expose_memmap: false,
                expose_smbios: false,
                expose_acpi: false,
            }
        }

        #[cfg(not(target_arch = "aarch64"))]
        {
            FwCfgPlatformConfig::default()
        }
    }

    /// Sets the VM status.
    pub fn set_vm_status(&self, status: VMStatus) {
        let mut inner_mut = self.inner_mut.lock();
        inner_mut.vm_status = status;
    }

    /// Returns the current VM status.
    pub fn vm_status(&self) -> VMStatus {
        let inner_mut = self.inner_mut.lock();
        inner_mut.vm_status
    }

    /// Retrieves the vCPU corresponding to the given vcpu_id for the VM.
    /// Returns None if the vCPU does not exist.
    #[inline]
    pub fn vcpu(&self, vcpu_id: usize) -> Option<AxVCpuRef> {
        self.vcpu_list().get(vcpu_id).cloned()
    }

    /// Returns the number of vCPUs corresponding to the VM.
    #[inline]
    pub fn vcpu_num(&self) -> usize {
        self.inner_const().vcpu_list.len()
    }

    fn inner_const(&self) -> &AxVMInnerConst {
        self.inner_const
            .get()
            .expect("VM inner_const not initialized")
    }

    /// Returns a reference to the list of vCPUs corresponding to the VM.
    #[inline]
    pub fn vcpu_list(&self) -> &[AxVCpuRef] {
        &self.inner_const().vcpu_list
    }

    /// Returns the base address of the two-stage address translation page table for the VM.
    pub fn ept_root(&self) -> HostPhysAddr {
        self.inner_mut.lock().address_space.page_table_root()
    }

    /// Returns to the VM's configuration.
    pub fn with_config<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&mut AxVMConfig) -> R,
    {
        let mut g = self.inner_mut.lock();
        f(&mut g.config)
    }

    /// Returns guest VM image load region in `Vec<&'static mut [u8]>`,
    /// according to the given `image_load_gpa` and `image_size.
    /// `Vec<&'static mut [u8]>` is a series of (HVA) address segments,
    /// which may correspond to non-contiguous physical addresses,
    ///
    /// FIXME:
    /// Find a more elegant way to manage potentially non-contiguous physical memory
    ///         instead of `Vec<&'static mut [u8]>`.
    pub fn get_image_load_region(
        &self,
        image_load_gpa: GuestPhysAddr,
        image_size: usize,
    ) -> AxResult<Vec<&'static mut [u8]>> {
        let g = self.inner_mut.lock();
        let image_load_hva = g
            .address_space
            .translated_byte_buffer(image_load_gpa, image_size)
            .expect("Failed to translate kernel image load address");
        Ok(image_load_hva)
    }

    /// Boots the VM by transitioning to Running state.
    pub fn boot(&self) -> AxResult {
        if !has_hardware_support() {
            ax_err!(Unsupported, "Hardware does not support virtualization")
        } else if self.running() {
            ax_err!(BadState, format!("VM[{}] is already running", self.id()))
        } else {
            info!("Booting VM[{}]", self.id());
            self.set_vm_status(VMStatus::Running);
            Ok(())
        }
    }

    /// Returns if the VM is running.
    pub fn running(&self) -> bool {
        self.vm_status() == VMStatus::Running
    }

    /// Returns if the VM is shutting down (in Stopping state).
    pub fn stopping(&self) -> bool {
        self.vm_status() == VMStatus::Stopping
    }

    /// Returns if the VM is suspended.
    pub fn suspending(&self) -> bool {
        self.vm_status() == VMStatus::Suspended
    }

    /// Returns if the VM is stopped.
    pub fn stopped(&self) -> bool {
        self.vm_status() == VMStatus::Stopped
    }

    /// Shuts down the VM by transitioning to Stopping state.
    ///
    /// This method sets the VM status to Stopping, which signals all vCPUs to exit.
    /// Currently, the "re-init" process of the VM is not implemented. Therefore, a VM can only be
    /// booted once. And after the VM is shut down, it cannot be booted again.
    pub fn shutdown(&self) -> AxResult {
        if self.stopping() {
            ax_err!(BadState, format!("VM[{}] is already stopping", self.id()))
        } else if self.stopped() {
            ax_err!(BadState, format!("VM[{}] is already stopped", self.id()))
        } else {
            info!("Shutting down VM[{}]", self.id());
            self.set_vm_status(VMStatus::Stopping);
            Ok(())
        }
    }

    // TODO: implement suspend/resume.
    // TODO: implement re-init.

    /// Returns this VM's emulated devices.
    pub fn get_devices(&self) -> &AxVmDevices {
        &self.inner_const().devices
    }

    /// Run a vCPU according to the given vcpu_id.
    ///
    /// ## Arguments
    /// * `vcpu_id` - the id of the vCPU to run.
    ///
    /// ## Returns
    /// * `AxVCpuExitReason` - the exit reason of the vCPU, wrapped in an `AxResult`.
    pub fn run_vcpu(&self, vcpu_id: usize) -> AxResult<AxVCpuExitReason> {
        let vcpu = self
            .vcpu(vcpu_id)
            .ok_or_else(|| ax_err_type!(InvalidInput, "Invalid vcpu_id"))?;

        vcpu.bind()?;

        let exit_reason = loop {
            let exit_reason = vcpu.run()?;
            trace!("{exit_reason:#x?}");
            let handled = match &exit_reason {
                AxVCpuExitReason::MmioRead {
                    addr,
                    width,
                    reg,
                    reg_width: _,
                    signed_ext: _,
                } => {
                    let val = self.get_devices().handle_mmio_read(*addr, *width)?;
                    vcpu.set_gpr(*reg, val);
                    true
                }
                AxVCpuExitReason::MmioWrite { addr, width, data } => {
                    self.handle_mmio_write(*addr, *width, *data as usize)?;
                    #[cfg(target_arch = "loongarch64")]
                    if is_loongarch_uart_access(*addr) {
                        vcpu.inject_interrupt(LOONGARCH_EXTIOI_VECTOR)?;
                    }
                    true
                }
                AxVCpuExitReason::IoRead { port, width } => {
                    let val = self.get_devices().handle_port_read(*port, *width)?;
                    #[cfg(not(target_arch = "riscv64"))]
                    vcpu.set_gpr(0, val); // The target is always eax/ax/al, todo: handle access_width correctly

                    #[cfg(target_arch = "riscv64")]
                    vcpu.set_gpr(riscv_vcpu::GprIndex::A0 as usize, val);

                    true
                }
                AxVCpuExitReason::IoWrite { port, width, data } => {
                    self.get_devices()
                        .handle_port_write(*port, *width, *data as usize)?;
                    true
                }
                AxVCpuExitReason::SysRegRead { addr, reg } => {
                    let val = self.get_devices().handle_sys_reg_read(
                        *addr,
                        // Generally speaking, the width of system register is fixed and needless to be specified.
                        // AccessWidth::Qword here is just a placeholder, may be changed in the future.
                        AccessWidth::Qword,
                    )?;
                    vcpu.set_gpr(*reg, val);
                    true
                }
                AxVCpuExitReason::SysRegWrite { addr, value } => {
                    self.get_devices().handle_sys_reg_write(
                        *addr,
                        AccessWidth::Qword,
                        *value as usize,
                    )?;
                    true
                }
                AxVCpuExitReason::NestedPageFault { addr, access_flags } => {
                    if self.get_devices().find_mmio_dev(*addr).is_some() {
                        if let Some(mmio_exit) =
                            vcpu.get_arch_vcpu().decode_mmio_fault(*addr, *access_flags)
                        {
                            match mmio_exit {
                                AxVCpuExitReason::MmioRead {
                                    addr,
                                    width,
                                    reg,
                                    reg_width: _,
                                    signed_ext: _,
                                } => {
                                    let val = self.get_devices().handle_mmio_read(addr, width)?;
                                    vcpu.set_gpr(reg, val);
                                    true
                                }
                                AxVCpuExitReason::MmioWrite { addr, width, data } => {
                                    self.handle_mmio_write(addr, width, data as usize)?;
                                    #[cfg(target_arch = "loongarch64")]
                                    if is_loongarch_uart_access(addr) {
                                        vcpu.inject_interrupt(LOONGARCH_EXTIOI_VECTOR)?;
                                    }
                                    true
                                }
                                _ => false,
                            }
                        } else {
                            false
                        }
                    } else {
                        self.handle_nested_page_fault(*addr, *access_flags)
                    }
                }
                _ => false,
            };
            if !handled {
                break exit_reason;
            }
        };

        vcpu.unbind()?;
        Ok(exit_reason)
    }

    fn handle_nested_page_fault(&self, addr: GuestPhysAddr, access_flags: MappingFlags) -> bool {
        if self
            .inner_mut
            .lock()
            .address_space
            .handle_page_fault(addr, access_flags)
        {
            return true;
        }

        #[cfg(target_arch = "loongarch64")]
        {
            self.fill_loongarch_stage2_tlb(addr)
        }
        #[cfg(not(target_arch = "loongarch64"))]
        {
            false
        }
    }

    #[cfg(target_arch = "loongarch64")]
    fn fill_loongarch_stage2_tlb(&self, addr: GuestPhysAddr) -> bool {
        let pair_gpa = GuestPhysAddr::from(addr.as_usize() & !(PAGE_SIZE_4K * 2 - 1));
        let even_gpa = pair_gpa;
        let odd_gpa = GuestPhysAddr::from(pair_gpa.as_usize() + PAGE_SIZE_4K);

        let (even_hpa, odd_hpa) = {
            let inner_mut = self.inner_mut.lock();
            (
                inner_mut.address_space.translate(even_gpa),
                inner_mut.address_space.translate(odd_gpa),
            )
        };

        if even_hpa.is_none() && odd_hpa.is_none() {
            return false;
        }

        let entry0 = even_hpa.map_or(0, loongarch_tlb_entry);
        let entry1 = odd_hpa.map_or(0, loongarch_tlb_entry);

        unsafe {
            loongarch_fill_stage2_tlb(pair_gpa, entry0, entry1);
        }
        true
    }

    /// Injects an interrupt to the vCPU.
    pub fn inject_interrupt_to_vcpu(
        &self,
        targets: CpuMask<TEMP_MAX_VCPU_NUM>,
        irq: usize,
    ) -> AxResult {
        let vm_id = self.id();
        // Check if the current running vm is self.
        //
        // It is not supported to inject interrupt to a vcpu in another VM yet.
        //
        // It may be supported in the future, as a essential feature for cross-VM communication.
        let current_running_vm = axvisor_api::vmm::current_vm_id();
        if current_running_vm != vm_id {
            panic!("Injecting interrupt to a vcpu in another VM is not supported");
        }

        axvisor_api::vmm::inject_interrupt_to_cpus(vm_id, targets, irq as InterruptVector);

        Ok(())
    }

    /// Returns vCpu id list and its corresponding pCpu affinity list, as well as its physical id.
    /// If the pCpu affinity is None, it means the vCpu will be allocated to any available pCpu randomly.
    /// if the pCPU id is not provided, the vCpu's physical id will be set as vCpu id.
    ///
    /// Returns a vector of tuples, each tuple contains:
    /// - The vCpu id.
    /// - The pCpu affinity mask, `None` if not set.
    /// - The physical id of the vCpu, equal to vCpu id if not provided.
    pub fn get_vcpu_affinities_pcpu_ids(&self) -> Vec<(usize, Option<usize>, usize)> {
        self.inner_const()
            .phys_cpu_ls
            .get_vcpu_affinities_pcpu_ids()
    }

    // /// Returns a reference to the VM's configuration.
    // pub fn config(&self) -> &AxVMConfig {
    //     &self.inner_const.config
    // }

    /// Maps a region of host physical memory to guest physical memory.
    pub fn map_region(
        &self,
        gpa: GuestPhysAddr,
        hpa: HostPhysAddr,
        size: usize,
        flags: MappingFlags,
    ) -> AxResult {
        self.inner_mut
            .lock()
            .address_space
            .map_linear(gpa, hpa, size, flags)?;
        Ok(())
    }

    /// Unmaps a region of guest physical memory.
    pub fn unmap_region(&self, gpa: GuestPhysAddr, size: usize) -> AxResult {
        self.inner_mut.lock().address_space.unmap(gpa, size)?;
        Ok(())
    }

    /// Reads an object of type `T` from the guest physical address.
    pub fn read_from_guest_of<T>(&self, gpa_ptr: GuestPhysAddr) -> AxResult<T> {
        let size = core::mem::size_of::<T>();

        // Ensure the address is properly aligned for the type.
        if !gpa_ptr
            .as_usize()
            .is_multiple_of(core::mem::align_of::<T>())
        {
            return ax_err!(InvalidInput, "Unaligned guest physical address");
        }

        let g = self.inner_mut.lock();
        match g.address_space.translated_byte_buffer(gpa_ptr, size) {
            Some(buffers) => {
                let mut data_bytes = Vec::with_capacity(size);
                for chunk in buffers {
                    let remaining = size - data_bytes.len();
                    let chunk_size = remaining.min(chunk.len());
                    data_bytes.extend_from_slice(&chunk[..chunk_size]);
                    if data_bytes.len() >= size {
                        break;
                    }
                }
                if data_bytes.len() < size {
                    return ax_err!(
                        InvalidInput,
                        "Insufficient data in guest memory to read the requested object"
                    );
                }
                let data: T = unsafe {
                    // Use `ptr::read_unaligned` for safety in case of unaligned memory.
                    core::ptr::read_unaligned(data_bytes.as_ptr() as *const T)
                };
                Ok(data)
            }
            None => ax_err!(
                InvalidInput,
                "Failed to translate guest physical address or insufficient buffer size"
            ),
        }
    }

    /// Reads bytes from guest physical memory.
    pub fn read_from_guest(&self, gpa_ptr: GuestPhysAddr, data: &mut [u8]) -> AxResult {
        let g = self.inner_mut.lock();
        match g.address_space.translated_byte_buffer(gpa_ptr, data.len()) {
            Some(buffers) => {
                let mut copied_bytes = 0;
                for chunk in buffers {
                    let remaining = data.len() - copied_bytes;
                    let chunk_size = remaining.min(chunk.len());
                    data[copied_bytes..copied_bytes + chunk_size]
                        .copy_from_slice(&chunk[..chunk_size]);
                    copied_bytes += chunk_size;
                    if copied_bytes == data.len() {
                        break;
                    }
                }
                if copied_bytes == data.len() {
                    Ok(())
                } else {
                    ax_err!(InvalidInput, "Insufficient guest memory to read bytes")
                }
            }
            None => ax_err!(InvalidInput, "Failed to translate guest physical address"),
        }
    }

    /// Writes an object of type `T` to the guest physical address.
    pub fn write_to_guest_of<T>(&self, gpa_ptr: GuestPhysAddr, data: &T) -> AxResult {
        match self
            .inner_mut
            .lock()
            .address_space
            .translated_byte_buffer(gpa_ptr, core::mem::size_of::<T>())
        {
            Some(mut buffer) => {
                let bytes = unsafe {
                    core::slice::from_raw_parts(
                        data as *const T as *const u8,
                        core::mem::size_of::<T>(),
                    )
                };
                let mut copied_bytes = 0;
                for chunk in buffer.iter_mut() {
                    let end = copied_bytes + chunk.len();
                    chunk.copy_from_slice(&bytes[copied_bytes..end]);
                    copied_bytes += chunk.len();
                }
                Ok(())
            }
            None => ax_err!(InvalidInput, "Failed to translate guest physical address"),
        }
    }

    /// Writes bytes to guest physical memory.
    pub fn write_to_guest(&self, gpa_ptr: GuestPhysAddr, data: &[u8]) -> AxResult {
        match self
            .inner_mut
            .lock()
            .address_space
            .translated_byte_buffer(gpa_ptr, data.len())
        {
            Some(mut buffers) => {
                let mut copied_bytes = 0;
                for chunk in buffers.iter_mut() {
                    let remaining = data.len() - copied_bytes;
                    let chunk_size = remaining.min(chunk.len());
                    chunk[..chunk_size]
                        .copy_from_slice(&data[copied_bytes..copied_bytes + chunk_size]);
                    copied_bytes += chunk_size;
                    if copied_bytes == data.len() {
                        break;
                    }
                }
                if copied_bytes == data.len() {
                    Ok(())
                } else {
                    ax_err!(InvalidInput, "Insufficient guest memory to write bytes")
                }
            }
            None => ax_err!(InvalidInput, "Failed to translate guest physical address"),
        }
    }

    fn handle_mmio_write(&self, addr: GuestPhysAddr, width: AccessWidth, data: usize) -> AxResult {
        if let Some(device) = self.get_devices().find_mmio_dev(addr)
            && let Some(result) = map_device_of_type(&device, |fw_cfg: &FwCfg| {
                if fw_cfg.is_dma_address(addr) {
                    fw_cfg
                        .write_dma_address(addr, width, data)
                        .and_then(|desc_addr| {
                            if let Some(desc_addr) = desc_addr {
                                fw_cfg.process_dma(
                                    desc_addr,
                                    |gpa, data| self.read_from_guest(gpa, data),
                                    |gpa, data| self.write_to_guest(gpa, data),
                                )?;
                            }
                            Ok(())
                        })
                } else {
                    self.get_devices().handle_mmio_write(addr, width, data)
                }
            })
        {
            return result;
        }

        self.get_devices().handle_mmio_write(addr, width, data)
    }
    /// Allocates an IVC channel for inter-VM communication region.
    ///
    /// ## Arguments
    /// * `expected_size` - The expected size of the IVC channel in bytes.
    /// ## Returns
    /// * `AxResult<(GuestPhysAddr, usize)>` - A tuple containing the guest physical address of the allocated IVC channel and its actual size.
    pub fn alloc_ivc_channel(&self, expected_size: usize) -> AxResult<(GuestPhysAddr, usize)> {
        // Ensure the expected size is aligned to 4K.
        let size = align_up_4k(expected_size);
        let gpa = self.inner_const().devices.alloc_ivc_channel(size)?;
        Ok((gpa, size))
    }

    /// Releases an IVC channel for inter-VM communication region.
    /// ## Arguments
    /// * `gpa` - The guest physical address of the IVC channel to release.
    /// * `size` - The size of the IVC channel in bytes.
    /// ## Returns
    /// * `AxResult<()>` - An empty result indicating success or failure.
    pub fn release_ivc_channel(&self, gpa: GuestPhysAddr, size: usize) -> AxResult {
        self.inner_const().devices.release_ivc_channel(gpa, size)?;
        Ok(())
    }

    /// Allocates a new memory region for the VM.
    pub fn alloc_memory_region(
        &self,
        layout: Layout,
        gpa: Option<GuestPhysAddr>,
    ) -> AxResult<&[u8]> {
        assert!(
            layout.size() > 0,
            "Cannot allocate zero-sized memory region"
        );

        let hva = unsafe { alloc::alloc::alloc_zeroed(layout) };
        if hva.is_null() {
            return Err(AxError::NoMemory);
        }
        let s = unsafe { core::slice::from_raw_parts_mut(hva, layout.size()) };
        let hva = HostVirtAddr::from_mut_ptr_of(hva);

        let hpa = axvisor_api::memory::virt_to_phys(hva);

        let gpa = gpa.unwrap_or_else(|| hpa.as_usize().into());

        let mut g = self.inner_mut.lock();
        g.address_space.map_linear(
            gpa,
            hpa,
            layout.size(),
            MappingFlags::READ | MappingFlags::WRITE | MappingFlags::EXECUTE | MappingFlags::USER,
        )?;
        g.memory_regions.push(VMMemoryRegion {
            gpa,
            hva,
            layout,
            needs_dealloc: true, // This region was allocated and needs to be freed
        });

        Ok(s)
    }

    /// Returns a list of all memory regions in the VM.
    pub fn memory_regions(&self) -> Vec<VMMemoryRegion> {
        self.inner_mut.lock().memory_regions.clone()
    }

    /// Maps a reserved memory region for the VM.
    pub fn map_reserved_memory_region(
        &self,
        layout: Layout,
        gpa: Option<GuestPhysAddr>,
    ) -> AxResult<&[u8]> {
        assert!(
            layout.size() > 0,
            "Cannot allocate zero-sized memory region"
        );
        let mut g = self.inner_mut.lock();
        g.address_space.map_linear(
            gpa.unwrap(),
            gpa.unwrap().as_usize().into(),
            layout.size(),
            MappingFlags::READ | MappingFlags::WRITE | MappingFlags::EXECUTE | MappingFlags::USER,
        )?;
        let hva = gpa.unwrap().as_usize().into();
        let tem_hva = gpa.unwrap().as_usize() as *mut u8;
        let s = unsafe { core::slice::from_raw_parts_mut(tem_hva, layout.size()) };
        let gpa = gpa.unwrap();
        g.memory_regions.push(VMMemoryRegion {
            gpa,
            hva,
            layout,
            needs_dealloc: false, // This is a reserved region, not allocated
        });
        Ok(s)
    }

    /// Cleanup resources for the VM before drop.
    /// This is called internally by the Drop implementation.
    fn cleanup_resources(&self) {
        info!("Cleaning up VM[{}] resources...", self.id());

        // 1. Ensure the VM is in Stopping or Stopped state
        let current_status = self.vm_status();
        if !matches!(current_status, VMStatus::Stopping | VMStatus::Stopped) {
            warn!(
                "VM[{}] is being dropped without explicit shutdown (status: {:?}), marking as \
                 stopping",
                self.id(),
                current_status
            );
            self.set_vm_status(VMStatus::Stopping);
        }

        let mut inner_mut = self.inner_mut.lock();

        // First, collect all memory regions to clean up
        // We need to clone the regions to avoid borrowing issues
        let regions_to_cleanup: Vec<VMMemoryRegion> = inner_mut.memory_regions.clone();

        // Unmap all memory regions from the address space
        // This must be done BEFORE deallocating memory to avoid use-after-free
        for region in &regions_to_cleanup {
            debug!(
                "VM[{}] unmapping memory region: GPA={:#x}, size={:#x}",
                self.id(),
                region.gpa.as_usize(),
                region.size()
            );
            // Unmap the region from guest physical address space
            if let Err(e) = inner_mut.address_space.unmap(region.gpa, region.size()) {
                warn!(
                    "VM[{}] failed to unmap region at GPA={:#x}: {:?}",
                    self.id(),
                    region.gpa.as_usize(),
                    e
                );
            }
        }

        // Now it's safe to deallocate the memory
        for region in &regions_to_cleanup {
            // Only deallocate memory regions that were allocated by the allocator
            if region.needs_dealloc {
                debug!(
                    "VM[{}] deallocating memory region: HVA={:#x}, size={:#x}",
                    self.id(),
                    region.hva.as_usize(),
                    region.size()
                );
                unsafe {
                    alloc::alloc::dealloc(region.hva.as_mut_ptr(), region.layout);
                }
            } else {
                debug!(
                    "VM[{}] skipping dealloc for reserved memory region: GPA={:#x}, HVA={:#x}, \
                     size={:#x}",
                    self.id(),
                    region.gpa.as_usize(),
                    region.hva.as_usize(),
                    region.size()
                );
            }
        }
        inner_mut.memory_regions.clear();

        // Clear remaining address space mappings
        // This includes:
        // - Passthrough device MMIO mappings
        // - Emulated device MMIO mappings
        // - Reserved memory mappings
        // - All other page table entries
        debug!(
            "VM[{}] clearing remaining address space mappings",
            self.id()
        );
        inner_mut.address_space.clear();

        // Release the lock before accessing inner_const
        drop(inner_mut);

        // Device cleanup
        // Although devices will be automatically dropped when inner_const is dropped,
        // we should perform explicit cleanup if devices hold resources like:
        // - Hardware interrupt registrations
        // - DMA mappings
        // - Background threads or timers
        if let Some(inner_const) = self.inner_const.get() {
            debug!(
                "VM[{}] devices cleanup: {} MMIO devices, {} SysReg devices",
                self.id(),
                inner_const.devices.iter_mmio_dev().count(),
                inner_const.devices.iter_sys_reg_dev().count()
            );

            // TODO: Add device-specific cleanup if needed
            // For example:
            // - Stop device background tasks
            // - Unregister interrupts
            // - Release device-specific resources

            // Note: Device Arc references will be dropped automatically when
            // inner_const is dropped at the end of AxVM's drop
        }

        info!("VM[{}] resources cleanup completed", self.id());
    }
}

#[cfg(target_arch = "loongarch64")]
fn is_loongarch_uart_access(addr: GuestPhysAddr) -> bool {
    (LOONGARCH_UART_BASE..LOONGARCH_UART_BASE + LOONGARCH_UART_SIZE).contains(&addr.as_usize())
}

impl Drop for AxVM {
    fn drop(&mut self) {
        info!("Dropping VM[{}]", self.id());

        // Clean up all allocated resources
        self.cleanup_resources();

        info!("VM[{}] dropped", self.id());
    }
}
