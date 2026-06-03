#[cfg(target_arch = "loongarch64")]
use core::sync::atomic::{AtomicUsize, Ordering};

use ax_errno::AxResult;
#[cfg(not(target_arch = "loongarch64"))]
use ax_errno::ax_err;
#[cfg(target_arch = "loongarch64")]
use ax_memory_addr::VirtAddr;
#[cfg(target_arch = "loongarch64")]
use ax_page_table_multiarch::PageSize;
#[cfg(target_arch = "loongarch64")]
use ax_page_table_multiarch::loongarch64::LA64MetaData;
use axaddrspace::{GuestPhysAddr, HostPhysAddr, MappingFlags};
use axvcpu::{AxArchVCpu, AxVCpuExitReason};
use axvisor_api::vmm::{VCpuId, VMId};
#[cfg(target_arch = "loongarch64")]
use axvisor_api::{memory, time::ticks_to_nanos};
#[cfg(target_arch = "loongarch64")]
use loongArch64::register::prmd;

#[cfg(target_arch = "loongarch64")]
use crate::exception::{TrapKind, handle_exception_irq, handle_exception_sync};
use crate::{
    context_frame::LoongArchContextFrame,
    registers::{
        CSR_ASID, CSR_CRMD, CSR_GCTL, CSR_GSTAT, CSR_GTLBC, CSR_KSAVE_KSP, CSR_PGDH, CSR_PGDL,
        CSR_PRMD, CSR_PWCH, CSR_PWCL, CSR_STLBPS, CSR_TLBEHI, CSR_TLBELO0, CSR_TLBELO1, CSR_TLBIDX,
        CSR_TLBREHI, CSR_TLBRELO0, CSR_TLBRELO1, CSR_TLBRENTRY, CSR_TLBRERA, INT_HWI0, INT_HWI7,
        INT_IPI, INT_TIMER, csr_read, csr_write, gcfg_set_gpm_num, gcfg_set_matc, gcfg_set_toci,
        gcfg_set_toe, gcfg_set_tohu, gcfg_set_top, gcfg_set_topi, gcfg_set_toti, get_ecfg_vs,
        gstat_set_gid, gstat_set_pvm, gtlbc_set_tgid, gtlbc_set_use_tgid, set_ecfg_line_enabled,
        set_ecfg_vs,
    },
};

#[cfg(target_arch = "loongarch64")]
unsafe extern "C" {
    fn _run_guest(ctx: *mut LoongArchContextFrame) -> !;
    fn _guest_tlb_refill_vector();
    static _exception_vectors: u8;
    safe static _stext: [u8; 0];
    safe static _ekernel: [u8; 0];
}

#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_SP: usize = 0;

#[cfg(target_arch = "loongarch64")]
unsafe fn save_host_sp() {
    let sp: usize;
    core::arch::asm!("move {0}, $sp", out(reg) sp);
    HOST_SP.write_current_raw(sp);
}

#[repr(C)]
#[derive(Debug)]
pub struct LoongArchVCpu {
    pub ctx: LoongArchContextFrame,
    #[allow(dead_code)]
    host_stack_top: usize,
    stage2_root: HostPhysAddr,
    vm_id: VMId,
    vcpu_id: VCpuId,
    cpu_id: usize,
    guest_timer_token: Option<usize>,
    #[cfg(target_arch = "loongarch64")]
    last_timer_state: (usize, usize, usize, usize),
}

#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_STAGE2_PGDL: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_STAGE2_PGDH: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_STAGE2_PWCL: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_STAGE2_PWCH: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_STAGE2_STLBPS: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_STAGE2_TLBRENTRY: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_STAGE2_ASID: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_CRMD: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_PRMD: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_KSAVE_KSP: usize = 0;
#[cfg(target_arch = "loongarch64")]
static STAGE2_TLB_FILL_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static GUEST_ENTRY_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static GUEST_ENTRY_TLB_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static STAGE2_INSN_COMPARE_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static STAGE2_DATA_COMPARE_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static STAGE2_BOOTINFO_WINDOW_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static STAGE2_MAPPING_HOOK_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static HV_CONFIG_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static GUEST_TIMER_STATE_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static INJECT_INTERRUPT_CTX_LOGS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "loongarch64")]
static STAGE2_MTLB_NEXT: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_arch = "loongarch64")]
const CSR_CRMD_IE: usize = 1 << 2;
#[cfg(target_arch = "loongarch64")]
const LOCAL_INTERRUPT_MASK: usize = (1 << (INT_IPI + 1)) - 1;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_GUEST_EXIT_EENTRY: usize = 0;
#[cfg(target_arch = "loongarch64")]
#[ax_percpu::def_percpu]
static HOST_ECFG_VS: usize = 0;

#[cfg(target_arch = "loongarch64")]
const GUEST_RESET_CRMD_DIRECT: usize = 1 << 3;
#[cfg(target_arch = "loongarch64")]
const GUEST_BOOT_PRMD: usize = 1 << 2;
#[cfg(target_arch = "loongarch64")]
const GUEST_DMW_DA_BITS: usize = 48;
#[cfg(target_arch = "loongarch64")]
const GUEST_DMW_PLV0: usize = 1 << 0;
#[cfg(target_arch = "loongarch64")]
const GUEST_DMW_MAT_CC: usize = 1 << 4;
#[cfg(target_arch = "loongarch64")]
const GUEST_BOOT_VSEG: usize = 0x9000;
#[cfg(target_arch = "loongarch64")]
const GUEST_BOOT_DMW: usize =
    (GUEST_BOOT_VSEG << GUEST_DMW_DA_BITS) | GUEST_DMW_PLV0 | GUEST_DMW_MAT_CC;
