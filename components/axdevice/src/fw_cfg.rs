use alloc::{vec, vec::Vec};

use ax_errno::{AxResult, ax_err};
use axaddrspace::{GuestPhysAddr, GuestPhysAddrRange, device::AccessWidth};
use axdevice_base::{BaseDeviceOps, EmuDeviceType};
use spin::Mutex;

const FW_CFG_SIGNATURE: u16 = 0x00;
const FW_CFG_ID: u16 = 0x01;
const FW_CFG_RAM_SIZE: u16 = 0x03;
const FW_CFG_NB_CPUS: u16 = 0x05;
const FW_CFG_MAX_CPUS: u16 = 0x0f;
const FW_CFG_KERNEL_SIZE: u16 = 0x08;
const FW_CFG_INITRD_SIZE: u16 = 0x0b;
const FW_CFG_KERNEL_DATA: u16 = 0x11;
const FW_CFG_INITRD_DATA: u16 = 0x12;
const FW_CFG_CMDLINE_SIZE: u16 = 0x14;
const FW_CFG_CMDLINE_DATA: u16 = 0x15;
const FW_CFG_KERNEL_SETUP_SIZE: u16 = 0x17;
const FW_CFG_KERNEL_SETUP_DATA: u16 = 0x18;
const FW_CFG_FILE_DIR: u16 = 0x19;
const FW_CFG_FILE_FIRST: u16 = 0x20;
const FW_CFG_FILE_NAME_SIZE: usize = 56;

const FW_CFG_VERSION: u32 = 0x01;
const FW_CFG_VERSION_DMA: u32 = 0x02;
const LOWMEM_BASE: u64 = 0;
const LOWMEM_LENGTH: u64 = 0x1000_0000;
const HIGHMEM_BASE: u64 = 0x8000_0000;
const HIGHMEM_LENGTH: u64 = 0x1000_0000;
const MEMMAP_RAM_TYPE: u32 = 1;
const VIRT_PCI_CFG_BASE: u64 = 0x2000_0000;
const VIRT_PCI_CFG_SIZE: u64 = 0x0800_0000;

const FW_CFG_DATA_OFFSET: usize = 0x00;
const FW_CFG_SELECTOR_OFFSET: usize = 0x08;
const FW_CFG_DMA_OFFSET: usize = 0x10;

const ACPI_TABLE_FILE: &str = "etc/acpi/tables";
const ACPI_RSDP_FILE: &str = "etc/acpi/rsdp";
const ACPI_LOADER_FILE: &str = "etc/table-loader";
const ACPI_OEM_ID: &[u8; 6] = b"BOCHS ";
const ACPI_OEM_TABLE_ID: &[u8; 8] = b"BXPC    ";

const QEMU_LOADER_CMD_ALLOCATE: u32 = 1;
const QEMU_LOADER_CMD_ADD_POINTER: u32 = 2;
const QEMU_LOADER_CMD_ADD_CHECKSUM: u32 = 3;
const QEMU_LOADER_ALLOC_HIGH: u8 = 1;
const QEMU_LOADER_ALLOC_FSEG: u8 = 2;
const QEMU_LOADER_ENTRY_SIZE: usize = 128;

const FW_CFG_DMA_CTL_ERROR: u32 = 0x01;
const FW_CFG_DMA_CTL_READ: u32 = 0x02;
const FW_CFG_DMA_CTL_SKIP: u32 = 0x04;
const FW_CFG_DMA_CTL_SELECT: u32 = 0x08;
const FW_CFG_DMA_CTL_WRITE: u32 = 0x10;
const FW_CFG_DMA_DESC_SIZE: usize = 16;

