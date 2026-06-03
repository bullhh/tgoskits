#[cfg(feature = "hypervisor")]
use core::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};

use ax_plat::irq::{HandlerTable, IpiTarget, IrqHandler, IrqIf};
use loongArch64::{
    iocsr::{iocsr_read_w, iocsr_write_w},
    register::{
        ecfg::{self, LineBasedInterrupt},
        ticlr,
    },
};

use crate::config::devices::{EIOINTC_IRQ, IPI_IRQ, TIMER_IRQ};

// TODO: move these modules to a separate crate
mod eiointc;
mod pch_pic;

/// The maximum number of IRQs.
pub const MAX_IRQ_COUNT: usize = 256;
const IOCSR_IPI_SEND_CPU_SHIFT: u32 = 16;
const IOCSR_IPI_SEND_BLOCKING: u32 = 1 << 31;
#[cfg(feature = "hypervisor")]
const IRQ_ROUTE_NONE: usize = 0;
#[cfg(feature = "hypervisor")]
const IRQ_TARGET_NONE: usize = usize::MAX;
#[cfg(feature = "hypervisor")]
const IRQ_BITSET_WORDS: usize = MAX_IRQ_COUNT / 64;
#[cfg(feature = "hypervisor")]
const IRQ_TARGET_VM_SHIFT: usize = 32;

// [Loongson 3A5000 Manual](https://loongson.github.io/LoongArch-Documentation/Loongson-3A5000-usermanual-EN.html)
// See Section 10.2 for details about IPI registers
const IOCSR_IPI_STATUS: usize = 0x1000;
const IOCSR_IPI_ENABLE: usize = 0x1004;
const IOCSR_IPI_CLEAR: usize = 0x100c;
const IOCSR_IPI_SEND: usize = 0x1040;

fn make_ipi_send_value(cpu_id: usize, vector: u32, blocking: bool) -> u32 {
    let mut value = (cpu_id as u32) << IOCSR_IPI_SEND_CPU_SHIFT | vector;
    if blocking {
        value |= IOCSR_IPI_SEND_BLOCKING;
    }
    value
}

static IRQ_HANDLER_TABLE: HandlerTable<MAX_IRQ_COUNT> = HandlerTable::new();

#[cfg(feature = "hypervisor")]
static VIRTUAL_IRQ_INJECTOR: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
#[cfg(feature = "hypervisor")]
static GUEST_IRQ_ROUTES: [AtomicUsize; MAX_IRQ_COUNT] =
    [const { AtomicUsize::new(IRQ_ROUTE_NONE) }; MAX_IRQ_COUNT];
#[cfg(feature = "hypervisor")]
static GUEST_IRQ_TARGETS: [AtomicUsize; MAX_IRQ_COUNT] =
    [const { AtomicUsize::new(IRQ_TARGET_NONE) }; MAX_IRQ_COUNT];
#[cfg(feature = "hypervisor")]
static GUEST_IRQ_PENDING: [AtomicU64; IRQ_BITSET_WORDS] =
    [const { AtomicU64::new(0) }; IRQ_BITSET_WORDS];
#[cfg(feature = "hypervisor")]
static GUEST_IRQ_DELEGATED: [AtomicU64; IRQ_BITSET_WORDS] =
    [const { AtomicU64::new(0) }; IRQ_BITSET_WORDS];
#[cfg(feature = "hypervisor")]
static GUEST_IRQ_COMPLETED_OBSERVED: [AtomicU64; IRQ_BITSET_WORDS] =
    [const { AtomicU64::new(0) }; IRQ_BITSET_WORDS];
#[cfg(feature = "hypervisor")]
static GUEST_IRQ_INJECT_COUNT: [AtomicUsize; MAX_IRQ_COUNT] =
    [const { AtomicUsize::new(0) }; MAX_IRQ_COUNT];
#[cfg(feature = "hypervisor")]
static PASSTHROUGH_IRQ_LOGS: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "hypervisor")]
static IRQ_ENABLE_LOGS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "hypervisor")]
static IRQ_HANDLE_LOGS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Registers the virtual interrupt injector used by hypervisor builds.
#[cfg(feature = "hypervisor")]
pub fn register_virtual_irq_injector(injector: fn(usize, usize, usize)) {
    VIRTUAL_IRQ_INJECTOR.store(injector as *mut (), Ordering::Release);
    info!("LoongArch platform virtual IRQ injector registered");
}

