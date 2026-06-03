use core::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use ax_errno::AxResult;
use axaddrspace::{GuestPhysAddr, MappingFlags};
use axvcpu::AxVCpuExitReason;
use axvisor_api::{
    time::{cancel_timer, current_time_nanos, register_timer, ticks_to_nanos},
    vmm::{self, VCpuId, VMId},
};

use crate::context_frame::LoongArchContextFrame;

const ECODE_HVC: usize = 0x17;
const ECODE_GSPR: usize = 0x16;
const ECODE_PIL: usize = 0x1;
const ECODE_PIS: usize = 0x2;
const ECODE_PIF: usize = 0x3;
const ECODE_PME: usize = 0x4;
const ECODE_PNR: usize = 0x5;
const ECODE_PNX: usize = 0x6;
const ECODE_PPI: usize = 0x7;
const ECODE_ADE: usize = 0x8;
const ECODE_ALE: usize = 0x9;
const ECODE_BCE: usize = 0xa;
const ECODE_SYS: usize = 0xb;
const ECODE_BP: usize = 0xc;
const ECODE_INE: usize = 0xd;
const ECODE_IPE: usize = 0xe;
const ECODE_FPDIS: usize = 0xf;
const ECODE_LSXDIS: usize = 0x10;
const ECODE_LASXDIS: usize = 0x11;
const ECODE_FPE: usize = 0x12;
const ECODE_WATCH: usize = 0x13;
const ECODE_BTDIS: usize = 0x14;
const ECODE_BTE: usize = 0x15;
const CPUCFG2_LSX: usize = 1 << 6;
const CPUCFG2_LASX: usize = 1 << 7;
const CPUCFG2_CRYPTO: usize = 1 << 9;
const LOCAL_INTERRUPT_MASK: usize = (1 << 13) - 1;
const INT_HWI0: usize = 2;
const INT_HWI7: usize = 9;
const INT_TIMER: usize = 11;
const INT_IPI: usize = 12;
const TIMER_BIT: usize = 1 << INT_TIMER;
const IPI_BIT: usize = 1 << INT_IPI;
const HWI_MASK: usize = ((1 << (INT_HWI7 + 1)) - 1) & !((1 << INT_HWI0) - 1);
const CSR_CRMD: usize = 0x0;
const CSR_CRMD_PLV_MASK: usize = 0b11;
const CSR_CRMD_IE: usize = 1 << 2;
const CSR_CRMD_DA: usize = 1 << 3;
const CSR_CRMD_PG: usize = 1 << 4;
const CSR_PRMD: usize = 0x1;
const CSR_EUEN: usize = 0x2;
const CSR_MISC: usize = 0x3;
const CSR_ECFG: usize = 0x4;
const CSR_ESTAT: usize = 0x5;
const CSR_ERA: usize = 0x6;
const CSR_BADV: usize = 0x7;
const CSR_BADI: usize = 0x8;
const CSR_EENTRY: usize = 0xc;
const CSR_TLBIDX: usize = 0x10;
const CSR_TLBEHI: usize = 0x11;
const CSR_TLBELO0: usize = 0x12;
const CSR_TLBELO1: usize = 0x13;
const CSR_ASID: usize = 0x18;
const CSR_PGDL: usize = 0x19;
const CSR_PGDH: usize = 0x1a;
const CSR_PGD: usize = 0x1b;
const CSR_PWCL: usize = 0x1c;
const CSR_PWCH: usize = 0x1d;
const CSR_STLBPS: usize = 0x1e;
const CSR_RAVCFG: usize = 0x1f;
const CSR_CPUID: usize = 0x20;
const CSR_PRCFG1: usize = 0x21;
const CSR_PRCFG2: usize = 0x22;
const CSR_PRCFG3: usize = 0x23;
const CSR_TID: usize = 0x40;
const CSR_LLBCTL: usize = 0x60;
const CSR_TLBRENTRY: usize = 0x88;
const CSR_TLBRBADV: usize = 0x89;
const CSR_TLBRERA: usize = 0x8a;
const CSR_TLBRSAVE: usize = 0x8b;
const CSR_TLBRELO0: usize = 0x8c;
const CSR_TLBRELO1: usize = 0x8d;
const CSR_TLBREHI: usize = 0x8e;
const CSR_TLBRPRMD: usize = 0x8f;
const CSR_DMW0: usize = 0x180;
const CSR_DMW1: usize = 0x181;
const CSR_DMW2: usize = 0x182;
const CSR_DMW3: usize = 0x183;
const CSR_TICLR_TI: usize = 0x1;
const CSR_TCFG_EN: usize = 1 << 0;
const CSR_TCFG_PERIODIC: usize = 1 << 1;
const CSR_TCFG_INITVAL_MASK: usize = !0x3;
const CSR_ESTAT_EXC_MASK: usize = (0x3f << 16) | (0x1ff << 22);
const CSR_ECFG_VS_SHIFT: usize = 16;
const CSR_ECFG_VS_MASK: usize = 0b111 << CSR_ECFG_VS_SHIFT;
const CSR_TLBRERA_ISTLBR: usize = 1;
const CSR_TLBREHI_PS_MASK: usize = 0x3f;
const CSR_TLBREHI_VPPN_MASK: usize = 0x0000_ffff_ffff_e000;
const DEFAULT_TLB_PAGE_SHIFT: usize = 12;
const GUEST_RAM_START: usize = 0x0008_0000;
const QEMU_VIRT_MMIO_START: usize = 0x1000_0000;
const QEMU_VIRT_MMIO_END: usize = 0x8000_0000;
const GUEST_RAM_END: usize = QEMU_VIRT_MMIO_START;

static DEBUG_IDLE_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_FAULT_DECISION_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_GUEST_FAULT_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_TIMER_CSR_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_TIMER_CALLBACK_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_HWI_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_SYNC_EXIT_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_HOST_PC_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_UNKNOWN_RAM_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_IDLE_INTERRUPT_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_SYNC_TIMER_LOGS: AtomicUsize = AtomicUsize::new(0);
static DEBUG_IDLE_TIMER_DUE_LOGS: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" {
    safe static _stext: [u8; 0];
    safe static _etext: [u8; 0];
    safe static _srodata: [u8; 0];
    safe static _erodata: [u8; 0];
    safe static _ekernel: [u8; 0];
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapKind {
    Synchronous = 0,
    Irq         = 1,
}

impl TryFrom<u8> for TrapKind {
    type Error = ();

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Synchronous),
            1 => Ok(Self::Irq),
            _ => Err(()),
        }
    }
}

fn get_exception_code(ctx: &LoongArchContextFrame) -> usize {
    (ctx.host_estat >> 16) & 0x3f
}

fn get_exception_subcode(ctx: &LoongArchContextFrame) -> usize {
    (ctx.host_estat >> 22) & 0x1ff
}

fn is_host_tlb_refill(ctx: &LoongArchContextFrame) -> bool {
    ctx.host_tlbrera & 0x1 != 0
}

