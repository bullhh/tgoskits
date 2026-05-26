use core::sync::atomic::{AtomicUsize, Ordering};

use ax_errno::AxResult;
use axaddrspace::{GuestPhysAddr, MappingFlags};
use axvcpu::AxVCpuExitReason;

use crate::{
    context_frame::{LoongArchContextFrame, LoongArchGuestSystemRegisters},
    registers::{CSR_BADI, CSR_BADV, CSR_ECFG, CSR_ESTAT, INT_TIMER, csr_read},
};

const ECODE_HVC: usize = 0x17;
const ECODE_PIL: usize = 0x1;
const ECODE_PIS: usize = 0x2;
const ECODE_PIF: usize = 0x3;
const ECODE_PME: usize = 0x4;
const ECODE_PPI: usize = 0x5;
const ECODE_TLBR: usize = 0x8;
const ECODE_RSE: usize = 0x10;
const ECODE_GSPR: usize = 0x16;
const ECODE_INT: usize = 0x0;

const INSN_OP_SHIFT: usize = 26;
const INSN_OP_MASK: usize = 0x3f;
const INSN_RJ_SHIFT: usize = 5;
const INSN_REG_MASK: usize = 0x1f;
const CPUCFG_OP: usize = 0;
const CPUCFG_SUBOP: usize = 0x1b;
const CSR_OP: usize = 0x1;
const IOCSRRD_PREFIX_LEN: usize = 22;
const IOCSRRD_PREFIX: usize = 0x19200;
const IOCSRWR_PREFIX: usize = 0x19204;
const IDLE_PREFIX_LEN: usize = 17;
const IDLE_PREFIX: usize = 0xc91;
const INTERRUPT_PENDING_MASK: usize = (1 << 13) - 1;
const QEMU_VIRT_LOWMEM_END: usize = 0x1000_0000;
const QEMU_VIRT_HIGHMEM_BASE: usize = 0x8000_0000;
const QEMU_VIRT_HIGHMEM_END: usize = 0x9000_0000;
const QEMU_VIRT_MMIO_START: usize = 0x1000_0000;
const QEMU_VIRT_MMIO_END: usize = 0x3000_0000;
const USER_NULL_GUARD_END: usize = 0x1000;
const CRMD_PLV_MASK: usize = 0b11;
const CRMD_IE: usize = 1 << 2;
const CRMD_DA: usize = 1 << 3;
const CRMD_PG: usize = 1 << 4;
const CSR_ECFG_VS_SHIFT: usize = 16;
const CSR_ECFG_VS_MASK: usize = 0b111 << CSR_ECFG_VS_SHIFT;
const CSR_TLBRERA_ISTLBR: usize = 1;
const CSR_TLBREHI_PS_MASK: usize = 0x3f;
const CSR_TLBREHI_VPPN_MASK: usize = 0x0000_ffff_ffff_e000;
const IOCSR_VERSION: usize = 0x0;
const IOCSR_FEATURES: usize = 0x8;
const IOCSR_VENDOR: usize = 0x10;
const IOCSR_CPUNAME: usize = 0x20;
const IOCSR_NODECNT: usize = 0x408;
const IOCSR_MISC_FUNC: usize = 0x420;
const IOCSRF_MSI: usize = 1 << 2;
const IOCSRF_EXTIOI: usize = 1 << 3;
const IOCSRF_CSRIPI: usize = 1 << 4;
const IOCSR_MISC_EXTIOI_EN: usize = 1 << 48;
const IOCSR_IPI_STATUS: usize = 0x1000;
const IOCSR_IPI_EN: usize = 0x1004;
const IOCSR_IPI_SET: usize = 0x1008;
const IOCSR_IPI_CLEAR: usize = 0x100c;
const EIOINTC_REG_NODEMAP: usize = 0x14a0;
const EIOINTC_REG_IPMAP: usize = 0x14c0;
const EIOINTC_REG_ENABLE: usize = 0x1600;
const EIOINTC_REG_BOUNCE: usize = 0x1680;
const EIOINTC_REG_ISR: usize = 0x1800;
const EIOINTC_REG_COREMAP: usize = 0x1c00;
const CPUCFG2_FP: usize = 1 << 0;
const CPUCFG2_FP_SP: usize = 1 << 1;
const CPUCFG2_FP_DP: usize = 1 << 2;
const CPUCFG2_FP_VER_1: usize = 1 << 3;
const CPUCFG2_LVZ_VER_1: usize = 1 << 11;
const CPUCFG2_LLFTP: usize = 1 << 14;
const CPUCFG2_LLFTP_VER_1: usize = 1 << 15;
const CPUCFG2_LSPW: usize = 1 << 21;
const CPUCFG2_LAM: usize = 1 << 22;