#[cfg(target_arch = "loongarch64")]
const TLB_PAGE_SIZE_4K: usize = 12;
#[cfg(target_arch = "loongarch64")]
const TLBIDX_PS_SHIFT: usize = 24;
#[cfg(target_arch = "loongarch64")]
const STAGE2_ASID: usize = 1;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_STLB_SIZE: usize = 2048;
#[cfg(target_arch = "loongarch64")]
const LOONGARCH_MTLB_SIZE: usize = 64;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_VALID: usize = 1 << 0;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_DIRTY: usize = 1 << 1;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_MAT_CC: usize = 1 << 4;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_MAT_SUC: usize = 0;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_NR: usize = 1 << 61;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_NX: usize = 1 << 62;

#[cfg(target_arch = "loongarch64")]
fn direct_map_stage2_debug_va(gpa: usize) -> usize {
    (GUEST_BOOT_VSEG << GUEST_DMW_DA_BITS) | gpa
}

#[cfg(target_arch = "loongarch64")]
fn host_kernel_word32(addr: usize) -> Option<u32> {
    let start = _stext.as_ptr() as usize;
    let end = _ekernel.as_ptr() as usize;
    if (start..end).contains(&addr) {
        Some(unsafe { core::ptr::read_unaligned(addr as *const u32) })
    } else {
        None
    }
}

#[derive(Clone, Debug, Default)]
pub struct LoongArchVCpuCreateConfig {
    pub cpu_id: usize,
    pub dtb_addr: usize,
    pub boot_args: [usize; 3],
    pub boot_stack_top: usize,
}

#[derive(Clone, Debug, Default)]
pub struct LoongArchVCpuSetupConfig {
    pub passthrough_interrupt: bool,
    pub passthrough_timer: bool,
}

impl AxArchVCpu for LoongArchVCpu {
    type CreateConfig = LoongArchVCpuCreateConfig;
    type SetupConfig = LoongArchVCpuSetupConfig;

    fn new(_vm_id: usize, _vcpu_id: usize, config: Self::CreateConfig) -> AxResult<Self> {
        let mut ctx = LoongArchContextFrame::default();
        if config.boot_args != [0; 3] {
            // Linux EFI-style boot
            ctx.set_argument(config.boot_args[0]);
            ctx.set_a1(config.boot_args[1]);
            ctx.set_a2(config.boot_args[2]);
            ctx.set_gpr(3, config.boot_stack_top);
        } else {
            // default direct boot convention
            ctx.set_argument(config.cpu_id);
            ctx.set_a1(config.dtb_addr);
        }

        Ok(Self {
            ctx,
            host_stack_top: 0,
            stage2_root: HostPhysAddr::from_usize(0),
            vm_id: _vm_id,
            vcpu_id: _vcpu_id,
            cpu_id: config.cpu_id,
            guest_timer_token: None,
            #[cfg(target_arch = "loongarch64")]
            last_timer_state: (usize::MAX, usize::MAX, usize::MAX, usize::MAX),
        })
    }

    fn set_entry(&mut self, entry: GuestPhysAddr) -> AxResult {
        self.ctx.sepc = entry.as_usize();
        self.ctx.gcsr_era = entry.as_usize();
        Ok(())
    }

    fn set_ept_root(&mut self, ept_root: HostPhysAddr) -> AxResult {
        self.stage2_root = ept_root;
        Ok(())
    }

    fn setup(&mut self, config: Self::SetupConfig) -> AxResult {
        self.init_hv(config);
        Ok(())
    }

    fn run(&mut self) -> AxResult<AxVCpuExitReason> {
        #[cfg(target_arch = "loongarch64")]
        {
            unsafe {
                self.enable_guest_mode();
            }
            if GUEST_ENTRY_LOGS.fetch_add(1, Ordering::Relaxed) < 4 {
                let (tlbidx, tlbehi, tlbelo0, tlbelo1) =
                    unsafe { self.lookup_tlb_snapshot(self.ctx.sepc) };
                log::trace!(
                    "LoongArch guest entry: pc={:#x}, ra={:#x}, sp={:#x}, a0={:#x}, a1={:#x}, \
                     a2={:#x}, crmd={:#x}, eentry={:#x}, tlbrentry={:#x}, dmw0={:#x}, dmw1={:#x}, \
                     csr_asid={:#x}, gstat={:#x}, gcfg={:#x}, gtlbc={:#x}, tlbidx={:#x}, \
                     tlbehi={:#x}, tlbelo0={:#x}, tlbelo1={:#x}",
                    self.ctx.sepc,
                    self.ctx.x[1],
                    self.ctx.x[3],
                    self.ctx.get_a0(),
                    self.ctx.get_a1(),
                    self.ctx.get_a2(),
                    self.ctx.gcsr_crmd,
                    self.ctx.gcsr_eentry,
                    self.ctx.gcsr_tlbrentry,
                    self.ctx.gcsr_dmw0,
                    self.ctx.gcsr_dmw1,
                    unsafe { csr_read::<CSR_ASID>() },
                    unsafe { csr_read::<CSR_GSTAT>() },
                    unsafe { csr_read::<CSR_GCTL>() },
                    unsafe { csr_read::<CSR_GTLBC>() },
                    tlbidx,
                    tlbehi,
                    tlbelo0,
                    tlbelo1
                );
            }
            log::debug!("LoongArch guest entry context:\n{}", self.ctx);
            let exit_reason = unsafe {
                save_host_sp();
                self.run_guest()
            };

            let trap_kind = TrapKind::try_from(exit_reason as u8).expect("invalid TrapKind");
            let result = self.vmexit_handler(trap_kind);
            if let Err(err) = &result {
                log::warn!(
                    "LoongArch vmexit handler failed: err={:?}, trap={:?}, pc={:#x}, sepc={:#x}, \
                     host_estat={:#x}, host_era={:#x}, host_tlbrera={:#x}, gcsr_estat={:#x}, \
                     gcsr_era={:#x}, gcsr_badi={:#x}, crmd={:#x}, eentry={:#x}",
                    err,
                    trap_kind,
                    self.ctx.host_era,
                    self.ctx.sepc,
                    self.ctx.host_estat,
                    self.ctx.host_era,
                    self.ctx.host_tlbrera,
                    self.ctx.gcsr_estat,
                    self.ctx.gcsr_era,
                    self.ctx.gcsr_badi,
                    self.ctx.gcsr_crmd,
                    self.ctx.gcsr_eentry
                );
            }
            result
        }

        #[cfg(not(target_arch = "loongarch64"))]
        {
            ax_err!(
                Unsupported,
                "LoongArch guest entry is only available on loongarch64 hosts"
            )
        }
    }