fn get_guest_pc(ctx: &LoongArchContextFrame) -> usize {
    if is_host_tlb_refill(ctx) {
        ctx.host_tlbrera & !0x1
    } else if ctx.host_era != 0 {
        ctx.host_era
    } else {
        ctx.gcsr_era
    }
}

fn direct_map_guest_addr_to_gpa(addr: usize) -> usize {
    if matches!(addr >> 48, 0x8000 | 0x9000 | 0xa000) {
        addr & 0x0000_ffff_ffff_ffff
    } else if matches!(addr >> 44, 0x8..=0xa) {
        addr & 0x0000_0fff_ffff_ffff
    } else {
        addr
    }
}

fn get_refill_access_flags(ctx: &LoongArchContextFrame) -> MappingFlags {
    let badv = direct_map_guest_addr_to_gpa(get_badv(ctx));
    let pc_gpa = direct_map_guest_addr_to_gpa(get_guest_pc(ctx));
    if badv == pc_gpa {
        MappingFlags::EXECUTE
    } else {
        MappingFlags::READ | MappingFlags::WRITE
    }
}

fn get_badv(ctx: &LoongArchContextFrame) -> usize {
    if ctx.host_tlbrera & 0x1 != 0 {
        ctx.host_tlbrbadv
    } else {
        ctx.host_badv
    }
}

fn get_badi(ctx: &LoongArchContextFrame) -> usize {
    ctx.host_badi
}

fn host_section(addr: usize) -> &'static str {
    let text_start = _stext.as_ptr() as usize;
    let text_end = _etext.as_ptr() as usize;
    let rodata_start = _srodata.as_ptr() as usize;
    let rodata_end = _erodata.as_ptr() as usize;
    let kernel_end = _ekernel.as_ptr() as usize;

    if (text_start..text_end).contains(&addr) {
        "host.text"
    } else if (rodata_start..rodata_end).contains(&addr) {
        "host.rodata"
    } else if (text_start..kernel_end).contains(&addr) {
        "host.kernel"
    } else {
        "not-host-kernel"
    }
}

fn host_word32(addr: usize) -> Option<u32> {
    if host_section(addr) == "not-host-kernel" {
        return None;
    }
    Some(unsafe { core::ptr::read_unaligned(addr as *const u32) })
}

fn guest_paging_enabled(ctx: &LoongArchContextFrame) -> bool {
    ctx.gcsr_crmd & CSR_CRMD_PG != 0
}

fn is_guest_direct_mapped_va(addr: usize) -> bool {
    matches!(addr >> 48, 0x8000 | 0x9000 | 0xa000) || matches!(addr >> 44, 0x8..=0xa)
}

fn is_known_guest_physical_addr(addr: usize) -> bool {
    (GUEST_RAM_START..GUEST_RAM_END).contains(&addr)
        || (QEMU_VIRT_MMIO_START..QEMU_VIRT_MMIO_END).contains(&addr)
}

fn should_inject_guest_virtual_fault(
    ctx: &LoongArchContextFrame,
    badv: usize,
    from_tlb_refill: bool,
) -> bool {
    let is_direct = is_guest_direct_mapped_va(badv);
    let known_physical = is_known_guest_physical_addr(badv);
    let paging = guest_paging_enabled(ctx);

    let inject = if from_tlb_refill {
        if ctx.gcsr_tlbrentry == 0 || is_direct {
            false
        } else {
            // We only reach Rust after the stage-2 refill vector failed to resolve
            // the address. Keep real guest RAM/MMIO faults on the stage-2 path, and
            // only inject addresses that cannot be GPAs.  Do not rely on
            // GCSR.CRMD.PG here: LoongArch switches to DA mode while entering the
            // guest TLB refill handler.
            !known_physical
        }
    } else if !paging || is_direct || ctx.gcsr_eentry == 0 {
        false
    } else {
        !known_physical
    };

    let gpa = direct_map_guest_addr_to_gpa(badv);
    if !known_physical
        && (GUEST_RAM_END..QEMU_VIRT_MMIO_START).contains(&gpa)
        && DEBUG_UNKNOWN_RAM_LOGS.fetch_add(1, Ordering::Relaxed) < 32
    {
        log::warn!(
            "LoongArch fault in configured-RAM gap candidate: from_tlbr={}, inject_guest={}, \
             badv={:#x}, gpa={:#x}, pc={:#x}, known_ram=[{:#x}, {:#x}), mmio=[{:#x}, {:#x}), \
             paging={}, direct={}, eentry={:#x}, tlbrentry={:#x}, crmd={:#x}, estat={:#x}",
            from_tlb_refill,
            inject,
            badv,
            gpa,
            get_guest_pc(ctx),
            GUEST_RAM_START,
            GUEST_RAM_END,
            QEMU_VIRT_MMIO_START,
            QEMU_VIRT_MMIO_END,
            paging,
            is_direct,
            ctx.gcsr_eentry,
            ctx.gcsr_tlbrentry,
            ctx.gcsr_crmd,
            ctx.gcsr_estat
        );
    }

    if DEBUG_FAULT_DECISION_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
        log::info!(
            "LoongArch fault decision: from_tlbr={}, inject_guest={}, badv={:#x}, pc={:#x}, \
             gpa={:#x}, paging={}, direct={}, known_phys={}, eentry={:#x}, tlbrentry={:#x}, \
             crmd={:#x}, estat={:#x}, tlbrehi={:#x}, pgd={:#x}, pgdl={:#x}, pgdh={:#x}",
            from_tlb_refill,
            inject,
            badv,
            get_guest_pc(ctx),
            gpa,
            paging,
            is_direct,
            known_physical,
            ctx.gcsr_eentry,
            ctx.gcsr_tlbrentry,
            ctx.gcsr_crmd,
            ctx.gcsr_estat,
            ctx.gcsr_tlbrehi,
            ctx.gcsr_pgd,
            ctx.gcsr_pgdl,
            ctx.gcsr_pgdh
        );
    }

    inject
}

fn should_inject_guest_regular_exception(ctx: &LoongArchContextFrame) -> bool {
    ctx.gcsr_eentry != 0
}

fn guest_exception_vector_size(ctx: &LoongArchContextFrame) -> usize {
    let vs = (ctx.gcsr_ectl & CSR_ECFG_VS_MASK) >> CSR_ECFG_VS_SHIFT;
    if vs == 0 { 0 } else { (1 << vs) * 4 }
}

fn guest_pgd(ctx: &LoongArchContextFrame) -> usize {
    let badv = if ctx.gcsr_tlbrera & CSR_TLBRERA_ISTLBR != 0 {
        ctx.gcsr_tlbrbadv
    } else {
        ctx.gcsr_badv
    };

    if badv >> (usize::BITS - 1) != 0 {
        ctx.gcsr_pgdh
    } else {
        ctx.gcsr_pgdl
    }
}

