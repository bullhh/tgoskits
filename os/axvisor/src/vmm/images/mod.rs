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

use ax_errno::AxResult;
use axaddrspace::GuestPhysAddr;

use axvm::VMMemoryRegion;
use axvm::config::AxVMCrateConfig;
use byte_unit::Byte;

use crate::hal::CacheOp;
use crate::vmm::VMRef;
use crate::vmm::config::{config, get_vm_dtb_arc};

mod linux;
#[cfg(target_arch = "x86_64")]
mod x86_boot;

#[cfg(target_arch = "loongarch64")]
pub mod loongarch_linux {
    use alloc::vec::Vec;

    use ax_errno::{AxResult, ax_err_type};
    use axvm::{VMMemoryRegion, config::AxVMCrateConfig};

    use crate::vmm::{VMRef, images::load_vm_image_from_memory};

    const BOOTINFO_GPA: usize = 0x0008_0000;
    const DTB_GPA: usize = 0x0010_0000;
    const CMDLINE_GPA: usize = BOOTINFO_GPA;
    const VENDOR_GPA: usize = BOOTINFO_GPA + 0x1000;
    const SYSTAB_GPA: usize = BOOTINFO_GPA + 0x2000;
    const CONFIG_TABLE_GPA: usize = BOOTINFO_GPA + 0x3000;
    const BOOT_MEMMAP_GPA: usize = BOOTINFO_GPA + 0x4000;
    const INITRD_TABLE_GPA: usize = BOOTINFO_GPA + 0x5000;
    const BOOT_STACK_GPA: usize = 0x000f_0000;
    const BOOT_STACK_SIZE: usize = 0x0001_0000;
    const EFI_MEMORY_WB: u64 = 1 << 3;
    const EFI_SYSTEM_TABLE_SIGNATURE: u64 = 0x5453_5953_2049_4249;
    const EFI_2_10_SYSTEM_TABLE_REVISION: u32 = (2 << 16) | 10;
    const EFI_MEMORY_DESCRIPTOR_VERSION: u32 = 1;
    const EFI_LOADER_DATA: u32 = 2;
    const EFI_CONVENTIONAL_MEMORY: u32 = 7;
    const EFI_MEMORY_DESC_SIZE: usize = 40;

