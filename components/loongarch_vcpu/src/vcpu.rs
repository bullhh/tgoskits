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
#[cfg(target_arch = "loongarch64")]
use axvisor_api::memory;
use axvisor_api::vmm::{VCpuId, VMId};
#[cfg(target_arch = "loongarch64")]
use loongArch64::register::prmd;

#[cfg(target_arch = "loongarch64")]
use crate::exception::{
    TrapKind, emulate_fetched_guest_instruction, handle_exception_irq, handle_exception_sync,
};
use crate::{
    context_frame::LoongArchContextFrame,
    registers::{
        CSR_PGDH, CSR_PGDL, CSR_PWCH, CSR_PWCL, CSR_STLBPS, CSR_TLBEHI, CSR_TLBELO0, CSR_TLBELO1,
        CSR_TLBIDX, CSR_TLBREHI, CSR_TLBRELO0, CSR_TLBRELO1, CSR_TLBRENTRY, INT_TIMER, csr_read,
        csr_write, gcfg_set_gpm_num, gcfg_set_matc, gcfg_set_toci, gcfg_set_toe, gcfg_set_tohu,
        gcfg_set_top, gcfg_set_topi, gcfg_set_toti, get_ecfg_vs, gstat_set_gid, gstat_set_pvm,
        gtlbc_set_tgid, gtlbc_set_use_tgid, set_ecfg_line_enabled, set_ecfg_vs,
    },
};

#[cfg(target_arch = "loongarch64")]
unsafe extern "C" {
    fn _run_guest(ctx: *mut LoongArchContextFrame) -> !;
    fn _guest_tlb_refill_vector();
    static _exception_vectors: u8;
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
const TLBENTRY_VALID: usize = 1 << 0;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_DIRTY: usize = 1 << 1;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_MAT_CC: usize = 1 << 4;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_MAT_SUC: usize = 0;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_GLOBAL: usize = 1 << 6;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_PRESENT: usize = 1 << 7;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_WRITE: usize = 1 << 8;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_NR: usize = 1 << 61;
#[cfg(target_arch = "loongarch64")]
const TLBENTRY_NX: usize = 1 << 62;

#[derive(Clone, Debug, Default)]
pub struct LoongArchVCpuCreateConfig {
    pub cpu_id: usize,
    pub dtb_addr: usize,
    pub boot_args: [usize; 3],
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
        })
    }

    fn set_entry(&mut self, entry: GuestPhysAddr) -> AxResult {
        self.ctx.sepc = entry.as_usize();
        self.ctx.gcsr_era = entry.as_usize();
        self.ctx.guest_pc = entry.as_usize();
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
            self.ctx.guest_pc = self.ctx.sepc;
            let exit_reason = unsafe {
                save_host_sp();
                self.run_guest()
            };

            let trap_kind = TrapKind::try_from(exit_reason as u8).expect("invalid TrapKind");
            self.vmexit_handler(trap_kind)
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
        crate::registers::inject_interrupt(vector);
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
        pair_mapping: Option<(HostPhysAddr, MappingFlags)>,
    ) -> AxResult<bool> {
        #[cfg(target_arch = "loongarch64")]
        unsafe {
            let _ = page_size;
            self.fill_stage2_tlb(gpa, hpa, access_flags, pair_mapping);
            Ok(true)
        }

        #[cfg(not(target_arch = "loongarch64"))]
        {
            let _ = (gpa, hpa, access_flags, page_size, pair_mapping);
            Ok(false)
        }
    }

    fn handle_fetched_guest_instruction(&mut self, ins: u32) -> AxResult<Option<AxVCpuExitReason>> {
        Ok(emulate_fetched_guest_instruction(&mut self.ctx, ins))
    }
}

impl LoongArchVCpu {
    fn init_hv(&mut self, config: LoongArchVCpuSetupConfig) {
        self.init_vm_context(config);
        // Configure HWI passthrough once during setup.  Writing GINTC on
        // every VM entry (via enable_guest_mode) can clear HWIS pending
        // bits, silently discarding interrupts that arrived between timer
        // VM exits and starving the guest's UART driver.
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
        HOST_GUEST_EXIT_EENTRY.write_current_raw(csr_read::<{ crate::registers::CSR_EENTRY }>());
        HOST_ECFG_VS.write_current_raw(get_ecfg_vs());
        HOST_STAGE2_PGDL.write_current_raw(csr_read::<CSR_PGDL>());
        HOST_STAGE2_PGDH.write_current_raw(csr_read::<CSR_PGDH>());
        HOST_STAGE2_PWCL.write_current_raw(csr_read::<CSR_PWCL>());
        HOST_STAGE2_PWCH.write_current_raw(csr_read::<CSR_PWCH>());
        HOST_STAGE2_STLBPS.write_current_raw(csr_read::<CSR_STLBPS>());
        HOST_STAGE2_TLBRENTRY.write_current_raw(csr_read::<CSR_TLBRENTRY>());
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
        gstat_set_pvm(true);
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
        core::arch::asm!("invtlb 0x0, $r0, $r0");
    }

