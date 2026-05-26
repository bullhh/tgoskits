use ax_errno::AxResult;
use axaddrspace::{GuestPhysAddr, GuestPhysAddrRange, device::AccessWidth};
use axdevice_base::{BaseDeviceOps, EmuDeviceType};

const PL031_DR: usize = 0x000;
const PL031_MR: usize = 0x004;
const PL031_LR: usize = 0x008;
const PL031_CR: usize = 0x00c;
const PL031_IMSC: usize = 0x010;
const PL031_RIS: usize = 0x014;
const PL031_MIS: usize = 0x018;
const PL031_ICR: usize = 0x01c;
const PL031_PERIPH_ID0: usize = 0xfe0;
const PL031_PERIPH_ID1: usize = 0xfe4;
const PL031_PERIPH_ID2: usize = 0xfe8;
const PL031_PERIPH_ID3: usize = 0xfec;
const PL031_PCELL_ID0: usize = 0xff0;
const PL031_PCELL_ID1: usize = 0xff4;
const PL031_PCELL_ID2: usize = 0xff8;
const PL031_PCELL_ID3: usize = 0xffc;

/// Minimal ARM PL031-compatible RTC MMIO device.
pub struct Pl031 {
    base: GuestPhysAddr,
    size: usize,
    epoch_seconds: spin::Mutex<u32>,
    control: spin::Mutex<u32>,
    interrupt_mask: spin::Mutex<u32>,
    raw_interrupt: spin::Mutex<u32>,
    match_value: spin::Mutex<u32>,
}

impl Pl031 {
    /// Creates a PL031 RTC instance.
    pub fn new(base: GuestPhysAddr, size: usize) -> Self {
        Self {
            base,
            size,
            epoch_seconds: spin::Mutex::new(1_704_067_200),
            control: spin::Mutex::new(1),
            interrupt_mask: spin::Mutex::new(0),
            raw_interrupt: spin::Mutex::new(0),
            match_value: spin::Mutex::new(0),
        }
    }

    fn read_reg(&self, offset: usize) -> u32 {
        match offset {
            PL031_DR => *self.epoch_seconds.lock(),
            PL031_MR => *self.match_value.lock(),
            PL031_LR => *self.epoch_seconds.lock(),
            PL031_CR => *self.control.lock(),
            PL031_IMSC => *self.interrupt_mask.lock(),
            PL031_RIS => *self.raw_interrupt.lock(),
            PL031_MIS => *self.raw_interrupt.lock() & *self.interrupt_mask.lock(),
            PL031_ICR => 0,
            PL031_PERIPH_ID0 => 0x31,
            PL031_PERIPH_ID1 => 0x10,
            PL031_PERIPH_ID2 => 0x14,
            PL031_PERIPH_ID3 => 0x00,
            PL031_PCELL_ID0 => 0x0d,
            PL031_PCELL_ID1 => 0xf0,
            PL031_PCELL_ID2 => 0x05,
            PL031_PCELL_ID3 => 0xb1,
            _ => 0,
        }
    }

    fn write_reg(&self, offset: usize, value: u32) {
        match offset {
            PL031_MR => *self.match_value.lock() = value,
            PL031_LR => *self.epoch_seconds.lock() = value,
            PL031_CR => *self.control.lock() = value & 1,
            PL031_IMSC => *self.interrupt_mask.lock() = value & 1,
            PL031_ICR => *self.raw_interrupt.lock() &= !(value & 1),
            _ => {}
        }
    }
}

impl BaseDeviceOps<GuestPhysAddrRange> for Pl031 {
    fn emu_type(&self) -> EmuDeviceType {
        EmuDeviceType::ArmPl031Rtc
    }

    fn address_range(&self) -> GuestPhysAddrRange {
        GuestPhysAddrRange::from_start_size(self.base, self.size)
    }

    fn handle_read(&self, addr: GuestPhysAddr, width: AccessWidth) -> AxResult<usize> {
        let offset = addr.as_usize() - self.base.as_usize();
        let value = self.read_reg(offset & !0x3).to_le_bytes();
        Ok(match width {
            AccessWidth::Byte => value[offset & 0x3] as usize,
            AccessWidth::Word => {
                u16::from_le_bytes(value[offset & 0x2..][..2].try_into().unwrap()) as usize
            }
            AccessWidth::Dword | AccessWidth::Qword => u32::from_le_bytes(value) as usize,
        })
    }

    fn handle_write(&self, addr: GuestPhysAddr, width: AccessWidth, val: usize) -> AxResult {
        let offset = addr.as_usize() - self.base.as_usize();
        if matches!(width, AccessWidth::Dword | AccessWidth::Qword) {
            self.write_reg(offset & !0x3, val as u32);
        }
        Ok(())
    }
}