    pub fn setup_bootinfo(vm: VMRef, crate_config: &AxVMCrateConfig) -> AxResult {
        let bootargs =
            crate_config.kernel.cmdline.clone().ok_or_else(|| {
                ax_err_type!(InvalidInput, "LoongArch Linux requires kernel.cmdline")
            })?;
        if !has_cmdline_arg(&bootargs, "init") && !has_cmdline_arg(&bootargs, "rdinit") {
            warn!("LoongArch Linux cmdline has no init= or rdinit= argument");
        }
        if !has_cmdline_arg(&bootargs, "console") {
            warn!("LoongArch Linux cmdline has no console= argument");
        }

        let mut cmdline = [0u8; 4096];
        let bytes = bootargs.as_bytes();
        let len = bytes.len().min(cmdline.len() - 1);
        cmdline[..len].copy_from_slice(&bytes[..len]);
        load_vm_image_from_memory(&cmdline, CMDLINE_GPA.into(), vm.clone())?;

        let mut vendor = [0u8; 64];
        let vendor_utf16 = [
            b'A' as u16,
            b'x' as u16,
            b'v' as u16,
            b'i' as u16,
            b's' as u16,
            b'o' as u16,
            b'r' as u16,
            0,
        ];
        for (idx, ch) in vendor_utf16.iter().enumerate() {
            vendor[idx * 2..idx * 2 + 2].copy_from_slice(&ch.to_le_bytes());
        }
        load_vm_image_from_memory(&vendor, VENDOR_GPA.into(), vm.clone())?;

        let vm_regions = vm.memory_regions();
        let regions = efi_memory_regions(&vm_regions, crate_config);
        let map_size = regions.len() * EFI_MEMORY_DESC_SIZE;
        let mut boot_memmap = Vec::new();
        write_u64(&mut boot_memmap, map_size as u64);
        write_u64(&mut boot_memmap, EFI_MEMORY_DESC_SIZE as u64);
        write_u32(&mut boot_memmap, EFI_MEMORY_DESCRIPTOR_VERSION);
        write_u32(&mut boot_memmap, 0);
        write_u64(&mut boot_memmap, 0);
        write_u64(&mut boot_memmap, map_size as u64);
        for region in &regions {
            let gpa = region.gpa.as_usize() as u64;
            let pages = (region.size() as u64).div_ceil(4096);
            let mem_type = match region.gpa.as_usize() {
                BOOTINFO_GPA | DTB_GPA => EFI_LOADER_DATA,
                _ => EFI_CONVENTIONAL_MEMORY,
            };
            write_efi_memory_desc(&mut boot_memmap, gpa, pages, mem_type);
        }
        load_vm_image_from_memory(&boot_memmap, BOOT_MEMMAP_GPA.into(), vm.clone())?;

        let (dtb_addr, initrd_range) = vm.with_config(|config| {
            let initrd_range = config.image_config.ramdisk.as_ref().and_then(|ramdisk| {
                let size = ramdisk.size?;
                let start = ramdisk.load_gpa.as_usize() as u64;
                Some((start, size as u64))
            });
            (config.image_config.dtb_load_gpa, initrd_range)
        });
        let mut config_table = Vec::new();
        write_guid(
            &mut config_table,
            0x800f683f,
            0xd08b,
            0x423a,
            &[0xa2, 0x93, 0x96, 0x5c, 0x3c, 0x6f, 0xe2, 0xb4],
        );
        write_u64(&mut config_table, BOOT_MEMMAP_GPA as u64);
        if let Some((base, size)) = initrd_range {
            let mut initrd_table = Vec::new();
            write_u64(&mut initrd_table, base);
            write_u64(&mut initrd_table, size);
            load_vm_image_from_memory(&initrd_table, INITRD_TABLE_GPA.into(), vm.clone())?;

            write_guid(
                &mut config_table,
                0x5568e427,
                0x68fc,
                0x4f3d,
                &[0xac, 0x74, 0xca, 0x55, 0x52, 0x31, 0xcc, 0x68],
            );
            write_u64(&mut config_table, INITRD_TABLE_GPA as u64);
        }
        if let Some(dtb_addr) = dtb_addr {
            write_guid(
                &mut config_table,
                0xb1b621d5,
                0xf19c,
                0x41a5,
                &[0x83, 0x0b, 0xd9, 0x15, 0x2c, 0x69, 0xaa, 0xe0],
            );
            write_u64(&mut config_table, dtb_addr.as_usize() as u64);
        }
        load_vm_image_from_memory(&config_table, CONFIG_TABLE_GPA.into(), vm.clone())?;

        let mut systab = Vec::new();
        write_u64(&mut systab, EFI_SYSTEM_TABLE_SIGNATURE);
        write_u32(&mut systab, EFI_2_10_SYSTEM_TABLE_REVISION);
        write_u32(&mut systab, 120);
        write_u32(&mut systab, 0);
        write_u32(&mut systab, 0);
        write_u64(&mut systab, VENDOR_GPA as u64);
        write_u32(&mut systab, 1);
        write_u32(&mut systab, 0);
        for _ in 0..8 {
            write_u64(&mut systab, 0);
        }
        write_u64(&mut systab, (config_table.len() / 24) as u64);
        write_u64(&mut systab, CONFIG_TABLE_GPA as u64);
        load_vm_image_from_memory(&systab, SYSTAB_GPA.into(), vm.clone())?;

        let boot_stack = [0u8; BOOT_STACK_SIZE];
        load_vm_image_from_memory(&boot_stack, BOOT_STACK_GPA.into(), vm.clone())?;

        vm.with_config(|config| {
            config.cpu_config.boot_args = [1, CMDLINE_GPA, SYSTAB_GPA];
            config.cpu_config.boot_stack_top = BOOT_STACK_GPA + BOOT_STACK_SIZE;
        });
        info!(
            "LoongArch Linux bootinfo: cmdline={:#x}, systab={:#x}, dtb={:?}, initrd={:?}, \
             boot_stack=[{:#x}, {:#x})",
            CMDLINE_GPA,
            SYSTAB_GPA,
            dtb_addr,
            initrd_range,
            BOOT_STACK_GPA,
            BOOT_STACK_GPA + BOOT_STACK_SIZE
        );

        Ok(())
    }

    fn efi_memory_regions<'a>(
        regions: &'a [VMMemoryRegion],
        crate_config: &AxVMCrateConfig,
    ) -> Vec<&'a VMMemoryRegion> {
        let configured_region_count = if crate_config.kernel.configured_memory_region_count == 0 {
            crate_config.kernel.memory_regions.len()
        } else {
            crate_config
                .kernel
                .configured_memory_region_count
                .min(crate_config.kernel.memory_regions.len())
        };

        crate_config
            .kernel
            .memory_regions
            .iter()
            .take(configured_region_count)
            .filter_map(|cfg| {
                let region = regions
                    .iter()
                    .find(|region| region.gpa.as_usize() == cfg.gpa && region.size() == cfg.size);
                if region.is_none() {
                    warn!(
                        "Configured guest memory region [{:#x}, {:#x}) is not mapped; skipping EFI memmap entry",
                        cfg.gpa,
                        cfg.gpa + cfg.size
                    );
                }
                region
            })
            .collect()
    }

    fn has_cmdline_arg(cmdline: &str, name: &str) -> bool {
        cmdline
            .split_ascii_whitespace()
            .any(|arg| arg.split_once('=').is_some_and(|(key, _)| key == name))
    }

    fn write_efi_memory_desc(buf: &mut Vec<u8>, phys_addr: u64, num_pages: u64, mem_type: u32) {
        write_u32(buf, mem_type);
        write_u32(buf, 0);
        write_u64(buf, phys_addr);
        write_u64(buf, 0);
        write_u64(buf, num_pages);
        write_u64(buf, EFI_MEMORY_WB);
    }

    fn write_guid(buf: &mut Vec<u8>, a: u32, b: u16, c: u16, d: &[u8; 8]) {
        write_u32(buf, a);
        write_u16(buf, b);
        write_u16(buf, c);
        buf.extend_from_slice(d);
    }

    fn write_u16(buf: &mut Vec<u8>, value: u16) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    fn write_u32(buf: &mut Vec<u8>, value: u32) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    fn write_u64(buf: &mut Vec<u8>, value: u64) {
        buf.extend_from_slice(&value.to_le_bytes());
    }
}