#[derive(Clone, Copy, Debug)]
pub struct FwCfgRamRegion {
    pub base: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct FwCfgPlatformConfig {
    pub ram_regions: &'static [FwCfgRamRegion],
    pub expose_memmap: bool,
    pub expose_smbios: bool,
    pub expose_acpi: bool,
}

impl Default for FwCfgPlatformConfig {
    fn default() -> Self {
        static DEFAULT_RAM_REGIONS: [FwCfgRamRegion; 2] = [
            FwCfgRamRegion {
                base: LOWMEM_BASE,
                size: LOWMEM_LENGTH,
            },
            FwCfgRamRegion {
                base: HIGHMEM_BASE,
                size: HIGHMEM_LENGTH,
            },
        ];

        Self {
            ram_regions: &DEFAULT_RAM_REGIONS,
            expose_memmap: true,
            expose_smbios: true,
            expose_acpi: true,
        }
    }
}

struct FwCfgState {
    selected: u16,
    offset: usize,
    dma_address: u64,
    last_logged_selected: u16,
}

/// Minimal QEMU-compatible fw_cfg MMIO device.
pub struct FwCfg {
    base: GuestPhysAddr,
    size: usize,
    kernel: &'static [u8],
    initrd: Option<&'static [u8]>,
    cmdline: Vec<u8>,
    file_dir: Vec<u8>,
    memmap: Vec<u8>,
    smbios_tables: Vec<u8>,
    smbios_anchor: Vec<u8>,
    acpi_tables: Vec<u8>,
    acpi_rsdp: Vec<u8>,
    acpi_loader: Vec<u8>,
    boot_fail_wait: Vec<u8>,
    bootorder: Vec<u8>,
    bios_geometry: Vec<u8>,
    cpu_num: u16,
    ram_size: u64,
    state: Mutex<FwCfgState>,
}

impl FwCfg {
    /// Create a fw_cfg device at `base`.
    pub fn new(
        base: GuestPhysAddr,
        size: usize,
        kernel: &'static [u8],
        initrd: Option<&'static [u8]>,
        cmdline: Option<&str>,
        cpu_num: u16,
        platform: FwCfgPlatformConfig,
    ) -> Self {
        let mut cmdline = cmdline.unwrap_or("").as_bytes().to_vec();
        if !cmdline.ends_with(&[0]) {
            cmdline.push(0);
        }

        let ram_size = platform
            .ram_regions
            .iter()
            .fold(0u64, |acc, region| acc.saturating_add(region.size));
        let memmap = build_memmap(platform.ram_regions);
        let smbios_tables = build_smbios_tables();
        let smbios_anchor = build_smbios_anchor();
        let acpi = platform.expose_acpi.then(|| build_acpi(cpu_num));
        let boot_fail_wait = 0u32.to_le_bytes().to_vec();
        let bootorder = Vec::new();
        let bios_geometry = Vec::new();
        let acpi_tables_size = acpi.as_ref().map_or(0, |acpi| acpi.tables.len()) as u32;
        let acpi_rsdp_size = acpi.as_ref().map_or(0, |acpi| acpi.rsdp.len()) as u32;
        let acpi_loader_size = acpi.as_ref().map_or(0, |acpi| acpi.loader.len()) as u32;
        let mut selector = FW_CFG_FILE_FIRST;
        let mut files = Vec::new();
        files.push(FwCfgFile {
            name: "etc/boot-fail-wait",
            selector,
            size: boot_fail_wait.len() as u32,
        });
        selector += 1;
        if platform.expose_memmap {
            files.push(FwCfgFile {
                name: "etc/memmap",
                selector,
                size: memmap.len() as u32,
            });
            selector += 1;
        }
        if platform.expose_smbios {
            files.push(FwCfgFile {
                name: "etc/smbios/smbios-tables",
                selector,
                size: smbios_tables.len() as u32,
            });
            selector += 1;
            files.push(FwCfgFile {
                name: "etc/smbios/smbios-anchor",
                selector,
                size: smbios_anchor.len() as u32,
            });
            selector += 1;
        }
        if platform.expose_acpi {
            files.push(FwCfgFile {
                name: ACPI_TABLE_FILE,
                selector,
                size: acpi_tables_size,
            });
            selector += 1;
            files.push(FwCfgFile {
                name: ACPI_RSDP_FILE,
                selector,
                size: acpi_rsdp_size,
            });
            selector += 1;
            files.push(FwCfgFile {
                name: ACPI_LOADER_FILE,
                selector,
                size: acpi_loader_size,
            });
            selector += 1;
        }
        files.extend([
            FwCfgFile {
                name: "bootorder",
                selector,
                size: bootorder.len() as u32,
            },
            FwCfgFile {
                name: "bios-geometry",
                selector: selector + 1,
                size: bios_geometry.len() as u32,
            },
        ]);
        let file_dir = build_file_dir(&files);
        let (acpi_tables, acpi_rsdp, acpi_loader) = acpi
            .map(|acpi| (acpi.tables, acpi.rsdp, acpi.loader))
            .unwrap_or_else(|| (Vec::new(), Vec::new(), Vec::new()));

        Self {
            base,
            size,
            kernel,
            initrd,
            cmdline,
            file_dir,
            memmap,
            smbios_tables,
            smbios_anchor,
            acpi_tables,
            acpi_rsdp,
            acpi_loader,
            boot_fail_wait,
            bootorder,
            bios_geometry,
            cpu_num,
            ram_size,
            state: Mutex::new(FwCfgState {
                selected: FW_CFG_SIGNATURE,
                offset: 0,
                dma_address: 0,
                last_logged_selected: u16::MAX,
            }),
        }
    }