fn inject_guest_regular_exception(
    ctx: &mut LoongArchContextFrame,
    ecode: usize,
    esubcode: usize,
    badv: usize,
) {
    let pc = get_guest_pc(ctx);
    ctx.gcsr_badv = badv;
    ctx.gcsr_badi = get_badi(ctx);
    ctx.gcsr_tlbehi = badv & !0x1fff;
    ctx.gcsr_estat = (ctx.gcsr_estat & !CSR_ESTAT_EXC_MASK)
        | ((ecode & 0x3f) << 16)
        | ((esubcode & 0x1ff) << 22);
    ctx.gcsr_prmd = (ctx.gcsr_prmd & !0b111) | (ctx.gcsr_crmd & (CSR_CRMD_PLV_MASK | CSR_CRMD_IE));
    ctx.gcsr_era = pc;
    ctx.gcsr_crmd &= !(CSR_CRMD_PLV_MASK | CSR_CRMD_IE);
    ctx.sepc = ctx.gcsr_eentry + ecode * guest_exception_vector_size(ctx);

    if DEBUG_GUEST_FAULT_LOGS.fetch_add(1, Ordering::Relaxed) < 48 {
        log::trace!(
            "LoongArch inject guest exception: ecode={:#x}, esubcode={:#x}, pc={:#x}, badv={:#x}, \
             entry={:#x}, crmd={:#x}, prmd={:#x}, estat={:#x}, tlbehi={:#x}",
            ecode,
            esubcode,
            pc,
            badv,
            ctx.sepc,
            ctx.gcsr_crmd,
            ctx.gcsr_prmd,
            ctx.gcsr_estat,
            ctx.gcsr_tlbehi
        );
    }
}

fn inject_guest_interrupt(ctx: &mut LoongArchContextFrame, vector: usize) {
    let pc = get_guest_pc(ctx);
    ctx.gcsr_prmd = (ctx.gcsr_prmd & !0b111) | (ctx.gcsr_crmd & (CSR_CRMD_PLV_MASK | CSR_CRMD_IE));
    ctx.gcsr_era = pc;
    ctx.gcsr_crmd &= !(CSR_CRMD_PLV_MASK | CSR_CRMD_IE);
    ctx.sepc = ctx.gcsr_eentry + (64 + vector) * guest_exception_vector_size(ctx);

    if DEBUG_IDLE_INTERRUPT_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
        log::trace!(
            "LoongArch inject guest interrupt from idle: vector={}, pc={:#x}, entry={:#x}, \
             crmd={:#x}, prmd={:#x}, estat={:#x}, ecfg={:#x}",
            vector,
            pc,
            ctx.sepc,
            ctx.gcsr_crmd,
            ctx.gcsr_prmd,
            ctx.gcsr_estat,
            ctx.gcsr_ectl
        );
    }
}

fn inject_guest_tlb_refill(ctx: &mut LoongArchContextFrame, badv: usize) {
    let pc = get_guest_pc(ctx);
    let page_shift = match ctx.gcsr_stlbps & CSR_TLBREHI_PS_MASK {
        0 => DEFAULT_TLB_PAGE_SHIFT,
        shift => shift,
    };
    let pair_mask = (1usize << (page_shift + 1)) - 1;
    let vppn = (badv & !pair_mask) & CSR_TLBREHI_VPPN_MASK;

    ctx.gcsr_tlbrbadv = badv;
    ctx.gcsr_tlbrehi =
        (ctx.gcsr_tlbrehi & !(CSR_TLBREHI_VPPN_MASK | CSR_TLBREHI_PS_MASK)) | vppn | page_shift;
    ctx.gcsr_tlbrera = (pc & !0x3) | CSR_TLBRERA_ISTLBR;
    ctx.gcsr_tlbrprmd =
        (ctx.gcsr_tlbrprmd & !0b111) | (ctx.gcsr_crmd & (CSR_CRMD_PLV_MASK | CSR_CRMD_IE));
    ctx.gcsr_pgd = guest_pgd(ctx);
    ctx.gcsr_crmd =
        (ctx.gcsr_crmd | CSR_CRMD_DA) & !(CSR_CRMD_PG | CSR_CRMD_PLV_MASK | CSR_CRMD_IE);
    ctx.sepc = ctx.gcsr_tlbrentry;

    if DEBUG_GUEST_FAULT_LOGS.fetch_add(1, Ordering::Relaxed) < 48 {
        log::info!(
            "LoongArch inject guest TLB refill: pc={:#x}, badv={:#x}, tlbrentry={:#x}, \
             tlbrehi={:#x}, tlbrera={:#x}, tlbrprmd={:#x}, pgd={:#x}, pgdl={:#x}, pgdh={:#x}, \
             crmd={:#x}",
            pc,
            badv,
            ctx.sepc,
            ctx.gcsr_tlbrehi,
            ctx.gcsr_tlbrera,
            ctx.gcsr_tlbrprmd,
            ctx.gcsr_pgd,
            ctx.gcsr_pgdl,
            ctx.gcsr_pgdh,
            ctx.gcsr_crmd
        );
    }
}

fn get_guest_interrupt_status(ctx: &LoongArchContextFrame) -> usize {
    ctx.host_estat & LOCAL_INTERRUPT_MASK
}

fn ack_host_timer_interrupt() {
    unsafe {
        let value = CSR_TICLR_TI;
        core::arch::asm!("csrwr {}, 0x44", inout(reg) value => _);
    }
}

fn guest_timer_enabled(ctx: &LoongArchContextFrame) -> bool {
    ctx.gcsr_ectl & TIMER_BIT != 0
}

fn guest_timer_periodic(ctx: &LoongArchContextFrame) -> bool {
    ctx.gcsr_tcfg & CSR_TCFG_PERIODIC != 0
}

fn guest_timer_init_ticks(ctx: &LoongArchContextFrame) -> usize {
    ctx.gcsr_tcfg & CSR_TCFG_INITVAL_MASK
}

fn guest_timer_due_without_pending(ctx: &LoongArchContextFrame) -> bool {
    guest_timer_enabled(ctx)
        && ctx.gcsr_tcfg & CSR_TCFG_EN != 0
        && ctx.gcsr_tval == 0
        && ctx.gcsr_estat & TIMER_BIT == 0
}

fn complete_due_guest_timer(
    ctx: &mut LoongArchContextFrame,
    source: &str,
    guest_timer_token: bool,
) -> bool {
    if !guest_timer_due_without_pending(ctx) {
        return false;
    }

    if DEBUG_IDLE_TIMER_DUE_LOGS.fetch_add(1, Ordering::Relaxed) < 16 {
        log::trace!(
            "LoongArch guest timer due: source={}, era={:#x}, sepc={:#x}, crmd={:#x}, prmd={:#x}, \
             estat={:#x}, ecfg={:#x}, tcfg={:#x}, tval={:#x}, periodic={}, timer_token={}",
            source,
            ctx.gcsr_era,
            ctx.sepc,
            ctx.gcsr_crmd,
            ctx.gcsr_prmd,
            ctx.gcsr_estat,
            ctx.gcsr_ectl,
            ctx.gcsr_tcfg,
            ctx.gcsr_tval,
            guest_timer_periodic(ctx),
            guest_timer_token,
        );
    }
    ctx.gcsr_estat |= TIMER_BIT;
    if guest_timer_periodic(ctx) {
        ctx.gcsr_tval = guest_timer_init_ticks(ctx);
    } else {
        ctx.gcsr_tcfg &= !CSR_TCFG_EN;
    }
    true
}