#[cfg(feature = "hypervisor")]
fn irq_bit(irq: usize) -> Option<(usize, u64)> {
    if irq >= MAX_IRQ_COUNT {
        return None;
    }
    Some((irq / 64, 1u64 << (irq % 64)))
}

#[cfg(feature = "hypervisor")]
fn set_irq_bit(bits: &[AtomicU64; IRQ_BITSET_WORDS], irq: usize) {
    if let Some((word, bit)) = irq_bit(irq) {
        bits[word].fetch_or(bit, Ordering::AcqRel);
    }
}

#[cfg(feature = "hypervisor")]
fn clear_irq_bit(bits: &[AtomicU64; IRQ_BITSET_WORDS], irq: usize) {
    if let Some((word, bit)) = irq_bit(irq) {
        bits[word].fetch_and(!bit, Ordering::AcqRel);
    }
}

#[cfg(feature = "hypervisor")]
fn is_irq_bit_set(bits: &[AtomicU64; IRQ_BITSET_WORDS], irq: usize) -> bool {
    irq_bit(irq)
        .map(|(word, bit)| (bits[word].load(Ordering::Acquire) & bit) != 0)
        .unwrap_or(false)
}

#[cfg(feature = "hypervisor")]
fn encode_guest_vector(vector: usize) -> usize {
    vector + 1
}

#[cfg(feature = "hypervisor")]
fn decode_guest_vector(encoded: usize) -> Option<usize> {
    if encoded == IRQ_ROUTE_NONE {
        None
    } else {
        Some(encoded - 1)
    }
}

#[cfg(feature = "hypervisor")]
fn encode_guest_target(vm_id: usize, vcpu_id: usize) -> usize {
    (vm_id << IRQ_TARGET_VM_SHIFT) | vcpu_id
}

#[cfg(feature = "hypervisor")]
fn decode_guest_target(encoded: usize) -> Option<(usize, usize)> {
    if encoded == IRQ_TARGET_NONE {
        None
    } else {
        Some((
            encoded >> IRQ_TARGET_VM_SHIFT,
            encoded & ((1usize << IRQ_TARGET_VM_SHIFT) - 1),
        ))
    }
}

#[cfg(feature = "hypervisor")]
fn guest_route(physical_irq: usize) -> Option<(usize, usize, usize)> {
    if physical_irq >= MAX_IRQ_COUNT {
        return None;
    }
    let guest_vector = decode_guest_vector(GUEST_IRQ_ROUTES[physical_irq].load(Ordering::Acquire))?;
    let (vm_id, vcpu_id) =
        decode_guest_target(GUEST_IRQ_TARGETS[physical_irq].load(Ordering::Acquire))?;
    Some((vm_id, vcpu_id, guest_vector))
}

#[cfg(feature = "hypervisor")]
fn eiointc_irq_is_pending(eio_isr: u64, physical_irq: usize) -> bool {
    (eio_isr & (1u64 << (physical_irq % 64))) != 0
}

/// Routes one physical EIOINTC/PCH-PIC IRQ to a guest CPU interrupt vector.
///
/// The physical IRQ remains owned by the guest: the host may read EIOINTC ISR to
/// discover the pending source, but it must not complete the IRQ. The guest sees
/// the configured CPU vector and performs the real controller claim/complete
/// through its passthrough interrupt-controller MMIO.
#[cfg(feature = "hypervisor")]
pub fn register_guest_irq_route(
    physical_irq: usize,
    vm_id: usize,
    vcpu_id: usize,
    guest_vector: usize,
) {
    if physical_irq >= MAX_IRQ_COUNT {
        warn!("LoongArch guest IRQ route ignored: physical IRQ {physical_irq} out of range");
        return;
    }

    GUEST_IRQ_ROUTES[physical_irq].store(encode_guest_vector(guest_vector), Ordering::Release);
    GUEST_IRQ_TARGETS[physical_irq].store(encode_guest_target(vm_id, vcpu_id), Ordering::Release);
    eiointc::enable_irq(physical_irq);
    pch_pic::enable_irq(physical_irq);

    let (eio_enable, eio_bounce, eio_isr) = eiointc::debug_snapshot(physical_irq);
    let (pic_mask, pic_htmsi, pic_edge, pic_pol, pic_htv) = pch_pic::debug_snapshot(physical_irq);
    debug!(
        "LoongArch guest IRQ route: physical_irq={}, target=VM[{}] VCpu[{}], guest_vector={}, \
         eio_enable={:#x}, eio_bounce={:#x}, eio_isr={:#x}, pch_mask={:#x}, pch_htmsi={:#x}, \
         pch_edge={:#x}, pch_pol={:#x}, pch_htvec={:#x}",
        physical_irq,
        vm_id,
        vcpu_id,
        guest_vector,
        eio_enable,
        eio_bounce,
        eio_isr,
        pic_mask,
        pic_htmsi,
        pic_edge,
        pic_pol,
        pic_htv
    );
}

