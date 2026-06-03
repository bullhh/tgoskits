#![allow(unsafe_op_in_unsafe_fn)]

mod api;
pub mod cache;

use ax_kspin::SpinNoIrq as Mutex;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::task::AsVCpuTask;

const CSR_GSTAT: u16 = 0x50;
const CSR_GINTC: u16 = 0x52;

const GCSR_ESTAT: usize = 0x5;

const GSTAT_PVM: usize = 1 << 1;
const GSTAT_GIDBITS_MASK: usize = 0x3f << 4;
const GSTAT_GIDBITS_SHIFT: usize = 4;
const GSTAT_GID_MASK: usize = 0xff << 16;
const GSTAT_GID_SHIFT: usize = 16;

const GINTC_HWIS_MASK: usize = 0xff;
const GINTC_HWIS_SHIFT: usize = 0;

pub const INT_HWI0: usize = 2;
pub const INT_HWI7: usize = 9;
const INT_IPI: usize = 12;

static INJECT_INT_LOCK: Mutex<()> = Mutex::new(());
static LOONGARCH_INJECT_INTERRUPT_LOGS: AtomicUsize = AtomicUsize::new(0);

#[inline(always)]
unsafe fn csr_read<const CSR_NUM: u16>() -> usize {
    let value: usize;
    core::arch::asm!("csrrd {}, {}", out(reg) value, const CSR_NUM);
    value
}

#[inline(always)]
unsafe fn csr_write<const CSR_NUM: u16>(value: usize) {
    let value = value;
    core::arch::asm!("csrwr {}, {}", inout(reg) value => _, const CSR_NUM);
}

#[inline(always)]
unsafe fn gcsr_read<const GCSR_NUM: usize>() -> usize {
    let value: usize;
    core::arch::asm!("gcsrrd {}, {}", out(reg) value, const GCSR_NUM);
    value
}

#[inline(always)]
unsafe fn gcsr_write<const GCSR_NUM: usize>(value: usize) {
    let value = value;
    core::arch::asm!("gcsrwr {}, {}", inout(reg) value => _, const GCSR_NUM);
}

#[inline(always)]
fn read_gstat() -> usize {
    unsafe { csr_read::<CSR_GSTAT>() }
}

#[inline(always)]
fn read_gintc() -> usize {
    unsafe { csr_read::<CSR_GINTC>() }
}

#[inline(always)]
unsafe fn write_gintc(value: usize) {
    csr_write::<CSR_GINTC>(value);
}

#[inline(always)]
fn read_gcsr_estat() -> usize {
    unsafe { gcsr_read::<GCSR_ESTAT>() }
}

#[inline(always)]
unsafe fn write_gcsr_estat(value: usize) {
    gcsr_write::<GCSR_ESTAT>(value);
}

#[inline(always)]
unsafe fn cpucfg_read(reg: u32) -> u32 {
    let value: u32;
    core::arch::asm!("cpucfg {}, {}", out(reg) value, in(reg) reg);
    value
}

fn has_virtualization_support() -> bool {
    let cpucfg2 = unsafe { cpucfg_read(2) };
    (cpucfg2 & (1 << 10)) != 0
}

fn get_gidbits() -> usize {
    (read_gstat() & GSTAT_GIDBITS_MASK) >> GSTAT_GIDBITS_SHIFT
}

fn max_gid() -> usize {
    let gidbits = get_gidbits();
    if gidbits == 0 { 0 } else { (1 << gidbits) - 1 }
}

fn current_gid() -> usize {
    (read_gstat() & GSTAT_GID_MASK) >> GSTAT_GID_SHIFT
}

fn current_hwis() -> usize {
    (read_gintc() & GINTC_HWIS_MASK) >> GINTC_HWIS_SHIFT
}