static LOGGED_GUEST_TLB_REFILLS: AtomicUsize = AtomicUsize::new(0);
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

fn get_exception_code() -> usize {
    let estat = unsafe { csr_read::<CSR_ESTAT>() };
    (estat >> 16) & 0x3f
}

fn get_exception_subcode() -> usize {
    let estat = unsafe { csr_read::<CSR_ESTAT>() };
    (estat >> 22) & 0x1ff
}

fn get_badv() -> usize {
    unsafe { csr_read::<CSR_BADV>() }
}

fn get_badi() -> usize {
    unsafe { csr_read::<CSR_BADI>() }
}

pub(crate) fn current_badi() -> usize {
    get_badi()
}

pub fn handle_exception_sync(
    ctx: &mut LoongArchContextFrame,
    guest_regs: &mut LoongArchGuestSystemRegisters,
    cpu_id: usize,
) -> AxResult<AxVCpuExitReason> {
    let ecode = get_exception_code();
    let esubcode = get_exception_subcode();

    log::trace!(
        "LoongArch handle_exception_sync: ecode={:#x}, esubcode={:#x}, sepc={:#x}",
        ecode,
        esubcode,
        ctx.sepc
    );

    match ecode {
        ECODE_INT => handle_exception_irq(ctx),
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
            ctx.sepc += 4;
            Ok(AxVCpuExitReason::Hypercall { nr, args })
        }
        ECODE_PIL | ECODE_PIS | ECODE_PIF | ECODE_PME | ECODE_PPI => {
            let badv = get_badv();
            if is_guest_virtual_fault(ctx, guest_regs, badv) {
                inject_guest_page_fault(ctx, guest_regs, ecode, get_exception_subcode(), badv);
                return Ok(AxVCpuExitReason::Nothing);
            }

            log::trace!(
                "LoongArch nested fault: ecode={:#x}, sepc={:#x}, badv={:#x}",
                ecode,
                ctx.sepc,
                badv
            );
            let mut access_flags = MappingFlags::empty();
            if matches!(ecode, ECODE_PIS | ECODE_PME) {
                access_flags |= MappingFlags::WRITE;
            } else if ecode == ECODE_PIF {
                access_flags |= MappingFlags::EXECUTE;
            } else {
                access_flags |= MappingFlags::READ;
            }
            Ok(AxVCpuExitReason::NestedPageFault {
                addr: GuestPhysAddr::from(badv),
                access_flags,
            })
        }
        ECODE_TLBR => {
            let badv = get_badv();
            if is_guest_virtual_fault(ctx, guest_regs, badv) {
                inject_guest_tlb_refill(ctx, guest_regs, ECODE_PIL, 0, badv);
                Ok(AxVCpuExitReason::Nothing)
            } else {
                Ok(AxVCpuExitReason::NestedPageFault {
                    addr: GuestPhysAddr::from(badv),
                    access_flags: MappingFlags::READ,
                })
            }
        }
        ECODE_RSE => Ok(AxVCpuExitReason::Halt),
        ECODE_GSPR => handle_gspr(ctx, guest_regs, cpu_id, get_badi()),
        _ => panic!(
            "Unhandled synchronous exception: ecode={:#x}, esubcode={:#x}, sepc={:#x}, \
             badv={:#x}, badi={:#x}",
            ecode,
            esubcode,
            ctx.sepc,
            get_badv(),
            get_badi()
        ),
    }
}