/// Logs the currently registered guest-owned IRQ routes and their runtime state.
#[cfg(feature = "hypervisor")]
pub fn log_guest_irq_routes(reason: &str) {
    let mut route_count = 0usize;
    for (physical_irq, inject_count) in GUEST_IRQ_INJECT_COUNT.iter().enumerate() {
        let Some((vm_id, vcpu_id, guest_vector)) = guest_route(physical_irq) else {
            continue;
        };
        route_count += 1;
        let pending = is_irq_bit_set(&GUEST_IRQ_PENDING, physical_irq);
        let delegated = is_irq_bit_set(&GUEST_IRQ_DELEGATED, physical_irq);
        let (eio_enable, eio_bounce, eio_isr) = eiointc::debug_snapshot(physical_irq);
        let controller_pending = eiointc_irq_is_pending(eio_isr, physical_irq);
        if delegated && !controller_pending {
            set_irq_bit(&GUEST_IRQ_COMPLETED_OBSERVED, physical_irq);
        }
        let completed_observed = is_irq_bit_set(&GUEST_IRQ_COMPLETED_OBSERVED, physical_irq);
        let inject_count = inject_count.load(Ordering::Acquire);
        let (pic_mask, pic_htmsi, pic_edge, pic_pol, pic_htv) =
            pch_pic::debug_snapshot(physical_irq);
        debug!(
            "  physical_irq={}, target=VM[{}] VCpu[{}], guest_vector={}, pending={}, \
             delegated={}, completed_observed={}, controller_pending={}, inject_count={}, \
             eio_enable={:#x}, eio_bounce={:#x}, eio_isr={:#x}, pch_mask={:#x}, pch_htmsi={:#x}, \
             pch_edge={:#x}, pch_pol={:#x}, pch_htvec={:#x}",
            physical_irq,
            vm_id,
            vcpu_id,
            guest_vector,
            pending,
            delegated,
            completed_observed,
            controller_pending,
            inject_count,
            eio_enable,
            eio_bounce,
            eio_isr,
            pic_mask,
            pic_htmsi,
            pic_edge,
            pic_pol,
            pic_htv
        );
    }
    info!("LoongArch guest IRQ route snapshot: {reason}, routes={route_count}");
}