    #[cfg(target_arch = "loongarch64")]
    unsafe fn fill_stage2_tlb(
        &self,
        gpa: GuestPhysAddr,
        hpa: HostPhysAddr,
        access_flags: MappingFlags,
        pair_mapping: Option<(HostPhysAddr, MappingFlags)>,
    ) {
        let ps = TLB_PAGE_SIZE_4K;
        let pair_size = 1usize << (ps + 1);
        let page_bytes = 1usize << ps;
        let fault_gpa = gpa.as_usize();
        let pair_gpa = fault_gpa & !(pair_size - 1);
        let is_odd_page = (fault_gpa & page_bytes) != 0;

        let make_entry = |hpa: HostPhysAddr, flags: MappingFlags| {
            let mat = if flags.contains(MappingFlags::DEVICE) {
                TLBENTRY_MAT_SUC
            } else {
                TLBENTRY_MAT_CC
            };
            let mut entry_flags = TLBENTRY_VALID | TLBENTRY_PRESENT | mat | TLBENTRY_GLOBAL;
            if flags.contains(MappingFlags::WRITE) {
                entry_flags |= TLBENTRY_DIRTY | TLBENTRY_WRITE;
            }
            if !flags.contains(MappingFlags::READ) {
                entry_flags |= TLBENTRY_NR;
            }
            if !flags.contains(MappingFlags::EXECUTE) {
                entry_flags |= TLBENTRY_NX;
            }
            (hpa.as_usize() & !(page_bytes - 1)) | entry_flags
        };

        let (even_entry, odd_entry) = if is_odd_page {
            let even_entry = pair_mapping
                .map(|(pair_hpa, pair_flags)| make_entry(pair_hpa, pair_flags))
                .unwrap_or(0);
            (even_entry, make_entry(hpa, access_flags))
        } else {
            let odd_entry = pair_mapping
                .map(|(pair_hpa, pair_flags)| make_entry(pair_hpa, pair_flags))
                .unwrap_or(0);
            (make_entry(hpa, access_flags), odd_entry)
        };
        let pair_complete = even_entry != 0 && odd_entry != 0;
        let allow_single_half_device_entry =
            !pair_complete && access_flags.contains(MappingFlags::DEVICE);

        if !pair_complete {
            log::warn!(
                "LoongArch stage2 tlbfill missing pair half: gpa_base={:#x}, fault_gpa={:#x}, \
                 access={:?}, odd={}, device_single_half={}",
                pair_gpa,
                fault_gpa,
                access_flags,
                is_odd_page,
                allow_single_half_device_entry
            );
        }

        if !pair_complete && !allow_single_half_device_entry {
            return;
        }

        let old_tlbidx = csr_read::<CSR_TLBIDX>();
        let old_tlbehi = csr_read::<CSR_TLBEHI>();
        let old_tlbelo0 = csr_read::<CSR_TLBELO0>();
        let old_tlbelo1 = csr_read::<CSR_TLBELO1>();
        let old_tlbrehi = csr_read::<CSR_TLBREHI>();
        let old_tlbrel0 = csr_read::<CSR_TLBRELO0>();
        let old_tlbrel1 = csr_read::<CSR_TLBRELO1>();

        csr_write::<CSR_TLBIDX>(ps << TLBIDX_PS_SHIFT);
        csr_write::<CSR_TLBEHI>(pair_gpa);
        csr_write::<CSR_TLBELO0>(even_entry);
        csr_write::<CSR_TLBELO1>(odd_entry);
        csr_write::<CSR_TLBREHI>(ps | pair_gpa);
        csr_write::<CSR_TLBRELO0>(even_entry);
        csr_write::<CSR_TLBRELO1>(odd_entry);
        core::arch::asm!(
            "dbar 0",
            "invtlb 0x6, $r0, {addr}",
            addr = in(reg) pair_gpa,
            options(nostack)
        );
        core::arch::asm!("tlbsrch");
        let search_tlbidx = csr_read::<CSR_TLBIDX>();
        if search_tlbidx >> 31 != 0 {
            csr_write::<CSR_TLBIDX>(ps << TLBIDX_PS_SHIFT);
            core::arch::asm!("tlbfill");
        } else {
            csr_write::<CSR_TLBIDX>(
                (search_tlbidx & ((1 << TLBIDX_PS_SHIFT) - 1)) | (ps << TLBIDX_PS_SHIFT),
            );
            core::arch::asm!("tlbwr");
        }
        core::arch::asm!("dbar 0", options(nostack));

        csr_write::<CSR_TLBREHI>(old_tlbrehi);
        csr_write::<CSR_TLBRELO0>(old_tlbrel0);
        csr_write::<CSR_TLBRELO1>(old_tlbrel1);
        csr_write::<CSR_TLBIDX>(old_tlbidx);
        csr_write::<CSR_TLBEHI>(old_tlbehi);
        csr_write::<CSR_TLBELO0>(old_tlbelo0);
        csr_write::<CSR_TLBELO1>(old_tlbelo1);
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
        match exit_reason {
            TrapKind::Synchronous => handle_exception_sync(&mut self.ctx),
            TrapKind::Irq => handle_exception_irq(&mut self.ctx),
        }
    }
}