    fn bind(&mut self) -> AxResult {
        let _ = self.cpu_id;
        #[cfg(target_arch = "loongarch64")]
        unsafe {
            self.save_host_translation_state();
            self.activate_stage2_walk_state();
            self.install_host_exit_vectors();
            // Our guest-exit vector table uses 0x80-byte spacing between entries,
            // i.e. 32 instructions, so CSR.ECFG.VS must be 5.
            set_ecfg_vs(5);
            self.enable_guest_mode();
        }
        Ok(())
    }

    fn unbind(&mut self) -> AxResult {
        #[cfg(target_arch = "loongarch64")]
        unsafe {
            set_ecfg_line_enabled(INT_TIMER, true);
            self.restore_host_translation_state();
        }
        Ok(())
    }

    fn set_gpr(&mut self, idx: usize, val: usize) {
        self.ctx.set_gpr(idx, val);
    }

    fn inject_interrupt(&mut self, vector: usize) -> AxResult {
        if vector > INT_IPI {
            log::warn!("LoongArch64: invalid interrupt vector {vector}");
        } else if (INT_HWI0..=INT_HWI7).contains(&vector) {
            // HWI uses GINTC passthrough state rather than GCSR.ESTAT bits.
            // Keep the existing pulse path until the passthrough
            // claim/complete state machine is fully buffered in the vCPU.
            crate::registers::inject_interrupt(vector);
        } else {
            if INJECT_INTERRUPT_CTX_LOGS.fetch_add(1, Ordering::Relaxed) < 16 {
                log::debug!(
                    "LoongArch queue local interrupt in vCPU context: vector={}, old_estat={:#x}, \
                     new_estat={:#x}",
                    vector,
                    self.ctx.gcsr_estat,
                    self.ctx.gcsr_estat | (1usize << vector)
                );
            }
            self.ctx.gcsr_estat |= 1usize << vector;
        }
        Ok(())
    }

    fn set_return_value(&mut self, val: usize) {
        self.ctx.set_a0(val);
    }

    fn handle_nested_page_mapping(
        &mut self,
        gpa: GuestPhysAddr,
        hpa: HostPhysAddr,
        access_flags: MappingFlags,
        page_size: PageSize,
    ) -> AxResult<bool> {
        #[cfg(target_arch = "loongarch64")]
        unsafe {
            let _ = page_size;
            let trace = STAGE2_MAPPING_HOOK_LOGS.fetch_add(1, Ordering::Relaxed) < 8;
            if trace {
                log::info!(
                    "LoongArch stage2 mapping hook before fill: gpa={:#x}, hpa={:#x}, \
                     access={:?}, page_size={:?}, csr_asid={:#x}, gstat={:#x}, gcfg={:#x}, \
                     gtlbc={:#x}",
                    gpa.as_usize(),
                    hpa.as_usize(),
                    access_flags,
                    page_size,
                    csr_read::<CSR_ASID>(),
                    csr_read::<CSR_GSTAT>(),
                    csr_read::<CSR_GCTL>(),
                    csr_read::<CSR_GTLBC>(),
                );
            }
            self.fill_stage2_tlb(gpa, hpa, access_flags);
            if trace {
                let (tlbidx, tlbehi, tlbelo0, tlbelo1) = self.read_tlb_snapshot(gpa.as_usize());
                log::info!(
                    "LoongArch stage2 mapping hook after fill: gpa={:#x}, tlbidx={:#x}, \
                     tlbehi={:#x}, tlbelo0={:#x}, tlbelo1={:#x}, csr_asid={:#x}, gstat={:#x}, \
                     gcfg={:#x}, gtlbc={:#x}",
                    gpa.as_usize(),
                    tlbidx,
                    tlbehi,
                    tlbelo0,
                    tlbelo1,
                    csr_read::<CSR_ASID>(),
                    csr_read::<CSR_GSTAT>(),
                    csr_read::<CSR_GCTL>(),
                    csr_read::<CSR_GTLBC>(),
                );
            }
            Ok(true)
        }

        #[cfg(not(target_arch = "loongarch64"))]
        {
            let _ = (gpa, hpa, access_flags, page_size);
            Ok(false)
        }
    }
}