    fn selected_bytes(&self, selector: u16) -> FwCfgEntry<'_> {
        match selector {
            FW_CFG_SIGNATURE => FwCfgEntry::Bytes(b"QEMU"),
            FW_CFG_ID => {
                FwCfgEntry::Owned((FW_CFG_VERSION | FW_CFG_VERSION_DMA).to_le_bytes().to_vec())
            }
            FW_CFG_RAM_SIZE => FwCfgEntry::Owned(self.ram_size.to_le_bytes().to_vec()),
            FW_CFG_NB_CPUS => FwCfgEntry::Owned(self.cpu_num.to_le_bytes().to_vec()),
            FW_CFG_MAX_CPUS => FwCfgEntry::Owned(self.cpu_num.to_le_bytes().to_vec()),
            FW_CFG_KERNEL_SIZE => {
                FwCfgEntry::Owned((self.kernel.len() as u32).to_le_bytes().to_vec())
            }
            FW_CFG_KERNEL_DATA => FwCfgEntry::Bytes(self.kernel),
            FW_CFG_INITRD_SIZE => {
                let size = self.initrd.map_or(0, |initrd| initrd.len()) as u32;
                FwCfgEntry::Owned(size.to_le_bytes().to_vec())
            }
            FW_CFG_INITRD_DATA => FwCfgEntry::Bytes(self.initrd.unwrap_or(&[])),
            FW_CFG_CMDLINE_SIZE => {
                FwCfgEntry::Owned((self.cmdline.len() as u32).to_le_bytes().to_vec())
            }
            FW_CFG_CMDLINE_DATA => FwCfgEntry::Bytes(&self.cmdline),
            FW_CFG_KERNEL_SETUP_SIZE => FwCfgEntry::Owned(0u32.to_le_bytes().to_vec()),
            FW_CFG_KERNEL_SETUP_DATA => FwCfgEntry::Bytes(&[]),
            FW_CFG_FILE_DIR => FwCfgEntry::Bytes(&self.file_dir),
            selector => self
                .file_payload(selector)
                .map_or(FwCfgEntry::Bytes(&[]), FwCfgEntry::Bytes),
        }
    }

    fn file_payload(&self, selector: u16) -> Option<&[u8]> {
        let mut current = FW_CFG_FILE_FIRST;
        if selector == current {
            return Some(&self.boot_fail_wait);
        }
        current += 1;
        if !self.memmap.is_empty() {
            if selector == current {
                return Some(&self.memmap);
            }
            current += 1;
        }
        if !self.smbios_tables.is_empty() {
            if selector == current {
                return Some(&self.smbios_tables);
            }
            current += 1;
            if selector == current {
                return Some(&self.smbios_anchor);
            }
            current += 1;
        }
        if !self.acpi_tables.is_empty() {
            if selector == current {
                return Some(&self.acpi_tables);
            }
            current += 1;
            if selector == current {
                return Some(&self.acpi_rsdp);
            }
            current += 1;
            if selector == current {
                return Some(&self.acpi_loader);
            }
            current += 1;
        }
        if selector == current {
            return Some(&self.bootorder);
        }
        current += 1;
        if selector == current {
            return Some(&self.bios_geometry);
        }
        None
    }

    fn read_data(&self, width: AccessWidth) -> usize {
        let mut state = self.state.lock();
        let entry = self.selected_bytes(state.selected);
        let data = entry.as_slice();
        let mut value = 0usize;
        let mut remaining = width.size();

        let mut shift = 0;
        while remaining > 0 && state.offset < data.len() {
            value |= (data[state.offset] as usize) << shift;
            state.offset += 1;
            remaining -= 1;
            shift += 8;
        }
        value
    }

    fn write_selector(&self, width: AccessWidth, value: usize) {
        let mut state = self.state.lock();
        state.selected = match width {
            AccessWidth::Byte => value as u16,
            AccessWidth::Word | AccessWidth::Dword | AccessWidth::Qword => {
                ((value & 0xffff) as u16).swap_bytes()
            }
        };
        state.offset = 0;
        self.log_select(&mut state);
    }

    fn log_select(&self, state: &mut FwCfgState) {
        if state.selected != state.last_logged_selected && is_boot_blob_selector(state.selected) {
            state.last_logged_selected = state.selected;
            debug!("fw_cfg select {:#x}", state.selected);
        }
    }

    pub fn is_dma_address(&self, addr: GuestPhysAddr) -> bool {
        let offset = addr.as_usize().saturating_sub(self.base.as_usize());
        (FW_CFG_DMA_OFFSET..FW_CFG_DMA_OFFSET + core::mem::size_of::<u64>()).contains(&offset)
    }

    pub fn write_dma_address(
        &self,
        addr: GuestPhysAddr,
        width: AccessWidth,
        value: usize,
    ) -> AxResult<Option<GuestPhysAddr>> {
        let offset = addr.as_usize() - self.base.as_usize();
        if !self.is_dma_address(addr) {
            return Ok(None);
        }

        let mut state = self.state.lock();
        match (offset - FW_CFG_DMA_OFFSET, width) {
            (0, AccessWidth::Dword) => {
                let high = (value as u32).swap_bytes() as u64;
                state.dma_address = (high << 32) | (state.dma_address & u32::MAX as u64);
                Ok(None)
            }
            (4, AccessWidth::Dword) => {
                let low = (value as u32).swap_bytes() as u64;
                state.dma_address = (state.dma_address & !u32::MAX as u64) | low;
                Ok(Some(GuestPhysAddr::from_usize(state.dma_address as usize)))
            }
            (0, AccessWidth::Qword) => {
                state.dma_address = (value as u64).swap_bytes();
                Ok(Some(GuestPhysAddr::from_usize(state.dma_address as usize)))
            }
            _ => {
                warn!(
                    "Unsupported fw_cfg DMA address write: offset={:#x}, width={:?}",
                    offset, width
                );
                ax_err!(InvalidInput, "Unsupported fw_cfg DMA address write")
            }
        }
    }