fn register_guest_timer(
    vm_id: VMId,
    vcpu_id: VCpuId,
    tcfg: usize,
    timer_token: &mut Option<usize>,
) {
    if let Some(token) = timer_token.take() {
        cancel_timer(token);
    }

    if tcfg & CSR_TCFG_EN == 0 {
        return;
    }

    let ticks = tcfg & CSR_TCFG_INITVAL_MASK;
    if ticks == 0 {
        return;
    }

    let deadline_ns = current_time_nanos() + ticks_to_nanos(ticks as u64);
    let token = register_timer(
        Duration::from_nanos(deadline_ns),
        alloc::boxed::Box::new(move |_| {
            if DEBUG_TIMER_CALLBACK_LOGS.fetch_add(1, Ordering::Relaxed) < 32 {
                log::info!(
                    "LoongArch guest timer callback: vm={}, vcpu={}, vector={}, deadline_ns={}",
                    vm_id,
                    vcpu_id,
                    INT_TIMER,
                    deadline_ns
                );
            }
            vmm::inject_interrupt(vm_id, vcpu_id, INT_TIMER as u8);
            vmm::notify_vcpu_timer_expired(vm_id, vcpu_id);
        }),
    );
    *timer_token = Some(token);
}

fn decode_interrupt_vector(is: usize) -> Option<usize> {
    if is & IPI_BIT != 0 {
        return Some(INT_IPI);
    }
    if is & TIMER_BIT != 0 {
        return Some(INT_TIMER);
    }

    let hwi = is & HWI_MASK;
    if hwi != 0 {
        return Some(hwi.trailing_zeros() as usize);
    }

    None
}

fn extract_field(value: usize, offset: usize, width: usize) -> usize {
    (value >> offset) & ((1usize << width) - 1)
}

fn advance_guest_pc(ctx: &mut LoongArchContextFrame) {
    ctx.sepc = get_guest_pc(ctx).wrapping_add(4);
}

fn emulate_cpucfg(ctx: &mut LoongArchContextFrame, ins: usize) -> AxVCpuExitReason {
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let cpucfg_idx = ctx.x[rj];
    let mut value = if cpucfg_idx > 20 {
        0
    } else {
        let result: usize;
        unsafe {
            core::arch::asm!("cpucfg {}, {}", out(reg) result, in(reg) cpucfg_idx);
        }
        result
    };
    if cpucfg_idx == 2 {
        value &= !(CPUCFG2_LSX | CPUCFG2_LASX | CPUCFG2_CRYPTO);
    }
    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    AxVCpuExitReason::Nothing
}

fn emulate_csrx(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
    vm_id: VMId,
    vcpu_id: VCpuId,
    guest_timer_token: &mut Option<usize>,
) -> AxVCpuExitReason {
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let csr = extract_field(ins, 10, 14);

    emulate_guest_csr(ctx, rd, rj, csr, vm_id, vcpu_id, guest_timer_token);
    advance_guest_pc(ctx);
    AxVCpuExitReason::Nothing
}

/// Timer CSR numbers (matching GCSR encoding in LoongArch LVZ).
const CSR_TCFG: usize = 0x41;
const CSR_TVAL: usize = 0x42;
const CSR_TICLR: usize = 0x44;
fn emulate_guest_csr(
    ctx: &mut LoongArchContextFrame,
    rd: usize,
    rj: usize,
    csr: usize,
    vm_id: VMId,
    vcpu_id: VCpuId,
    guest_timer_token: &mut Option<usize>,
) {
    let old_value = read_guest_csr(ctx, csr);
    let mut return_value = old_value;
    let new_value = if rj == 0 {
        old_value
    } else if rj == 1 {
        ctx.x[rd]
    } else {
        let mask = ctx.x[rj];
        return_value &= mask;
        (old_value & !mask) | (ctx.x[rd] & mask)
    };

    if rj != 0 {
        write_guest_csr(ctx, csr, new_value, vm_id, vcpu_id, guest_timer_token);
    }

    ctx.set_gpr(rd, return_value);
}

fn read_guest_csr(ctx: &LoongArchContextFrame, csr: usize) -> usize {
    match csr {
        CSR_CRMD => ctx.gcsr_crmd,
        CSR_PRMD => ctx.gcsr_prmd,
        CSR_EUEN => ctx.gcsr_euen,
        CSR_MISC => ctx.gcsr_misc,
        CSR_ECFG => ctx.gcsr_ectl,
        CSR_ESTAT => ctx.gcsr_estat,
        CSR_ERA => ctx.gcsr_era,
        CSR_BADV => ctx.gcsr_badv,
        CSR_BADI => ctx.gcsr_badi,
        CSR_EENTRY => ctx.gcsr_eentry,
        CSR_TLBIDX => ctx.gcsr_tlbidx,
        CSR_TLBEHI => ctx.gcsr_tlbehi,
        CSR_TLBELO0 => ctx.gcsr_tlbelo0,
        CSR_TLBELO1 => ctx.gcsr_tlbelo1,
        CSR_ASID => ctx.gcsr_asid,
        CSR_PGDL => ctx.gcsr_pgdl,
        CSR_PGDH => ctx.gcsr_pgdh,
        CSR_PGD => guest_pgd(ctx),
        CSR_PWCL => ctx.gcsr_pwcl,
        CSR_PWCH => ctx.gcsr_pwch,
        CSR_STLBPS => ctx.gcsr_stlbps,
        CSR_RAVCFG => ctx.gcsr_ravcfg,
        CSR_CPUID => ctx.gcsr_cpuid,
        CSR_PRCFG1 => ctx.gcsr_prcfg1,
        CSR_PRCFG2 => ctx.gcsr_prcfg2,
        CSR_PRCFG3 => ctx.gcsr_prcfg3,
        0x30 => ctx.gcsr_save0,
        0x31 => ctx.gcsr_save1,
        0x32 => ctx.gcsr_save2,
        0x33 => ctx.gcsr_save3,
        0x34 => ctx.gcsr_save4,
        0x35 => ctx.gcsr_save5,
        0x36 => ctx.gcsr_save6,
        0x37 => ctx.gcsr_save7,
        0x38 => ctx.gcsr_save8,
        0x39 => ctx.gcsr_save9,
        0x3a => ctx.gcsr_save10,
        0x3b => ctx.gcsr_save11,
        0x3c => ctx.gcsr_save12,
        0x3d => ctx.gcsr_save13,
        0x3e => ctx.gcsr_save14,
        0x3f => ctx.gcsr_save15,
        CSR_TID => ctx.gcsr_tid,
        CSR_TCFG => ctx.gcsr_tcfg,
        CSR_TVAL => ctx.gcsr_tval,
        CSR_TICLR => ctx.gcsr_ticlr,
        CSR_LLBCTL => ctx.gcsr_llbctl,
        CSR_TLBRENTRY => ctx.gcsr_tlbrentry,
        CSR_TLBRBADV => ctx.gcsr_tlbrbadv,
        CSR_TLBRERA => ctx.gcsr_tlbrera,
        CSR_TLBRSAVE => ctx.gcsr_tlbrsave,
        CSR_TLBRELO0 => ctx.gcsr_tlbrelo0,
        CSR_TLBRELO1 => ctx.gcsr_tlbrelo1,
        CSR_TLBREHI => ctx.gcsr_tlbrehi,
        CSR_TLBRPRMD => ctx.gcsr_tlbrprmd,
        CSR_DMW0 => ctx.gcsr_dmw0,
        CSR_DMW1 => ctx.gcsr_dmw1,
        CSR_DMW2 => ctx.gcsr_dmw2,
        CSR_DMW3 => ctx.gcsr_dmw3,
        _ => {
            log::debug!("LoongArch GSPR csrrd emulation: csr={:#x}", csr);
            0
        }
    }
}