#[cfg(target_arch = "loongarch64")]
mod loongarch_elf {
    use ax_errno::{AxResult, ax_err_type};
    use axaddrspace::GuestPhysAddr;

    use crate::vmm::{
        VMRef,
        images::{load_vm_image_from_memory, zero_vm_memory},
    };

    const ELF_MAGIC: &[u8; 4] = b"\x7fELF";
    const ELF_CLASS_64: u8 = 2;
    const ELF_DATA_LE: u8 = 1;
    const EM_LOONGARCH: u16 = 258;
    const PT_LOAD: u32 = 1;
    const LOONGARCH_DMW_MASK: u64 = (1u64 << 48) - 1;

    #[derive(Clone, Copy, Debug)]
    pub struct ElfInfo {
        pub entry: GuestPhysAddr,
    }

    #[derive(Clone, Copy, Debug)]
    struct ProgramHeader {
        p_type: u32,
        p_offset: u64,
        p_paddr: u64,
        p_filesz: u64,
        p_memsz: u64,
    }

    pub fn try_load(image: &[u8], vm: VMRef) -> AxResult<Option<ElfInfo>> {
        let Some(header) = Header::parse(image)? else {
            return Ok(None);
        };

        for idx in 0..header.e_phnum {
            let ph = read_program_header(image, &header, idx)?;
            if ph.p_type != PT_LOAD || ph.p_memsz == 0 {
                continue;
            }

            let file_start = ph.p_offset as usize;
            let file_size = ph.p_filesz as usize;
            let file_end = file_start.checked_add(file_size).ok_or_else(|| {
                ax_err_type!(
                    InvalidInput,
                    "LoongArch ELF LOAD segment file range overflows usize"
                )
            })?;
            let mem_size = ph.p_memsz as usize;
            if file_end > image.len() {
                return Err(ax_err_type!(
                    InvalidInput,
                    format!(
                        "LoongArch ELF LOAD segment exceeds image size: offset {:#x}, filesz {:#x}, image {:#x}",
                        ph.p_offset,
                        ph.p_filesz,
                        image.len()
                    )
                ));
            }
            if ph.p_filesz > ph.p_memsz {
                return Err(ax_err_type!(
                    InvalidInput,
                    "LoongArch ELF LOAD segment filesz is larger than memsz"
                ));
            }

            let load_gpa = GuestPhysAddr::from((ph.p_paddr & LOONGARCH_DMW_MASK) as usize);
            info!(
                "Loading LoongArch ELF segment: paddr={:#x} -> gpa={:#x}, filesz={:#x}, memsz={:#x}",
                ph.p_paddr,
                load_gpa.as_usize(),
                ph.p_filesz,
                ph.p_memsz
            );

            zero_vm_memory(load_gpa, mem_size, vm.clone())?;
            load_vm_image_from_memory(&image[file_start..file_end], load_gpa, vm.clone())?;
        }

        Ok(Some(ElfInfo {
            entry: GuestPhysAddr::from(header.e_entry as usize),
        }))
    }

    struct Header {
        e_entry: u64,
        e_phoff: u64,
        e_phentsize: u16,
        e_phnum: u16,
    }

    impl Header {
        fn parse(image: &[u8]) -> AxResult<Option<Self>> {
            if image.len() < 64 || &image[0..4] != ELF_MAGIC {
                return Ok(None);
            }
            if image[4] != ELF_CLASS_64 || image[5] != ELF_DATA_LE {
                return Err(ax_err_type!(
                    InvalidInput,
                    "LoongArch kernel ELF must be 64-bit little-endian"
                ));
            }
            let machine = read_u16(image, 18)?;
            if machine != EM_LOONGARCH {
                return Ok(None);
            }

            let e_phentsize = read_u16(image, 54)?;
            if e_phentsize < 56 {
                return Err(ax_err_type!(
                    InvalidInput,
                    format!("LoongArch ELF program header is too small: {e_phentsize}")
                ));
            }

            Ok(Some(Self {
                e_entry: read_u64(image, 24)?,
                e_phoff: read_u64(image, 32)?,
                e_phentsize,
                e_phnum: read_u16(image, 56)?,
            }))
        }
    }