impl LoongArchVCpu {
    #[cfg(target_arch = "loongarch64")]
    pub fn has_enabled_pending_interrupt(&self) -> bool {
        self.ctx.gcsr_eentry != 0
            && self.ctx.gcsr_crmd & CSR_CRMD_IE != 0
            && self.ctx.gcsr_estat & self.ctx.gcsr_ectl & LOCAL_INTERRUPT_MASK != 0
    }

    #[cfg(target_arch = "loongarch64")]
    pub fn idle_wait_timeout(&self) -> core::time::Duration {
        const TIMER_ENABLE: usize = 1 << 0;
        const TIMER_INIT_MASK: usize = !0x3;
        const MIN_WAIT: core::time::Duration = core::time::Duration::from_micros(50);
        const MAX_WAIT: core::time::Duration = core::time::Duration::from_millis(10);

        if self.ctx.gcsr_ectl & (1usize << INT_TIMER) == 0 || self.ctx.gcsr_tcfg & TIMER_ENABLE == 0
        {
            return MAX_WAIT;
        }

        let ticks = if self.ctx.gcsr_tval == 0 {
            self.ctx.gcsr_tcfg & TIMER_INIT_MASK
        } else {
            self.ctx.gcsr_tval
        };
        if ticks == 0 {
            return MIN_WAIT;
        }

        let nanos = ticks_to_nanos(ticks as u64);
        core::time::Duration::from_nanos(nanos).clamp(MIN_WAIT, MAX_WAIT)
    }

    #[cfg(target_arch = "loongarch64")]
    fn log_guest_timer_state_change(&mut self, phase: &str) {
        let state = (
            self.ctx.gcsr_estat,
            self.ctx.gcsr_tcfg,
            self.ctx.gcsr_tval,
            self.ctx.gcsr_ticlr,
        );
        if state != self.last_timer_state
            && GUEST_TIMER_STATE_LOGS.fetch_add(1, Ordering::Relaxed) < 64
        {
            log::trace!(
                "LoongArch guest timer state {phase}: estat={:#x}, ecfg={:#x}, tcfg={:#x}, \
                 tval={:#x}, ticlr={:#x}, era={:#x}, sepc={:#x}, token={}",
                self.ctx.gcsr_estat,
                self.ctx.gcsr_ectl,
                self.ctx.gcsr_tcfg,
                self.ctx.gcsr_tval,
                self.ctx.gcsr_ticlr,
                self.ctx.gcsr_era,
                self.ctx.sepc,
                self.guest_timer_token.is_some()
            );
        }
        self.last_timer_state = state;
    }

    #[cfg(target_arch = "loongarch64")]
    unsafe fn lookup_tlb_snapshot(&self, vaddr: usize) -> (usize, usize, usize, usize) {
        if GUEST_ENTRY_TLB_LOGS.fetch_add(1, Ordering::Relaxed) >= 16 {
            return (0, 0, 0, 0);
        }

        self.read_tlb_snapshot(vaddr)
    }

    #[cfg(target_arch = "loongarch64")]
    unsafe fn read_tlb_snapshot(&self, vaddr: usize) -> (usize, usize, usize, usize) {
        let old_tlbidx = csr_read::<CSR_TLBIDX>();
        let old_tlbehi = csr_read::<CSR_TLBEHI>();
        let old_tlbelo0 = csr_read::<CSR_TLBELO0>();
        let old_tlbelo1 = csr_read::<CSR_TLBELO1>();
        let old_tlbrera = csr_read::<CSR_TLBRERA>();
        let old_asid = csr_read::<CSR_ASID>();

        let pair_size = 1usize << (TLB_PAGE_SIZE_4K + 1);
        let vppn = vaddr & !(pair_size - 1);
        csr_write::<CSR_TLBIDX>(TLB_PAGE_SIZE_4K << TLBIDX_PS_SHIFT);
        csr_write::<CSR_TLBEHI>(vppn);
        csr_write::<CSR_TLBELO0>(0);
        csr_write::<CSR_TLBELO1>(0);
        csr_write::<CSR_TLBRERA>(old_tlbrera & !1);
        core::arch::asm!("tlbsrch");
        let found_tlbidx = csr_read::<CSR_TLBIDX>();
        let (found_tlbehi, found_tlbelo0, found_tlbelo1) = if found_tlbidx >> 31 == 0 {
            csr_write::<CSR_TLBIDX>(
                (found_tlbidx & ((1 << TLBIDX_PS_SHIFT) - 1))
                    | (TLB_PAGE_SIZE_4K << TLBIDX_PS_SHIFT),
            );
            core::arch::asm!("tlbrd");
            (
                csr_read::<CSR_TLBEHI>(),
                csr_read::<CSR_TLBELO0>(),
                csr_read::<CSR_TLBELO1>(),
            )
        } else {
            (0, 0, 0)
        };

        csr_write::<CSR_TLBIDX>(old_tlbidx);
        csr_write::<CSR_TLBEHI>(old_tlbehi);
        csr_write::<CSR_TLBELO0>(old_tlbelo0);
        csr_write::<CSR_TLBELO1>(old_tlbelo1);
        csr_write::<CSR_TLBRERA>(old_tlbrera);
        csr_write::<CSR_ASID>(old_asid);

        (found_tlbidx, found_tlbehi, found_tlbelo0, found_tlbelo1)
    }

