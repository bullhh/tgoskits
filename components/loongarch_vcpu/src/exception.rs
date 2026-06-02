use core::sync::atomic::{AtomicUsize, Ordering};

use ax_errno::AxResult;
use axaddrspace::{GuestPhysAddr, MappingFlags, device::AccessWidth};
use axvcpu::AxVCpuExitReason;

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
const CPUCFG2_LSPW: usize = 1 << 21;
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
const CSR_ECFG: usize = 0x4;
const CSR_ESTAT: usize = 0x5;
const CSR_PGDL: usize = 0x19;
const CSR_PGDH: usize = 0x1a;
const CSR_PGD: usize = 0x1b;
const CSR_PWCL: usize = 0x1c;
const CSR_PWCH: usize = 0x1d;
const CSR_STLBPS: usize = 0x1e;
const CSR_SAVE0: usize = 0x30;
const CSR_SAVE15: usize = 0x3f;
const CSR_TICLR_TI: usize = 0x1;
const CSR_ESTAT_EXC_MASK: usize = (0x3f << 16) | (0x1ff << 22);
const CSR_ECFG_VS_SHIFT: usize = 16;
const CSR_ECFG_VS_MASK: usize = 0b111 << CSR_ECFG_VS_SHIFT;
const CSR_TLBRERA_ISTLBR: usize = 1;
const CSR_TLBREHI_PS_MASK: usize = 0x3f;
const CSR_TLBREHI_VPPN_MASK: usize = 0x0000_ffff_ffff_e000;
const DEFAULT_TLB_PAGE_SHIFT: usize = 12;
const GUEST_RAM_START: usize = 0x0008_0000;
const GUEST_RAM_END: usize = 0x0800_0000;
const QEMU_VIRT_MMIO_START: usize = 0x1000_0000;
const QEMU_VIRT_MMIO_END: usize = 0x3000_0000;
const IOCSR_IPI_STATUS: usize = 0x1000;
const IOCSR_IPI_ENABLE: usize = 0x1004;
const IOCSR_IPI_CLEAR: usize = 0x100c;
const IOCSR_IPI_SEND: usize = 0x1040;
const LDPTR_W_PREFIX: usize = 0b0010_0100;
const STPTR_W_PREFIX: usize = 0b0010_0101;
const LDPTR_D_PREFIX: usize = 0b0010_0110;
const STPTR_D_PREFIX: usize = 0b0010_0111;
const LD_B_OPCODE: usize = 0xa0;
const LD_H_OPCODE: usize = 0xa1;
const LD_W_OPCODE: usize = 0xa2;
const LD_D_OPCODE: usize = 0xa3;
const ST_B_OPCODE: usize = 0xa4;
const ST_H_OPCODE: usize = 0xa5;
const ST_W_OPCODE: usize = 0xa6;
const ST_D_OPCODE: usize = 0xa7;
const LD_BU_OPCODE: usize = 0xa8;
const LD_HU_OPCODE: usize = 0xa9;
const LD_WU_OPCODE: usize = 0xaa;
const LL_W_OPCODE: usize = 0x80;
const SC_W_OPCODE: usize = 0x84;
const LL_D_OPCODE: usize = 0x88;
const SC_D_OPCODE: usize = 0x8c;
const LU12I_W_OPCODE: usize = 0x0a;
const LU32I_D_OPCODE: usize = 0x0b;
const LU52I_D_OPCODE: usize = 0x0c;
const PCALAU12I_OPCODE: usize = 0x0d;
const ADDI_W_OPCODE: usize = 0x0a;
const ADDI_D_OPCODE: usize = 0x0b;
const ANDI_OPCODE: usize = 0x0d;
const ORI_OPCODE: usize = 0x0e;
const XORI_OPCODE: usize = 0x0f;
const BEQZ_OPCODE: usize = 0x10;
const BNEZ_OPCODE: usize = 0x11;
const DBAR_OPCODE: usize = 0x3872;
const BSTRINS_D_OPCODE: usize = 0x2;
const SLLI_W_PREFIX: usize = 0x81;
const JIRL_OPCODE: usize = 0x13;
const B_OPCODE: usize = 0x14;
const BL_OPCODE: usize = 0x15;
const BEQ_OPCODE: usize = 0x16;
const BNE_OPCODE: usize = 0x17;
const BLT_OPCODE: usize = 0x18;
const BGE_OPCODE: usize = 0x19;
const BLTU_OPCODE: usize = 0x1a;
const BGEU_OPCODE: usize = 0x1b;
const ADD_D_PREFIX: usize = 0x21;
const SUB_D_PREFIX: usize = 0x23;
const AND_PREFIX: usize = 0x29;
const OR_PREFIX: usize = 0x2a;
const XOR_PREFIX: usize = 0x2b;
const ALSL_D_PREFIX: usize = 0x16;
const ROTRI_D_PREFIX: usize = 0x4d;
const INVALID_QEMU_BADI_PREFIX: usize = 0x90;

static GUEST_IOCSR_IPI_STATUS: AtomicUsize = AtomicUsize::new(0);
static GUEST_IOCSR_IPI_ENABLE: AtomicUsize = AtomicUsize::new(0);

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

fn get_guest_exception_code(ctx: &LoongArchContextFrame) -> usize {
    (ctx.gcsr_estat >> 16) & 0x3f
}

fn guest_exception_entry(ctx: &LoongArchContextFrame) -> usize {
    ctx.gcsr_eentry + get_guest_exception_code(ctx) * guest_exception_vector_size(ctx)
}

fn is_qemu_invalid_badi(ins: usize) -> bool {
    ins == 0 || ins >> 24 == INVALID_QEMU_BADI_PREFIX
}