    fn read_program_header(image: &[u8], header: &Header, idx: u16) -> AxResult<ProgramHeader> {
        let start = (header.e_phoff as usize)
            .checked_add(idx as usize * header.e_phentsize as usize)
            .ok_or_else(|| ax_err_type!(InvalidInput, "LoongArch ELF phdr offset overflow"))?;
        let end = start
            .checked_add(header.e_phentsize as usize)
            .ok_or_else(|| ax_err_type!(InvalidInput, "LoongArch ELF phdr end overflow"))?;
        if end > image.len() {
            return Err(ax_err_type!(
                InvalidInput,
                "LoongArch ELF program header exceeds image size"
            ));
        }

        Ok(ProgramHeader {
            p_type: read_u32(image, start)?,
            p_offset: read_u64(image, start + 8)?,
            p_paddr: read_u64(image, start + 24)?,
            p_filesz: read_u64(image, start + 32)?,
            p_memsz: read_u64(image, start + 40)?,
        })
    }

    fn read_u16(image: &[u8], offset: usize) -> AxResult<u16> {
        let bytes = image
            .get(offset..offset + 2)
            .ok_or_else(|| ax_err_type!(InvalidInput, "LoongArch ELF u16 read out of range"))?;
        Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn read_u32(image: &[u8], offset: usize) -> AxResult<u32> {
        let bytes = image
            .get(offset..offset + 4)
            .ok_or_else(|| ax_err_type!(InvalidInput, "LoongArch ELF u32 read out of range"))?;
        Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn read_u64(image: &[u8], offset: usize) -> AxResult<u64> {
        let bytes = image
            .get(offset..offset + 8)
            .ok_or_else(|| ax_err_type!(InvalidInput, "LoongArch ELF u64 read out of range"))?;
        Ok(u64::from_le_bytes(bytes.try_into().unwrap()))
    }
}

pub fn get_image_header(config: &AxVMCrateConfig) -> Option<linux::Header> {
    match config.kernel.image_location.as_deref() {
        Some("memory") => with_memory_image(config, linux::Header::parse),
        #[cfg(feature = "fs")]
        Some("fs") => {
            let read_size = linux::Header::hdr_size();
            let data = fs::kernal_read(config, read_size).ok()?;
            linux::Header::parse(&data)
        }
        _ => unimplemented!(
            "Check your \"image_location\" in config.toml, \"memory\" and \"fs\" are supported,\n NOTE: \"fs\" feature should be enabled if you want to load images from filesystem. (APP_FEATURES=fs)"
        ),
    }
}

fn with_memory_image<F, R>(config: &AxVMCrateConfig, func: F) -> R
where
    F: FnOnce(&[u8]) -> R,
{
    let vm_imags = config::get_memory_images()
        .iter()
        .find(|&v| v.id == config.base.id)
        .expect("VM images is missed, Perhaps add `VM_CONFIGS=PATH/CONFIGS/FILE` command.");

    func(vm_imags.kernel)
}

pub struct ImageLoader {
    main_memory: VMMemoryRegion,
    vm: VMRef,
    config: AxVMCrateConfig,
    kernel_load_gpa: GuestPhysAddr,
    bios_load_gpa: Option<GuestPhysAddr>,
    dtb_load_gpa: Option<GuestPhysAddr>,
}

impl ImageLoader {
    pub fn new(main_memory: VMMemoryRegion, config: AxVMCrateConfig, vm: VMRef) -> Self {
        Self {
            main_memory,
            vm,
            config,
            kernel_load_gpa: GuestPhysAddr::default(),
            bios_load_gpa: None,
            dtb_load_gpa: None,
        }
    }

    pub fn load(&mut self) -> AxResult {
        info!(
            "Loading VM[{}] images into memory region: gpa={:#x}, hva={:#x}, size={:#}",
            self.vm.id(),
            self.main_memory.gpa,
            self.main_memory.hva,
            Byte::from(self.main_memory.size())
        );

        self.vm.with_config(|config| {
            self.kernel_load_gpa = config.image_config.kernel_load_gpa;
            self.dtb_load_gpa = config.image_config.dtb_load_gpa;
            self.bios_load_gpa = config.image_config.bios_load_gpa;
        });

        match self.config.kernel.image_location.as_deref() {
            Some("memory") => self.load_vm_images_from_memory(),
            #[cfg(feature = "fs")]
            Some("fs") => fs::load_vm_images_from_filesystem(self),
            _ => unimplemented!(
                "Check your \"image_location\" in config.toml, \"memory\" and \"fs\" are supported,\n NOTE: \"fs\" feature should be enabled if you want to load images from filesystem. (APP_FEATURES=fs)"
            ),
        }
    }

    /// Load VM images from memory
    /// into the guest VM's memory space based on the VM configuration.
    fn load_vm_images_from_memory(&self) -> AxResult {
        info!("Loading VM[{}] images from memory", self.config.base.id);

        let vm_imags = config::get_memory_images()
            .iter()
            .find(|&v| v.id == self.config.base.id)
            .expect("VM images is missed, Perhaps add `VM_CONFIGS=PATH/CONFIGS/FILE` command.");

        self.load_kernel_from_memory(vm_imags.kernel)
            .expect("Failed to load VM images");

        // Load Ramdisk image and record its size before regenerating the DTB.
        if let Some(buffer) = vm_imags.ramdisk {
            self.load_ramdisk_from_memory(buffer)
                .expect("Failed to load Ramdisk images");
        }
        // Load DTB image
        let vm_config = axvm::config::AxVMConfig::from(self.config.clone());

        if let Some(dtb_arc) = get_vm_dtb_arc(&vm_config) {
            let _dtb_slice: &[u8] = &dtb_arc;
            #[cfg(any(
                target_arch = "aarch64",
                target_arch = "loongarch64",
                target_arch = "riscv64"
            ))]
            crate::vmm::fdt::update_fdt(
                core::ptr::NonNull::new(_dtb_slice.as_ptr() as *mut u8).unwrap(),
                _dtb_slice.len(),
                self.vm.clone(),
                &self.config,
            );
        } else {
            #[cfg(any(target_arch = "loongarch64", target_arch = "riscv64"))]
            if let Some(buffer) = vm_imags.dtb {
                load_vm_image_from_memory(buffer, self.dtb_load_gpa.unwrap(), self.vm.clone())
                    .expect("Failed to load DTB images");
            } else {
                info!("dtb_load_gpa not provided");
            }

            #[cfg(not(target_arch = "riscv64"))]
            {
                info!("dtb_load_gpa not provided");
            }
        }