fn write_guest_csr(
    ctx: &mut LoongArchContextFrame,
    csr: usize,
    value: usize,
    vm_id: VMId,
    vcpu_id: VCpuId,
    guest_timer_token: &mut Option<usize>,
) {
    match csr {
        CSR_CRMD => ctx.gcsr_crmd = value,
        CSR_PRMD => ctx.gcsr_prmd = value,
        CSR_EUEN => ctx.gcsr_euen = value,
        CSR_MISC => ctx.gcsr_misc = value,
        CSR_ECFG => ctx.gcsr_ectl = value,
        CSR_ESTAT => {
            // Software writes to ESTAT update software interrupt bits; hardware
            // interrupt pending bits such as timer are owned by the injector.
            ctx.gcsr_estat = (ctx.gcsr_estat & !0x3) | (value & 0x3);
        }
        CSR_ERA => ctx.gcsr_era = value,
        CSR_BADV => ctx.gcsr_badv = value,
        CSR_BADI => ctx.gcsr_badi = value,
        CSR_EENTRY => ctx.gcsr_eentry = value,
        CSR_TLBIDX => ctx.gcsr_tlbidx = value,
        CSR_TLBEHI => ctx.gcsr_tlbehi = value,
        CSR_TLBELO0 => ctx.gcsr_tlbelo0 = value,
        CSR_TLBELO1 => ctx.gcsr_tlbelo1 = value,
        CSR_ASID => ctx.gcsr_asid = value,
        CSR_PGDL => ctx.gcsr_pgdl = value,
        CSR_PGDH => ctx.gcsr_pgdh = value,
        CSR_PGD => ctx.gcsr_pgd = value,
        CSR_PWCL => ctx.gcsr_pwcl = value,
        CSR_PWCH => ctx.gcsr_pwch = value,
        CSR_STLBPS => ctx.gcsr_stlbps = value,
        CSR_RAVCFG => ctx.gcsr_ravcfg = value,
        CSR_CPUID => ctx.gcsr_cpuid = value,
        CSR_PRCFG1 => ctx.gcsr_prcfg1 = value,
        CSR_PRCFG2 => ctx.gcsr_prcfg2 = value,
        CSR_PRCFG3 => ctx.gcsr_prcfg3 = value,
        0x30 => ctx.gcsr_save0 = value,
        0x31 => ctx.gcsr_save1 = value,
        0x32 => ctx.gcsr_save2 = value,
        0x33 => ctx.gcsr_save3 = value,
        0x34 => ctx.gcsr_save4 = value,
        0x35 => ctx.gcsr_save5 = value,
        0x36 => ctx.gcsr_save6 = value,
        0x37 => ctx.gcsr_save7 = value,
        0x38 => ctx.gcsr_save8 = value,
        0x39 => ctx.gcsr_save9 = value,
        0x3a => ctx.gcsr_save10 = value,
        0x3b => ctx.gcsr_save11 = value,
        0x3c => ctx.gcsr_save12 = value,
        0x3d => ctx.gcsr_save13 = value,
        0x3e => ctx.gcsr_save14 = value,
        0x3f => ctx.gcsr_save15 = value,
        CSR_TID => ctx.gcsr_tid = value,
        CSR_TCFG | CSR_TVAL | CSR_TICLR => {
            emulate_timer_write(ctx, csr, value, vm_id, vcpu_id, guest_timer_token)
        }
        CSR_LLBCTL => ctx.gcsr_llbctl = value,
        CSR_TLBRENTRY => ctx.gcsr_tlbrentry = value,
        CSR_TLBRBADV => ctx.gcsr_tlbrbadv = value,
        CSR_TLBRERA => ctx.gcsr_tlbrera = value,
        CSR_TLBRSAVE => ctx.gcsr_tlbrsave = value,
        CSR_TLBRELO0 => ctx.gcsr_tlbrelo0 = value,
        CSR_TLBRELO1 => ctx.gcsr_tlbrelo1 = value,
        CSR_TLBREHI => ctx.gcsr_tlbrehi = value,
        CSR_TLBRPRMD => ctx.gcsr_tlbrprmd = value,
        CSR_DMW0 => ctx.gcsr_dmw0 = value,
        CSR_DMW1 => ctx.gcsr_dmw1 = value,
        CSR_DMW2 => ctx.gcsr_dmw2 = value,
        CSR_DMW3 => ctx.gcsr_dmw3 = value,
        _ => log::debug!(
            "LoongArch GSPR csr write emulation ignored: csr={:#x}, value={:#x}",
            csr,
            value
        ),
    }
}

fn emulate_timer_write(
    ctx: &mut LoongArchContextFrame,
    csr: usize,
    value: usize,
    vm_id: VMId,
    vcpu_id: VCpuId,
    guest_timer_token: &mut Option<usize>,
) {
    let old_estat = ctx.gcsr_estat;

    match csr {
        CSR_TCFG => {
            ctx.gcsr_tcfg = value;
            ctx.gcsr_tval = guest_timer_init_ticks(ctx);
            register_guest_timer(vm_id, vcpu_id, ctx.gcsr_tcfg, guest_timer_token);
        }
        CSR_TVAL => {
            ctx.gcsr_tval = value;
        }
        CSR_TICLR => {
            ctx.gcsr_ticlr = value;
            if value & CSR_TICLR_TI != 0 {
                ctx.gcsr_estat &= !TIMER_BIT;
                if guest_timer_periodic(ctx) {
                    register_guest_timer(vm_id, vcpu_id, ctx.gcsr_tcfg, guest_timer_token);
                } else if let Some(token) = guest_timer_token.take() {
                    cancel_timer(token);
                    ctx.gcsr_tcfg &= !CSR_TCFG_EN;
                }
            }
        }
        _ => {}
    }

    if DEBUG_TIMER_CSR_LOGS.fetch_add(1, Ordering::Relaxed) < 16 {
        log::info!(
            "LoongArch guest timer CSR write: csr={:#x}, value={:#x}, old_estat={:#x}, \
             new_estat={:#x}, tcfg={:#x}, tval={:#x}, crmd={:#x}, prmd={:#x}, era={:#x}, \
             sepc={:#x}",
            csr,
            value,
            old_estat,
            ctx.gcsr_estat,
            ctx.gcsr_tcfg,
            ctx.gcsr_tval,
            ctx.gcsr_crmd,
            ctx.gcsr_prmd,
            ctx.gcsr_era,
            ctx.sepc
        );
    }
}

