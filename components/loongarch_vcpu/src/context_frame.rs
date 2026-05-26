use core::fmt::{self, Formatter};

#[allow(dead_code)]
#[allow(missing_docs)]
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GprIndex {
    R0 = 0,
    R1,
    R2,
    R3,
    R4,
    R5,
    R6,
    R7,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
    R16,
    R17,
    R18,
    R19,
    R20,
    R21,
    R22,
    R23,
    R24,
    R25,
    R26,
    R27,
    R28,
    R29,
    R30,
    R31,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LoongArchContextFrame {
    pub x: [usize; 32],
    pub sepc: usize,
    pub crmd: usize,
    pub prmd: usize,
    pub euen: usize,
    pub estat: usize,
}

impl LoongArchContextFrame {
    pub fn set_argument(&mut self, arg: usize) {
        self.x[4] = arg;
    }

    pub fn set_gpr(&mut self, index: usize, val: usize) {
        match index {
            0 => {}
            1..=31 => self.x[index] = val,
            _ => panic!("invalid general-purpose register index {index}"),
        }
    }

    pub fn gpr(&self, index: usize) -> usize {
        match index {
            0 => 0,
            1..=31 => self.x[index],
            _ => panic!("invalid general-purpose register index {index}"),
        }
    }

    pub fn get_a0(&self) -> usize {
        self.x[4]
    }

    pub fn get_a1(&self) -> usize {
        self.x[5]
    }

    pub fn get_a2(&self) -> usize {
        self.x[6]
    }

    pub fn get_a3(&self) -> usize {
        self.x[7]
    }

    pub fn get_a4(&self) -> usize {
        self.x[8]
    }

    pub fn get_a5(&self) -> usize {
        self.x[9]
    }

    pub fn get_a6(&self) -> usize {
        self.x[10]
    }

    pub fn set_a0(&mut self, val: usize) {
        self.x[4] = val;
    }
}

impl fmt::Display for LoongArchContextFrame {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (idx, value) in self.x.iter().enumerate() {
            write!(f, "x{idx:02}: {value:016x}   ")?;
            if (idx + 1) % 2 == 0 {
                writeln!(f)?;
            }
        }
        writeln!(f, "sepc: {:016x}", self.sepc)?;
        writeln!(f, "crmd: {:016x}", self.crmd)?;
        writeln!(f, "prmd: {:016x}", self.prmd)?;
        writeln!(f, "euen: {:016x}", self.euen)?;
        write!(f, "estat: {:016x}", self.estat)
    }
}

#[repr(C)]
#[repr(align(16))]
#[derive(Debug, Clone, Copy)]
pub struct LoongArchGuestSystemRegisters {
    pub gcrmd: usize,
    pub gprmd: usize,
    pub geuen: usize,
    pub gmisc: usize,
    pub gecfg: usize,
    pub gpgd: usize,
    pub gpgdl: usize,
    pub gpgdh: usize,
    pub gpwcl: usize,
    pub gpwch: usize,
    pub gstlbps: usize,
    pub grvacfg: usize,
    pub gcpuid: usize,
    pub gprcfg1: usize,
    pub gprcfg2: usize,
    pub gprcfg3: usize,
    pub gasid: usize,
    pub gtmid: usize,
    pub gtcfg: usize,
    pub gtval: usize,
    pub gcntc: usize,
    pub gticlr: usize,
    pub gtlbehi: usize,
    pub gtlbelo0: usize,
    pub gtlbelo1: usize,
    pub gtlbidx: usize,
    pub gllbctl: usize,
    pub gtlbrentry: usize,
    pub gstat: usize,
    pub gctl: usize,
    pub geentry: usize,
    pub gera: usize,
    pub gbadv: usize,
    pub gbadi: usize,
    pub gsave: [usize; 16],
    pub gtlbrbadv: usize,
    pub gtlbrera: usize,
    pub gtlbrsave: usize,
    pub gtlbrelo0: usize,
    pub gtlbrelo1: usize,
    pub gtlbrehi: usize,
    pub gtlbrprmd: usize,
    pub gmerrctl: usize,
    pub gmerrinfo1: usize,
    pub gmerrinfo2: usize,
    pub gmerrentry: usize,
    pub gmerrera: usize,
    pub gmerrsave: usize,
    pub gdmw: [usize; 4],
    pub giocsr_misc: usize,
    pub gextioi_nodemap: [u32; 8],
    pub gextioi_ipmap: [u32; 2],
    pub gextioi_enable: [u32; 8],
    pub gextioi_bounce: [u32; 8],
    pub gextioi_isr: [u32; 8],
    pub gextioi_coremap: [u32; 64],
}