        #[cfg(target_arch = "loongarch64")]
        loongarch_linux::setup_bootinfo(self.vm.clone(), &self.config)?;

        self.load_boot_image_from_memory(vm_imags.bios)?;

        Ok(())
    }

    fn load_boot_image_from_memory(&self, bios: Option<&[u8]>) -> AxResult {
        if !self.config.kernel.enable_bios {
            return Ok(());
        }

        if let Some(buffer) = bios {
            let load_gpa = self
                .bios_load_gpa
                .expect("BIOS image present but BIOS load addr is missed");
            load_vm_image_from_memory(buffer, load_gpa, self.vm.clone())
                .expect("Failed to load BIOS images");
            #[cfg(target_arch = "x86_64")]
            self.load_x86_multiboot_info(buffer, load_gpa)?;
            return Ok(());
        }

        #[cfg(target_arch = "x86_64")]
        if self.should_load_default_x86_boot_image() {
            let bios_load_gpa = builtin_x86_bios_load_gpa(self.bios_load_gpa)?;
            info!(
                "Loading built-in x86 boot image at GPA {:#x}",
                bios_load_gpa.as_usize()
            );
            load_vm_image_from_memory(x86_boot::DEFAULT_BIOS_IMAGE, bios_load_gpa, self.vm.clone())
                .expect("Failed to load built-in x86 boot image");
            #[cfg(target_arch = "x86_64")]
            self.load_x86_multiboot_info(x86_boot::DEFAULT_BIOS_IMAGE, bios_load_gpa)?;
        }

        Ok(())
    }

    fn load_kernel_from_memory(&self, kernel: &[u8]) -> AxResult {
        #[cfg(target_arch = "loongarch64")]
        if let Some(info) = loongarch_elf::try_load(kernel, self.vm.clone())? {
            self.vm.with_config(|config| {
                config.cpu_config.bsp_entry = info.entry;
                config.cpu_config.ap_entry = info.entry;
            });
            info!(
                "LoongArch ELF kernel entry set to {:#x}",
                info.entry.as_usize()
            );
            return Ok(());
        }

        load_vm_image_from_memory(kernel, self.kernel_load_gpa, self.vm.clone())
    }

    #[cfg(target_arch = "x86_64")]
    fn should_load_default_x86_boot_image(&self) -> bool {
        self.config.kernel.enable_bios && self.config.kernel.bios_path.is_none()
    }

    #[cfg(target_arch = "x86_64")]
    fn load_x86_multiboot_info(&self, bios_image: &[u8], bios_load_gpa: GuestPhysAddr) -> AxResult {
        const MULTIBOOT_INFO_GPA: usize = 0x6000;
        const MULTIBOOT_MMAP_GPA: usize = 0x6040;
        const MULTIBOOT_INFO_FLAGS: u32 = (1 << 0) | (1 << 6);
        const MULTIBOOT_MEMORY_AVAILABLE: u32 = 1;

        let mem_base = self.main_memory.gpa.as_usize() as u64;
        let mem_size = self.main_memory.size() as u64;
        let mem_upper_kb = mem_size.saturating_sub(0x100000) / 1024;

        let mut mbi = [0u8; 52];
        write_u32(&mut mbi, 0, MULTIBOOT_INFO_FLAGS);
        write_u32(&mut mbi, 4, 639);
        write_u32(&mut mbi, 8, mem_upper_kb as u32);
        write_u32(&mut mbi, 44, 24);
        write_u32(&mut mbi, 48, MULTIBOOT_MMAP_GPA as u32);

        let mut mmap = [0u8; 24];
        write_u32(&mut mmap, 0, 20);
        write_u64(&mut mmap, 4, mem_base);
        write_u64(&mut mmap, 12, mem_size);
        write_u32(&mut mmap, 20, MULTIBOOT_MEMORY_AVAILABLE);

        let mbi_gpa = (MULTIBOOT_INFO_GPA as u32).to_le_bytes();
        validate_x86_bios_patch_region(bios_image)?;
        load_vm_image_from_memory(&mbi, MULTIBOOT_INFO_GPA.into(), self.vm.clone())?;
        load_vm_image_from_memory(&mmap, MULTIBOOT_MMAP_GPA.into(), self.vm.clone())?;
        load_vm_image_from_memory(
            &mbi_gpa,
            (bios_load_gpa.as_usize() + x86_boot::AXVM_BIOS_EBX_IMM_OFFSET).into(),
            self.vm.clone(),
        )?;
        Ok(())
    }

    fn load_ramdisk_from_memory(&self, ramdisk: &[u8]) -> AxResult {
        let load_gpa = self
            .vm
            .with_config(|config| config.image_config.ramdisk.as_ref().map(|r| r.load_gpa))
            .expect("Ramdisk image present but ramdisk info is missing");
        let size = ramdisk.len();
        self.vm.with_config(|config| {
            if let Some(ref mut rd) = config.image_config.ramdisk {
                rd.size = Some(size);
            }
        });
        info!(
            "Loading ramdisk image from memory ({} bytes) into GPA @{:#x}",
            size,
            load_gpa.as_usize()
        );
        load_vm_image_from_memory(ramdisk, load_gpa, self.vm.clone())
    }

    #[cfg(feature = "fs")]
    fn load_ramdisk_from_filesystem(&self, ramdisk_path: &str) -> AxResult {
        let load_gpa = self
            .vm
            .with_config(|config| config.image_config.ramdisk.as_ref().map(|r| r.load_gpa))
            .ok_or_else(|| ax_errno::ax_err_type!(NotFound, "Ramdisk load addr is missed"))?;
        let (_, ramdisk_size) = fs::open_image_file(ramdisk_path)?;
        self.vm.with_config(|config| {
            if let Some(ref mut rd) = config.image_config.ramdisk {
                rd.size = Some(ramdisk_size);
            }
        });
        info!(
            "Loading ramdisk image from filesystem {} ({} bytes) into GPA @{:#x}",
            ramdisk_path,
            ramdisk_size,
            load_gpa.as_usize()
        );
        fs::load_vm_image(ramdisk_path, load_gpa, self.vm.clone())
    }
}