fn is_guest_physical_fault(badv: usize) -> bool {
    (badv < QEMU_VIRT_LOWMEM_END)
        || (QEMU_VIRT_HIGHMEM_BASE..QEMU_VIRT_HIGHMEM_END).contains(&badv)
        || (QEMU_VIRT_MMIO_START..QEMU_VIRT_MMIO_END).contains(&badv)
}

fn is_guest_virtual_fault(
    ctx: &LoongArchContextFrame,
    guest_regs: &LoongArchGuestSystemRegisters,
    badv: usize,
) -> bool {
    guest_paging_enabled(ctx, guest_regs)
        && (guest_user_mode(ctx, guest_regs) || !is_guest_physical_fault(badv))
        && (badv < USER_NULL_GUARD_END || !is_guest_physical_fault(badv))
}

fn guest_paging_enabled(
    ctx: &LoongArchContextFrame,
    guest_regs: &LoongArchGuestSystemRegisters,
) -> bool {
    ((ctx.crmd | guest_regs.gcrmd) & CRMD_PG) != 0
}

fn guest_user_mode(
    ctx: &LoongArchContextFrame,
    guest_regs: &LoongArchGuestSystemRegisters,
) -> bool {
    ((ctx.crmd | guest_regs.gcrmd) & CRMD_PLV_MASK) == CRMD_PLV_MASK
}

fn inject_guest_page_fault(
    ctx: &mut LoongArchContextFrame,
    guest_regs: &mut LoongArchGuestSystemRegisters,
    ecode: usize,
    esubcode: usize,
    badv: usize,
) {
    inject_guest_regular_exception(ctx, guest_regs, ecode, esubcode, badv);
}

fn inject_guest_tlb_refill(
    ctx: &mut LoongArchContextFrame,
    guest_regs: &mut LoongArchGuestSystemRegisters,
    _ecode: usize,
    _esubcode: usize,
    badv: usize,
) {
    let logged = LOGGED_GUEST_TLB_REFILLS.fetch_add(1, Ordering::Relaxed);
    if logged < 8 {
        log::info!(
            "LoongArch guest TLB refill: sepc={:#x}, badv={:#x}, tlbrentry={:#x}, crmd={:#x}, \
             gcrmd={:#x}",
            ctx.sepc,
            badv,
            guest_regs.gtlbrentry,
            ctx.crmd,
            guest_regs.gcrmd,
        );
    }

    guest_regs.gtlbrbadv = badv;
    let page_shift = guest_regs.gstlbps & CSR_TLBREHI_PS_MASK;
    let page_mask = if page_shift < usize::BITS as usize {
        (1usize << page_shift) - 1
    } else {
        usize::MAX
    };
    let vppn = badv & !page_mask & CSR_TLBREHI_VPPN_MASK;
    guest_regs.gtlbrehi =
        (guest_regs.gtlbrehi & !(CSR_TLBREHI_VPPN_MASK | CSR_TLBREHI_PS_MASK)) | vppn | page_shift;
    guest_regs.gtlbrera = (ctx.sepc & !0x3) | CSR_TLBRERA_ISTLBR;
    guest_regs.gtlbrprmd = (guest_regs.gtlbrprmd & !0b111)
        | (guest_regs.gcrmd & CRMD_PLV_MASK)
        | (guest_regs.gcrmd & CRMD_IE);
    guest_regs.gcrmd = (guest_regs.gcrmd | CRMD_DA) & !(CRMD_PG | CRMD_PLV_MASK | CRMD_IE);
    ctx.crmd = guest_regs.gcrmd;
    ctx.sepc = guest_regs.gtlbrentry;
}