fn emulate_cacop(ctx: &mut LoongArchContextFrame, _ins: usize) -> AxVCpuExitReason {
    log::debug!(
        "LoongArch GSPR cacop emulation skipped at guest_pc={:#x}",
        get_guest_pc(ctx)
    );
    advance_guest_pc(ctx);
    AxVCpuExitReason::Nothing
}

fn emulate_idle(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
    guest_timer_token: &Option<usize>,
) -> AxVCpuExitReason {
    let level = extract_field(ins, 0, 15);
    let pending_enabled = ctx.gcsr_estat & ctx.gcsr_ectl & LOCAL_INTERRUPT_MASK;
    if ctx.gcsr_eentry != 0
        && ctx.gcsr_crmd & CSR_CRMD_IE != 0
        && let Some(vector) = decode_interrupt_vector(pending_enabled)
    {
        inject_guest_interrupt(ctx, vector);
        return AxVCpuExitReason::Nothing;
    }
    if DEBUG_IDLE_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
        log::trace!(
            "LoongArch guest idle request: level={:#x}, era={:#x}, sepc={:#x}, crmd={:#x}, \
             prmd={:#x}, estat={:#x}, ecfg={:#x}, pending_enabled={:#x}, timer_enabled={}, \
             timer_pending={}, timer_token={}, tcfg={:#x}, tval={:#x}, ticlr={:#x}",
            level,
            ctx.gcsr_era,
            ctx.sepc,
            ctx.gcsr_crmd,
            ctx.gcsr_prmd,
            ctx.gcsr_estat,
            ctx.gcsr_ectl,
            pending_enabled,
            guest_timer_enabled(ctx),
            ctx.gcsr_estat & TIMER_BIT != 0,
            guest_timer_token.is_some(),
            ctx.gcsr_tcfg,
            ctx.gcsr_tval,
            ctx.gcsr_ticlr
        );
    }
    advance_guest_pc(ctx);
    AxVCpuExitReason::Idle
}

fn emulate_iocsr(ctx: &mut LoongArchContextFrame, ins: usize) -> AxVCpuExitReason {
    let ty = extract_field(ins, 10, 3);
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let rj_value = ctx.x[rj];

    match ty {
        0 => {
            let value: usize;
            unsafe {
                core::arch::asm!("iocsrrd.b {}, {}", out(reg) value, in(reg) rj_value);
            }
            ctx.set_gpr(rd, (value as i8) as isize as usize);
        }
        1 => {
            let value: usize;
            unsafe {
                core::arch::asm!("iocsrrd.h {}, {}", out(reg) value, in(reg) rj_value);
            }
            ctx.set_gpr(rd, (value as i16) as isize as usize);
        }
        2 => {
            let value: usize;
            unsafe {
                core::arch::asm!("iocsrrd.w {}, {}", out(reg) value, in(reg) rj_value);
            }
            ctx.set_gpr(rd, (value as i32) as isize as usize);
        }
        3 => {
            let value: usize;
            unsafe {
                core::arch::asm!("iocsrrd.d {}, {}", out(reg) value, in(reg) rj_value);
            }
            ctx.set_gpr(rd, value);
        }
        4 => unsafe {
            core::arch::asm!("iocsrwr.b {}, {}", in(reg) ctx.x[rd], in(reg) rj_value);
        },
        5 => unsafe {
            core::arch::asm!("iocsrwr.h {}, {}", in(reg) ctx.x[rd], in(reg) rj_value);
        },
        6 => unsafe {
            core::arch::asm!("iocsrwr.w {}, {}", in(reg) ctx.x[rd], in(reg) rj_value);
        },
        7 => unsafe {
            core::arch::asm!("iocsrwr.d {}, {}", in(reg) ctx.x[rd], in(reg) rj_value);
        },
        _ => panic!("invalid LoongArch IOCSR opcode type: {ty}"),
    }

    advance_guest_pc(ctx);
    AxVCpuExitReason::Nothing
}

fn emulate_gspr(
    ctx: &mut LoongArchContextFrame,
    vm_id: VMId,
    vcpu_id: VCpuId,
    guest_timer_token: &mut Option<usize>,
) -> AxVCpuExitReason {
    let ins = get_badi(ctx) as u32 as usize;
    const OPCODE_CPUCFG: usize = 0b0000000000000000011011;
    const OPCODE_CPUCFG_LEN: usize = 22;
    const OPCODE_CACOP: usize = 0b0000011000;
    const OPCODE_CACOP_LEN: usize = 10;
    const OPCODE_IDLE: usize = 0b0_0000_1100_1001_0001;
    const OPCODE_IDLE_LEN: usize = 17;
    const OPCODE_CSRX: usize = 0b00000100;
    const OPCODE_CSRX_LEN: usize = 8;
    const OPCODE_IOCSR: usize = 0b0000011001;
    const OPCODE_IOCSR_LEN: usize = 10;

    let matches = |opcode: usize, len: usize| -> bool {
        let shift = 32 - len;
        ((ins >> shift) & ((1usize << len) - 1)) == opcode
    };

    if matches(OPCODE_CPUCFG, OPCODE_CPUCFG_LEN) {
        return emulate_cpucfg(ctx, ins);
    }
    if matches(OPCODE_CACOP, OPCODE_CACOP_LEN) {
        return emulate_cacop(ctx, ins);
    }
    if matches(OPCODE_IDLE, OPCODE_IDLE_LEN) {
        return emulate_idle(ctx, ins, guest_timer_token);
    }
    if matches(OPCODE_CSRX, OPCODE_CSRX_LEN) {
        return emulate_csrx(ctx, ins, vm_id, vcpu_id, guest_timer_token);
    }
    if matches(OPCODE_IOCSR, OPCODE_IOCSR_LEN) {
        return emulate_iocsr(ctx, ins);
    }

    panic!(
        "Unhandled LoongArch GSPR instruction: pc={:#x}, badi={:#x}",
        get_guest_pc(ctx),
        ins
    );
}

