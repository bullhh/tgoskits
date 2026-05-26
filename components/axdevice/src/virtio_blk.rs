use alloc::{sync::Arc, vec::Vec};
use core::{cmp::min, convert::TryInto};

use ax_errno::{AxResult, ax_err, ax_err_type};
use axaddrspace::{GuestPhysAddr, GuestPhysAddrRange, device::AccessWidth};
use axdevice_base::{BaseDeviceOps, EmuDeviceType};
use spin::Mutex;

const VIRTIO_MMIO_MAGIC: u32 = 0x7472_6976;
const VIRTIO_MMIO_VERSION: u32 = 2;
const VIRTIO_DEVICE_ID_BLOCK: u32 = 2;
const VIRTIO_VENDOR_ID_AXVISOR: u32 = 0x4158_5653;

const REG_MAGIC_VALUE: usize = 0x000;
const REG_VERSION: usize = 0x004;
const REG_DEVICE_ID: usize = 0x008;
const REG_VENDOR_ID: usize = 0x00c;
const REG_DEVICE_FEATURES: usize = 0x010;
const REG_DEVICE_FEATURES_SEL: usize = 0x014;
const REG_DRIVER_FEATURES: usize = 0x020;
const REG_DRIVER_FEATURES_SEL: usize = 0x024;
const REG_QUEUE_SEL: usize = 0x030;
const REG_QUEUE_NUM_MAX: usize = 0x034;
const REG_QUEUE_NUM: usize = 0x038;
const REG_QUEUE_READY: usize = 0x044;
const REG_QUEUE_NOTIFY: usize = 0x050;
const REG_INTERRUPT_STATUS: usize = 0x060;
const REG_INTERRUPT_ACK: usize = 0x064;
const REG_STATUS: usize = 0x070;
const REG_QUEUE_DESC_LOW: usize = 0x080;
const REG_QUEUE_DESC_HIGH: usize = 0x084;
const REG_QUEUE_DRIVER_LOW: usize = 0x090;
const REG_QUEUE_DRIVER_HIGH: usize = 0x094;
const REG_QUEUE_DEVICE_LOW: usize = 0x0a0;
const REG_QUEUE_DEVICE_HIGH: usize = 0x0a4;
const REG_CONFIG_GENERATION: usize = 0x0fc;
const REG_CONFIG: usize = 0x100;

const VIRTIO_F_VERSION_1: u64 = 1 << 32;
const VIRTQ_DESC_F_NEXT: u16 = 1;
const VIRTQ_DESC_F_WRITE: u16 = 2;

const VIRTIO_BLK_T_IN: u32 = 0;
const VIRTIO_BLK_T_OUT: u32 = 1;
const VIRTIO_BLK_T_FLUSH: u32 = 4;

const VIRTIO_BLK_S_OK: u8 = 0;
const VIRTIO_BLK_S_IOERR: u8 = 1;
const VIRTIO_BLK_S_UNSUPP: u8 = 2;

const VIRTIO_MMIO_INT_VRING: u32 = 1;

const SECTOR_SIZE: usize = 512;
const DEFAULT_QUEUE_SIZE: u16 = 128;
const MAX_CHAIN_LEN: usize = DEFAULT_QUEUE_SIZE as usize;

/// Guest-memory DMA callbacks used by emulated virtio devices.
pub trait VirtioDmaOps: Send + Sync {
    /// Reads bytes from guest physical memory.
    fn read_from_guest(&self, gpa: GuestPhysAddr, data: &mut [u8]) -> AxResult;

    /// Writes bytes to guest physical memory.
    fn write_to_guest(&self, gpa: GuestPhysAddr, data: &[u8]) -> AxResult;

    /// Injects the device interrupt into the guest.
    fn inject_irq(&self, irq: usize) -> AxResult;
}

/// Callback used by emulated virtio devices to notify an interrupt controller.
pub trait VirtioIrqOps: Send + Sync {
    /// Sets the given interrupt pending for the guest.
    fn set_irq_pending(&self, irq: usize) -> AxResult;
}

#[derive(Clone, Copy, Debug, Default)]
struct QueueState {
    size: u16,
    ready: bool,
    desc: u64,
    driver: u64,
    device: u64,
    last_avail_idx: u16,
}

#[derive(Clone, Copy, Debug)]
struct VirtqDesc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