    pub fn process_dma<R, W>(
        &self,
        desc_addr: GuestPhysAddr,
        mut read_guest: R,
        mut write_guest: W,
    ) -> AxResult
    where
        R: FnMut(GuestPhysAddr, &mut [u8]) -> AxResult,
        W: FnMut(GuestPhysAddr, &[u8]) -> AxResult,
    {
        let mut desc = [0u8; FW_CFG_DMA_DESC_SIZE];
        read_guest(desc_addr, &mut desc)?;

        let mut control = u32::from_be_bytes(desc[0..4].try_into().unwrap());
        let length = u32::from_be_bytes(desc[4..8].try_into().unwrap()) as usize;
        let buffer_addr =
            GuestPhysAddr::from_usize(u64::from_be_bytes(desc[8..16].try_into().unwrap()) as usize);

        let result = self.process_dma_command(
            control,
            length,
            buffer_addr,
            &mut read_guest,
            &mut write_guest,
        );
        if result.is_err() {
            control = FW_CFG_DMA_CTL_ERROR;
        } else {
            control = 0;
        }
        write_guest(desc_addr, &control.to_be_bytes())?;
        result
    }

    fn process_dma_command<R, W>(
        &self,
        control: u32,
        length: usize,
        buffer_addr: GuestPhysAddr,
        read_guest: &mut R,
        write_guest: &mut W,
    ) -> AxResult
    where
        R: FnMut(GuestPhysAddr, &mut [u8]) -> AxResult,
        W: FnMut(GuestPhysAddr, &[u8]) -> AxResult,
    {
        let mut state = self.state.lock();
        if control & FW_CFG_DMA_CTL_SELECT != 0 {
            state.selected = (control >> 16) as u16;
            state.offset = 0;
            self.log_select(&mut state);
        }

        if control & FW_CFG_DMA_CTL_SKIP != 0 {
            state.offset = state.offset.saturating_add(length);
        }

        let transfer = control & (FW_CFG_DMA_CTL_READ | FW_CFG_DMA_CTL_WRITE);
        match transfer {
            0 => Ok(()),
            FW_CFG_DMA_CTL_READ => {
                if is_boot_blob_selector(state.selected) || length >= 0x100000 {
                    debug!(
                        "fw_cfg DMA read selector={:#x}, offset={:#x}, length={:#x}",
                        state.selected, state.offset, length
                    );
                }
                let entry = self.selected_bytes(state.selected);
                let data = entry.as_slice();
                let start = state.offset.min(data.len());
                let end = start.saturating_add(length).min(data.len());
                let mut out = Vec::with_capacity(length);
                out.extend_from_slice(&data[start..end]);
                out.resize(length, 0);
                state.offset = state.offset.saturating_add(length);
                drop(state);
                write_guest(buffer_addr, &out)
            }
            FW_CFG_DMA_CTL_WRITE => {
                let mut ignored = vec![0; length];
                if length != 0 {
                    read_guest(buffer_addr, &mut ignored)?;
                }
                state.offset = state.offset.saturating_add(length);
                Ok(())
            }
            _ => {
                warn!("Invalid fw_cfg DMA control {:#x}", control);
                ax_err!(InvalidInput, "Invalid fw_cfg DMA control")
            }
        }
    }
}

struct FwCfgFile<'a> {
    name: &'a str,
    selector: u16,
    size: u32,
}