fn inject_guest_regular_exception(
    ctx: &mut LoongArchContextFrame,
    guest_regs: &mut LoongArchGuestSystemRegisters,
    ecode: usize,
    esubcode: usize,
    badv: usize,
) {
    guest_regs.gbadv = badv;
    guest_regs.gtlbehi = badv & !0x1fff;
    ctx.estat = (ctx.estat & !((0x3f << 16) | (0x1ff << 22)))
        | ((ecode & 0x3f) << 16)
        | ((esubcode & 0x1ff) << 22);
    guest_regs.gprmd = (guest_regs.gprmd & !0b111)
        | (guest_regs.gcrmd & CRMD_PLV_MASK)
        | (guest_regs.gcrmd & CRMD_IE);
    guest_regs.gera = ctx.sepc;
    guest_regs.gcrmd &= !(CRMD_PLV_MASK | CRMD_IE);
    ctx.crmd = guest_regs.gcrmd;
    ctx.sepc = guest_regs.geentry + ecode * guest_exception_vector_size(guest_regs.gecfg);
}

fn guest_exception_vector_size(gecfg: usize) -> usize {
    let vs = (gecfg & CSR_ECFG_VS_MASK) >> CSR_ECFG_VS_SHIFT;
    if vs == 0 { 0 } else { (1 << vs) * 4 }
}

fn handle_gspr(
    ctx: &mut LoongArchContextFrame,
    guest_regs: &mut LoongArchGuestSystemRegisters,
    cpu_id: usize,
    insn: usize,
) -> AxResult<AxVCpuExitReason> {
    if is_cpucfg(insn) {
        let rd = insn & INSN_REG_MASK;
        let rj = (insn >> INSN_RJ_SHIFT) & INSN_REG_MASK;
        let index = ctx.gpr(rj);
        ctx.set_gpr(rd, la464_cpucfg(index));
        ctx.sepc += 4;
        return Ok(AxVCpuExitReason::Nothing);
    }

    if is_csr(insn) {
        handle_guest_csr(ctx, guest_regs, cpu_id, insn);
        return Ok(AxVCpuExitReason::Nothing);
    }

    if is_iocsr_read(insn) {
        let rd = insn & INSN_REG_MASK;
        let rj = (insn >> INSN_RJ_SHIFT) & INSN_REG_MASK;
        let addr = ctx.gpr(rj);
        let value = read_guest_iocsr(guest_regs, addr, iocsr_access_len(insn));
        ctx.set_gpr(rd, value);
        ctx.sepc += 4;
        return Ok(AxVCpuExitReason::Nothing);
    }

    if is_iocsr_write(insn) {
        let rd = insn & INSN_REG_MASK;
        let rj = (insn >> INSN_RJ_SHIFT) & INSN_REG_MASK;
        let addr = ctx.gpr(rj);
        write_guest_iocsr(guest_regs, addr, iocsr_access_len(insn), ctx.gpr(rd));
        ctx.sepc += 4;
        return Ok(AxVCpuExitReason::Nothing);
    }

    if is_idle(insn) {
        ctx.sepc += 4;
        return Ok(AxVCpuExitReason::ExternalInterrupt {
            vector: INT_TIMER as u64,
        });
    }

    panic!(
        "Unhandled synchronous exception: ecode={:#x}, esubcode={:#x}, sepc={:#x}, badv={:#x}, \
         badi={:#x}",
        ECODE_GSPR,
        get_exception_subcode(),
        ctx.sepc,
        get_badv(),
        insn
    )
}

fn is_cpucfg(insn: usize) -> bool {
    ((insn >> INSN_OP_SHIFT) & INSN_OP_MASK) == CPUCFG_OP && ((insn >> 10) & 0xffff) == CPUCFG_SUBOP
}

fn is_csr(insn: usize) -> bool {
    ((insn >> INSN_OP_SHIFT) & INSN_OP_MASK) == CSR_OP
}