struct VirtioBlkInner {
    selected_features: u32,
    driver_features_sel: u32,
    driver_features: u64,
    queue_sel: u32,
    queue: QueueState,
    interrupt_status: u32,
    status: u32,
    disk: Vec<u8>,
    dma: Option<Arc<dyn VirtioDmaOps>>,
    irq_ops: Option<Arc<dyn VirtioIrqOps>>,
}

/// Minimal virtio-mmio block device used when passthrough DMA cannot be identity-mapped.
pub struct VirtioBlk {
    base: GuestPhysAddr,
    size: usize,
    irq: usize,
    inner: Mutex<VirtioBlkInner>,
}

impl VirtioBlk {
    /// Creates a virtio block device with an in-memory disk image.
    pub fn new(base: GuestPhysAddr, size: usize, irq: usize, disk: Vec<u8>) -> Self {
        Self {
            base,
            size,
            irq,
            inner: Mutex::new(VirtioBlkInner {
                selected_features: 0,
                driver_features_sel: 0,
                driver_features: 0,
                queue_sel: 0,
                queue: QueueState::default(),
                interrupt_status: 0,
                status: 0,
                disk,
                dma: None,
                irq_ops: None,
            }),
        }
    }

    /// Installs guest-memory and interrupt callbacks.
    pub fn set_dma_ops(&self, dma: Arc<dyn VirtioDmaOps>) {
        self.inner.lock().dma = Some(dma);
    }

    /// Installs interrupt-controller callbacks.
    pub fn set_irq_ops(&self, irq_ops: Arc<dyn VirtioIrqOps>) {
        self.inner.lock().irq_ops = Some(irq_ops);
    }

    /// Replaces the in-memory disk image.
    pub fn load_image(&self, disk: Vec<u8>) {
        self.inner.lock().disk = disk;
    }

    fn features() -> u64 {
        VIRTIO_F_VERSION_1
    }

    fn config_read(&self, offset: usize, width: AccessWidth) -> AxResult<usize> {
        let inner = self.inner.lock();
        let capacity = (inner.disk.len() / SECTOR_SIZE) as u64;
        let mut config = [0_u8; 24];
        config[0..8].copy_from_slice(&capacity.to_le_bytes());
        config[20] = 1; // writeback cache enabled.

        read_le(&config, offset, width)
    }

    fn process_queue(&self, inner: &mut VirtioBlkInner) -> AxResult {
        if inner.queue_sel != 0 || !inner.queue.ready || inner.queue.size == 0 {
            return Ok(());
        }

        let Some(dma) = inner.dma.clone() else {
            return ax_err!(NotFound, "virtio-blk DMA callbacks are not installed");
        };

        let queue_size = inner.queue.size;
        let avail_idx_addr = GuestPhysAddr::from((inner.queue.driver + 2) as usize);
        let avail_idx = read_guest_obj::<u16>(&dma, avail_idx_addr)?;

        while inner.queue.last_avail_idx != avail_idx {
            let ring_slot = inner.queue.last_avail_idx % queue_size;
            let head_addr =
                GuestPhysAddr::from((inner.queue.driver + 4 + ring_slot as u64 * 2) as usize);
            let head = read_guest_obj::<u16>(&dma, head_addr)?;
            trace!(
                "virtio-blk kick: last_avail={} avail={} head={}",
                inner.queue.last_avail_idx, avail_idx, head
            );
            let used_len = self.process_request(inner, &dma, head)?;
            self.write_used(inner, &dma, head, used_len)?;
            inner.queue.last_avail_idx = inner.queue.last_avail_idx.wrapping_add(1);
        }

        inner.interrupt_status |= VIRTIO_MMIO_INT_VRING;
        if let Some(irq_ops) = inner.irq_ops.clone() {
            irq_ops.set_irq_pending(self.irq)
        } else {
            dma.inject_irq(self.irq)
        }
    }