impl Default for LoongArchGuestSystemRegisters {
    fn default() -> Self {
        Self {
            gcrmd: 0,
            gprmd: 0,
            geuen: 0,
            gmisc: 0,
            gecfg: 0,
            gpgd: 0,
            gpgdl: 0,
            gpgdh: 0,
            gpwcl: 0,
            gpwch: 0,
            gstlbps: 0,
            grvacfg: 0,
            gcpuid: 0,
            gprcfg1: 8 | (0x2f << 4) | (7 << 12),
            gprcfg2: 0x3fff_f000,
            gprcfg3: 2 | (63 << 4) | (7 << 12) | (8 << 20),
            gasid: 0,
            gtmid: 0,
            gtcfg: 0,
            gtval: 0,
            gcntc: 0,
            gticlr: 0,
            gtlbehi: 0,
            gtlbelo0: 0,
            gtlbelo1: 0,
            gtlbidx: 0,
            gllbctl: 0,
            gtlbrentry: 0,
            gstat: 0,
            gctl: 0,
            geentry: 0,
            gera: 0,
            gbadv: 0,
            gbadi: 0,
            gsave: [0; 16],
            gtlbrbadv: 0,
            gtlbrera: 0,
            gtlbrsave: 0,
            gtlbrelo0: 0,
            gtlbrelo1: 0,
            gtlbrehi: 0,
            gtlbrprmd: 0,
            gmerrctl: 0,
            gmerrinfo1: 0,
            gmerrinfo2: 0,
            gmerrentry: 0,
            gmerrera: 0,
            gmerrsave: 0,
            gdmw: [0; 4],
            giocsr_misc: 0,
            gextioi_nodemap: [0; 8],
            gextioi_ipmap: [0; 2],
            gextioi_enable: [0; 8],
            gextioi_bounce: [0; 8],
            gextioi_isr: [0; 8],
            gextioi_coremap: [0; 64],
        }
    }
}