    fn init_hv(&mut self, config: LoongArchVCpuSetupConfig) {
        self.init_vm_context(config);
        // Configure HWI passthrough once during setup.  Writing GINTC on
        // every VM entry (via enable_guest_mode) can clear HWIS pending
        // bits, silently discarding interrupts that arrived between timer
        // VM exits and starving the guest's UART driver.
        //
        #[cfg(target_arch = "loongarch64")]
        unsafe {
            crate::registers::gintc_set_hwi_passthrough(0xff);
        }
    }

    fn init_vm_context(&mut self, config: LoongArchVCpuSetupConfig) {
        #[cfg(target_arch = "loongarch64")]
        {
            self.init_guest_boot_state();
            self.init_guest_page_table_state();
            self.init_guest_exception_state();
        }

        self.ctx.gcsr_asid = self.vcpu_id;
        self.ctx.gcsr_cpuid = self.cpu_id;

        if config.passthrough_timer {
            // Do not preset TCFG with init_val/periodic mode.
            // The guest kernel programs TCFG/TVAL via its own timer
            // driver.  Premature timer interrupts before guest
            // initialisation completes cause memory corruption.
        }
    }

    /// Set guest architectural boot state: CRMD (DA mode), PRMD (PIE), EUEN, DMW0-3.
    #[cfg(target_arch = "loongarch64")]
    fn init_guest_boot_state(&mut self) {
        self.ctx.gcsr_crmd = GUEST_RESET_CRMD_DIRECT;
        self.ctx.gcsr_prmd = GUEST_BOOT_PRMD;
        self.ctx.gcsr_euen = 0;
        self.ctx.gcsr_dmw0 = GUEST_BOOT_DMW;
        self.ctx.gcsr_dmw1 = 0;
        self.ctx.gcsr_dmw2 = 0;
        self.ctx.gcsr_dmw3 = 0;
    }

    /// Zero guest page-table CSRs. Guest starts in DA mode (CRMD.DA=1)
    /// with no active page table; it programs these itself when enabling paging.
    #[cfg(target_arch = "loongarch64")]
    fn init_guest_page_table_state(&mut self) {
        self.ctx.gcsr_pgdl = 0;
        self.ctx.gcsr_pgdh = 0;
        self.ctx.gcsr_pgd = 0;
        self.ctx.gcsr_pwcl = 0;
        self.ctx.gcsr_pwch = 0;
        self.ctx.gcsr_stlbps = 0;
    }

    /// Zero guest exception vectors. The guest programs its own EENTRY
    /// and TLBRENTRY early in boot before any exception can occur.
    #[cfg(target_arch = "loongarch64")]
    fn init_guest_exception_state(&mut self) {
        self.ctx.gcsr_eentry = 0;
        self.ctx.gcsr_tlbrentry = 0;
        self.ctx.gcsr_tlbrprmd = 0;
        self.ctx.gcsr_tlbrera = 0;
    }

    /// Save host translation CSRs to per-CPU storage before switching to stage2.
    #[cfg(target_arch = "loongarch64")]
    unsafe fn save_host_translation_state(&self) {
        HOST_CRMD.write_current_raw(csr_read::<CSR_CRMD>());
        HOST_PRMD.write_current_raw(csr_read::<CSR_PRMD>());
        HOST_KSAVE_KSP.write_current_raw(csr_read::<CSR_KSAVE_KSP>());
        HOST_GUEST_EXIT_EENTRY.write_current_raw(csr_read::<{ crate::registers::CSR_EENTRY }>());
        HOST_ECFG_VS.write_current_raw(get_ecfg_vs());
        HOST_STAGE2_PGDL.write_current_raw(csr_read::<CSR_PGDL>());
        HOST_STAGE2_PGDH.write_current_raw(csr_read::<CSR_PGDH>());
        HOST_STAGE2_PWCL.write_current_raw(csr_read::<CSR_PWCL>());
        HOST_STAGE2_PWCH.write_current_raw(csr_read::<CSR_PWCH>());
        HOST_STAGE2_STLBPS.write_current_raw(csr_read::<CSR_STLBPS>());
        HOST_STAGE2_TLBRENTRY.write_current_raw(csr_read::<CSR_TLBRENTRY>());
        HOST_STAGE2_ASID.write_current_raw(csr_read::<CSR_ASID>());
    }

    /// Program stage2 page-walk CSRs from the VM's stage2 root.
    #[cfg(target_arch = "loongarch64")]
    unsafe fn activate_stage2_walk_state(&self) {
        let root = self.stage2_root.as_usize();
        csr_write::<CSR_PWCL>(LA64MetaData::PWCL_VALUE as usize);
        csr_write::<CSR_PWCH>(LA64MetaData::PWCH_VALUE as usize);
        csr_write::<CSR_STLBPS>(12);
        csr_write::<CSR_PGDL>(root);
        csr_write::<CSR_PGDH>(root);
        csr_write::<CSR_ASID>(STAGE2_ASID);
    }

    /// Install host exit vector table (CSR.EENTRY) and TLB refill handler
    /// (CSR.TLBRENTRY), then flush stale TLB entries.
    #[cfg(target_arch = "loongarch64")]
    unsafe fn install_host_exit_vectors(&self) {
        let tlbrentry_vaddr = VirtAddr::from_ptr_of(_guest_tlb_refill_vector as *const ());
        let tlbrentry_paddr = memory::virt_to_phys(tlbrentry_vaddr).as_usize();
        let guest_exit_eentry = core::ptr::addr_of!(_exception_vectors) as usize;

        csr_write::<CSR_TLBRENTRY>(tlbrentry_paddr);
        csr_write::<{ crate::registers::CSR_EENTRY }>(guest_exit_eentry);
        core::arch::asm!("invtlb 0x0, $r0, $r0");
    }