    fn process_request(
        &self,
        inner: &mut VirtioBlkInner,
        dma: &Arc<dyn VirtioDmaOps>,
        head: u16,
    ) -> AxResult<u32> {
        let chain = self.read_desc_chain(inner.queue, dma, head)?;
        if chain.len() < 2 {
            return self
                .write_status(dma, chain.last(), VIRTIO_BLK_S_IOERR)
                .map(|_| 0);
        }

        let mut header = [0_u8; 16];
        dma.read_from_guest(GuestPhysAddr::from(chain[0].addr as usize), &mut header)?;
        let req_type = u32::from_le_bytes(header[0..4].try_into().unwrap());
        let sector = u64::from_le_bytes(header[8..16].try_into().unwrap());
        trace!(
            "virtio-blk request: type={} sector={} descs={}",
            req_type,
            sector,
            chain.len()
        );

        let Some(status_desc) = chain.last().copied() else {
            return Ok(0);
        };

        let data_descs = &chain[1..chain.len() - 1];
        let status = match req_type {
            VIRTIO_BLK_T_IN => self.handle_read(inner, dma, sector, data_descs),
            VIRTIO_BLK_T_OUT => self.handle_write(inner, dma, sector, data_descs),
            VIRTIO_BLK_T_FLUSH => Ok(0),
            _ => {
                warn!("virtio-blk unsupported request type {req_type}");
                Err(ax_err_type!(Unsupported, "unsupported virtio-blk request"))
            }
        };

        match status {
            Ok(bytes) => {
                self.write_status(dma, Some(&status_desc), VIRTIO_BLK_S_OK)?;
                Ok(bytes + 1)
            }
            Err(err) => {
                warn!("virtio-blk request failed: {err:?}");
                let code = if req_type == VIRTIO_BLK_T_IN || req_type == VIRTIO_BLK_T_OUT {
                    VIRTIO_BLK_S_IOERR
                } else {
                    VIRTIO_BLK_S_UNSUPP
                };
                self.write_status(dma, Some(&status_desc), code)?;
                Ok(1)
            }
        }
    }

    fn handle_read(
        &self,
        inner: &VirtioBlkInner,
        dma: &Arc<dyn VirtioDmaOps>,
        sector: u64,
        descs: &[VirtqDesc],
    ) -> AxResult<u32> {
        let mut disk_offset = sector
            .checked_mul(SECTOR_SIZE as u64)
            .ok_or_else(|| ax_err_type!(InvalidInput, "virtio-blk sector overflow"))?
            as usize;
        let mut total = 0_u32;

        for desc in descs {
            if desc.flags & VIRTQ_DESC_F_WRITE == 0 {
                return ax_err!(InvalidInput, "read request data descriptor is not writable");
            }
            let len = desc.len as usize;
            if disk_offset >= inner.disk.len() {
                let zeros = alloc::vec![0; len];
                dma.write_to_guest(GuestPhysAddr::from(desc.addr as usize), &zeros)?;
            } else {
                let available = min(len, inner.disk.len() - disk_offset);
                dma.write_to_guest(
                    GuestPhysAddr::from(desc.addr as usize),
                    &inner.disk[disk_offset..disk_offset + available],
                )?;
                if available < len {
                    let zeros = alloc::vec![0; len - available];
                    dma.write_to_guest(
                        GuestPhysAddr::from(desc.addr as usize + available),
                        &zeros,
                    )?;
                }
            }
            disk_offset = disk_offset.saturating_add(len);
            total = total.saturating_add(desc.len);
        }

        Ok(total)
    }

    fn handle_write(
        &self,
        inner: &mut VirtioBlkInner,
        dma: &Arc<dyn VirtioDmaOps>,
        sector: u64,
        descs: &[VirtqDesc],
    ) -> AxResult<u32> {
        let mut disk_offset = sector
            .checked_mul(SECTOR_SIZE as u64)
            .ok_or_else(|| ax_err_type!(InvalidInput, "virtio-blk sector overflow"))?
            as usize;
        let mut total = 0_u32;

        for desc in descs {
            if desc.flags & VIRTQ_DESC_F_WRITE != 0 {
                return ax_err!(InvalidInput, "write request data descriptor is writable");
            }
            let len = desc.len as usize;
            let end = disk_offset
                .checked_add(len)
                .ok_or_else(|| ax_err_type!(InvalidInput, "virtio-blk write overflow"))?;
            if end > inner.disk.len() {
                return ax_err!(InvalidInput, "virtio-blk write exceeds disk image");
            }
            dma.read_from_guest(
                GuestPhysAddr::from(desc.addr as usize),
                &mut inner.disk[disk_offset..end],
            )?;
            disk_offset = end;
            total = total.saturating_add(desc.len);
        }

        Ok(total)
    }