impl LoongArchGuestSystemRegisters {
    /// Stores guest system registers into this software snapshot.
    ///
    /// # Safety
    ///
    /// The caller must ensure the current CPU is in the correct host context to
    /// access guest system-register state.
    pub unsafe fn store(&mut self) {
        use crate::registers::*;

        self.gcrmd = gcsr_read::<GCSR_CRMD>();
        self.gprmd = gcsr_read::<GCSR_PRMD>();
        self.geuen = gcsr_read::<GCSR_EUEN>();
        self.gmisc = gcsr_read::<GCSR_MISC>();
        self.gecfg = gcsr_read::<GCSR_ECFG>();
        self.gpgd = gcsr_read::<GCSR_PGD>();
        self.gpgdl = gcsr_read::<GCSR_PGDL>();
        self.gpgdh = gcsr_read::<GCSR_PGDH>();
        self.gpwcl = gcsr_read::<GCSR_PWCL>();
        self.gpwch = gcsr_read::<GCSR_PWCH>();
        self.gstlbps = gcsr_read::<GCSR_STLBPS>();
        self.grvacfg = gcsr_read::<GCSR_RVACFG>();
        self.gcpuid = gcsr_read::<GCSR_CPUID>();
        self.gprcfg1 = gcsr_read::<GCSR_PRCFG1>();
        self.gprcfg2 = gcsr_read::<GCSR_PRCFG2>();
        self.gprcfg3 = gcsr_read::<GCSR_PRCFG3>();
        self.gasid = gcsr_read::<GCSR_ASID>();
        self.gtmid = gcsr_read::<GCSR_TMID>();
        self.gtcfg = gcsr_read::<GCSR_TCFG>();
        self.gtval = gcsr_read::<GCSR_TVAL>();
        self.gcntc = gcsr_read::<GCSR_CNTC>();
        self.gticlr = gcsr_read::<GCSR_TICLR>();
        self.gtlbehi = gcsr_read::<GCSR_TLBEHI>();
        self.gtlbelo0 = gcsr_read::<GCSR_TLBELO0>();
        self.gtlbelo1 = gcsr_read::<GCSR_TLBELO1>();
        self.gtlbidx = gcsr_read::<GCSR_TLBIDX>();
        self.gllbctl = gcsr_read::<GCSR_LLBCTL>();
        self.gtlbrentry = gcsr_read::<GCSR_TLBRENTRY>();
        self.gstat = gstat_read();
        self.gera = gcsr_read::<GCSR_ERA>();
        self.geentry = gcsr_read::<GCSR_EENTRY>();
        self.gbadv = gcsr_read::<GCSR_BADV>();
        self.gbadi = gcsr_read::<GCSR_BADI>();
        self.gsave = [
            gcsr_read::<GCSR_SAVE0>(),
            gcsr_read::<GCSR_SAVE1>(),
            gcsr_read::<GCSR_SAVE2>(),
            gcsr_read::<GCSR_SAVE3>(),
            gcsr_read::<GCSR_SAVE4>(),
            gcsr_read::<GCSR_SAVE5>(),
            gcsr_read::<GCSR_SAVE6>(),
            gcsr_read::<GCSR_SAVE7>(),
            gcsr_read::<GCSR_SAVE8>(),
            gcsr_read::<GCSR_SAVE9>(),
            gcsr_read::<GCSR_SAVE10>(),
            gcsr_read::<GCSR_SAVE11>(),
            gcsr_read::<GCSR_SAVE12>(),
            gcsr_read::<GCSR_SAVE13>(),
            gcsr_read::<GCSR_SAVE14>(),
            gcsr_read::<GCSR_SAVE15>(),
        ];
        self.gtlbrbadv = gcsr_read::<GCSR_TLBRBADV>();
        self.gtlbrera = gcsr_read::<GCSR_TLBRERA>();
        self.gtlbrsave = gcsr_read::<GCSR_TLBRSAVE>();
        self.gtlbrelo0 = gcsr_read::<GCSR_TLBRELO0>();
        self.gtlbrelo1 = gcsr_read::<GCSR_TLBRELO1>();
        self.gtlbrehi = gcsr_read::<GCSR_TLBREHI>();
        self.gtlbrprmd = gcsr_read::<GCSR_TLBRPRMD>();
        self.gmerrctl = gcsr_read::<GCSR_MERRCTL>();
        self.gmerrinfo1 = gcsr_read::<GCSR_MERRINFO1>();
        self.gmerrinfo2 = gcsr_read::<GCSR_MERRINFO2>();
        self.gmerrentry = gcsr_read::<GCSR_MERRENTRY>();
        self.gmerrera = gcsr_read::<GCSR_MERRERA>();
        self.gmerrsave = gcsr_read::<GCSR_MERRSAVE>();
        self.gdmw = [
            gcsr_read::<GCSR_DMW0>(),
            gcsr_read::<GCSR_DMW1>(),
            gcsr_read::<GCSR_DMW2>(),
            gcsr_read::<GCSR_DMW3>(),
        ];
        self.gctl = csr_read::<CSR_GCTL>();
    }