fn handle_guest_csr(
    ctx: &mut LoongArchContextFrame,
    guest_regs: &mut LoongArchGuestSystemRegisters,
    cpu_id: usize,
    insn: usize,
) {
    let rd = insn & INSN_REG_MASK;
    let rj = (insn >> INSN_RJ_SHIFT) & INSN_REG_MASK;
    let csr = (insn >> 10) & 0xffff;

    let old = read_guest_csr(ctx, guest_regs, cpu_id, csr);
    match rj {
        0 => {
            ctx.set_gpr(rd, old);
        }
        1 => {
            write_guest_csr(ctx, guest_regs, csr, ctx.gpr(rd));
            ctx.set_gpr(rd, old);
        }
        _ => {
            let mask = ctx.gpr(rj);
            let value = (old & !mask) | (ctx.gpr(rd) & mask);
            write_guest_csr(ctx, guest_regs, csr, value);
            ctx.set_gpr(rd, old);
        }
    }
    ctx.sepc += 4;
}

fn read_guest_csr(
    ctx: &LoongArchContextFrame,
    guest_regs: &LoongArchGuestSystemRegisters,
    _cpu_id: usize,
    csr: usize,
) -> usize {
    match csr {
        0x0 => ctx.crmd,
        0x1 => ctx.prmd,
        0x2 => ctx.euen,
        0x3 => guest_regs.gmisc,
        0x4 => guest_regs.gecfg,
        0x5 => ctx.estat,
        0x6 => guest_regs.gera,
        0x7 => guest_regs.gbadv,
        0x8 => guest_regs.gbadi,
        0xc => guest_regs.geentry,
        0x10 => guest_regs.gtlbidx,
        0x11 => guest_regs.gtlbehi,
        0x12 => guest_regs.gtlbelo0,
        0x13 => guest_regs.gtlbelo1,
        0x18 => guest_regs.gasid,
        0x19 => guest_regs.gpgdl,
        0x1a => guest_regs.gpgdh,
        0x1b => guest_regs.gpgd,
        0x1c => guest_regs.gpwcl,
        0x1d => guest_regs.gpwch,
        0x1e => guest_regs.gstlbps,
        0x1f => guest_regs.grvacfg,
        0x20 => guest_regs.gcpuid,
        0x21 => guest_regs.gprcfg1,
        0x22 => guest_regs.gprcfg2,
        0x23 => guest_regs.gprcfg3,
        0x30..=0x3f => guest_regs.gsave[csr - 0x30],
        0x40 => guest_regs.gtmid,
        0x41 => guest_regs.gtcfg,
        0x42 => guest_regs.gtval,
        0x43 => guest_regs.gcntc,
        0x44 => guest_regs.gticlr,
        0x60 => guest_regs.gllbctl,
        0x88 => guest_regs.gtlbrentry,
        0x89 => guest_regs.gtlbrbadv,
        0x8a => guest_regs.gtlbrera,
        0x8b => guest_regs.gtlbrsave,
        0x8c => guest_regs.gtlbrelo0,
        0x8d => guest_regs.gtlbrelo1,
        0x8e => guest_regs.gtlbrehi,
        0x8f => guest_regs.gtlbrprmd,
        0x90 => guest_regs.gmerrctl,
        0x91 => guest_regs.gmerrinfo1,
        0x92 => guest_regs.gmerrinfo2,
        0x93 => guest_regs.gmerrentry,
        0x94 => guest_regs.gmerrera,
        0x95 => guest_regs.gmerrsave,
        0x180..=0x183 => guest_regs.gdmw[csr - 0x180],
        _ => {
            log::debug!("LoongArch guest read unsupported CSR {csr:#x}; returning 0");
            0
        }
    }
}