pub fn load_vm_image_from_memory(
    image_buffer: &[u8],
    load_addr: GuestPhysAddr,
    vm: VMRef,
) -> AxResult {
    let mut buffer_pos = 0;

    let image_size = image_buffer.len();

    debug!(
        "loading VM image from memory {:?} {}",
        load_addr,
        image_buffer.len()
    );

    let image_load_regions = vm.get_image_load_region(load_addr, image_size)?;

    for region in image_load_regions {
        let region_len = region.len();
        let bytes_to_write = region_len.min(image_size - buffer_pos);

        // copy data from memory
        unsafe {
            core::ptr::copy_nonoverlapping(
                image_buffer[buffer_pos..].as_ptr(),
                region.as_mut_ptr().cast(),
                bytes_to_write,
            );
        }

        crate::hal::arch::cache::dcache_range(
            CacheOp::Clean,
            (region.as_ptr() as usize).into(),
            region_len,
        );
        crate::hal::arch::cache::sync_icache();

        // Update the position of the buffer.
        buffer_pos += bytes_to_write;

        // If the buffer is fully written, exit the loop.
        if buffer_pos >= image_size {
            debug!("copy size: {bytes_to_write}");
            break;
        }
    }

    Ok(())
}

pub fn zero_vm_memory(load_addr: GuestPhysAddr, size: usize, vm: VMRef) -> AxResult {
    debug!("zeroing VM memory from {:?}, size {}", load_addr, size);

    for region in vm.get_image_load_region(load_addr, size)? {
        unsafe {
            core::ptr::write_bytes(region.as_mut_ptr(), 0, region.len());
        }

        crate::hal::arch::cache::dcache_range(
            CacheOp::Clean,
            (region.as_ptr() as usize).into(),
            region.len(),
        );
        crate::hal::arch::cache::sync_icache();
    }

    Ok(())
}

#[cfg(feature = "fs")]
pub mod fs {
    use super::*;
    use ax_errno::{AxResult, ax_err, ax_err_type};
    use std::{fs::File, vec::Vec};