pub fn handle_exception_sync(
    ctx: &mut LoongArchContextFrame,
    vm_id: VMId,
    vcpu_id: VCpuId,
    guest_timer_token: &mut Option<usize>,
) -> AxResult<AxVCpuExitReason> {
    let ecode = get_exception_code(ctx);
    let esubcode = get_exception_subcode(ctx);
    let host_timer_pending = get_guest_interrupt_status(ctx) & TIMER_BIT != 0;

    let sync_exit_log_index = DEBUG_SYNC_EXIT_LOGS.fetch_add(1, Ordering::Relaxed);
    if sync_exit_log_index < 48 {
        let pc = get_guest_pc(ctx);
        log::trace!(
            "LoongArch sync exit: ecode={:#x}, esubcode={:#x}, pc={:#x}, sepc={:#x}, badv={:#x}, \
             badi={:#x}, host_tlbr={}, host_estat={:#x}, host_era={:#x}, host_tlbrera={:#x}, \
             ra={:#x}, sp={:#x}, a0={:#x}, a1={:#x}, a2={:#x}, s0={:#x}, s1={:#x}, s2={:#x}, \
             s3={:#x}, s4={:#x}, crmd={:#x}, eentry={:#x}, tlbrentry={:#x}, host_pc_section={}, \
             host_pc_word={:?}, gcsr_era={:#x}, gcsr_badi={:#x}, dmw0={:#x}, dmw1={:#x}",
            ecode,
            esubcode,
            pc,
            ctx.sepc,
            get_badv(ctx),
            get_badi(ctx),
            is_host_tlb_refill(ctx),
            ctx.host_estat,
            ctx.host_era,
            ctx.host_tlbrera,
            ctx.x[1],
            ctx.x[3],
            ctx.get_a0(),
            ctx.get_a1(),
            ctx.get_a2(),
            ctx.x[23],
            ctx.x[24],
            ctx.x[25],
            ctx.x[26],
            ctx.x[27],
            ctx.gcsr_crmd,
            ctx.gcsr_eentry,
            ctx.gcsr_tlbrentry,
            host_section(pc),
            host_word32(pc),
            ctx.gcsr_era,
            ctx.gcsr_badi,
            ctx.gcsr_dmw0,
            ctx.gcsr_dmw1
        );
    }

    if is_host_tlb_refill(ctx) {
        let badv = get_badv(ctx);
        if should_inject_guest_virtual_fault(ctx, badv, true) {
            inject_guest_tlb_refill(ctx, badv);
            return Ok(AxVCpuExitReason::Nothing);
        }
        ctx.sepc = get_guest_pc(ctx);
        let gpa = direct_map_guest_addr_to_gpa(badv);
        let access_flags = get_refill_access_flags(ctx);
        if DEBUG_GUEST_FAULT_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
            log::info!(
                "LoongArch stage2 refill request: badv={:#x}, pc={:#x}, gpa={:#x}, pc_gpa={:#x}, \
                 access={:?}, host_tlbrera={:#x}, host_tlbrbadv={:#x}, crmd={:#x}, eentry={:#x}, \
                 tlbrentry={:#x}",
                badv,
                get_guest_pc(ctx),
                gpa,
                direct_map_guest_addr_to_gpa(get_guest_pc(ctx)),
                access_flags,
                ctx.host_tlbrera,
                ctx.host_tlbrbadv,
                ctx.gcsr_crmd,
                ctx.gcsr_eentry,
                ctx.gcsr_tlbrentry,
            );
        }
        if gpa == 0 {
            log::warn!(
                "LoongArch stage2 refill to GPA0: badv={:#x}, pc={:#x}, host_tlbrera={:#x}, \
                 host_tlbrbadv={:#x}, gcrmd={:#x}, geentry={:#x}, gtlbrentry={:#x}, \
                 gtlbrehi={:#x}, gpgd={:#x}, gpgdl={:#x}, gpgdh={:#x}",
                badv,
                get_guest_pc(ctx),
                ctx.host_tlbrera,
                ctx.host_tlbrbadv,
                ctx.gcsr_crmd,
                ctx.gcsr_eentry,
                ctx.gcsr_tlbrentry,
                ctx.gcsr_tlbrehi,
                ctx.gcsr_pgd,
                ctx.gcsr_pgdl,
                ctx.gcsr_pgdh
            );
        }
        return Ok(AxVCpuExitReason::NestedPageFault {
            addr: GuestPhysAddr::from(gpa),
            access_flags,
        });
    }

    if ecode == 0 {
        return handle_exception_irq(ctx, vm_id, vcpu_id, guest_timer_token);
    }

    if matches!(ecode, ECODE_INE | ECODE_IPE)
        && DEBUG_HOST_PC_LOGS.fetch_add(1, Ordering::Relaxed) < 16
    {
        let pc = get_guest_pc(ctx);
        log::warn!(
            "LoongArch suspicious instruction exception: ecode={:#x}, pc={:#x}, badi={:#x}, \
             host_pc_section={}, host_pc_word={:?}, badv={:#x}, host_tlbr={}, host_era={:#x}, \
             host_tlbrera={:#x}, sepc={:#x}",
            ecode,
            pc,
            get_badi(ctx),
            host_section(pc),
            host_word32(pc),
            get_badv(ctx),
            is_host_tlb_refill(ctx),
            ctx.host_era,
            ctx.host_tlbrera,
            ctx.sepc
        );
    }

    let result = match ecode {
        ECODE_HVC => {
            let nr = ctx.get_a0() as u64;
            let args = [
                ctx.get_a1() as u64,
                ctx.get_a2() as u64,
                ctx.get_a3() as u64,
                ctx.get_a4() as u64,
                ctx.get_a5() as u64,
                ctx.get_a6() as u64,
            ];
            advance_guest_pc(ctx);
            Ok(AxVCpuExitReason::Hypercall { nr, args })
        }
        ECODE_GSPR => Ok(emulate_gspr(ctx, vm_id, vcpu_id, guest_timer_token)),
        ECODE_PIL | ECODE_PIS | ECODE_PIF | ECODE_PME | ECODE_PNR | ECODE_PNX | ECODE_PPI => {
            let badv = get_badv(ctx);
            if should_inject_guest_virtual_fault(ctx, badv, false) {
                inject_guest_regular_exception(ctx, ecode, esubcode, badv);
                return Ok(AxVCpuExitReason::Nothing);
            }
            ctx.sepc = get_guest_pc(ctx);
            let gpa = direct_map_guest_addr_to_gpa(badv);
            if gpa == 0 {
                log::warn!(
                    "LoongArch stage2 regular fault to GPA0: ecode={:#x}, badv={:#x}, pc={:#x}, \
                     host_badv={:#x}, gcrmd={:#x}, geentry={:#x}, gtlbrentry={:#x}, \
                     gtlbehi={:#x}, gpgd={:#x}, gpgdl={:#x}, gpgdh={:#x}",
                    ecode,
                    badv,
                    get_guest_pc(ctx),
                    ctx.host_badv,
                    ctx.gcsr_crmd,
                    ctx.gcsr_eentry,
                    ctx.gcsr_tlbrentry,
                    ctx.gcsr_tlbehi,
                    ctx.gcsr_pgd,
                    ctx.gcsr_pgdl,
                    ctx.gcsr_pgdh
                );
            }
            let mut access_flags = MappingFlags::empty();
            if matches!(ecode, ECODE_PIS | ECODE_PME) {
                access_flags |= MappingFlags::WRITE;
            } else if ecode == ECODE_PIF {
                access_flags |= MappingFlags::EXECUTE;
            } else {
                access_flags |= MappingFlags::READ;
            }
            if DEBUG_GUEST_FAULT_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                log::info!(
                    "LoongArch stage2 regular request: ecode={:#x}, badv={:#x}, pc={:#x}, \
                     gpa={:#x}, access={:?}, host_badv={:#x}, crmd={:#x}, eentry={:#x}, \
                     tlbrentry={:#x}",
                    ecode,
                    badv,
                    get_guest_pc(ctx),
                    gpa,
                    access_flags,
                    ctx.host_badv,
                    ctx.gcsr_crmd,
                    ctx.gcsr_eentry,
                    ctx.gcsr_tlbrentry,
                );
            }
            Ok(AxVCpuExitReason::NestedPageFault {
                addr: GuestPhysAddr::from(gpa),
                access_flags,
            })
        }
        ECODE_ADE | ECODE_ALE | ECODE_BCE | ECODE_SYS | ECODE_BP | ECODE_INE | ECODE_IPE
        | ECODE_FPDIS | ECODE_LSXDIS | ECODE_LASXDIS | ECODE_FPE | ECODE_WATCH | ECODE_BTDIS
        | ECODE_BTE
            if should_inject_guest_regular_exception(ctx) =>
        {
            inject_guest_regular_exception(ctx, ecode, esubcode, get_badv(ctx));
            Ok(AxVCpuExitReason::Nothing)
        }
        _ => {
            // During early boot the guest's exception vector table
            // (EENTRY) is not yet installed. Keep returning to the guest PC;
            // advancing here can skip required setup instructions and corrupt
            // the early boot control flow.
            log::warn!(
                "LoongArch sync exception skipped (EENTRY=0): ecode={:#x}, pc={:#x}, badi={:#x}, \
                 host_estat={:#x}, host_era={:#x}, host_badv={:#x}, host_tlbrera={:#x}, \
                 gcsr_estat={:#x}, gcsr_era={:#x}, gcsr_badv={:#x}, gcsr_badi={:#x}, \
                 gcsr_eentry={:#x}, gcsr_tlbrentry={:#x}, ra={:#x}, sp={:#x}, s0={:#x}, s1={:#x}, \
                 s2={:#x}, s3={:#x}, s4={:#x}",
                ecode,
                get_guest_pc(ctx),
                get_badi(ctx),
                ctx.host_estat,
                ctx.host_era,
                ctx.host_badv,
                ctx.host_tlbrera,
                ctx.gcsr_estat,
                ctx.gcsr_era,
                ctx.gcsr_badv,
                ctx.gcsr_badi,
                ctx.gcsr_eentry,
                ctx.gcsr_tlbrentry,
                ctx.x[1],
                ctx.x[3],
                ctx.x[23],
                ctx.x[24],
                ctx.x[25],
                ctx.x[26],
                ctx.x[27]
            );
            Ok(AxVCpuExitReason::Nothing)
        }
    };
    if host_timer_pending && DEBUG_SYNC_TIMER_LOGS.fetch_add(1, Ordering::Relaxed) < 16 {
        log::trace!(
            "LoongArch sync exit has host timer pending: ecode={:#x}, esubcode={:#x}, pc={:#x}, \
             sepc={:#x}, host_estat={:#x}, gcsr_estat={:#x}, gcsr_ecfg={:#x}, \
             guest_timer_enabled={}, guest_timer_pending={}, guest_timer_token={}, tcfg={:#x}, \
             tval={:#x}, ticlr={:#x}",
            ecode,
            esubcode,
            get_guest_pc(ctx),
            ctx.sepc,
            ctx.host_estat,
            ctx.gcsr_estat,
            ctx.gcsr_ectl,
            guest_timer_enabled(ctx),
            ctx.gcsr_estat & TIMER_BIT != 0,
            guest_timer_token.is_some(),
            ctx.gcsr_tcfg,
            ctx.gcsr_tval,
            ctx.gcsr_ticlr
        );
    }

    if host_timer_pending {
        ack_host_timer_interrupt();
        complete_due_guest_timer(ctx, "host-timer-sync", guest_timer_token.is_some());
    }
    result
}