fn write_guest_csr(
    ctx: &mut LoongArchContextFrame,
    guest_regs: &mut LoongArchGuestSystemRegisters,
    csr: usize,
    value: usize,
) {
    match csr {
        0x0 => {
            ctx.crmd = value;
            guest_regs.gcrmd = value;
        }
        0x1 => {
            ctx.prmd = value;
            guest_regs.gprmd = value;
        }
        0x2 => {
            ctx.euen = value;
            guest_regs.geuen = value;
        }
        0x3 => guest_regs.gmisc = value,
        0x4 => guest_regs.gecfg = value,
        0x5 => ctx.estat = (ctx.estat & !0x3) | (value & 0x3),
        0x6 => guest_regs.gera = value,
        0x7 => guest_regs.gbadv = value,
        0x8 => guest_regs.gbadi = value,
        0xc => guest_regs.geentry = value,
        0x10 => guest_regs.gtlbidx = value,
        0x11 => guest_regs.gtlbehi = value,
        0x12 => guest_regs.gtlbelo0 = value,
        0x13 => guest_regs.gtlbelo1 = value,
        0x18 => guest_regs.gasid = (guest_regs.gasid & !0x3ff) | (value & 0x3ff),
        0x19 => guest_regs.gpgdl = value,
        0x1a => guest_regs.gpgdh = value,
        0x1b => guest_regs.gpgd = value,
        0x1c => guest_regs.gpwcl = value,
        0x1d => guest_regs.gpwch = value,
        0x1e => guest_regs.gstlbps = value,
        0x1f => guest_regs.grvacfg = value,
        0x20 => guest_regs.gcpuid = value,
        0x21 => guest_regs.gprcfg1 = value,
        0x22 => guest_regs.gprcfg2 = value,
        0x23 => guest_regs.gprcfg3 = value,
        0x30..=0x3f => guest_regs.gsave[csr - 0x30] = value,
        0x40 => guest_regs.gtmid = value,
        0x41 => guest_regs.gtcfg = value,
        0x42 => guest_regs.gtval = value,
        0x43 => guest_regs.gcntc = value,
        0x44 => {
            guest_regs.gticlr = value;
            if value & 1 != 0 {
                ctx.estat &= !(1 << INT_TIMER);
            }
        }
        0x60 => guest_regs.gllbctl = value,
        0x88 => guest_regs.gtlbrentry = value,
        0x89 => guest_regs.gtlbrbadv = value,
        0x8a => guest_regs.gtlbrera = value,
        0x8b => guest_regs.gtlbrsave = value,
        0x8c => guest_regs.gtlbrelo0 = value,
        0x8d => guest_regs.gtlbrelo1 = value,
        0x8e => guest_regs.gtlbrehi = value,
        0x8f => guest_regs.gtlbrprmd = value,
        0x90 => guest_regs.gmerrctl = value,
        0x91 => guest_regs.gmerrinfo1 = value,
        0x92 => guest_regs.gmerrinfo2 = value,
        0x93 => guest_regs.gmerrentry = value,
        0x94 => guest_regs.gmerrera = value,
        0x95 => guest_regs.gmerrsave = value,
        0x180..=0x183 => guest_regs.gdmw[csr - 0x180] = value,
        _ => log::debug!(
            "LoongArch guest ignored unsupported CSR write: csr={csr:#x}, value={value:#x}"
        ),
    }
}

fn la464_cpucfg(index: usize) -> usize {
    match index {
        0 => 0x0014_c010,
        1 => 0x03f2_f2fe,
        2 => {
            CPUCFG2_FP
                | CPUCFG2_FP_SP
                | CPUCFG2_FP_DP
                | CPUCFG2_FP_VER_1
                | CPUCFG2_LVZ_VER_1
                | CPUCFG2_LLFTP
                | CPUCFG2_LLFTP_VER_1
                | CPUCFG2_LSPW
                | CPUCFG2_LAM
        }
        4 => 100_000_000,
        5 => 0x0001_0001,
        16 => 0x0000_2c3d,
        17 | 18 => 0x0608_0003,
        19 => 0x0608_000f,
        20 => 0x060e_000f,
        _ => 0,
    }
}