fn build_file_dir(files: &[FwCfgFile<'_>]) -> Vec<u8> {
    let mut dir = Vec::with_capacity(4 + files.len() * (4 + 2 + 2 + FW_CFG_FILE_NAME_SIZE));
    dir.extend_from_slice(&(files.len() as u32).to_be_bytes());
    for file in files {
        dir.extend_from_slice(&file.size.to_be_bytes());
        dir.extend_from_slice(&file.selector.to_be_bytes());
        dir.extend_from_slice(&0u16.to_be_bytes());
        let name = file.name.as_bytes();
        let name_len = core::cmp::min(name.len(), FW_CFG_FILE_NAME_SIZE);
        dir.extend_from_slice(&name[..name_len]);
        dir.resize(dir.len() + FW_CFG_FILE_NAME_SIZE - name_len, 0);
    }
    dir
}

fn is_boot_blob_selector(selector: u16) -> bool {
    matches!(
        selector,
        FW_CFG_KERNEL_SIZE
            | FW_CFG_KERNEL_DATA
            | FW_CFG_INITRD_SIZE
            | FW_CFG_INITRD_DATA
            | FW_CFG_CMDLINE_SIZE
            | FW_CFG_CMDLINE_DATA
            | FW_CFG_KERNEL_SETUP_SIZE
            | FW_CFG_KERNEL_SETUP_DATA
    )
}

fn build_memmap(regions: &[FwCfgRamRegion]) -> Vec<u8> {
    let mut memmap = Vec::with_capacity(regions.len() * 24);
    for region in regions {
        push_memmap_entry(&mut memmap, region.base, region.size);
    }
    memmap
}

fn push_memmap_entry(memmap: &mut Vec<u8>, base: u64, length: u64) {
    memmap.extend_from_slice(&base.to_le_bytes());
    memmap.extend_from_slice(&length.to_le_bytes());
    memmap.extend_from_slice(&MEMMAP_RAM_TYPE.to_le_bytes());
    memmap.extend_from_slice(&0u32.to_le_bytes());
}

fn build_smbios_tables() -> Vec<u8> {
    let mut table = Vec::with_capacity(6);
    table.push(127);
    table.push(4);
    table.extend_from_slice(&0x7f00u16.to_le_bytes());
    table.extend_from_slice(&[0, 0]);
    table
}

fn build_smbios_anchor() -> Vec<u8> {
    let table = build_smbios_tables();
    let mut anchor = Vec::with_capacity(24);
    anchor.extend_from_slice(b"_SM3_");
    anchor.push(0);
    anchor.push(24);
    anchor.push(3);
    anchor.push(0);
    anchor.push(0);
    anchor.push(1);
    anchor.push(0);
    anchor.extend_from_slice(&(table.len() as u32).to_le_bytes());
    anchor.extend_from_slice(&0u64.to_le_bytes());
    let checksum = (0u8).wrapping_sub(anchor.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    anchor[5] = checksum;
    anchor
}

struct AcpiBlobs {
    tables: Vec<u8>,
    rsdp: Vec<u8>,
    loader: Vec<u8>,
}

fn build_acpi(cpu_num: u16) -> AcpiBlobs {
    let mut tables = Vec::new();
    let mut loader = Vec::new();

    push_loader_allocate(&mut loader, ACPI_TABLE_FILE, 64, QEMU_LOADER_ALLOC_HIGH);

    let facs = tables.len() as u32;
    build_facs(&mut tables);

    let dsdt = tables.len() as u32;
    build_dsdt(&mut tables);
    push_loader_add_checksum(
        &mut loader,
        ACPI_TABLE_FILE,
        dsdt as usize,
        table_len(&tables, dsdt),
    );

    let fadt = tables.len() as u32;
    build_fadt(&mut tables, facs, dsdt);
    write_le_at(&mut tables, facs as u64, fadt as usize + 36, 4);
    push_loader_add_pointer(
        &mut loader,
        ACPI_TABLE_FILE,
        fadt + 36,
        4,
        ACPI_TABLE_FILE,
        facs,
    );
    write_le_at(&mut tables, dsdt as u64, fadt as usize + 40, 4);
    push_loader_add_pointer(
        &mut loader,
        ACPI_TABLE_FILE,
        fadt + 40,
        4,
        ACPI_TABLE_FILE,
        dsdt,
    );
    write_le_at(&mut tables, dsdt as u64, fadt as usize + 140, 8);
    push_loader_add_pointer(
        &mut loader,
        ACPI_TABLE_FILE,
        fadt + 140,
        8,
        ACPI_TABLE_FILE,
        dsdt,
    );
    push_loader_add_checksum(
        &mut loader,
        ACPI_TABLE_FILE,
        fadt as usize,
        table_len(&tables, fadt),
    );

    let madt = tables.len() as u32;
    build_madt(&mut tables, cpu_num);
    push_loader_add_checksum(
        &mut loader,
        ACPI_TABLE_FILE,
        madt as usize,
        table_len(&tables, madt),
    );

    let srat = tables.len() as u32;
    build_srat(&mut tables, cpu_num);
    push_loader_add_checksum(
        &mut loader,
        ACPI_TABLE_FILE,
        srat as usize,
        table_len(&tables, srat),
    );

    let spcr = tables.len() as u32;
    build_spcr(&mut tables);
    push_loader_add_checksum(
        &mut loader,
        ACPI_TABLE_FILE,
        spcr as usize,
        table_len(&tables, spcr),
    );

    let mcfg = tables.len() as u32;
    build_mcfg(&mut tables);
    push_loader_add_checksum(
        &mut loader,
        ACPI_TABLE_FILE,
        mcfg as usize,
        table_len(&tables, mcfg),
    );

    let mut table_offsets = Vec::new();
    table_offsets.extend_from_slice(&[fadt, madt, srat, spcr, mcfg]);

    let rsdt = tables.len() as u32;
    build_rsdt(&mut tables, &table_offsets);
    for (idx, table_offset) in table_offsets.iter().enumerate() {
        write_le_at(
            &mut tables,
            *table_offset as u64,
            rsdt as usize + 36 + (idx * 4),
            4,
        );
        push_loader_add_pointer(
            &mut loader,
            ACPI_TABLE_FILE,
            rsdt + 36 + (idx as u32 * 4),
            4,
            ACPI_TABLE_FILE,
            *table_offset,
        );
    }
    push_loader_add_checksum(
        &mut loader,
        ACPI_TABLE_FILE,
        rsdt as usize,
        table_len(&tables, rsdt),
    );

    let mut rsdp = Vec::new();
    push_loader_allocate(&mut loader, ACPI_RSDP_FILE, 16, QEMU_LOADER_ALLOC_FSEG);
    build_rsdp(&mut rsdp);
    write_le_at(&mut rsdp, rsdt as u64, 16, 4);
    push_loader_add_pointer(&mut loader, ACPI_RSDP_FILE, 16, 4, ACPI_TABLE_FILE, rsdt);
    push_loader_add_checksum(&mut loader, ACPI_RSDP_FILE, 0, 20);

    AcpiBlobs {
        tables,
        rsdp,
        loader,
    }
}

fn table_len(tables: &[u8], offset: u32) -> usize {
    u32::from_le_bytes(
        tables[offset as usize + 4..offset as usize + 8]
            .try_into()
            .unwrap(),
    ) as usize
}

fn build_facs(tables: &mut Vec<u8>) {
    tables.extend_from_slice(b"FACS");
    push_le(tables, 64, 4);
    push_le(tables, 0, 4);
    push_le(tables, 0, 4);
    push_le(tables, 0, 4);
    push_le(tables, 0, 4);
    tables.resize(tables.len() + 40, 0);
}

fn build_dsdt(tables: &mut Vec<u8>) {
    let start = begin_acpi_table(tables, b"DSDT", 1);
    tables.extend_from_slice(&build_empty_aml_definition_block());
    end_acpi_table(tables, start);
}

fn build_fadt(tables: &mut Vec<u8>, _facs: u32, _dsdt: u32) {
    let start = begin_acpi_table(tables, b"FACP", 5);
    push_le(tables, 0, 4);
    push_le(tables, 0, 4);
    push_le(tables, 0, 1);
    push_le(tables, 0, 1);
    push_le(tables, 0, 2);
    push_le(tables, 0, 4);
    push_le(tables, 0, 1);
    push_le(tables, 0, 1);
    push_le(tables, 0, 1);
    push_le(tables, 0, 1);
    for _ in 0..8 {
        push_le(tables, 0, 4);
    }
    for _ in 0..8 {
        push_le(tables, 0, 1);
    }
    push_le(tables, 0, 2);
    push_le(tables, 0, 2);
    push_le(tables, 0, 2);
    push_le(tables, 0, 2);
    for _ in 0..5 {
        push_le(tables, 0, 1);
    }
    push_le(tables, 0, 2);
    push_le(tables, 0, 1);
    push_le(tables, (1u64 << 10) | (1u64 << 20), 4);
    push_gas(tables, 0, 8, 0, 1, 0x100e_001e);
    push_le(tables, 0x42, 1);
    push_le(tables, 0, 3);
    push_le(tables, 0, 8);
    push_le(tables, 0, 8);
    for _ in 0..8 {
        push_gas(tables, 0, 0, 0, 0, 0);
    }
    push_gas(tables, 0, 8, 0, 1, 0x100e_001c);
    push_gas(tables, 0, 8, 0, 1, 0x100e_001d);
    end_acpi_table(tables, start);
}

fn build_madt(tables: &mut Vec<u8>, cpu_num: u16) {
    let start = begin_acpi_table(tables, b"APIC", 1);
    push_le(tables, 0, 4);
    push_le(tables, 1, 4);

    for cpu_id in 0..cpu_num {
        push_le(tables, 17, 1);
        push_le(tables, 15, 1);
        push_le(tables, 1, 1);
        push_le(tables, cpu_id as u64, 4);
        push_le(tables, cpu_id as u64, 4);
        push_le(tables, 1, 4);
    }

    push_le(tables, 20, 1);
    push_le(tables, 13, 1);
    push_le(tables, 1, 1);
    push_le(tables, 3, 1);
    push_le(tables, 0, 1);
    push_le(tables, 0xffff, 8);

    push_le(tables, 21, 1);
    push_le(tables, 19, 1);
    push_le(tables, 1, 1);
    push_le(tables, 0x2ff0_0000, 8);
    push_le(tables, 0x40, 4);
    push_le(tables, 0xc0, 4);

    push_le(tables, 22, 1);
    push_le(tables, 17, 1);
    push_le(tables, 1, 1);
    push_le(tables, 0x1000_0000, 8);
    push_le(tables, 0x1000, 2);
    push_le(tables, 0, 2);
    push_le(tables, 0x40, 2);

    end_acpi_table(tables, start);
}

fn build_srat(tables: &mut Vec<u8>, cpu_num: u16) {
    let start = begin_acpi_table(tables, b"SRAT", 1);
    push_le(tables, 1, 4);
    push_le(tables, 0, 8);

    for cpu_id in 0..cpu_num {
        push_le(tables, 0, 1);
        push_le(tables, 16, 1);
        push_le(tables, 0, 1);
        push_le(tables, cpu_id as u64, 1);
        push_le(tables, 1, 4);
        push_le(tables, 0, 1);
        push_le(tables, 0, 3);
        push_le(tables, 0, 4);
    }

    push_srat_memory(tables, LOWMEM_BASE, LOWMEM_LENGTH);
    push_srat_memory(tables, HIGHMEM_BASE, HIGHMEM_LENGTH);

    end_acpi_table(tables, start);
}

fn push_srat_memory(tables: &mut Vec<u8>, base: u64, length: u64) {
    push_le(tables, 1, 1);
    push_le(tables, 40, 1);
    push_le(tables, 0, 4);
    push_le(tables, 0, 2);
    push_le(tables, base, 4);
    push_le(tables, base >> 32, 4);
    push_le(tables, length, 4);
    push_le(tables, length >> 32, 4);
    push_le(tables, 0, 4);
    push_le(tables, 1, 4);
    push_le(tables, 0, 8);
}

fn build_spcr(tables: &mut Vec<u8>) {
    let start = begin_acpi_table(tables, b"SPCR", 2);
    push_le(tables, 0, 1);
    push_le(tables, 0, 3);
    push_gas(tables, 0, 8, 0, 1, 0x1fe0_01e0);
    push_le(tables, 0, 1);
    push_le(tables, 0, 1);
    push_le(tables, 66, 4);
    push_le(tables, 7, 1);
    push_le(tables, 0, 1);
    push_le(tables, 1, 1);
    push_le(tables, 0, 1);
    push_le(tables, 3, 1);
    push_le(tables, 0, 1);
    push_le(tables, 0xffff, 2);
    push_le(tables, 0xffff, 2);
    push_le(tables, 0, 1);
    push_le(tables, 0, 1);
    push_le(tables, 0, 1);
    push_le(tables, 0, 4);
    push_le(tables, 0, 1);
    push_le(tables, 0, 4);
    push_le(tables, 100_000_000, 4);
    push_le(tables, 115_200, 4);
    push_le(tables, 0, 2);
    push_le(tables, 0, 2);
    end_acpi_table(tables, start);
}

fn build_mcfg(tables: &mut Vec<u8>) {
    let start = begin_acpi_table(tables, b"MCFG", 1);
    push_le(tables, 0, 8);
    push_le(tables, VIRT_PCI_CFG_BASE, 8);
    push_le(tables, 0, 2);
    push_le(tables, 0, 1);
    push_le(tables, (VIRT_PCI_CFG_SIZE - 1) >> 20, 1);
    push_le(tables, 0, 4);
    end_acpi_table(tables, start);
}

fn build_rsdt(tables: &mut Vec<u8>, table_offsets: &[u32]) {
    let start = begin_acpi_table(tables, b"RSDT", 1);
    for _ in table_offsets {
        push_le(tables, 0, 4);
    }
    end_acpi_table(tables, start);
}

fn build_rsdp(rsdp: &mut Vec<u8>) {
    rsdp.extend_from_slice(b"RSD PTR ");
    push_le(rsdp, 0, 1);
    rsdp.extend_from_slice(ACPI_OEM_ID);
    push_le(rsdp, 0, 1);
    push_le(rsdp, 0, 4);
}

fn begin_acpi_table(tables: &mut Vec<u8>, signature: &[u8; 4], revision: u8) -> usize {
    let start = tables.len();
    tables.extend_from_slice(signature);
    push_le(tables, 0, 4);
    push_le(tables, revision as u64, 1);
    push_le(tables, 0, 1);
    tables.extend_from_slice(ACPI_OEM_ID);
    tables.extend_from_slice(ACPI_OEM_TABLE_ID);
    push_le(tables, 1, 4);
    tables.extend_from_slice(b"BXPC");
    push_le(tables, 1, 4);
    start
}

fn end_acpi_table(tables: &mut [u8], start: usize) {
    let length = (tables.len() - start) as u32;
    tables[start + 4..start + 8].copy_from_slice(&length.to_le_bytes());
}

fn build_empty_aml_definition_block() -> Vec<u8> {
    [
        0x10, 0x43, 0x0a, 0x5f, 0x53, 0x42, 0x5f, 0x5b, 0x82, 0x4b, 0x09, 0x43, 0x4f, 0x4d, 0x41,
        0x08, 0x5f, 0x48, 0x49, 0x44, 0x0d, 0x50, 0x4e, 0x50, 0x30, 0x35, 0x30, 0x31, 0x00, 0x08,
        0x5f, 0x55, 0x49, 0x44, 0x00, 0x08, 0x5f, 0x43, 0x43, 0x41, 0x01, 0x08, 0x5f, 0x43, 0x52,
        0x53, 0x11, 0x3c, 0x0a, 0x39, 0x8a, 0x2b, 0x00, 0x00, 0x0d, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0xe0, 0x01, 0xe0, 0x1f, 0x00, 0x00, 0x00, 0x00, 0xdf, 0x02, 0xe0,
        0x1f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x89, 0x06, 0x00, 0x09, 0x01, 0x42, 0x00, 0x00, 0x00,
        0x79, 0x00, 0x08, 0x5f, 0x44, 0x53, 0x44, 0x12, 0x33, 0x02, 0x11, 0x13, 0x0a, 0x10, 0x14,
        0xd8, 0xff, 0xda, 0xba, 0x6e, 0x8c, 0x4d, 0x8a, 0x91, 0xbc, 0x9b, 0xbf, 0x4a, 0xa3, 0x01,
        0x12, 0x1c, 0x01, 0x12, 0x19, 0x02, 0x0c, 0x00, 0xe1, 0xf5, 0x05, 0x0d, 0x63, 0x6c, 0x6f,
        0x63, 0x6b, 0x2d, 0x66, 0x72, 0x65, 0x6e, 0x71, 0x75, 0x65, 0x6e, 0x63, 0x79, 0x00,
    ]
    .to_vec()
}

fn push_gas(out: &mut Vec<u8>, space: u8, bit_width: u8, bit_offset: u8, access: u8, addr: u64) {
    out.push(space);
    out.push(bit_width);
    out.push(bit_offset);
    out.push(access);
    push_le(out, addr, 8);
}

fn push_loader_allocate(out: &mut Vec<u8>, file: &str, align: u32, zone: u8) {
    let mut entry = [0u8; QEMU_LOADER_ENTRY_SIZE];
    entry[0..4].copy_from_slice(&QEMU_LOADER_CMD_ALLOCATE.to_le_bytes());
    write_loader_file(&mut entry[4..60], file);
    entry[60..64].copy_from_slice(&align.to_le_bytes());
    entry[64] = zone;
    out.extend_from_slice(&entry);
}

fn push_loader_add_pointer(
    out: &mut Vec<u8>,
    pointer_file: &str,
    pointer_offset: u32,
    pointer_size: u8,
    pointee_file: &str,
    pointee_offset: u32,
) {
    let mut entry = [0u8; QEMU_LOADER_ENTRY_SIZE];
    entry[0..4].copy_from_slice(&QEMU_LOADER_CMD_ADD_POINTER.to_le_bytes());
    write_loader_file(&mut entry[4..60], pointer_file);
    write_loader_file(&mut entry[60..116], pointee_file);
    entry[116..120].copy_from_slice(&pointer_offset.to_le_bytes());
    entry[120] = pointer_size;
    let _ = pointee_offset;
    out.extend_from_slice(&entry);
}

fn push_loader_add_checksum(out: &mut Vec<u8>, file: &str, start: usize, length: usize) {
    let mut entry = [0u8; QEMU_LOADER_ENTRY_SIZE];
    entry[0..4].copy_from_slice(&QEMU_LOADER_CMD_ADD_CHECKSUM.to_le_bytes());
    write_loader_file(&mut entry[4..60], file);
    entry[60..64].copy_from_slice(&((start + 9) as u32).to_le_bytes());
    entry[64..68].copy_from_slice(&(start as u32).to_le_bytes());
    entry[68..72].copy_from_slice(&(length as u32).to_le_bytes());
    out.extend_from_slice(&entry);
}

fn write_loader_file(dst: &mut [u8], file: &str) {
    let bytes = file.as_bytes();
    let len = core::cmp::min(bytes.len(), dst.len().saturating_sub(1));
    dst[..len].copy_from_slice(&bytes[..len]);
}

fn write_le_at(out: &mut [u8], value: u64, offset: usize, size: u8) {
    let bytes = value.to_le_bytes();
    out[offset..offset + size as usize].copy_from_slice(&bytes[..size as usize]);
}

fn push_le(out: &mut Vec<u8>, value: u64, size: usize) {
    out.extend_from_slice(&value.to_le_bytes()[..size]);
}

enum FwCfgEntry<'a> {
    Bytes(&'a [u8]),
    Owned(Vec<u8>),
}

impl<'a> FwCfgEntry<'a> {
    fn as_slice(&'a self) -> &'a [u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Owned(bytes) => bytes,
        }
    }
}

impl BaseDeviceOps<GuestPhysAddrRange> for FwCfg {
    fn emu_type(&self) -> EmuDeviceType {
        EmuDeviceType::FwCfg
    }

    fn address_range(&self) -> GuestPhysAddrRange {
        GuestPhysAddrRange::from_start_size(self.base, self.size)
    }

    fn handle_read(&self, addr: GuestPhysAddr, width: AccessWidth) -> AxResult<usize> {
        match addr.as_usize() - self.base.as_usize() {
            FW_CFG_DATA_OFFSET => Ok(self.read_data(width)),
            FW_CFG_SELECTOR_OFFSET => Ok(self.state.lock().selected as usize),
            _ => Ok(0),
        }
    }

    fn handle_write(&self, addr: GuestPhysAddr, width: AccessWidth, val: usize) -> AxResult {
        if addr.as_usize() - self.base.as_usize() == FW_CFG_SELECTOR_OFFSET {
            self.write_selector(width, val);
        }
        Ok(())
    }
}