pub(crate) fn init() {
    eiointc::init();
    pch_pic::init();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IrqType {
    Timer,
    Ipi,
    Io,
    Ex(usize),
}

impl IrqType {
    fn new(irq: usize) -> Self {
        match irq {
            TIMER_IRQ => Self::Timer,
            IPI_IRQ => Self::Ipi,
            EIOINTC_IRQ => Self::Io,
            n => Self::Ex(n),
        }
    }

    fn as_usize(&self) -> usize {
        match self {
            IrqType::Timer => TIMER_IRQ,
            IrqType::Ipi => IPI_IRQ,
            IrqType::Io => EIOINTC_IRQ,
            IrqType::Ex(n) => *n,
        }
    }

    fn as_line(&self) -> Option<LineBasedInterrupt> {
        match self {
            IrqType::Timer => Some(LineBasedInterrupt::TIMER),
            IrqType::Ipi => Some(LineBasedInterrupt::IPI),
            IrqType::Io => LineBasedInterrupt::from_bits(1 << EIOINTC_IRQ),
            _ => None,
        }
    }
}

struct IrqIfImpl;

#[impl_plat_interface]
impl IrqIf for IrqIfImpl {
    /// Enables or disables the given IRQ.
    fn set_enable(irq: usize, enabled: bool) {
        let irq = IrqType::new(irq);

        match irq {
            IrqType::Ipi => {
                let value = if enabled { u32::MAX } else { 0 };
                iocsr_write_w(IOCSR_IPI_ENABLE, value);
            }
            IrqType::Ex(irq) => {
                if enabled {
                    eiointc::enable_irq(irq);
                    pch_pic::enable_irq(irq);
                } else {
                    eiointc::disable_irq(irq);
                    pch_pic::disable_irq(irq);
                }
                #[cfg(feature = "hypervisor")]
                if IRQ_ENABLE_LOGS.fetch_add(1, Ordering::Relaxed) < 64 {
                    let (eio_enable, eio_bounce, eio_isr) = eiointc::debug_snapshot(irq);
                    let (pic_mask, pic_htmsi, pic_edge, pic_pol, pic_htv) =
                        pch_pic::debug_snapshot(irq);
                    debug!(
                        "LoongArch IRQ set_enable: irq={}, enabled={}, eio_enable={:#x}, \
                         eio_bounce={:#x}, eio_isr={:#x}, pch_mask={:#x}, pch_htmsi={:#x}, \
                         pch_edge={:#x}, pch_pol={:#x}, pch_htvec={:#x}",
                        irq,
                        enabled,
                        eio_enable,
                        eio_bounce,
                        eio_isr,
                        pic_mask,
                        pic_htmsi,
                        pic_edge,
                        pic_pol,
                        pic_htv
                    );
                }
            }
            _ => {}
        }

        if let Some(line) = irq.as_line() {
            let old_value = ecfg::read().lie();
            let new_value = match enabled {
                true => old_value | line,
                false => old_value & !line,
            };
            ecfg::set_lie(new_value);
        }
    }

    /// Registers an IRQ handler for the given IRQ.
    fn register(irq: usize, handler: IrqHandler) -> bool {
        if IRQ_HANDLER_TABLE.register_handler(irq, handler) {
            Self::set_enable(irq, true);
            return true;
        }
        warn!("register handler for IRQ {} failed", irq);
        false
    }

    /// Unregisters the IRQ handler for the given IRQ.
    ///
    /// It also disables the IRQ if the unregistration succeeds. It returns the
    /// existing handler if it is registered, `None` otherwise.
    fn unregister(irq: usize) -> Option<IrqHandler> {
        IRQ_HANDLER_TABLE
            .unregister_handler(irq)
            .inspect(|_| Self::set_enable(irq, false))
    }

    /// Handles the IRQ.
    ///
    /// It is called by the common interrupt handler. It should look up in the
    /// IRQ handler table and calls the corresponding handler. If necessary, it
    /// also acknowledges the interrupt controller after handling.
    fn handle(irq: usize) -> Option<usize> {
        let mut irq = IrqType::new(irq);

        #[cfg(feature = "hypervisor")]
        if !matches!(irq, IrqType::Timer) && IRQ_HANDLE_LOGS.fetch_add(1, Ordering::Relaxed) < 128 {
            let injector = VIRTUAL_IRQ_INJECTOR.load(Ordering::Acquire);
            let (eio_enable, eio_bounce, eio_isr) = eiointc::debug_snapshot(EIOINTC_IRQ);
            let irq16 = pch_pic::debug_snapshot(16);
            let irq17 = pch_pic::debug_snapshot(17);
            let irq18 = pch_pic::debug_snapshot(18);
            let irq19 = pch_pic::debug_snapshot(19);
            debug!(
                "LoongArch IRQ handle entry: irq={:?}, injector_registered={}, eio_enable={:#x}, \
                 eio_bounce={:#x}, eio_isr={:#x}, pch16={:?}, pch17={:?}, pch18={:?}, pch19={:?}",
                irq,
                !injector.is_null(),
                eio_enable,
                eio_bounce,
                eio_isr,
                irq16,
                irq17,
                irq18,
                irq19
            );
        }

        if matches!(irq, IrqType::Io) {
            let Some(ex_irq) = eiointc::claim_irq() else {
                debug!("Spurious external IRQ");
                return None;
            };

            #[cfg(feature = "hypervisor")]
            {
                if let Some((vm_id, vcpu_id, guest_vector)) = guest_route(ex_irq) {
                    set_irq_bit(&GUEST_IRQ_PENDING, ex_irq);
                    set_irq_bit(&GUEST_IRQ_DELEGATED, ex_irq);
                    clear_irq_bit(&GUEST_IRQ_COMPLETED_OBSERVED, ex_irq);

                    let injector = VIRTUAL_IRQ_INJECTOR.load(Ordering::Acquire);
                    if injector.is_null() {
                        warn!(
                            "LoongArch guest-owned IRQ {ex_irq} has no virtual IRQ injector; \
                             leaving it pending for guest"
                        );
                        return Some(ex_irq);
                    }

                    if PASSTHROUGH_IRQ_LOGS.fetch_add(1, Ordering::Relaxed) < 32 {
                        debug!(
                            "LoongArch route physical IRQ {ex_irq} to VM[{vm_id}] VCpu[{vcpu_id}] \
                             guest vector {guest_vector}"
                        );
                    }
                    GUEST_IRQ_INJECT_COUNT[ex_irq].fetch_add(1, Ordering::AcqRel);
                    // SAFETY: The injector is registered through
                    // register_virtual_irq_injector as a valid function pointer.
                    unsafe {
                        core::mem::transmute::<*mut (), fn(usize, usize, usize)>(injector)(
                            vm_id,
                            vcpu_id,
                            guest_vector,
                        );
                    }
                    clear_irq_bit(&GUEST_IRQ_PENDING, ex_irq);
                    return Some(ex_irq);
                }
            }

            irq = IrqType::Ex(ex_irq);
        }

        trace!("IRQ {irq:?}");

        if let IrqType::Ipi = irq {
            let mut status = iocsr_read_w(IOCSR_IPI_STATUS);
            if status != 0 {
                iocsr_write_w(IOCSR_IPI_CLEAR, status);
                trace!("IPI status = {:#x}", status);

                while status != 0 {
                    let vector = status.trailing_zeros() as usize;
                    status &= !(1 << vector);
                    if !IRQ_HANDLER_TABLE.handle(irq.as_usize()) {
                        warn!("Unhandled IRQ {irq:?}");
                    }
                }
            }
        } else if let IrqType::Ex(ex_irq) = irq {
            #[cfg(feature = "hypervisor")]
            {
                trace!("Leaving passthrough external IRQ {ex_irq} to guest interrupt controller");
            }

            #[cfg(not(feature = "hypervisor"))]
            {
                if !IRQ_HANDLER_TABLE.handle(ex_irq) {
                    debug!("Unhandled IRQ {irq:?}");
                }
            }
        } else {
            if !IRQ_HANDLER_TABLE.handle(irq.as_usize()) {
                debug!("Unhandled IRQ {irq:?}");
            }
        }

        match irq {
            IrqType::Timer => {
                ticlr::clear_timer_interrupt();
            }
            IrqType::Ex(_irq) => {
                eiointc::complete_irq(_irq);
            }
            _ => {}
        }

        Some(irq.as_usize())
    }

    /// Sends an inter-processor interrupt (IPI) to the specified target CPU or all CPUs.
    ///
    /// Runtime IPIs are sent NON-blocking (`IOCSR_IPI_SEND_BLOCKING` unset). The
    /// blocking variant stalls the issuing CPU until the target clears its
    /// `IOCSR_IPI_STATUS`; under a high-rate IPI burst the sender can block while
    /// the target is mid-handler (IRQs disabled) — or while the sender itself holds
    /// an IRQ-disabling lock — which deadlocks (the arceos-ipi SMP test hung 6h on
    /// loongarch). Linux/riscv/x86 likewise fire runtime IPIs non-blocking; the
    /// blocking form is reserved for the secondary-CPU boot mailbox (see `mp.rs`).
    fn send_ipi(_irq_num: usize, target: IpiTarget) {
        match target {
            IpiTarget::Current { cpu_id } => {
                iocsr_write_w(IOCSR_IPI_SEND, make_ipi_send_value(cpu_id, 0, false));
            }
            IpiTarget::Other { cpu_id } => {
                iocsr_write_w(IOCSR_IPI_SEND, make_ipi_send_value(cpu_id, 0, false));
            }
            IpiTarget::AllExceptCurrent { cpu_id, cpu_num } => {
                for i in 0..cpu_num {
                    if i != cpu_id {
                        iocsr_write_w(IOCSR_IPI_SEND, make_ipi_send_value(i, 0, false));
                    }
                }
            }
        }
    }
}