fn read_guest_iocsr(
    guest_regs: &mut LoongArchGuestSystemRegisters,
    addr: usize,
    len: usize,
) -> usize {
    let value = match addr {
        IOCSR_VERSION => 0x11,
        IOCSR_FEATURES => IOCSRF_MSI | IOCSRF_EXTIOI | IOCSRF_CSRIPI,
        IOCSR_VENDOR => 0x6e6f_7367_6e6f_6f4c,
        IOCSR_CPUNAME => 0x3030_3035_4133,
        IOCSR_NODECNT => 1,
        IOCSR_MISC_FUNC => guest_regs.giocsr_misc | IOCSR_MISC_EXTIOI_EN,
        IOCSR_IPI_STATUS | IOCSR_IPI_EN => 0,
        EIOINTC_REG_NODEMAP..=0x14bf => {
            read_u32_slots(&guest_regs.gextioi_nodemap, addr, EIOINTC_REG_NODEMAP, len)
        }
        EIOINTC_REG_IPMAP..=0x14c7 => {
            read_u32_slots(&guest_regs.gextioi_ipmap, addr, EIOINTC_REG_IPMAP, len)
        }
        EIOINTC_REG_ENABLE..=0x161f => {
            read_u32_slots(&guest_regs.gextioi_enable, addr, EIOINTC_REG_ENABLE, len)
        }
        EIOINTC_REG_BOUNCE..=0x169f => {
            read_u32_slots(&guest_regs.gextioi_bounce, addr, EIOINTC_REG_BOUNCE, len)
        }
        EIOINTC_REG_ISR..=0x181f => {
            read_u32_slots(&guest_regs.gextioi_isr, addr, EIOINTC_REG_ISR, len)
        }
        EIOINTC_REG_COREMAP..=0x1cff => {
            read_u32_slots(&guest_regs.gextioi_coremap, addr, EIOINTC_REG_COREMAP, len)
        }
        _ => {
            log::debug!("LoongArch guest read unsupported IOCSR: addr={addr:#x}, len={len}");
            0
        }
    };
    sign_extend_iocsr_value(value, len)
}

fn write_guest_iocsr(
    guest_regs: &mut LoongArchGuestSystemRegisters,
    addr: usize,
    len: usize,
    value: usize,
) {
    match addr {
        IOCSR_MISC_FUNC => guest_regs.giocsr_misc = value,
        IOCSR_IPI_EN | IOCSR_IPI_SET | IOCSR_IPI_CLEAR => {}
        EIOINTC_REG_NODEMAP..=0x14bf => write_u32_slots(
            &mut guest_regs.gextioi_nodemap,
            addr,
            EIOINTC_REG_NODEMAP,
            len,
            value,
        ),
        EIOINTC_REG_IPMAP..=0x14c7 => write_u32_slots(
            &mut guest_regs.gextioi_ipmap,
            addr,
            EIOINTC_REG_IPMAP,
            len,
            value,
        ),
        EIOINTC_REG_ENABLE..=0x161f => write_u32_slots(
            &mut guest_regs.gextioi_enable,
            addr,
            EIOINTC_REG_ENABLE,
            len,
            value,
        ),
        EIOINTC_REG_BOUNCE..=0x169f => write_u32_slots(
            &mut guest_regs.gextioi_bounce,
            addr,
            EIOINTC_REG_BOUNCE,
            len,
            value,
        ),
        EIOINTC_REG_ISR..=0x181f => {
            let index = (addr - EIOINTC_REG_ISR) >> 2;
            if let Some(slot) = guest_regs.gextioi_isr.get_mut(index) {
                *slot &= !(value as u32);
            }
            if len == 8
                && let Some(slot) = guest_regs.gextioi_isr.get_mut(index + 1)
            {
                *slot &= !((value >> 32) as u32);
            }
        }
        EIOINTC_REG_COREMAP..=0x1cff => write_u32_slots(
            &mut guest_regs.gextioi_coremap,
            addr,
            EIOINTC_REG_COREMAP,
            len,
            value,
        ),
        _ => {
            log::debug!(
                "LoongArch guest ignored unsupported IOCSR write: addr={addr:#x}, len={len}, \
                 value={value:#x}"
            );
        }
    }
}

