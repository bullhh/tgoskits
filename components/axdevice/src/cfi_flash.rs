use alloc::{vec, vec::Vec};

use ax_errno::AxResult;
use axaddrspace::{GuestPhysAddr, GuestPhysAddrRange, device::AccessWidth};
use axdevice_base::{BaseDeviceOps, EmuDeviceType};
use spin::Mutex;

const STATUS_READY: u8 = 0x80;
const INTERLEAVE: usize = 2;
const QUERY_Q: usize = 0x10;
const QUERY_R: usize = 0x11;
const QUERY_Y: usize = 0x12;
const QUERY_DEVICE_SIZE: usize = 0x27;
const QUERY_BUFFER_SIZE_LO: usize = 0x2a;
const QUERY_BUFFER_SIZE_HI: usize = 0x2b;
const QUERY_BLOCK_SIZE_LO: usize = 0x2f;
const QUERY_BLOCK_SIZE_HI: usize = 0x30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlashMode {
    ReadArray,
    Query,
    Status,
    Program,
    EraseSetup,
    BufferedWriteSetup,
    BufferedWriteData { remaining: usize },
    BufferedWriteConfirm,
}

struct FlashState {
    mode: FlashMode,
    data: Vec<u8>,
}

/// Minimal CFI NOR flash model for QEMU virt UEFI variable storage.
pub struct CfiFlash {
    base: GuestPhysAddr,
    size: usize,
    block_size: usize,
    state: Mutex<FlashState>,
}

impl CfiFlash {
    /// Creates a flash bank initialized to the erased state.
    pub fn new(base: GuestPhysAddr, size: usize, block_size: usize) -> Self {
        Self {
            base,
            size,
            block_size,
            state: Mutex::new(FlashState {
                mode: FlashMode::ReadArray,
                data: vec![0xff; size],
            }),
        }
    }

    /// Initializes the flash array from an existing pflash image.
    pub fn load_image(&self, image: &[u8]) {
        let mut state = self.state.lock();
        let copy_len = core::cmp::min(image.len(), state.data.len());
        state.data.fill(0xff);
        state.data[..copy_len].copy_from_slice(&image[..copy_len]);
        state.mode = FlashMode::ReadArray;
    }
}

impl BaseDeviceOps<GuestPhysAddrRange> for CfiFlash {
    fn emu_type(&self) -> EmuDeviceType {
        EmuDeviceType::CfiFlash
    }

    fn address_range(&self) -> GuestPhysAddrRange {
        GuestPhysAddrRange::from_start_size(self.base, self.size)
    }

    fn handle_read(&self, addr: GuestPhysAddr, width: AccessWidth) -> AxResult<usize> {
        let offset = addr.as_usize() - self.base.as_usize();
        let state = self.state.lock();
        let value = match state.mode {
            FlashMode::Query => read_query(offset, width, self.size, self.block_size),
            FlashMode::Status | FlashMode::BufferedWriteSetup => {
                repeat_device_word(STATUS_READY as u16, width)
            }
            _ => read_bytes(&state.data, offset, width),
        };

        Ok(value)
    }

    fn handle_write(&self, addr: GuestPhysAddr, width: AccessWidth, val: usize) -> AxResult {
        let offset = addr.as_usize() - self.base.as_usize();
        let mut state = self.state.lock();
        let command = cfi_command(val);

        match state.mode {
            FlashMode::Program => {
                program_bytes(&mut state.data, offset, width, val);
                state.mode = FlashMode::Status;
            }
            FlashMode::EraseSetup if command == 0xd0 => {
                erase_block(&mut state.data, offset, self.block_size);
                state.mode = FlashMode::Status;
            }
            FlashMode::EraseSetup => {
                state.mode = command_mode(command);
            }
            FlashMode::BufferedWriteSetup => {
                if command == 0xe8 {
                    state.mode = FlashMode::BufferedWriteSetup;
                } else {
                    state.mode = FlashMode::BufferedWriteData {
                        remaining: command as usize + 1,
                    };
                }
            }
            FlashMode::BufferedWriteData { remaining } => {
                program_bytes(&mut state.data, offset, width, val);
                state.mode = if remaining <= 1 {
                    FlashMode::BufferedWriteConfirm
                } else {
                    FlashMode::BufferedWriteData {
                        remaining: remaining - 1,
                    }
                };
            }
            FlashMode::BufferedWriteConfirm => {
                state.mode = if command == 0xd0 {
                    FlashMode::Status
                } else {
                    command_mode(command)
                };
            }
            _ => {
                state.mode = command_mode(command);
            }
        }

        Ok(())
    }
}

fn command_mode(command: u8) -> FlashMode {
    match command {
        0x10 | 0x40 => FlashMode::Program,
        0x20 => FlashMode::EraseSetup,
        0x50 => FlashMode::ReadArray,
        0x70 => FlashMode::Status,
        0x90 | 0x98 => FlashMode::Query,
        0xe8 => FlashMode::BufferedWriteSetup,
        0xff => FlashMode::ReadArray,
        _ => FlashMode::ReadArray,
    }
}

fn cfi_command(value: usize) -> u8 {
    (value & 0xff) as u8
}

fn read_bytes(data: &[u8], offset: usize, width: AccessWidth) -> usize {
    let mut value = 0usize;
    for i in 0..width.size() {
        let byte = data.get(offset + i).copied().unwrap_or(0xff);
        value |= (byte as usize) << (i * 8);
    }
    value
}

fn repeat_device_word(word: u16, width: AccessWidth) -> usize {
    let mut value = 0usize;
    for i in 0..(width.size() / 2) {
        value |= (word as usize) << (i * 16);
    }
    value
}

fn read_query(offset: usize, width: AccessWidth, size: usize, block_size: usize) -> usize {
    let mut value = 0usize;
    for i in 0..(width.size() / 2) {
        let query_offset = offset / INTERLEAVE + i;
        value |= (query_byte(query_offset, size / INTERLEAVE, block_size / INTERLEAVE) as usize)
            << (i * 16);
    }
    value
}

fn query_byte(offset: usize, size: usize, block_size: usize) -> u8 {
    match offset {
        QUERY_Q => b'Q',
        QUERY_R => b'R',
        QUERY_Y => b'Y',
        QUERY_DEVICE_SIZE => size.trailing_zeros() as u8,
        QUERY_BUFFER_SIZE_LO => 0x05,
        QUERY_BUFFER_SIZE_HI => 0x00,
        QUERY_BLOCK_SIZE_LO => ((block_size / 256) & 0xff) as u8,
        QUERY_BLOCK_SIZE_HI => (((block_size / 256) >> 8) & 0xff) as u8,
        _ => 0,
    }
}

fn program_bytes(data: &mut [u8], offset: usize, width: AccessWidth, value: usize) {
    for i in 0..width.size() {
        if let Some(byte) = data.get_mut(offset + i) {
            *byte &= ((value >> (i * 8)) & 0xff) as u8;
        }
    }
}

fn erase_block(data: &mut [u8], offset: usize, block_size: usize) {
    let start = offset / block_size * block_size;
    let end = core::cmp::min(start + block_size, data.len());
    data[start..end].fill(0xff);
}