unsafe fn pulse_hwi(vector: usize) {
    let hwis_bit = 1 << (vector - INT_HWI0);

    let mut gintc = read_gintc();
    let cleared_hwis = current_hwis() & !hwis_bit;
    gintc &= !GINTC_HWIS_MASK;
    gintc |= (cleared_hwis << GINTC_HWIS_SHIFT) & GINTC_HWIS_MASK;
    write_gintc(gintc);

    let mut gintc = read_gintc();
    gintc &= !GINTC_HWIS_MASK;
    gintc |= ((cleared_hwis | hwis_bit) << GINTC_HWIS_SHIFT) & GINTC_HWIS_MASK;
    write_gintc(gintc);
}

pub fn hardware_check() {
    api::init_platform_irq_injector();

    let gstat = read_gstat();
    info!("CSR.GSTAT = 0x{gstat:x}");

    if has_virtualization_support() {
        info!("LoongArch virtualization extensions supported (CPUCFG.2.LVZ[10]=1)");
    } else {
        warn!("LoongArch virtualization extensions not supported (CPUCFG.2.LVZ[10]=0)");
    }

    if (gstat & GSTAT_PVM) != 0 {
        info!("Next ERTN will enter guest mode (PVM=1)");
    } else {
        info!("Next ERTN will stay in host mode (PVM=0)");
    }

    let gidbits = get_gidbits();
    info!(
        "GIDBITS value: {gidbits} (supports {} GIDs)",
        1usize << gidbits
    );
    info!("Maximum GID value: {}", max_gid());
    info!("Current GID value: {}", current_gid());
}

pub fn init_guest_irq_routes(
    vm_id: usize,
    vcpu_id: usize,
    routes: &[crate::vmm::fdt::LoongArchGuestIrqRoute],
) {
    api::init_guest_irq_routes(vm_id, vcpu_id, routes);
}

pub fn inject_interrupt(vector: usize) {
    if vector > INT_IPI {
        warn!("LoongArch64: invalid interrupt vector {vector}");
        return;
    }

    let _guard = INJECT_INT_LOCK.lock();

    unsafe {
        if (INT_HWI0..=INT_HWI7).contains(&vector) {
            if LOONGARCH_INJECT_INTERRUPT_LOGS.fetch_add(1, Ordering::Relaxed) < 128 {
                debug!(
                    "LoongArch inject HWI: vector={}, gintc_before={:#x}, hwis_before={:#x}",
                    vector,
                    read_gintc(),
                    (read_gintc() & GINTC_HWIS_MASK) >> GINTC_HWIS_SHIFT
                );
            }
            pulse_hwi(vector);
        } else {
            write_gcsr_estat(read_gcsr_estat() | (1usize << vector));
        }
    }
}

pub fn inject_passthrough_interrupt(vm_id: usize, vcpu_id: usize, vector: usize) {
    if LOONGARCH_INJECT_INTERRUPT_LOGS.fetch_add(1, Ordering::Relaxed) < 128 {
        debug!("LoongArch route passthrough IRQ to VM[{vm_id}] VCpu[{vcpu_id}]: vector={vector}");
    }

    let current = std::os::arceos::modules::ax_task::current();
    if let Some(task) = current.try_as_vcpu_task()
        && task.vm().id() == vm_id
        && task.vcpu.id() == vcpu_id
    {
        if let Err(err) = task.vcpu.inject_interrupt(vector) {
            warn!("LoongArch passthrough IRQ inject failed: vector={vector}, err={err:?}");
        }
        return;
    }

    if let Some(()) = crate::vmm::with_vm_and_vcpu(vm_id, vcpu_id, |_, vcpu| {
        if let Err(err) = vcpu.inject_interrupt(vector) {
            warn!("LoongArch passthrough IRQ inject failed: vector={vector}, err={err:?}");
        }
    }) {
        crate::vmm::vcpus::notify_vcpu(vm_id, vcpu_id);
    } else {
        warn!("LoongArch passthrough IRQ target missing: VM[{vm_id}] VCpu[{vcpu_id}]");
    }
}