pub(crate) fn set_guest_eiointc_pending(
    guest_regs: &mut LoongArchGuestSystemRegisters,
    vector: usize,
) {
    let index = vector >> 5;
    if let Some(slot) = guest_regs.gextioi_isr.get_mut(index) {
        *slot |= 1u32 << (vector & 0x1f);
    }
}

fn read_u32_slots<const N: usize>(slots: &[u32; N], addr: usize, base: usize, len: usize) -> usize {
    let index = (addr - base) >> 2;
    let value = slots.get(index).copied().unwrap_or(0) as usize;
    if len == 8 {
        value | ((slots.get(index + 1).copied().unwrap_or(0) as usize) << 32)
    } else {
        value
    }
}

fn write_u32_slots<const N: usize>(
    slots: &mut [u32; N],
    addr: usize,
    base: usize,
    len: usize,
    value: usize,
) {
    let index = (addr - base) >> 2;
    if let Some(slot) = slots.get_mut(index) {
        *slot = value as u32;
    }
    if len == 8
        && let Some(slot) = slots.get_mut(index + 1)
    {
        *slot = (value >> 32) as u32;
    }
}

fn sign_extend_iocsr_value(value: usize, len: usize) -> usize {
    match len {
        1 => (value as i8) as isize as usize,
        2 => (value as i16) as isize as usize,
        4 => (value as i32) as isize as usize,
        8 => value,
        _ => 0,
    }
}

fn iocsr_prefix(insn: usize) -> usize {
    insn >> (32 - IOCSRRD_PREFIX_LEN)
}

fn iocsr_access_len(insn: usize) -> usize {
    match iocsr_prefix(insn) & 0x3 {
        0 => 1,
        1 => 2,
        2 => 4,
        _ => 8,
    }
}

fn is_iocsr_read(insn: usize) -> bool {
    (IOCSRRD_PREFIX..=IOCSRRD_PREFIX + 3).contains(&iocsr_prefix(insn))
}

fn is_iocsr_write(insn: usize) -> bool {
    (IOCSRWR_PREFIX..=IOCSRWR_PREFIX + 3).contains(&iocsr_prefix(insn))
}

fn is_idle(insn: usize) -> bool {
    (insn >> (32 - IDLE_PREFIX_LEN)) == IDLE_PREFIX
}

pub fn handle_exception_irq(_ctx: &mut LoongArchContextFrame) -> AxResult<AxVCpuExitReason> {
    let estat = unsafe { csr_read::<CSR_ESTAT>() };
    let ecfg = unsafe { csr_read::<CSR_ECFG>() };
    let enabled_pending = estat & ecfg & INTERRUPT_PENDING_MASK;
    let pending = if enabled_pending != 0 {
        enabled_pending
    } else {
        estat & INTERRUPT_PENDING_MASK
    };

    if pending == 0 {
        log::debug!(
            "LoongArch IRQ exit without pending interrupt: ESTAT={estat:#x}, ECFG={ecfg:#x}"
        );
        return Ok(AxVCpuExitReason::Nothing);
    }

    Ok(AxVCpuExitReason::ExternalInterrupt {
        vector: pending.trailing_zeros() as u64,
    })
}

#[cfg(target_arch = "loongarch64")]
core::arch::global_asm!(include_str!("exception.S"));

#[cfg(target_arch = "loongarch64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn vmexit_trampoline() -> ! {
    core::arch::naked_asm!(
        "addi.d $t0, $sp, {host_stack_top_offset}",
        "ld.d $t1, $t0, 0",
        "move $sp, $t1",
        "csrrd $t1, 0x35",
        "csrwr $t1, 0xc",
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
        host_stack_top_offset = const core::mem::size_of::<LoongArchContextFrame>(),
    )
}