    fn read_desc_chain(
        &self,
        queue: QueueState,
        dma: &Arc<dyn VirtioDmaOps>,
        head: u16,
    ) -> AxResult<Vec<VirtqDesc>> {
        if head >= queue.size {
            return ax_err!(InvalidInput, "virtio queue head exceeds queue size");
        }

        let mut descs = Vec::new();
        let mut index = head;
        for _ in 0..MAX_CHAIN_LEN {
            let desc = read_desc(
                dma,
                GuestPhysAddr::from((queue.desc + index as u64 * 16) as usize),
            )?;
            descs.push(desc);
            if desc.flags & VIRTQ_DESC_F_NEXT == 0 {
                return Ok(descs);
            }
            index = desc.next;
            if index >= queue.size {
                return ax_err!(InvalidInput, "virtio descriptor next exceeds queue size");
            }
        }

        ax_err!(InvalidInput, "virtio descriptor chain is too long")
    }

    fn write_status(
        &self,
        dma: &Arc<dyn VirtioDmaOps>,
        desc: Option<&VirtqDesc>,
        status: u8,
    ) -> AxResult {
        let Some(desc) = desc else {
            return Ok(());
        };
        if desc.len == 0 || desc.flags & VIRTQ_DESC_F_WRITE == 0 {
            return ax_err!(InvalidInput, "virtio-blk status descriptor is invalid");
        }
        dma.write_to_guest(GuestPhysAddr::from(desc.addr as usize), &[status])
    }

    fn write_used(
        &self,
        inner: &VirtioBlkInner,
        dma: &Arc<dyn VirtioDmaOps>,
        id: u16,
        len: u32,
    ) -> AxResult {
        let used_idx_addr = GuestPhysAddr::from((inner.queue.device + 2) as usize);
        let old_idx = read_guest_obj::<u16>(dma, used_idx_addr)?;
        let slot = old_idx % inner.queue.size;
        trace!(
            "virtio-blk used: old_idx={} new_idx={} id={} len={}",
            old_idx,
            old_idx.wrapping_add(1),
            id,
            len
        );
        let elem_addr = GuestPhysAddr::from((inner.queue.device + 4 + slot as u64 * 8) as usize);
        dma.write_to_guest(elem_addr, &(id as u32).to_le_bytes())?;
        dma.write_to_guest(
            GuestPhysAddr::from(elem_addr.as_usize() + 4),
            &len.to_le_bytes(),
        )?;
        dma.write_to_guest(used_idx_addr, &old_idx.wrapping_add(1).to_le_bytes())
    }
}

impl BaseDeviceOps<GuestPhysAddrRange> for VirtioBlk {
    fn emu_type(&self) -> EmuDeviceType {
        EmuDeviceType::VirtioBlk
    }

    fn address_range(&self) -> GuestPhysAddrRange {
        GuestPhysAddrRange::from_start_size(self.base, self.size)
    }

    fn handle_read(&self, addr: GuestPhysAddr, width: AccessWidth) -> AxResult<usize> {
        let offset = addr.as_usize() - self.base.as_usize();
        if offset >= REG_CONFIG {
            return self.config_read(offset - REG_CONFIG, width);
        }

        if width != AccessWidth::Dword {
            return ax_err!(InvalidInput, "virtio-mmio registers require 32-bit access");
        }

        let inner = self.inner.lock();
        let value = match offset {
            REG_MAGIC_VALUE => VIRTIO_MMIO_MAGIC,
            REG_VERSION => VIRTIO_MMIO_VERSION,
            REG_DEVICE_ID => {
                if inner.status == 0xffff_ffff {
                    0
                } else {
                    VIRTIO_DEVICE_ID_BLOCK
                }
            }
            REG_VENDOR_ID => VIRTIO_VENDOR_ID_AXVISOR,
            REG_DEVICE_FEATURES => (Self::features() >> (inner.selected_features * 32)) as u32,
            REG_QUEUE_NUM_MAX if inner.queue_sel == 0 => DEFAULT_QUEUE_SIZE as u32,
            REG_QUEUE_NUM_MAX => 0,
            REG_QUEUE_NUM => inner.queue.size as u32,
            REG_QUEUE_READY => u32::from(inner.queue.ready),
            REG_INTERRUPT_STATUS => inner.interrupt_status,
            REG_STATUS => inner.status,
            REG_QUEUE_DESC_LOW => inner.queue.desc as u32,
            REG_QUEUE_DESC_HIGH => (inner.queue.desc >> 32) as u32,
            REG_QUEUE_DRIVER_LOW => inner.queue.driver as u32,
            REG_QUEUE_DRIVER_HIGH => (inner.queue.driver >> 32) as u32,
            REG_QUEUE_DEVICE_LOW => inner.queue.device as u32,
            REG_QUEUE_DEVICE_HIGH => (inner.queue.device >> 32) as u32,
            REG_CONFIG_GENERATION => 0,
            _ => 0,
        };
        Ok(value as usize)
    }