fn is_host_tlb_refill(ctx: &LoongArchContextFrame) -> bool {
    ctx.host_tlbrera & 0x1 != 0
}

fn should_use_guest_era_for_invalid_badi(ctx: &LoongArchContextFrame) -> bool {
    if get_exception_code(ctx) != ECODE_INE || !is_qemu_invalid_badi(get_guest_instruction(ctx)) {
        return false;
    }

    let guest_ecode = get_guest_exception_code(ctx);
    (guest_ecode != 0 && ctx.guest_pc == guest_exception_entry(ctx))
        || (guest_ecode == ECODE_INE && ctx.gcsr_era != 0)
        || (ctx.gcsr_era != 0
            && ctx.sepc == ctx.host_era
            && ctx.gcsr_era >= ctx.sepc
            && ctx.gcsr_era.wrapping_sub(ctx.sepc) <= 64)
}

fn should_use_shadow_pc_for_invalid_badi(ctx: &LoongArchContextFrame) -> bool {
    get_exception_code(ctx) == ECODE_INE
        && is_qemu_invalid_badi(get_guest_instruction(ctx))
        && ctx.guest_pc != 0
        && ctx.guest_pc != ctx.sepc
}

fn get_guest_pc(ctx: &LoongArchContextFrame) -> usize {
    if is_host_tlb_refill(ctx) {
        ctx.host_tlbrera & !0x1
    } else if should_use_shadow_pc_for_invalid_badi(ctx)
        || (ctx.guest_pc != 0 && should_use_guest_era_for_invalid_badi(ctx))
    {
        ctx.guest_pc
    } else if should_use_guest_era_for_invalid_badi(ctx) {
        ctx.gcsr_era
    } else if ctx.sepc != 0 {
        ctx.sepc
    } else if ctx.gcsr_era != 0 {
        ctx.gcsr_era
    } else {
        ctx.host_era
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

fn get_host_badi(ctx: &LoongArchContextFrame) -> usize {
    ctx.host_badi
}

fn get_guest_badi(ctx: &LoongArchContextFrame) -> usize {
    ctx.gcsr_badi
}

fn get_guest_instruction(ctx: &LoongArchContextFrame) -> usize {
    match get_host_badi(ctx) as u32 {
        0 => get_guest_badi(ctx) as u32 as usize,
        ins => ins as usize,
    }
}

fn trace_exception_context(ctx: &LoongArchContextFrame, ecode: usize, esubcode: usize) {
    log::trace!(
        "LoongArch vmexit sync: ecode={:#x}, esub={:#x}, pc={:#x}, sepc={:#x}, badv={:#x}, \
         host_badi={:#x}, guest_badi={:#x}, chosen_ins={:#x}, host_estat={:#x}, host_era={:#x}, \
         host_tlbrera={:#x}, gcrmd={:#x}, geentry={:#x}, gtlbrentry={:#x}, gtlbrera={:#x}, \
         gtlbrbadv={:#x}, pgdl={:#x}, pgdh={:#x}, pgd={:#x}, pwcl={:#x}, pwch={:#x}, r12={:#x}, \
         r13={:#x}, r19={:#x}, r20={:#x}, r23={:#x}, r24={:#x}, r26={:#x}",
        ecode,
        esubcode,
        get_guest_pc(ctx),
        ctx.sepc,
        get_badv(ctx),
        get_host_badi(ctx),
        get_guest_badi(ctx),
        get_guest_instruction(ctx),
        ctx.host_estat,
        ctx.host_era,
        ctx.host_tlbrera,
        ctx.gcsr_crmd,
        ctx.gcsr_eentry,
        ctx.gcsr_tlbrentry,
        ctx.gcsr_tlbrera,
        ctx.gcsr_tlbrbadv,
        ctx.gcsr_pgdl,
        ctx.gcsr_pgdh,
        ctx.gcsr_pgd,
        ctx.gcsr_pwcl,
        ctx.gcsr_pwch,
        ctx.x[12],
        ctx.x[13],
        ctx.x[19],
        ctx.x[20],
        ctx.x[23],
        ctx.x[24],
        ctx.x[26],
    );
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
    if !guest_paging_enabled(ctx) || is_guest_direct_mapped_va(badv) {
        return false;
    }

    if from_tlb_refill {
        if ctx.gcsr_tlbrentry == 0 {
            return false;
        }
        // We only reach Rust after the stage-2 refill vector failed to resolve
        // the address. Keep real guest RAM/MMIO faults on the stage-2 path, and
        // only inject addresses that cannot be GPAs (for example null/user VA
        // faults such as 0x15 during late init).
        return !is_known_guest_physical_addr(badv);
    }

    if ctx.gcsr_eentry == 0 {
        return false;
    }

    !is_known_guest_physical_addr(badv)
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
    ctx.gcsr_badi = get_host_badi(ctx);
    ctx.gcsr_tlbehi = badv & !0x1fff;
    ctx.gcsr_estat = (ctx.gcsr_estat & !CSR_ESTAT_EXC_MASK)
        | ((ecode & 0x3f) << 16)
        | ((esubcode & 0x1ff) << 22);
    ctx.gcsr_prmd = (ctx.gcsr_prmd & !0b111) | (ctx.gcsr_crmd & (CSR_CRMD_PLV_MASK | CSR_CRMD_IE));
    ctx.gcsr_era = pc;
    ctx.gcsr_crmd &= !(CSR_CRMD_PLV_MASK | CSR_CRMD_IE);
    ctx.sepc = ctx.gcsr_eentry + ecode * guest_exception_vector_size(ctx);
    ctx.guest_pc = ctx.sepc;
}

fn inject_guest_emulated_memory_fault(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
    va: usize,
    gpa: usize,
    is_store: bool,
) -> AxVCpuExitReason {
    let ecode = if is_store { ECODE_PIS } else { ECODE_PIL };
    let _ = (ins, gpa, is_store);
    inject_guest_regular_exception(ctx, ecode, 0, va);
    AxVCpuExitReason::Nothing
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
}

fn get_guest_interrupt_status(ctx: &LoongArchContextFrame) -> usize {
    ctx.host_estat & LOCAL_INTERRUPT_MASK
}

fn ack_host_timer_interrupt() {
    unsafe {
        core::arch::asm!("csrwr {}, 0x44", in(reg) CSR_TICLR_TI);
    }
}

fn forward_timer_interrupt(ctx: &mut LoongArchContextFrame) {
    ctx.gcsr_estat |= TIMER_BIT;
    ack_host_timer_interrupt();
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

fn sign_extend(value: usize, bits: usize) -> isize {
    let shift = usize::BITS as usize - bits;
    ((value << shift) as isize) >> shift
}

fn advance_guest_pc(ctx: &mut LoongArchContextFrame) {
    let pc = get_guest_pc(ctx).wrapping_add(4);
    ctx.sepc = pc;
    ctx.guest_pc = pc;
    ctx.gcsr_estat &= !CSR_ESTAT_EXC_MASK;
}

fn set_guest_pc(ctx: &mut LoongArchContextFrame, pc: usize) {
    ctx.sepc = pc;
    ctx.guest_pc = pc;
    ctx.gcsr_estat &= !CSR_ESTAT_EXC_MASK;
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
        value &= !(CPUCFG2_LSX | CPUCFG2_LASX | CPUCFG2_CRYPTO | CPUCFG2_LSPW);
    }
    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    AxVCpuExitReason::Nothing
}

fn emulate_csrx(ctx: &mut LoongArchContextFrame, ins: usize) -> AxVCpuExitReason {
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let csr = extract_field(ins, 10, 14);

    emulate_guest_csr(ctx, rd, rj, csr);
    advance_guest_pc(ctx);
    if csr == CSR_CRMD && ctx.gcsr_crmd & CSR_CRMD_IE != 0 && ctx.gcsr_estat & TIMER_BIT != 0 {
        forward_timer_interrupt(ctx);
    }
    AxVCpuExitReason::Nothing
}

/// Timer CSR numbers (matching GCSR encoding in LoongArch LVZ).
const CSR_TCFG: usize = 0x41;
const CSR_TVAL: usize = 0x42;
const CSR_TICLR: usize = 0x44;

fn emulate_guest_csr(ctx: &mut LoongArchContextFrame, rd: usize, rj: usize, csr: usize) {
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
        write_guest_csr(ctx, csr, new_value);
    }

    ctx.set_gpr(rd, return_value);
}

fn read_guest_csr(ctx: &LoongArchContextFrame, csr: usize) -> usize {
    match csr {
        CSR_CRMD => ctx.gcsr_crmd,
        CSR_ECFG => ctx.gcsr_ectl,
        CSR_ESTAT => ctx.gcsr_estat,
        CSR_PGDL => ctx.gcsr_pgdl,
        CSR_PGDH => ctx.gcsr_pgdh,
        CSR_PGD => guest_pgd(ctx),
        CSR_PWCL => ctx.gcsr_pwcl,
        CSR_PWCH => ctx.gcsr_pwch,
        CSR_STLBPS => ctx.gcsr_stlbps,
        CSR_TCFG | CSR_TVAL | CSR_TICLR => read_host_timer_csr(csr),
        CSR_SAVE0..=CSR_SAVE15 => read_guest_save_csr(ctx, csr),
        _ => 0,
    }
}

fn write_guest_csr(ctx: &mut LoongArchContextFrame, csr: usize, value: usize) {
    match csr {
        CSR_CRMD => ctx.gcsr_crmd = value,
        CSR_ECFG => ctx.gcsr_ectl = value,
        CSR_ESTAT => {
            // Software writes to ESTAT update software interrupt bits; hardware
            // interrupt pending bits such as timer are owned by the injector.
            ctx.gcsr_estat = (ctx.gcsr_estat & !0x3) | (value & 0x3);
        }
        CSR_PGDL => ctx.gcsr_pgdl = value,
        CSR_PGDH => ctx.gcsr_pgdh = value,
        CSR_PGD => ctx.gcsr_pgd = value,
        CSR_PWCL => ctx.gcsr_pwcl = value,
        CSR_PWCH => ctx.gcsr_pwch = value,
        CSR_STLBPS => ctx.gcsr_stlbps = value,
        CSR_TCFG | CSR_TVAL | CSR_TICLR => emulate_timer_write(ctx, csr, value),
        CSR_SAVE0..=CSR_SAVE15 => write_guest_save_csr(ctx, csr, value),
        _ => {}
    }
}

fn read_guest_save_csr(ctx: &LoongArchContextFrame, csr: usize) -> usize {
    match csr - CSR_SAVE0 {
        0 => ctx.gcsr_save0,
        1 => ctx.gcsr_save1,
        2 => ctx.gcsr_save2,
        3 => ctx.gcsr_save3,
        4 => ctx.gcsr_save4,
        5 => ctx.gcsr_save5,
        6 => ctx.gcsr_save6,
        7 => ctx.gcsr_save7,
        8 => ctx.gcsr_save8,
        9 => ctx.gcsr_save9,
        10 => ctx.gcsr_save10,
        11 => ctx.gcsr_save11,
        12 => ctx.gcsr_save12,
        13 => ctx.gcsr_save13,
        14 => ctx.gcsr_save14,
        15 => ctx.gcsr_save15,
        _ => 0,
    }
}

fn write_guest_save_csr(ctx: &mut LoongArchContextFrame, csr: usize, value: usize) {
    match csr - CSR_SAVE0 {
        0 => ctx.gcsr_save0 = value,
        1 => ctx.gcsr_save1 = value,
        2 => ctx.gcsr_save2 = value,
        3 => ctx.gcsr_save3 = value,
        4 => ctx.gcsr_save4 = value,
        5 => ctx.gcsr_save5 = value,
        6 => ctx.gcsr_save6 = value,
        7 => ctx.gcsr_save7 = value,
        8 => ctx.gcsr_save8 = value,
        9 => ctx.gcsr_save9 = value,
        10 => ctx.gcsr_save10 = value,
        11 => ctx.gcsr_save11 = value,
        12 => ctx.gcsr_save12 = value,
        13 => ctx.gcsr_save13 = value,
        14 => ctx.gcsr_save14 = value,
        15 => ctx.gcsr_save15 = value,
        _ => {}
    }
}

/// Emulate guest timer CSR accesses by passing through to the host hardware
/// timer. In the 1:1 vCPU model the host hardware timer is shared: when the
/// guest writes TCFG/TVAL we program the actual timer so that it fires, and
/// when it fires the IRQ handler injects the interrupt into the guest ESTAT.
fn emulate_timer_write(ctx: &mut LoongArchContextFrame, csr: usize, value: usize) {
    write_host_timer_csr(csr, value);
    if csr == CSR_TICLR && (value & CSR_TICLR_TI) != 0 {
        ctx.gcsr_estat &= !TIMER_BIT;
        ack_host_timer_interrupt();
    }
}

/// Read a host hardware timer CSR via inline assembly.
fn read_host_timer_csr(csr: usize) -> usize {
    let value: usize;
    unsafe {
        match csr {
            CSR_TCFG => core::arch::asm!("csrrd {}, 0x41", out(reg) value),
            CSR_TVAL => core::arch::asm!("csrrd {}, 0x42", out(reg) value),
            CSR_TICLR => core::arch::asm!("csrrd {}, 0x44", out(reg) value),
            _ => value = 0,
        }
    }
    value
}

/// Write a host hardware timer CSR via inline assembly.
fn write_host_timer_csr(csr: usize, value: usize) {
    unsafe {
        match csr {
            CSR_TCFG => core::arch::asm!("csrwr {}, 0x41", in(reg) value),
            CSR_TVAL => core::arch::asm!("csrwr {}, 0x42", in(reg) value),
            CSR_TICLR => core::arch::asm!("csrwr {}, 0x44", in(reg) value),
            _ => {}
        }
    }
}

fn emulate_cacop(ctx: &mut LoongArchContextFrame, _ins: usize) -> AxVCpuExitReason {
    advance_guest_pc(ctx);
    AxVCpuExitReason::Nothing
}

fn emulate_idle(ctx: &mut LoongArchContextFrame, ins: usize) -> AxVCpuExitReason {
    let _ = ins;
    advance_guest_pc(ctx);
    AxVCpuExitReason::Idle
}

fn read_guest_iocsr_ipi(addr: usize) -> Option<usize> {
    match addr {
        IOCSR_IPI_STATUS => Some(GUEST_IOCSR_IPI_STATUS.load(Ordering::Relaxed)),
        IOCSR_IPI_ENABLE => Some(GUEST_IOCSR_IPI_ENABLE.load(Ordering::Relaxed)),
        _ => None,
    }
}

fn write_guest_iocsr_ipi(ctx: &mut LoongArchContextFrame, addr: usize, value: usize) -> bool {
    match addr {
        IOCSR_IPI_ENABLE => {
            GUEST_IOCSR_IPI_ENABLE.store(value, Ordering::Relaxed);
            true
        }
        IOCSR_IPI_CLEAR => {
            let old_status = GUEST_IOCSR_IPI_STATUS.fetch_and(!value, Ordering::Relaxed);
            if old_status & !value == 0 {
                ctx.gcsr_estat &= !IPI_BIT;
            }
            true
        }
        IOCSR_IPI_SEND => {
            let vector = value & 0x1f;
            let pending = 1usize << vector;
            GUEST_IOCSR_IPI_STATUS.fetch_or(pending, Ordering::Relaxed);
            ctx.gcsr_estat |= IPI_BIT;
            true
        }
        _ => false,
    }
}

fn emulate_iocsr(ctx: &mut LoongArchContextFrame, ins: usize) -> AxVCpuExitReason {
    let ty = extract_field(ins, 10, 3);
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let rj_value = ctx.x[rj];
    let rd_value = ctx.x[rd];

    if ty <= 3 {
        if let Some(value) = read_guest_iocsr_ipi(rj_value) {
            match ty {
                0 => ctx.set_gpr(rd, (value as i8) as isize as usize),
                1 => ctx.set_gpr(rd, (value as i16) as isize as usize),
                2 => ctx.set_gpr(rd, (value as i32) as isize as usize),
                3 => ctx.set_gpr(rd, value),
                _ => unreachable!(),
            }
            advance_guest_pc(ctx);
            return AxVCpuExitReason::Nothing;
        }
    } else if write_guest_iocsr_ipi(ctx, rj_value, rd_value) {
        advance_guest_pc(ctx);
        return AxVCpuExitReason::Nothing;
    }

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

fn emulate_guest_bitfield(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 22 != 0x3 {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let lsb = extract_field(ins, 10, 6);
    let msb = extract_field(ins, 16, 6);

    if msb < lsb || msb >= usize::BITS as usize {
        return None;
    }

    let width = msb - lsb + 1;
    let value = if width == usize::BITS as usize {
        ctx.x[rj]
    } else {
        (ctx.x[rj] >> lsb) & ((1usize << width) - 1)
    };
    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_bitfield_insert_d(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
) -> Option<AxVCpuExitReason> {
    if ins >> 22 != BSTRINS_D_OPCODE {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let lsb = extract_field(ins, 10, 6);
    let msb = extract_field(ins, 16, 6);

    if msb < lsb || msb >= usize::BITS as usize {
        return None;
    }

    let width = msb - lsb + 1;
    let field_mask = if width == usize::BITS as usize {
        usize::MAX
    } else {
        ((1usize << width) - 1) << lsb
    };
    let value = (ctx.x[rd] & !field_mask) | ((ctx.x[rj] << lsb) & field_mask);

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_shift_imm(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
) -> Option<AxVCpuExitReason> {
    if ins >> 15 != SLLI_W_PREFIX {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let shift = extract_field(ins, 10, 5);
    let value = ((ctx.x[rj] as u32).wrapping_shl(shift as u32) as i32) as isize as usize;

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_alsl_d(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 17 != ALSL_D_PREFIX {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let rk = extract_field(ins, 10, 5);
    let shift = extract_field(ins, 15, 2) + 1;
    let value = ctx.x[rk].wrapping_add(ctx.x[rj].wrapping_shl(shift as u32));

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_rotri_d(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 16 != ROTRI_D_PREFIX {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let shift = extract_field(ins, 10, 6);
    let value = ctx.x[rj].rotate_right(shift as u32);

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_lu12i_w(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 25 != LU12I_W_OPCODE {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let imm = extract_field(ins, 5, 20);
    let value = sign_extend(imm << 12, 32) as usize;

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_lu32i_d(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 25 != LU32I_D_OPCODE {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let imm = extract_field(ins, 5, 20);
    let value = (ctx.x[rd] & 0xffff_ffff) | ((sign_extend(imm, 20) as usize) << 32);

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_lu52i_d(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 22 != LU52I_D_OPCODE {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let imm = extract_field(ins, 10, 12);
    let value = (ctx.x[rj] & 0x000f_ffff_ffff_ffff) | (imm << 52);

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_pcalau12i(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
) -> Option<AxVCpuExitReason> {
    if ins >> 25 != PCALAU12I_OPCODE {
        return None;
    }

    let pc = get_guest_pc(ctx);
    let rd = extract_field(ins, 0, 5);
    let imm = sign_extend(extract_field(ins, 5, 20) << 12, 32) as usize;
    let value = pc.wrapping_add(imm) & !0xfff;

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_addi_w(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 22 != ADDI_W_OPCODE {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let imm = sign_extend(extract_field(ins, 10, 12), 12);
    let value = ((ctx.x[rj] as isize).wrapping_add(imm) as i32) as isize as usize;

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_addi_d(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 22 != ADDI_D_OPCODE {
        return None;
    }

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let imm = sign_extend(extract_field(ins, 10, 12), 12) as usize;
    let value = ctx.x[rj].wrapping_add(imm);

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_alu_reg(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    let prefix = ins >> 15;
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let rk = extract_field(ins, 10, 5);
    let value = match prefix {
        ADD_D_PREFIX => ctx.x[rj].wrapping_add(ctx.x[rk]),
        SUB_D_PREFIX => ctx.x[rj].wrapping_sub(ctx.x[rk]),
        AND_PREFIX => ctx.x[rj] & ctx.x[rk],
        OR_PREFIX => ctx.x[rj] | ctx.x[rk],
        XOR_PREFIX => ctx.x[rj] ^ ctx.x[rk],
        _ => return None,
    };

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_branch(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    let opcode = ins >> 26;
    let pc = get_guest_pc(ctx);
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let offset16 = sign_extend(extract_field(ins, 10, 16), 16).wrapping_shl(2) as usize;
    let offset26 = sign_extend(
        extract_field(ins, 10, 16) | (extract_field(ins, 0, 10) << 16),
        26,
    )
    .wrapping_shl(2) as usize;

    let taken = match opcode {
        JIRL_OPCODE => {
            ctx.set_gpr(rd, pc.wrapping_add(4));
            set_guest_pc(ctx, ctx.x[rj].wrapping_add(offset16));
            return Some(AxVCpuExitReason::Nothing);
        }
        B_OPCODE => {
            set_guest_pc(ctx, pc.wrapping_add(offset26));
            return Some(AxVCpuExitReason::Nothing);
        }
        BL_OPCODE => {
            ctx.set_gpr(1, pc.wrapping_add(4));
            set_guest_pc(ctx, pc.wrapping_add(offset26));
            return Some(AxVCpuExitReason::Nothing);
        }
        BEQ_OPCODE => ctx.x[rj] == ctx.x[rd],
        BNE_OPCODE => ctx.x[rj] != ctx.x[rd],
        BLT_OPCODE => (ctx.x[rj] as isize) < (ctx.x[rd] as isize),
        BGE_OPCODE => (ctx.x[rj] as isize) >= (ctx.x[rd] as isize),
        BLTU_OPCODE => ctx.x[rj] < ctx.x[rd],
        BGEU_OPCODE => ctx.x[rj] >= ctx.x[rd],
        _ => return None,
    };

    if taken {
        set_guest_pc(ctx, pc.wrapping_add(offset16));
    } else {
        advance_guest_pc(ctx);
    }
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_compact_branch(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
) -> Option<AxVCpuExitReason> {
    let opcode = ins >> 26;
    let rj = extract_field(ins, 5, 5);
    let imm = extract_field(ins, 10, 16) | (extract_field(ins, 0, 5) << 16);
    let offset = sign_extend(imm, 21).wrapping_shl(2) as usize;
    let pc = get_guest_pc(ctx);

    let taken = match opcode {
        BEQZ_OPCODE => ctx.x[rj] == 0,
        BNEZ_OPCODE => ctx.x[rj] != 0,
        _ => return None,
    };

    if taken {
        set_guest_pc(ctx, pc.wrapping_add(offset));
    } else {
        advance_guest_pc(ctx);
    }
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_pointer_access(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
) -> Option<AxVCpuExitReason> {
    let op = ins >> 24;
    let width = match op {
        LDPTR_W_PREFIX | STPTR_W_PREFIX => AccessWidth::Dword,
        LDPTR_D_PREFIX | STPTR_D_PREFIX => AccessWidth::Qword,
        _ => return None,
    };
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let imm = sign_extend(extract_field(ins, 10, 14), 14).wrapping_shl(2) as usize;
    let va = ctx.x[rj].wrapping_add(imm);
    let addr = direct_map_guest_addr_to_gpa(va);
    let is_store = matches!(op, STPTR_W_PREFIX | STPTR_D_PREFIX);

    log::trace!(
        "LoongArch guest ptr access decode: ins={:#x}, op={:#x}, pc={:#x}, rd={}, rj={}, \
         rj_val={:#x}, imm={:#x}, va={:#x}, gpa={:#x}, width={:?}",
        ins,
        op,
        get_guest_pc(ctx),
        rd,
        rj,
        ctx.x[rj],
        imm,
        va,
        addr,
        width,
    );
    if should_inject_guest_regular_exception(ctx) && !is_known_guest_physical_addr(addr) {
        return Some(inject_guest_emulated_memory_fault(
            ctx, ins, va, addr, is_store,
        ));
    }

    advance_guest_pc(ctx);
    match op {
        LDPTR_W_PREFIX | LDPTR_D_PREFIX => Some(AxVCpuExitReason::GuestMemoryRead {
            addr: GuestPhysAddr::from(addr),
            width,
            reg: rd,
            signed_ext: op == LDPTR_W_PREFIX,
        }),
        STPTR_W_PREFIX | STPTR_D_PREFIX => Some(AxVCpuExitReason::GuestMemoryWrite {
            addr: GuestPhysAddr::from(addr),
            width,
            data: ctx.x[rd] as u64,
        }),
        _ => None,
    }
}

fn emulate_guest_regular_memory_access(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
) -> Option<AxVCpuExitReason> {
    let opcode = ins >> 22;
    let (width, is_store, signed_ext) = match opcode {
        LD_B_OPCODE => (AccessWidth::Byte, false, true),
        LD_H_OPCODE => (AccessWidth::Word, false, true),
        LD_W_OPCODE => (AccessWidth::Dword, false, true),
        LD_D_OPCODE => (AccessWidth::Qword, false, false),
        ST_B_OPCODE => (AccessWidth::Byte, true, false),
        ST_H_OPCODE => (AccessWidth::Word, true, false),
        ST_W_OPCODE => (AccessWidth::Dword, true, false),
        ST_D_OPCODE => (AccessWidth::Qword, true, false),
        LD_BU_OPCODE => (AccessWidth::Byte, false, false),
        LD_HU_OPCODE => (AccessWidth::Word, false, false),
        LD_WU_OPCODE => (AccessWidth::Dword, false, false),
        _ => return None,
    };
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let imm = sign_extend(extract_field(ins, 10, 12), 12) as usize;
    let va = ctx.x[rj].wrapping_add(imm);
    let addr = direct_map_guest_addr_to_gpa(va);

    log::trace!(
        "LoongArch guest regular memory access decode: ins={:#x}, opcode={:#x}, pc={:#x}, rd={}, \
         rj={}, rj_val={:#x}, imm={:#x}, va={:#x}, gpa={:#x}, width={:?}, store={}",
        ins,
        opcode,
        get_guest_pc(ctx),
        rd,
        rj,
        ctx.x[rj],
        imm,
        va,
        addr,
        width,
        is_store,
    );
    if should_inject_guest_regular_exception(ctx) && !is_known_guest_physical_addr(addr) {
        return Some(inject_guest_emulated_memory_fault(
            ctx, ins, va, addr, is_store,
        ));
    }

    advance_guest_pc(ctx);
    if is_store {
        Some(AxVCpuExitReason::GuestMemoryWrite {
            addr: GuestPhysAddr::from(addr),
            width,
            data: ctx.x[rd] as u64,
        })
    } else {
        Some(AxVCpuExitReason::GuestMemoryRead {
            addr: GuestPhysAddr::from(addr),
            width,
            reg: rd,
            signed_ext,
        })
    }
}

fn emulate_guest_ll_sc(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    let opcode = ins >> 22;
    let (width, is_store, signed_ext) = match opcode {
        LL_W_OPCODE => (AccessWidth::Dword, false, true),
        LL_D_OPCODE => (AccessWidth::Qword, false, false),
        SC_W_OPCODE => (AccessWidth::Dword, true, false),
        SC_D_OPCODE => (AccessWidth::Qword, true, false),
        _ => return None,
    };
    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let imm = sign_extend(extract_field(ins, 10, 14), 14).wrapping_shl(2) as usize;
    let va = ctx.x[rj].wrapping_add(imm);
    let addr = direct_map_guest_addr_to_gpa(va);

    if should_inject_guest_regular_exception(ctx) && !is_known_guest_physical_addr(addr) {
        return Some(inject_guest_emulated_memory_fault(
            ctx, ins, va, addr, is_store,
        ));
    }

    advance_guest_pc(ctx);
    if is_store {
        let data = ctx.x[rd] as u64;
        ctx.set_gpr(rd, 1);
        Some(AxVCpuExitReason::GuestMemoryWrite {
            addr: GuestPhysAddr::from(addr),
            width,
            data,
        })
    } else {
        Some(AxVCpuExitReason::GuestMemoryRead {
            addr: GuestPhysAddr::from(addr),
            width,
            reg: rd,
            signed_ext,
        })
    }
}

fn emulate_guest_logical_imm(
    ctx: &mut LoongArchContextFrame,
    ins: usize,
) -> Option<AxVCpuExitReason> {
    let opcode = ins >> 22;

    let rd = extract_field(ins, 0, 5);
    let rj = extract_field(ins, 5, 5);
    let imm = extract_field(ins, 10, 12);
    let value = match opcode {
        ANDI_OPCODE => ctx.x[rj] & imm,
        ORI_OPCODE => ctx.x[rj] | imm,
        XORI_OPCODE => ctx.x[rj] ^ imm,
        _ => return None,
    };

    ctx.set_gpr(rd, value);
    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

fn emulate_guest_barrier(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
    if ins >> 16 != DBAR_OPCODE {
        return None;
    }

    advance_guest_pc(ctx);
    Some(AxVCpuExitReason::Nothing)
}

pub fn emulate_fetched_guest_instruction(
    ctx: &mut LoongArchContextFrame,
    ins: u32,
) -> Option<AxVCpuExitReason> {
    let ins = ins as usize;
    emulate_guest_pointer_access(ctx, ins)
        .or_else(|| emulate_guest_regular_memory_access(ctx, ins))
        .or_else(|| emulate_guest_ll_sc(ctx, ins))
        .or_else(|| emulate_guest_logical_imm(ctx, ins))
        .or_else(|| emulate_guest_barrier(ctx, ins))
        .or_else(|| emulate_guest_bitfield(ctx, ins))
        .or_else(|| emulate_guest_bitfield_insert_d(ctx, ins))
        .or_else(|| emulate_guest_shift_imm(ctx, ins))
        .or_else(|| emulate_guest_alsl_d(ctx, ins))
        .or_else(|| emulate_guest_rotri_d(ctx, ins))
        .or_else(|| emulate_guest_lu12i_w(ctx, ins))
        .or_else(|| emulate_guest_lu32i_d(ctx, ins))
        .or_else(|| emulate_guest_lu52i_d(ctx, ins))
        .or_else(|| emulate_guest_pcalau12i(ctx, ins))
        .or_else(|| emulate_guest_addi_w(ctx, ins))
        .or_else(|| emulate_guest_addi_d(ctx, ins))
        .or_else(|| emulate_guest_alu_reg(ctx, ins))
        .or_else(|| emulate_guest_compact_branch(ctx, ins))
        .or_else(|| emulate_guest_branch(ctx, ins))
        .or_else(|| try_emulate_gspr(ctx, ins))
}

fn try_emulate_gspr(ctx: &mut LoongArchContextFrame, ins: usize) -> Option<AxVCpuExitReason> {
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
        return Some(emulate_cpucfg(ctx, ins));
    }
    if matches(OPCODE_CACOP, OPCODE_CACOP_LEN) {
        return Some(emulate_cacop(ctx, ins));
    }
    if matches(OPCODE_IDLE, OPCODE_IDLE_LEN) {
        return Some(emulate_idle(ctx, ins));
    }
    if matches(OPCODE_CSRX, OPCODE_CSRX_LEN) {
        return Some(emulate_csrx(ctx, ins));
    }
    if matches(OPCODE_IOCSR, OPCODE_IOCSR_LEN) {
        return Some(emulate_iocsr(ctx, ins));
    }

    None
}

fn emulate_gspr(ctx: &mut LoongArchContextFrame) -> AxVCpuExitReason {
    let ins = get_guest_instruction(ctx);
    if let Some(reason) = try_emulate_gspr(ctx, ins) {
        return reason;
    }

    let pc = get_guest_pc(ctx);
    let fetch_gpa = direct_map_guest_addr_to_gpa(pc);
    AxVCpuExitReason::GuestInstructionFetch {
        addr: GuestPhysAddr::from(fetch_gpa),
    }
}

pub fn handle_exception_sync(ctx: &mut LoongArchContextFrame) -> AxResult<AxVCpuExitReason> {
    let ecode = get_exception_code(ctx);
    let esubcode = get_exception_subcode(ctx);
    trace_exception_context(ctx, ecode, esubcode);

    if is_host_tlb_refill(ctx) {
        let badv = get_badv(ctx);
        if should_inject_guest_virtual_fault(ctx, badv, true) {
            inject_guest_tlb_refill(ctx, badv);
            return Ok(AxVCpuExitReason::Nothing);
        }
        ctx.sepc = get_guest_pc(ctx);
        let gpa = direct_map_guest_addr_to_gpa(badv);
        let access_flags = get_refill_access_flags(ctx);
        if gpa < GUEST_RAM_START {
            log::warn!(
                "LoongArch low stage2 refill fault: gpa={:#x}, access={:?}, pc={:#x}, badv={:#x}, \
                 badi={:#x}, tlbrbadv={:#x}, pgdl={:#x}, pgdh={:#x}, pwcl={:#x}, pwch={:#x}, \
                 r12={:#x}, r13={:#x}",
                gpa,
                access_flags,
                get_guest_pc(ctx),
                badv,
                get_host_badi(ctx),
                ctx.gcsr_tlbrbadv,
                ctx.gcsr_pgdl,
                ctx.gcsr_pgdh,
                ctx.gcsr_pwcl,
                ctx.gcsr_pwch,
                ctx.x[12],
                ctx.x[13],
            );
        }
        return Ok(AxVCpuExitReason::NestedPageFault {
            addr: GuestPhysAddr::from(gpa),
            access_flags,
        });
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
        ECODE_GSPR => Ok(emulate_gspr(ctx)),
        ECODE_PIL | ECODE_PIS | ECODE_PIF | ECODE_PME | ECODE_PNR | ECODE_PNX | ECODE_PPI => {
            let badv = get_badv(ctx);
            if should_inject_guest_virtual_fault(ctx, badv, false) {
                inject_guest_regular_exception(ctx, ecode, esubcode, badv);
                return Ok(AxVCpuExitReason::Nothing);
            }
            ctx.sepc = get_guest_pc(ctx);
            let mut access_flags = MappingFlags::empty();
            if matches!(ecode, ECODE_PIS | ECODE_PME) {
                access_flags |= MappingFlags::WRITE;
            } else if ecode == ECODE_PIF {
                access_flags |= MappingFlags::EXECUTE;
            } else {
                access_flags |= MappingFlags::READ;
            }
            let gpa = direct_map_guest_addr_to_gpa(badv);
            if gpa < GUEST_RAM_START {
                log::warn!(
                    "LoongArch low stage2 page fault: ecode={:#x}, gpa={:#x}, access={:?}, \
                     pc={:#x}, badv={:#x}, badi={:#x}, tlbrbadv={:#x}, pgdl={:#x}, pgdh={:#x}, \
                     pwcl={:#x}, pwch={:#x}, r12={:#x}, r13={:#x}",
                    ecode,
                    gpa,
                    access_flags,
                    get_guest_pc(ctx),
                    badv,
                    get_host_badi(ctx),
                    ctx.gcsr_tlbrbadv,
                    ctx.gcsr_pgdl,
                    ctx.gcsr_pgdh,
                    ctx.gcsr_pwcl,
                    ctx.gcsr_pwch,
                    ctx.x[12],
                    ctx.x[13],
                );
            }
            Ok(AxVCpuExitReason::NestedPageFault {
                addr: GuestPhysAddr::from(gpa),
                access_flags,
            })
        }
        ECODE_INE => {
            let ins = get_guest_instruction(ctx);
            if let Some(exit_reason) = emulate_guest_pointer_access(ctx, ins) {
                Ok(exit_reason)
            } else if is_qemu_invalid_badi(ins) {
                let pc = get_guest_pc(ctx);
                let fetch_gpa = direct_map_guest_addr_to_gpa(pc);
                Ok(AxVCpuExitReason::GuestInstructionFetch {
                    addr: GuestPhysAddr::from(fetch_gpa),
                })
            } else if should_inject_guest_regular_exception(ctx) {
                inject_guest_regular_exception(ctx, ecode, esubcode, get_badv(ctx));
                Ok(AxVCpuExitReason::Nothing)
            } else {
                log::warn!(
                    "Unhandled LoongArch early INE: pc={:#x}, badi={:#x}",
                    get_guest_pc(ctx),
                    get_guest_instruction(ctx)
                );
                Ok(AxVCpuExitReason::FailEntry {
                    hardware_entry_failure_reason: ecode as u64,
                })
            }
        }
        ECODE_ADE | ECODE_ALE | ECODE_BCE | ECODE_SYS | ECODE_BP | ECODE_IPE | ECODE_FPDIS
        | ECODE_LSXDIS | ECODE_LASXDIS | ECODE_FPE | ECODE_WATCH | ECODE_BTDIS | ECODE_BTE
            if should_inject_guest_regular_exception(ctx) =>
        {
            inject_guest_regular_exception(ctx, ecode, esubcode, get_badv(ctx));
            Ok(AxVCpuExitReason::Nothing)
        }
        _ => {
            // During early boot the guest's exception vector table
            // (EENTRY) is not yet installed.  Skip the exception so
            // the guest can continue initialising.
            log::warn!(
                "LoongArch sync exception skipped (EENTRY=0): ecode={:#x}, pc={:#x}",
                ecode,
                get_guest_pc(ctx)
            );
            Ok(AxVCpuExitReason::Nothing)
        }
    };
    // When a timer interrupt is pending alongside a synchronous exception, the
    // sync exception wins in the hardware priority arbitration and the IRQ exit
    // is never taken. Forward the timer interrupt into the guest by setting the
    // timer bit in the guest ESTAT so that it is observed on the next VM entry.
    if get_guest_interrupt_status(ctx) & TIMER_BIT != 0 {
        forward_timer_interrupt(ctx);
    }
    result
}

pub fn handle_exception_irq(ctx: &mut LoongArchContextFrame) -> AxResult<AxVCpuExitReason> {
    let guest_is = get_guest_interrupt_status(ctx);
    let is = guest_is;

    if let Some(vector) = decode_interrupt_vector(is) {
        // Inject the timer interrupt into the guest by setting the timer bit
        // in the guest ESTAT. On the next VM entry RESTORE_GUEST_REGS will
        // write this to GCSR ESTAT, so the guest sees the interrupt.
        // Return ExternalInterrupt so that the vCPU loop calls
        // check_events() to process pending timer events.
        if vector == INT_TIMER {
            forward_timer_interrupt(ctx);
            return Ok(AxVCpuExitReason::ExternalInterrupt {
                vector: vector as u64,
            });
        }

        if (INT_HWI0..=INT_HWI7).contains(&vector) {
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