pub fn handle_exception_irq(
    ctx: &mut LoongArchContextFrame,
    vm_id: VMId,
    vcpu_id: VCpuId,
    guest_timer_token: &mut Option<usize>,
) -> AxResult<AxVCpuExitReason> {
    let guest_is = get_guest_interrupt_status(ctx);
    let is = guest_is;

    if let Some(vector) = decode_interrupt_vector(is) {
        if vector != INT_TIMER {
            log::debug!(
                "LoongArch irq exit: vec={} guest_is={:#x} sepc={:#x} gera={:#x}",
                vector,
                guest_is,
                get_guest_pc(ctx),
                ctx.gcsr_era
            );
        }

        // Host timer exits drive the scheduler and the VMM timer wheel. Do not
        // translate every host timer tick into a guest timer interrupt; guest
        // timer delivery is handled by GCSR state and the VMM timer callback.
        if vector == INT_TIMER {
            let _ = (vm_id, vcpu_id);
            ack_host_timer_interrupt();
            complete_due_guest_timer(ctx, "host-timer-irq", guest_timer_token.is_some());
            return Ok(AxVCpuExitReason::ExternalInterrupt {
                vector: vector as u64,
            });
        }

        if (INT_HWI0..=INT_HWI7).contains(&vector) {
            if DEBUG_HWI_LOGS.fetch_add(1, Ordering::Relaxed) < 32 {
                log::info!(
                    "LoongArch HWI exit: vector={}, is={:#x}, era={:#x}, sepc={:#x}, crmd={:#x}, \
                     estat={:#x}, ecfg={:#x}",
                    vector,
                    guest_is,
                    ctx.gcsr_era,
                    get_guest_pc(ctx),
                    ctx.gcsr_crmd,
                    ctx.gcsr_estat,
                    ctx.gcsr_ectl
                );
            }
            ctx.sepc = get_guest_pc(ctx);
            return Ok(AxVCpuExitReason::ExternalInterrupt {
                vector: vector as u64,
            });
        }

        return Ok(AxVCpuExitReason::ExternalInterrupt {
            vector: vector as u64,
        });
    }

    log::warn!(
        "LoongArch guest irq exit with unknown status: guest_is={:#x}, saved_estat={:#x}, \
         sepc={:#x}, gera={:#x}",
        guest_is,
        ctx.host_estat,
        get_guest_pc(ctx),
        ctx.gcsr_era
    );
    Ok(AxVCpuExitReason::Nothing)
}

#[cfg(target_arch = "loongarch64")]
core::arch::global_asm!(include_str!("exception.S"));

#[cfg(target_arch = "loongarch64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn vmexit_trampoline() -> ! {
    core::arch::naked_asm!(
        "addi.d $t0, $sp, {ctx_size}",
        "ld.d $t1, $t0, 0",
        "move $sp, $t1",
        "ld.d $ra, $sp, 0",
        "ld.d $s0, $sp, 8",
        "ld.d $s1, $sp, 16",
        "ld.d $s2, $sp, 24",
        "ld.d $s3, $sp, 32",
        "ld.d $s4, $sp, 40",
        "ld.d $s5, $sp, 48",
        "ld.d $s6, $sp, 56",
        "ld.d $s7, $sp, 64",
        "ld.d $s8, $sp, 72",
        "ld.d $fp, $sp, 80",
        "ld.d $tp, $sp, 88",
        "ld.d $r21, $sp, 96",
        "addi.d $sp, $sp, 14 * 8",
        "jr $ra",
        ctx_size = const core::mem::size_of::<LoongArchContextFrame>(),
    )
}