    /// Enable LVZ guest-mode hardware: GID, TGID, PVM, GCFG, PRMD.PIE.
    /// Note: GINTC HWI passthrough is configured once in init_hv(), NOT here,
    /// because writing GINTC on every VM entry can clear HWIS pending bits.
    #[cfg(target_arch = "loongarch64")]
    unsafe fn enable_guest_mode(&self) {
        let guest_id = 0;
        gstat_set_gid(guest_id);
        gtlbc_set_use_tgid(true);
        gtlbc_set_tgid(guest_id);
        gcfg_set_matc(0x1);
        gcfg_set_topi(false);
        gcfg_set_toti(false);
        gcfg_set_toe(false);
        gcfg_set_top(false);
        gcfg_set_tohu(false);
        gcfg_set_toci(0x2);
        gcfg_set_gpm_num(0);
        gstat_set_pvm(true);
        if HV_CONFIG_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
            log::trace!(
                "LoongArch HV config: gstat={:#x}, gcfg={:#x}, gtlbc={:#x}",
                csr_read::<CSR_GSTAT>(),
                csr_read::<CSR_GCTL>(),
                csr_read::<CSR_GTLBC>(),
            );
        }
        // Keep the guest's timer LIE (ECFG.LIE[11]) enabled so that
        // forward_timer_interrupt (which sets ESTAT.TIMER) is actually
        // delivered to the guest hardware interrupt logic.
        prmd::set_pie(true);
    }

    /// Restore host translation CSRs from per-CPU storage.
    #[cfg(target_arch = "loongarch64")]
    unsafe fn restore_host_translation_state(&self) {
        csr_write::<{ crate::registers::CSR_EENTRY }>(HOST_GUEST_EXIT_EENTRY.read_current_raw());
        set_ecfg_vs(HOST_ECFG_VS.read_current_raw());
        csr_write::<CSR_PGDL>(HOST_STAGE2_PGDL.read_current_raw());
        csr_write::<CSR_PGDH>(HOST_STAGE2_PGDH.read_current_raw());
        csr_write::<CSR_PWCL>(HOST_STAGE2_PWCL.read_current_raw());
        csr_write::<CSR_PWCH>(HOST_STAGE2_PWCH.read_current_raw());
        csr_write::<CSR_STLBPS>(HOST_STAGE2_STLBPS.read_current_raw());
        csr_write::<CSR_TLBRENTRY>(HOST_STAGE2_TLBRENTRY.read_current_raw());
        csr_write::<CSR_ASID>(HOST_STAGE2_ASID.read_current_raw());
        csr_write::<CSR_KSAVE_KSP>(HOST_KSAVE_KSP.read_current_raw());
        csr_write::<CSR_PRMD>(HOST_PRMD.read_current_raw());
        csr_write::<CSR_CRMD>(HOST_CRMD.read_current_raw());
        core::arch::asm!("invtlb 0x0, $r0, $r0");
    }

    #[cfg(target_arch = "loongarch64")]
    unsafe fn fill_stage2_tlb(
        &self,
        gpa: GuestPhysAddr,
        hpa: HostPhysAddr,
        access_flags: MappingFlags,
    ) {
        let ps = TLB_PAGE_SIZE_4K;
        let pair_size = 1usize << (ps + 1);
        let page_bytes = 1usize << ps;
        let gpa = gpa.as_usize();
        let gpa_base = gpa & !(pair_size - 1);
        let hpa = hpa.as_usize() & !(page_bytes - 1);

        let mat = if access_flags.contains(MappingFlags::DEVICE) {
            TLBENTRY_MAT_SUC
        } else {
            TLBENTRY_MAT_CC
        };
        let mut entry_flags = TLBENTRY_VALID | mat;
        if access_flags.contains(MappingFlags::WRITE) {
            entry_flags |= TLBENTRY_DIRTY;
        }
        if !access_flags.contains(MappingFlags::READ) {
            entry_flags |= TLBENTRY_NR;
        }
        if !access_flags.contains(MappingFlags::EXECUTE) {
            entry_flags |= TLBENTRY_NX;
        }
        let old_tlbidx = csr_read::<CSR_TLBIDX>();
        let old_tlbehi = csr_read::<CSR_TLBEHI>();
        let old_tlbelo0 = csr_read::<CSR_TLBELO0>();
        let old_tlbelo1 = csr_read::<CSR_TLBELO1>();
        let old_tlbrera = csr_read::<CSR_TLBRERA>();
        let old_tlbrehi = csr_read::<CSR_TLBREHI>();
        let old_tlbrel0 = csr_read::<CSR_TLBRELO0>();
        let old_tlbrel1 = csr_read::<CSR_TLBRELO1>();
        let old_asid = csr_read::<CSR_ASID>();

        csr_write::<CSR_TLBIDX>(ps << TLBIDX_PS_SHIFT);
        csr_write::<CSR_TLBEHI>(gpa_base);
        csr_write::<CSR_TLBELO0>(0);
        csr_write::<CSR_TLBELO1>(0);
        csr_write::<CSR_TLBREHI>(ps | gpa_base);
        csr_write::<CSR_TLBRELO0>(0);
        csr_write::<CSR_TLBRELO1>(0);
        core::arch::asm!("tlbsrch");
        let search_tlbidx = csr_read::<CSR_TLBIDX>();

        let (mut tlbelo0, mut tlbelo1) = if search_tlbidx >> 31 == 0 {
            csr_write::<CSR_TLBIDX>(
                (search_tlbidx & ((1 << TLBIDX_PS_SHIFT) - 1)) | (ps << TLBIDX_PS_SHIFT),
            );
            core::arch::asm!("tlbrd");
            (csr_read::<CSR_TLBELO0>(), csr_read::<CSR_TLBELO1>())
        } else {
            (0, 0)
        };
        if gpa & page_bytes == 0 {
            tlbelo0 = hpa | entry_flags;
        } else {
            tlbelo1 = hpa | entry_flags;
        }
        csr_write::<CSR_TLBEHI>(gpa_base);
        csr_write::<CSR_TLBELO0>(tlbelo0);
        csr_write::<CSR_TLBELO1>(tlbelo1);
        csr_write::<CSR_TLBREHI>(ps | gpa_base);
        csr_write::<CSR_TLBRELO0>(tlbelo0);
        csr_write::<CSR_TLBRELO1>(tlbelo1);
        let write_index = if search_tlbidx >> 31 == 0 {
            search_tlbidx & ((1 << TLBIDX_PS_SHIFT) - 1)
        } else {
            LOONGARCH_STLB_SIZE
                + STAGE2_MTLB_NEXT.fetch_add(1, Ordering::Relaxed) % LOONGARCH_MTLB_SIZE
        };
        csr_write::<CSR_TLBIDX>((ps << TLBIDX_PS_SHIFT) | write_index);
        let pre_tlbidx = csr_read::<CSR_TLBIDX>();
        let pre_tlbehi = csr_read::<CSR_TLBEHI>();
        let pre_tlbelo0 = csr_read::<CSR_TLBELO0>();
        let pre_tlbelo1 = csr_read::<CSR_TLBELO1>();
        let pre_tlbrera = csr_read::<CSR_TLBRERA>();
        let pre_tlbrehi = csr_read::<CSR_TLBREHI>();
        let pre_tlbrel0 = csr_read::<CSR_TLBRELO0>();
        let pre_tlbrel1 = csr_read::<CSR_TLBRELO1>();
        let pre_asid = csr_read::<CSR_ASID>();
        core::arch::asm!("tlbwr");
        core::arch::asm!("dbar 0", options(nostack));
        let post_write_tlbidx = csr_read::<CSR_TLBIDX>();
        let post_write_tlbrera = csr_read::<CSR_TLBRERA>();
        let post_write_asid = csr_read::<CSR_ASID>();

        csr_write::<CSR_TLBIDX>((ps << TLBIDX_PS_SHIFT) | write_index);
        core::arch::asm!("tlbrd");
        let direct_tlbidx = csr_read::<CSR_TLBIDX>();
        let direct_tlbehi = csr_read::<CSR_TLBEHI>();
        let direct_tlbelo0 = csr_read::<CSR_TLBELO0>();
        let direct_tlbelo1 = csr_read::<CSR_TLBELO1>();
        let direct_asid = csr_read::<CSR_ASID>();

        csr_write::<CSR_TLBREHI>(old_tlbrehi);
        csr_write::<CSR_TLBRELO0>(old_tlbrel0);
        csr_write::<CSR_TLBRELO1>(old_tlbrel1);
        csr_write::<CSR_TLBIDX>(old_tlbidx);
        csr_write::<CSR_TLBEHI>(old_tlbehi);
        csr_write::<CSR_TLBELO0>(old_tlbelo0);
        csr_write::<CSR_TLBELO1>(old_tlbelo1);
        csr_write::<CSR_ASID>(old_asid);

        if STAGE2_TLB_FILL_LOGS.fetch_add(1, Ordering::Relaxed) < 4 {
            log::info!(
                "LoongArch stage2 tlbfill: gpa_base={:#x}, hpa={:#x}, even_entry={:#x}, \
                 odd_entry={:#x}, access={:?}, flags={:#x}, search_tlbidx={:#x}, \
                 old_tlbrera={:#x}, old_asid={:#x}, write_index={:#x}, pre_tlbidx={:#x}, \
                 pre_tlbehi={:#x}, pre_tlbelo0={:#x}, pre_tlbelo1={:#x}, pre_tlbrera={:#x}, \
                 pre_tlbrehi={:#x}, pre_tlbrel0={:#x}, pre_tlbrel1={:#x}, pre_asid={:#x}, \
                 post_write_tlbidx={:#x}, post_write_tlbrera={:#x}, post_write_asid={:#x}, \
                 direct_tlbidx={:#x}, direct_tlbehi={:#x}, direct_tlbelo0={:#x}, \
                 direct_tlbelo1={:#x}, direct_asid={:#x}, op={}",
                gpa_base,
                hpa,
                tlbelo0,
                tlbelo1,
                access_flags,
                entry_flags,
                search_tlbidx,
                old_tlbrera,
                old_asid,
                write_index,
                pre_tlbidx,
                pre_tlbehi,
                pre_tlbelo0,
                pre_tlbelo1,
                pre_tlbrera,
                pre_tlbrehi,
                pre_tlbrel0,
                pre_tlbrel1,
                pre_asid,
                post_write_tlbidx,
                post_write_tlbrera,
                post_write_asid,
                direct_tlbidx,
                direct_tlbehi,
                direct_tlbelo0,
                direct_tlbelo1,
                direct_asid,
                "tlbwr-single-stlb",
            );
        }

        if access_flags.contains(MappingFlags::EXECUTE)
            && STAGE2_INSN_COMPARE_LOGS.fetch_add(1, Ordering::Relaxed) < 4
        {
            let page_offset = gpa & (page_bytes - 1);
            let hpa_insn_addr = hpa + page_offset;
            let hva = memory::phys_to_virt(HostPhysAddr::from_usize(hpa_insn_addr));
            let guest_word = core::ptr::read_unaligned(hva.as_usize() as *const u32);
            let same_numeric_host_va = direct_map_stage2_debug_va(gpa);
            let host_word = host_kernel_word32(same_numeric_host_va);
            log::info!(
                "LoongArch stage2 insn compare: gpa={:#x}, hpa={:#x}, hva={:#x}, \
                 guest_word={:#x}, same_numeric_host_va={:#x}, host_word={:?}, access={:?}",
                gpa,
                hpa_insn_addr,
                hva.as_usize(),
                guest_word,
                same_numeric_host_va,
                host_word,
                access_flags
            );
        }

        let trace_stack_or_bootinfo = (0x000f_ff80..0x0010_0080).contains(&gpa)
            && STAGE2_BOOTINFO_WINDOW_LOGS.fetch_add(1, Ordering::Relaxed) < 4;
        let trace_data =
            trace_stack_or_bootinfo || STAGE2_DATA_COMPARE_LOGS.fetch_add(1, Ordering::Relaxed) < 4;
        if trace_data {
            let page_offset = gpa & (page_bytes - 1);
            let hpa_data_addr = hpa + page_offset;
            let hva = memory::phys_to_virt(HostPhysAddr::from_usize(hpa_data_addr));
            let guest_qword = core::ptr::read_unaligned(hva.as_usize() as *const u64);
            let guest_word = core::ptr::read_unaligned(hva.as_usize() as *const u32);
            log::info!(
                "LoongArch stage2 data compare: gpa={:#x}, hpa={:#x}, hva={:#x}, \
                 guest_qword={:#x}, guest_word={:#x}, access={:?}",
                gpa,
                hpa_data_addr,
                hva.as_usize(),
                guest_qword,
                guest_word,
                access_flags
            );
            if trace_stack_or_bootinfo {
                let window_gpa = gpa & !0x3f;
                let window_hpa = hpa + (window_gpa & (page_bytes - 1));
                let window_hva = memory::phys_to_virt(HostPhysAddr::from_usize(window_hpa));
                let ptr = window_hva.as_usize() as *const u64;
                let q0 = core::ptr::read_unaligned(ptr);
                let q1 = core::ptr::read_unaligned(ptr.add(1));
                let q2 = core::ptr::read_unaligned(ptr.add(2));
                let q3 = core::ptr::read_unaligned(ptr.add(3));
                let q4 = core::ptr::read_unaligned(ptr.add(4));
                let q5 = core::ptr::read_unaligned(ptr.add(5));
                let q6 = core::ptr::read_unaligned(ptr.add(6));
                let q7 = core::ptr::read_unaligned(ptr.add(7));
                log::info!(
                    "LoongArch stage2 stack/bootinfo window: gpa={:#x}, window_gpa={:#x}, \
                     window_hpa={:#x}, window_hva={:#x}, qwords=[{:#x}, {:#x}, {:#x}, {:#x}, \
                     {:#x}, {:#x}, {:#x}, {:#x}]",
                    gpa,
                    window_gpa,
                    window_hpa,
                    window_hva.as_usize(),
                    q0,
                    q1,
                    q2,
                    q3,
                    q4,
                    q5,
                    q6,
                    q7
                );
            }
        }
    }

    #[cfg(target_arch = "loongarch64")]
    #[unsafe(naked)]
    #[unsafe(no_mangle)]
    unsafe extern "C" fn run_guest(&mut self) -> usize {
        core::arch::naked_asm!(
            "addi.d $sp, $sp, -14 * 8",
            "st.d $ra, $sp, 0",
            "st.d $s0, $sp, 8",
            "st.d $s1, $sp, 16",
            "st.d $s2, $sp, 24",
            "st.d $s3, $sp, 32",
            "st.d $s4, $sp, 40",
            "st.d $s5, $sp, 48",
            "st.d $s6, $sp, 56",
            "st.d $s7, $sp, 64",
            "st.d $s8, $sp, 72",
            "st.d $fp, $sp, 80",
            "st.d $tp, $sp, 88",
            "st.d $r21, $sp, 96",
            "move $t0, $sp",
            "addi.d $t1, $a0, {host_stack_top_offset}",
            "st.d $t0, $t1, 0",
            "bl {run_guest_asm}",
            "bl {run_guest_panic}",
            host_stack_top_offset = const core::mem::size_of::<crate::context_frame::LoongArchContextFrame>(),
            run_guest_asm = sym _run_guest,
            run_guest_panic = sym Self::run_guest_panic,
        );
    }

    #[cfg(target_arch = "loongarch64")]
    unsafe fn run_guest_panic() -> ! {
        panic!("run_guest_panic: control returned to run_guest");
    }

    #[cfg(target_arch = "loongarch64")]
    fn vmexit_handler(&mut self, exit_reason: TrapKind) -> AxResult<AxVCpuExitReason> {
        self.log_guest_timer_state_change("before-handle");
        let result = match exit_reason {
            TrapKind::Synchronous => handle_exception_sync(
                &mut self.ctx,
                self.vm_id,
                self.vcpu_id,
                &mut self.guest_timer_token,
            ),
            TrapKind::Irq => handle_exception_irq(
                &mut self.ctx,
                self.vm_id,
                self.vcpu_id,
                &mut self.guest_timer_token,
            ),
        };
        self.log_guest_timer_state_change("after-handle");
        result
    }
}