    /// Restores guest system registers from this software snapshot.
    ///
    /// # Safety
    ///
    /// The caller must ensure the current CPU is ready to accept guest
    /// system-register state before invoking this routine.
    pub unsafe fn restore(&self) {
        use crate::registers::*;

        gcsr_write::<GCSR_CRMD>(self.gcrmd);
        gcsr_write::<GCSR_PRMD>(self.gprmd);
        gcsr_write::<GCSR_EUEN>(self.geuen);
        gcsr_write::<GCSR_MISC>(self.gmisc);
        gcsr_write::<GCSR_ECFG>(self.gecfg);
        gcsr_write::<GCSR_PGD>(self.gpgd);
        gcsr_write::<GCSR_PGDL>(self.gpgdl);
        gcsr_write::<GCSR_PGDH>(self.gpgdh);
        gcsr_write::<GCSR_PWCL>(self.gpwcl);
        gcsr_write::<GCSR_PWCH>(self.gpwch);
        gcsr_write::<GCSR_STLBPS>(self.gstlbps);
        gcsr_write::<GCSR_RVACFG>(self.grvacfg);
        gcsr_write::<GCSR_CPUID>(self.gcpuid);
        gcsr_write::<GCSR_PRCFG1>(self.gprcfg1);
        gcsr_write::<GCSR_PRCFG2>(self.gprcfg2);
        gcsr_write::<GCSR_PRCFG3>(self.gprcfg3);
        gcsr_write::<GCSR_ASID>(self.gasid);
        gcsr_write::<GCSR_TMID>(self.gtmid);
        gcsr_write::<GCSR_TCFG>(self.gtcfg);
        gcsr_write::<GCSR_TVAL>(self.gtval);
        gcsr_write::<GCSR_CNTC>(self.gcntc);
        gcsr_write::<GCSR_TICLR>(self.gticlr);
        gcsr_write::<GCSR_TLBEHI>(self.gtlbehi);
        gcsr_write::<GCSR_TLBELO0>(self.gtlbelo0);
        gcsr_write::<GCSR_TLBELO1>(self.gtlbelo1);
        gcsr_write::<GCSR_TLBIDX>(self.gtlbidx);
        gcsr_write::<GCSR_LLBCTL>(self.gllbctl);
        gcsr_write::<GCSR_TLBRENTRY>(self.gtlbrentry);
        gcsr_write::<GCSR_ERA>(self.gera);
        gcsr_write::<GCSR_EENTRY>(self.geentry);
        gcsr_write::<GCSR_BADV>(self.gbadv);
        gcsr_write::<GCSR_BADI>(self.gbadi);
        gcsr_write::<GCSR_SAVE0>(self.gsave[0]);
        gcsr_write::<GCSR_SAVE1>(self.gsave[1]);
        gcsr_write::<GCSR_SAVE2>(self.gsave[2]);
        gcsr_write::<GCSR_SAVE3>(self.gsave[3]);
        gcsr_write::<GCSR_SAVE4>(self.gsave[4]);
        gcsr_write::<GCSR_SAVE5>(self.gsave[5]);
        gcsr_write::<GCSR_SAVE6>(self.gsave[6]);
        gcsr_write::<GCSR_SAVE7>(self.gsave[7]);
        gcsr_write::<GCSR_SAVE8>(self.gsave[8]);
        gcsr_write::<GCSR_SAVE9>(self.gsave[9]);
        gcsr_write::<GCSR_SAVE10>(self.gsave[10]);
        gcsr_write::<GCSR_SAVE11>(self.gsave[11]);
        gcsr_write::<GCSR_SAVE12>(self.gsave[12]);
        gcsr_write::<GCSR_SAVE13>(self.gsave[13]);
        gcsr_write::<GCSR_SAVE14>(self.gsave[14]);
        gcsr_write::<GCSR_SAVE15>(self.gsave[15]);
        gcsr_write::<GCSR_TLBRBADV>(self.gtlbrbadv);
        gcsr_write::<GCSR_TLBRERA>(self.gtlbrera);
        gcsr_write::<GCSR_TLBRSAVE>(self.gtlbrsave);
        gcsr_write::<GCSR_TLBRELO0>(self.gtlbrelo0);
        gcsr_write::<GCSR_TLBRELO1>(self.gtlbrelo1);
        gcsr_write::<GCSR_TLBREHI>(self.gtlbrehi);
        gcsr_write::<GCSR_TLBRPRMD>(self.gtlbrprmd);
        gcsr_write::<GCSR_MERRCTL>(self.gmerrctl);
        gcsr_write::<GCSR_MERRINFO1>(self.gmerrinfo1);
        gcsr_write::<GCSR_MERRINFO2>(self.gmerrinfo2);
        gcsr_write::<GCSR_MERRENTRY>(self.gmerrentry);
        gcsr_write::<GCSR_MERRERA>(self.gmerrera);
        gcsr_write::<GCSR_MERRSAVE>(self.gmerrsave);
        gcsr_write::<GCSR_DMW0>(self.gdmw[0]);
        gcsr_write::<GCSR_DMW1>(self.gdmw[1]);
        gcsr_write::<GCSR_DMW2>(self.gdmw[2]);
        gcsr_write::<GCSR_DMW3>(self.gdmw[3]);
        csr_write::<CSR_GCTL>(self.gctl);
    }
}