    fn handle_write(&self, addr: GuestPhysAddr, width: AccessWidth, val: usize) -> AxResult {
        let offset = addr.as_usize() - self.base.as_usize();
        if offset >= REG_CONFIG {
            return Ok(());
        }

        if width != AccessWidth::Dword {
            return ax_err!(InvalidInput, "virtio-mmio registers require 32-bit access");
        }

        let mut inner = self.inner.lock();
        let val = val as u32;
        match offset {
            REG_DEVICE_FEATURES_SEL => inner.selected_features = val,
            REG_DRIVER_FEATURES => {
                let shift = inner.driver_features_sel * 32;
                let mask = 0xffff_ffff_u64 << shift;
                inner.driver_features = (inner.driver_features & !mask) | ((val as u64) << shift);
            }
            REG_DRIVER_FEATURES_SEL => inner.driver_features_sel = val,
            REG_QUEUE_SEL => inner.queue_sel = val,
            REG_QUEUE_NUM => inner.queue.size = min(val, DEFAULT_QUEUE_SIZE as u32) as u16,
            REG_QUEUE_READY => inner.queue.ready = val != 0,
            REG_QUEUE_NOTIFY => self.process_queue(&mut inner)?,
            REG_INTERRUPT_ACK => inner.interrupt_status &= !val,
            REG_STATUS => {
                inner.status = val;
                if val == 0 {
                    inner.queue = QueueState::default();
                    inner.interrupt_status = 0;
                    inner.driver_features = 0;
                }
            }
            REG_QUEUE_DESC_LOW => inner.queue.desc = (inner.queue.desc & !0xffff_ffff) | val as u64,
            REG_QUEUE_DESC_HIGH => {
                inner.queue.desc = (inner.queue.desc & 0xffff_ffff) | ((val as u64) << 32)
            }
            REG_QUEUE_DRIVER_LOW => {
                inner.queue.driver = (inner.queue.driver & !0xffff_ffff) | val as u64
            }
            REG_QUEUE_DRIVER_HIGH => {
                inner.queue.driver = (inner.queue.driver & 0xffff_ffff) | ((val as u64) << 32)
            }
            REG_QUEUE_DEVICE_LOW => {
                inner.queue.device = (inner.queue.device & !0xffff_ffff) | val as u64
            }
            REG_QUEUE_DEVICE_HIGH => {
                inner.queue.device = (inner.queue.device & 0xffff_ffff) | ((val as u64) << 32)
            }
            _ => {}
        }
        Ok(())
    }
}

fn read_desc(dma: &Arc<dyn VirtioDmaOps>, addr: GuestPhysAddr) -> AxResult<VirtqDesc> {
    let mut bytes = [0_u8; 16];
    dma.read_from_guest(addr, &mut bytes)?;
    Ok(VirtqDesc {
        addr: u64::from_le_bytes(bytes[0..8].try_into().unwrap()),
        len: u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        flags: u16::from_le_bytes(bytes[12..14].try_into().unwrap()),
        next: u16::from_le_bytes(bytes[14..16].try_into().unwrap()),
    })
}

fn read_guest_obj<T: Copy>(dma: &Arc<dyn VirtioDmaOps>, addr: GuestPhysAddr) -> AxResult<T> {
    let mut data = core::mem::MaybeUninit::<T>::uninit();
    let bytes = unsafe {
        core::slice::from_raw_parts_mut(data.as_mut_ptr() as *mut u8, core::mem::size_of::<T>())
    };
    dma.read_from_guest(addr, bytes)?;
    Ok(unsafe { data.assume_init() })
}

fn read_le(buffer: &[u8], offset: usize, width: AccessWidth) -> AxResult<usize> {
    let size = width.size();
    if offset
        .checked_add(size)
        .is_none_or(|end| end > buffer.len())
    {
        return Ok(0);
    }

    let value = match width {
        AccessWidth::Byte => buffer[offset] as u64,
        AccessWidth::Word => {
            u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap()) as u64
        }
        AccessWidth::Dword => {
            u32::from_le_bytes(buffer[offset..offset + 4].try_into().unwrap()) as u64
        }
        AccessWidth::Qword => u64::from_le_bytes(buffer[offset..offset + 8].try_into().unwrap()),
    };
    Ok(value as usize)
}