    pub fn kernal_read(config: &AxVMCrateConfig, read_size: usize) -> AxResult<Vec<u8>> {
        use std::fs::File;
        use std::io::Read;
        let file_name = &config.kernel.kernel_path;

        let mut file = File::open(file_name).map_err(|err| {
            ax_err_type!(
                NotFound,
                format!(
                    "Failed to open {}, err {:?}, please check your disk.img",
                    file_name, err
                )
            )
        })?;

        let mut buffer = vec![0u8; read_size];

        file.read_exact(&mut buffer).map_err(|err| {
            ax_err_type!(
                NotFound,
                format!(
                    "Failed to read {}, err {:?}, please check your disk.img",
                    file_name, err
                )
            )
        })?;

        Ok(buffer)
    }

    /// Loads the VM image files from the filesystem
    /// into the guest VM's memory space based on the VM configuration.
    pub(crate) fn load_vm_images_from_filesystem(loader: &ImageLoader) -> AxResult {
        info!("Loading VM images from filesystem");
        // Load kernel image.
        load_kernel_image(loader)?;
        // Load BIOS image if needed.
        if loader.config.kernel.enable_bios
            && let Some(bios_path) = &loader.config.kernel.bios_path
        {
            if let Some(bios_load_addr) = loader.bios_load_gpa {
                #[cfg(target_arch = "x86_64")]
                let bios_image = read_image_file(bios_path)?;
                #[cfg(target_arch = "x86_64")]
                {
                    validate_x86_bios_patch_region(&bios_image)?;
                    load_vm_image_from_memory(&bios_image, bios_load_addr, loader.vm.clone())?;
                    loader.load_x86_multiboot_info(&bios_image, bios_load_addr)?;
                }
                #[cfg(not(target_arch = "x86_64"))]
                load_vm_image(bios_path, bios_load_addr, loader.vm.clone())?;
            } else {
                return ax_err!(NotFound, "BIOS load addr is missed");
            }
        };
        #[cfg(target_arch = "x86_64")]
        if loader.should_load_default_x86_boot_image() {
            let bios_load_gpa = builtin_x86_bios_load_gpa(loader.bios_load_gpa)?;
            info!(
                "Loading built-in x86 boot image at GPA {:#x}",
                bios_load_gpa.as_usize()
            );
            load_vm_image_from_memory(
                x86_boot::DEFAULT_BIOS_IMAGE,
                bios_load_gpa,
                loader.vm.clone(),
            )
            .expect("Failed to load built-in x86 boot image");
            #[cfg(target_arch = "x86_64")]
            loader.load_x86_multiboot_info(x86_boot::DEFAULT_BIOS_IMAGE, bios_load_gpa)?;
        }
        // Load Ramdisk image if needed.
        if let Some(ramdisk_path) = &loader.config.kernel.ramdisk_path {
            loader.load_ramdisk_from_filesystem(ramdisk_path)?;
        };
        // Load DTB image if needed.
        let vm_config = axvm::config::AxVMConfig::from(loader.config.clone());
        if let Some(dtb_arc) = get_vm_dtb_arc(&vm_config) {
            let _dtb_slice: &[u8] = &dtb_arc;
            #[cfg(any(
                target_arch = "aarch64",
                target_arch = "loongarch64",
                target_arch = "riscv64"
            ))]
            crate::vmm::fdt::update_fdt(
                core::ptr::NonNull::new(_dtb_slice.as_ptr() as *mut u8).unwrap(),
                _dtb_slice.len(),
                loader.vm.clone(),
                &loader.config,
            );
        }

        #[cfg(target_arch = "loongarch64")]
        loongarch_linux::setup_bootinfo(loader.vm.clone(), &loader.config)?;

        Ok(())
    }

    fn load_kernel_image(loader: &ImageLoader) -> AxResult {
        #[cfg(target_arch = "loongarch64")]
        {
            let image = read_image_file(&loader.config.kernel.kernel_path)?;
            if let Some(info) = loongarch_elf::try_load(&image, loader.vm.clone())? {
                loader.vm.with_config(|config| {
                    config.cpu_config.bsp_entry = info.entry;
                    config.cpu_config.ap_entry = info.entry;
                });
                info!(
                    "LoongArch ELF kernel entry set to {:#x}",
                    info.entry.as_usize()
                );
                return Ok(());
            }
            return load_vm_image_from_memory(&image, loader.kernel_load_gpa, loader.vm.clone());
        }

        #[cfg(not(target_arch = "loongarch64"))]
        load_vm_image(
            &loader.config.kernel.kernel_path,
            loader.kernel_load_gpa,
            loader.vm.clone(),
        )
    }

    pub(crate) fn load_vm_image(
        image_path: &str,
        image_load_gpa: GuestPhysAddr,
        vm: VMRef,
    ) -> AxResult {
        use std::io::{BufReader, Read};
        let (image_file, image_size) = open_image_file(image_path)?;

        let image_load_regions = vm.get_image_load_region(image_load_gpa, image_size)?;
        let mut file = BufReader::new(image_file);

        for buffer in image_load_regions {
            file.read_exact(buffer).map_err(|err| {
                ax_err_type!(
                    Io,
                    format!("Failed in reading from file {}, err {:?}", image_path, err)
                )
            })?;

            crate::hal::arch::cache::dcache_range(
                CacheOp::Clean,
                (buffer.as_ptr() as usize).into(),
                buffer.len(),
            );
            crate::hal::arch::cache::sync_icache();
        }

        Ok(())
    }

    fn read_image_file(image_path: &str) -> AxResult<Vec<u8>> {
        use std::io::{BufReader, Read};
        let (image_file, image_size) = open_image_file(image_path)?;
        let mut image = vec![0; image_size];
        BufReader::new(image_file)
            .read_exact(&mut image)
            .map_err(|err| {
                ax_err_type!(
                    Io,
                    format!("Failed in reading from file {}, err {:?}", image_path, err)
                )
            })?;
        Ok(image)
    }

    pub fn open_image_file(file_name: &str) -> AxResult<(File, usize)> {
        let file = File::open(file_name).map_err(|err| {
            ax_err_type!(
                NotFound,
                format!(
                    "Failed to open {}, err {:?}, please check your disk.img",
                    file_name, err
                )
            )
        })?;
        let file_size = file
            .metadata()
            .map_err(|err| {
                ax_err_type!(
                    Io,
                    format!(
                        "Failed to get metadate of file {}, err {:?}",
                        file_name, err
                    )
                )
            })?
            .size() as usize;
        Ok((file, file_size))
    }
}

