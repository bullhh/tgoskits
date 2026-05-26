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

extern crate alloc;

use alloc::boxed::Box;
use core::time::Duration;

use aarch64_cpu::registers::{CNTPCT_EL0, Readable};
use aarch64_sysreg::SystemRegType;
use ax_errno::AxResult;
use axaddrspace::device::{AccessWidth, DeviceAddrRange, SysRegAddr, SysRegAddrRange};
use axdevice_base::{BaseDeviceOps, EmuDeviceType};
use axvisor_api::time::{current_time_nanos, register_timer, ticks_to_nanos};

const ARM_GUEST_VIRTUAL_TIMER_IRQ: u8 = 27;
const TIMER_CTL_ENABLE: usize = 1;
const TIMER_CTL_IMASK: usize = 1 << 1;

fn register_guest_timer(delta_ticks: u64) {
    let now = current_time_nanos();
    let deadline = now + ticks_to_nanos(delta_ticks);
    register_timer(
        Duration::from_nanos(deadline),
        Box::new(|_| {
            crate::api_reexp::hardware_inject_virtual_interrupt(ARM_GUEST_VIRTUAL_TIMER_IRQ);
        }),
    );
}

/// System register emulation for CNTV_TVAL_EL0.
#[derive(Default)]
pub struct SysCntvTvalEl0;

impl SysCntvTvalEl0 {
    /// Creates a new CNTV_TVAL_EL0 register emulator.
    pub fn new() -> Self {
        Self
    }
}

impl BaseDeviceOps<SysRegAddrRange> for SysCntvTvalEl0 {
    fn emu_type(&self) -> EmuDeviceType {
        EmuDeviceType::Console
    }

    fn address_range(&self) -> SysRegAddrRange {
        SysRegAddrRange {
            start: SysRegAddr::new(SystemRegType::CNTV_TVAL_EL0 as usize),
            end: SysRegAddr::new(SystemRegType::CNTV_TVAL_EL0 as usize),
        }
    }

    fn handle_read(
        &self,
        _addr: <SysRegAddrRange as DeviceAddrRange>::Addr,
        _width: AccessWidth,
    ) -> AxResult<usize> {
        Ok(0)
    }

    fn handle_write(
        &self,
        _addr: <SysRegAddrRange as DeviceAddrRange>::Addr,
        _width: AccessWidth,
        val: usize,
    ) -> AxResult {
        register_guest_timer(val as u32 as u64);
        Ok(())
    }
}

/// System register emulation for CNTV_CVAL_EL0.
#[derive(Default)]
pub struct SysCntvCvalEl0;

impl SysCntvCvalEl0 {
    /// Creates a new CNTV_CVAL_EL0 register emulator.
    pub fn new() -> Self {
        Self
    }
}

impl BaseDeviceOps<SysRegAddrRange> for SysCntvCvalEl0 {
    fn emu_type(&self) -> EmuDeviceType {
        EmuDeviceType::Console
    }

    fn address_range(&self) -> SysRegAddrRange {
        SysRegAddrRange {
            start: SysRegAddr::new(SystemRegType::CNTV_CVAL_EL0 as usize),
            end: SysRegAddr::new(SystemRegType::CNTV_CVAL_EL0 as usize),
        }
    }

    fn handle_read(
        &self,
        _addr: <SysRegAddrRange as DeviceAddrRange>::Addr,
        _width: AccessWidth,
    ) -> AxResult<usize> {
        Ok(0)
    }

    fn handle_write(
        &self,
        _addr: <SysRegAddrRange as DeviceAddrRange>::Addr,
        _width: AccessWidth,
        val: usize,
    ) -> AxResult {
        let now = CNTPCT_EL0.get();
        register_guest_timer((val as u64).saturating_sub(now));
        Ok(())
    }
}

/// System register emulation for CNTV_CTL_EL0.
#[derive(Default)]
pub struct SysCntvCtlEl0;

impl SysCntvCtlEl0 {
    /// Creates a new CNTV_CTL_EL0 register emulator.
    pub fn new() -> Self {
        Self
    }
}

impl BaseDeviceOps<SysRegAddrRange> for SysCntvCtlEl0 {
    fn emu_type(&self) -> EmuDeviceType {
        EmuDeviceType::Console
    }

    fn address_range(&self) -> SysRegAddrRange {
        SysRegAddrRange {
            start: SysRegAddr::new(SystemRegType::CNTV_CTL_EL0 as usize),
            end: SysRegAddr::new(SystemRegType::CNTV_CTL_EL0 as usize),
        }
    }

    fn handle_read(
        &self,
        _addr: <SysRegAddrRange as DeviceAddrRange>::Addr,
        _width: AccessWidth,
    ) -> AxResult<usize> {
        Ok(0)
    }

    fn handle_write(
        &self,
        _addr: <SysRegAddrRange as DeviceAddrRange>::Addr,
        _width: AccessWidth,
        val: usize,
    ) -> AxResult {
        if val & (TIMER_CTL_ENABLE | TIMER_CTL_IMASK) == TIMER_CTL_ENABLE {
            register_guest_timer(0);
        }
        Ok(())
    }
}