#[cfg(target_arch = "x86_64")]
fn builtin_x86_bios_load_gpa(configured_gpa: Option<GuestPhysAddr>) -> AxResult<GuestPhysAddr> {
    let default_gpa = GuestPhysAddr::from(x86_boot::DEFAULT_BIOS_LOAD_GPA);
    match configured_gpa {
        Some(gpa) if gpa != default_gpa => Err(ax_errno::ax_err_type!(
            InvalidInput,
            format!(
                "built-in x86 BIOS must be loaded at GPA {:#x}, but bios_load_addr is {:#x}; set bios_path to use a relocatable external BIOS image",
                default_gpa.as_usize(),
                gpa.as_usize()
            )
        )),
        Some(gpa) => Ok(gpa),
        None => Ok(default_gpa),
    }
}

#[cfg(target_arch = "x86_64")]
fn validate_x86_bios_patch_region(bios_image: &[u8]) -> AxResult {
    let patch_end = x86_boot::AXVM_BIOS_EBX_IMM_OFFSET + core::mem::size_of::<u32>();
    if bios_image.len() < patch_end {
        return Err(ax_errno::ax_err_type!(
            InvalidInput,
            format!(
                "x86 BIOS image is too small for multiboot info patch: size {}, need at least {} bytes for EBX immediate at offset {:#x}",
                bios_image.len(),
                patch_end,
                x86_boot::AXVM_BIOS_EBX_IMM_OFFSET
            )
        ));
    }

    if bios_image[x86_boot::AXVM_BIOS_EBX_IMM_OFFSET - 1] != x86_boot::MOV_EBX_IMM32_OPCODE {
        return Err(ax_errno::ax_err_type!(
            InvalidInput,
            format!(
                "x86 BIOS image does not match axvm-bios layout: expected mov ebx, imm32 opcode at offset {:#x}",
                x86_boot::AXVM_BIOS_EBX_IMM_OFFSET - 1
            )
        ));
    }

    Ok(())
}

#[cfg(target_arch = "x86_64")]
fn write_u32(buffer: &mut [u8], offset: usize, value: u32) {
    buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[cfg(target_arch = "x86_64")]
fn write_u64(buffer: &mut [u8], offset: usize, value: u64) {
    buffer[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn built_in_x86_bios_uses_default_gpa_when_unspecified() {
        assert_eq!(
            builtin_x86_bios_load_gpa(None).unwrap(),
            GuestPhysAddr::from(x86_boot::DEFAULT_BIOS_LOAD_GPA)
        );
    }

    #[test]
    fn built_in_x86_bios_accepts_explicit_default_gpa() {
        let default_gpa = GuestPhysAddr::from(x86_boot::DEFAULT_BIOS_LOAD_GPA);

        assert_eq!(
            builtin_x86_bios_load_gpa(Some(default_gpa)).unwrap(),
            default_gpa
        );
    }

    #[test]
    fn built_in_x86_bios_rejects_non_default_gpa() {
        let invalid_gpa = GuestPhysAddr::from(x86_boot::DEFAULT_BIOS_LOAD_GPA + 0x1000);

        assert!(builtin_x86_bios_load_gpa(Some(invalid_gpa)).is_err());
    }
}
