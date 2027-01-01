//! Host-side tests for the Turing CMP 40HX (`10de:1f0b`) minimal volatile
//! PCIe Gen3 fuse-shadow stage.
//!
//! `loader` only builds for `x86_64-unknown-uefi` and has no test harness,
//! so - same `#[path]` pattern as `identity.rs` - this test includes the real
//! pure module `loader/src/cmp_fuse_core.rs` verbatim. The FakeHardware
//! behavior model mirrors the upstream `core/tests/gen3.rs` model (sense
//! Row-0 zeroing, masked registers exposing real values, SCP debug bit,
//! capability persistence, TLS control writes) with additional fault knobs.
//!
//! The payload chain test at the bottom uses the `sim` crate's privilege
//! model (`FakeGpu` + `run_payload_chain`) to pin that the falcgen
//! `--gate cmp40hx` (aliases `40hx`, `cmp-gen3`) six-write payload opens
//! FEAT_PLM + the three Gen3 gates
//! and brings WPR2 down, does not touch SS0/SS1/FLOORSWEEP, leaves FEAT_PLM
//! open for the host selector phase, and that the stackpivot terminal's
//! cleanup writes do not touch FEAT_PLM or the three gates. The host stage
//! never closes any gate (keep-open shape), tested below.
//!
//! Scope note: this cut intentionally covers only the minimal Gen3 stage.
//! +2 SM/TPC, RT/TTU, SM speed-select clearing, DEVID swap and driver-side
//! policy are deferred; tests assert those shadows are left alone.

extern crate alloc;

#[path = "../../loader/src/cmp_fuse_core.rs"]
mod cmp_fuse_core;

use cmp_fuse_core as cf;
use std::collections::BTreeMap;

const FUSE_CTRL_CMD_WRITE: u32 = 2;
const DEFERRED_TTU: u32 = 0x0002_1168;
const DEFERRED_SPEED_START: u32 = 0x0002_17d4;
const DEFERRED_SPEED_COUNT: u32 = 7;
const DEFERRED_TPC_DISABLE: u32 = 0x0002_1760;
const DEFERRED_DEVID_OVR_DIS: u32 = 0x0002_1584;
const DEFERRED_DEVIDA: u32 = 0x0002_14d8;
const DEFERRED_DEVIDB: u32 = 0x0002_156c;

struct FakeHardware {
    mmio: BTreeMap<u32, u32>,
    gpu_cfg: BTreeMap<u8, u32>,
    port_cfg: BTreeMap<u8, u32>,
    sense_polls: u32,
    sense_timeout: bool,
    sense_bad: bool,
    force_debug_stuck: bool,
    persist_lcap: bool,
    mutate_deferred: bool,
    stuck_shadow: Option<u32>,
    tls_write_reject: bool,
    tls_write_stale: bool,
    wrote_wdata: bool,
    wrote_cmd_write: bool,
    wrote_masked_ff: Vec<u32>,
    debugctrl_sense_seen: bool,
    writes: Vec<(u32, u32)>,
    cfg_writes: Vec<(cf::PciTarget, u8, u16)>,
    delays_us: Vec<u32>,
}

impl FakeHardware {
    fn new() -> Self {
        let mut mmio = BTreeMap::new();
        mmio.insert(0, 0x1660_00a1);
        mmio.insert(cf::TU10X_FEAT_SS0, cf::SS0_FULL);
        mmio.insert(cf::TU10X_FEAT_SS1, cf::SS1_FULL);
        mmio.insert(cf::WPR2_HI, 0);
        mmio.insert(cf::WPR2_LO, cf::WPR2_LO_DOWN);
        // Keep-open handoff: the loader selector phase writes SS0/SS1 under
        // the open FEAT_PLM and leaves the gate open (project default since
        // the 2026-11-08 bench).
        mmio.insert(cf::TU10X_FEAT_PLM, 0xffff_ffff);
        mmio.insert(cf::SEC2_CPU, 0x10);
        mmio.insert(cf::SEC2_MBOX0, 0);
        mmio.insert(cf::GSP_CPU, 0x10);

        // Gates initially open after the falcgen --gate cmp40hx Booter run.
        for gate in cf::GATES {
            mmio.insert(gate.addr, 0xffff_ffff);
        }

        // Fuse controller IDLE, FUSE_WDATA == 0, override off, debug off.
        mmio.insert(cf::FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
        mmio.insert(cf::FUSE_WDATA, 0);
        mmio.insert(cf::FUSE_EN_SW_OVERRIDE, 0);
        mmio.insert(cf::FUSE_DEBUGCTRL, 0);

        // Representative security shadows cleared by the Row-0 sense, one
        // PLM-poisoned read, and the three masked Gen3 disable shadows.
        mmio.insert(0x0002_1410, 1);
        mmio.insert(cf::FUSE_OPT_PRIV_SEC_EN, 1);
        mmio.insert(0x0002_163c, 1);
        mmio.insert(cf::FUSE_OPT_GSP_DEBUG_DIS, 1);
        mmio.insert(0x0002_1178, 0xbadf_510c);
        for off in [0x0002_1210u32, 0x0002_1214, 0x0002_121c, 0x0002_1238] {
            mmio.insert(off, 0xffff_ffff);
        }
        mmio.insert(cf::FUSE_OPT_DISABLE_GEN3_SPEED, 1);
        mmio.insert(cf::FUSE_OPT_PCIE_BOOT_GEN23_DIS, 1);
        mmio.insert(cf::FUSE_OPT_PCIE_BOOT_GEN3_DIS, 1);

        // Deferred-feature shadows: the host stage must restore these to
        // their captured values and must not repurpose them.
        mmio.insert(DEFERRED_TTU, 0);
        for index in 0..DEFERRED_SPEED_COUNT {
            mmio.insert(DEFERRED_SPEED_START + index * 4, 6);
        }
        mmio.insert(DEFERRED_TPC_DISABLE, 1);
        mmio.insert(DEFERRED_DEVID_OVR_DIS, 1);
        mmio.insert(DEFERRED_DEVIDA, 0x1f0b);
        mmio.insert(DEFERRED_DEVIDB, 0x1f4b);

        mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
        mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);

        mmio.insert(cf::XVE_VSEC_HIERARCHY, 0x0000_1000);
        mmio.insert(cf::XP3G_VAL0, 0x0000_0001);
        mmio.insert(cf::XP3G_OVR0, 0x0000_0000);
        mmio.insert(cf::XP_PL_CYA0, 0x0000_000c);
        mmio.insert(cf::XP_LINK_CFG0, 0x0004_0000);
        mmio.insert(cf::XP_PL_LINK_RATE, 0x0002_0000);
        mmio.insert(cf::XVE_LINK_CAP, 0x0045_3d01);
        mmio.insert(cf::XVE_LINK_CAP2, 0x0000_0002);
        mmio.insert(cf::XVE_VSEC_DEVICE, 0x0000_0000);
        mmio.insert(cf::XP3G_STATUS0, 0x0000_0001);

        let mut gpu_cfg = BTreeMap::new();
        gpu_cfg.insert(0x00, 0x1f0b_10de);
        gpu_cfg.insert(0x08, 0x0300_00a1);
        gpu_cfg.insert(0x0c, 0x0000_0000);
        gpu_cfg.insert(0x34, 0x0000_0078);
        gpu_cfg.insert(0x78, 0x0002_0010); // PCIe cap v2, endpoint (type 0)
        gpu_cfg.insert(0x78 + 0x0c, 0x0045_3d03);
        gpu_cfg.insert(0x78 + 0x10, 0x1101_0040);
        gpu_cfg.insert(0x78 + 0x2c, 0x0000_000e);
        gpu_cfg.insert(0x78 + 0x30, 0x0000_0001); // TLS=1

        let mut port_cfg = BTreeMap::new();
        port_cfg.insert(0x00, 0x1483_1022);
        port_cfg.insert(0x08, 0x0604_0000);
        port_cfg.insert(0x0c, 0x0001_0000); // bridge header type 1
        port_cfg.insert(0x18, 0x0010_1000); // pri=0, sec=0x10, sub=0x10
        port_cfg.insert(0x34, 0x0000_0058);
        port_cfg.insert(0x58, 0x0042_0010); // PCIe cap v2, root port (type 4)
        port_cfg.insert(0x58 + 0x0c, 0x0045_3d03);
        port_cfg.insert(0x58 + 0x10, 0x1101_0040);
        port_cfg.insert(0x58 + 0x2c, 0x0000_000e);
        port_cfg.insert(0x58 + 0x30, 0x0000_0001); // TLS=1

        Self {
            mmio,
            gpu_cfg,
            port_cfg,
            sense_polls: 0,
            sense_timeout: false,
            sense_bad: false,
            force_debug_stuck: false,
            persist_lcap: true,
            mutate_deferred: false,
            stuck_shadow: None,
            tls_write_reject: false,
            tls_write_stale: false,
            wrote_wdata: false,
            wrote_cmd_write: false,
            wrote_masked_ff: Vec::new(),
            debugctrl_sense_seen: false,
            writes: Vec::new(),
            cfg_writes: Vec::new(),
            delays_us: Vec::new(),
        }
    }

    fn update_scp(&mut self) {
        if self.force_debug_stuck {
            self.mmio
                .insert(cf::SEC2_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
            self.mmio
                .insert(cf::GSP_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
            return;
        }
        let sec2_dis = *self.mmio.get(&0x0002_163c).unwrap_or(&0);
        let gsp_dis = *self.mmio.get(&cf::FUSE_OPT_GSP_DEBUG_DIS).unwrap_or(&0);
        let debug = cf::SCP_CTL_STAT_DEBUG_MODE | 2;
        self.mmio
            .insert(cf::SEC2_SCP_CTL_STAT, if sec2_dis == 1 { 0x2 } else { debug });
        self.mmio
            .insert(cf::GSP_SCP_CTL_STAT, if gsp_dis == 1 { 0x2 } else { debug });
    }

    fn update_link_caps(&mut self) {
        if !self.persist_lcap {
            return;
        }
        let en = *self.mmio.get(&cf::FUSE_EN_SW_OVERRIDE).unwrap_or(&0);
        let g3 = *self
            .mmio
            .get(&cf::FUSE_OPT_DISABLE_GEN3_SPEED)
            .unwrap_or(&1);
        let g23 = *self
            .mmio
            .get(&cf::FUSE_OPT_PCIE_BOOT_GEN23_DIS)
            .unwrap_or(&1);
        let bg3 = *self
            .mmio
            .get(&cf::FUSE_OPT_PCIE_BOOT_GEN3_DIS)
            .unwrap_or(&1);
        let misc = *self.mmio.get(&cf::XVE_PRIV_MISC1).unwrap_or(&0);
        if en == 1 && g3 == 0 && g23 == 0 && bg3 == 0 && misc == 0x60b4_ad00 {
            self.mmio.insert(cf::XVE_LINK_CAP, 0x0045_3d03);
            self.mmio.insert(cf::XVE_LINK_CAP2, 0x0000_000e);
        }
    }

    fn mmio_read(&mut self, offset: u32) -> u32 {
        if offset == cf::FUSE_CTRL && self.sense_polls > 0 {
            if self.sense_bad {
                return 0xbadf_5040;
            }
            self.sense_polls -= 1;
            if self.sense_polls == 0 {
                self.mmio
                    .insert(cf::FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
            }
        }
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn mmio_write(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == cf::FUSE_WDATA {
            self.wrote_wdata = true;
        }
        if offset == cf::FUSE_CTRL && (value & cf::FUSE_CTRL_CMD_MASK) == FUSE_CTRL_CMD_WRITE {
            self.wrote_cmd_write = true;
        }
        if matches!(
            offset,
            cf::FUSE_OPT_DISABLE_GEN3_SPEED
                | cf::FUSE_OPT_PCIE_BOOT_GEN23_DIS
                | cf::FUSE_OPT_PCIE_BOOT_GEN3_DIS
                | DEFERRED_TTU
        ) && value == u32::MAX
        {
            self.wrote_masked_ff.push(offset);
        }
        if offset == cf::FUSE_CTRL && value == cf::FUSE_CTRL_CMD_SENSE_CTRL {
            let dbg = *self.mmio.get(&cf::FUSE_DEBUGCTRL).unwrap_or(&0);
            if dbg & cf::FUSE_DEBUGCTRL_SENSE_ZERO != 0 {
                self.debugctrl_sense_seen = true;
                // Row-0 zeroing clears the security shadows and exposes the
                // real masked values; the restore loop must write the
                // non-masked pre-values back and skip the masked set.
                self.mmio.insert(0x0002_1410, 0);
                self.mmio.insert(cf::FUSE_OPT_PRIV_SEC_EN, 0);
                self.mmio.insert(0x0002_163c, 0);
                self.mmio.insert(cf::FUSE_OPT_GSP_DEBUG_DIS, 0);
                self.mmio.insert(0x0002_1210, 0x1234_5678);
                self.mmio.insert(0x0002_1214, 0x9abc_def0);
                self.mmio.insert(0x0002_121c, 0x0000_0042);
                self.mmio.insert(0x0002_1238, 0x0000_0001);
                if self.mutate_deferred {
                    // Simulate sense touching deferred-feature shadows: the
                    // restore loop must bring every one back to its pre-value.
                    self.mmio.insert(DEFERRED_TTU, 1);
                    for index in 0..DEFERRED_SPEED_COUNT {
                        self.mmio
                            .insert(DEFERRED_SPEED_START + index * 4, 0);
                    }
                    self.mmio.insert(DEFERRED_TPC_DISABLE, 0);
                    self.mmio.insert(DEFERRED_DEVID_OVR_DIS, 0x1111);
                    self.mmio.insert(DEFERRED_DEVIDA, 0x2222);
                    self.mmio.insert(DEFERRED_DEVIDB, 0x3333);
                }
                self.update_scp();
            }
            self.sense_polls = if self.sense_timeout { 6000 } else { 8 };
            self.mmio.insert(cf::FUSE_CTRL, 0x0001_0003);
            return;
        }
        if self.stuck_shadow == Some(offset) {
            return;
        }
        self.mmio.insert(offset, value);
        self.update_scp();
        self.update_link_caps();
    }
}

impl cf::MmioIo for FakeHardware {
    fn read32(&mut self, offset: u32) -> u32 {
        self.mmio_read(offset)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.mmio_write(offset, value)
    }
}

impl cf::CmpIo for FakeHardware {
    fn config_read(&mut self, target: cf::PciTarget, offset: u8) -> u32 {
        match target {
            cf::PciTarget::Gpu => *self.gpu_cfg.get(&offset).unwrap_or(&0),
            cf::PciTarget::UpstreamPort => *self.port_cfg.get(&offset).unwrap_or(&0),
        }
    }

    fn config_write16(&mut self, target: cf::PciTarget, offset: u8, value: u16) -> bool {
        self.cfg_writes.push((target, offset, value));
        if self.tls_write_reject {
            return false;
        }
        if self.tls_write_stale {
            return true;
        }
        let map = match target {
            cf::PciTarget::Gpu => &mut self.gpu_cfg,
            cf::PciTarget::UpstreamPort => &mut self.port_cfg,
        };
        let aligned = offset & !3;
        let cur = *map.get(&aligned).unwrap_or(&0);
        let updated = if offset & 2 == 0 {
            (cur & 0xffff_0000) | u32::from(value)
        } else {
            (cur & 0x0000_ffff) | (u32::from(value) << 16)
        };
        map.insert(aligned, updated);
        true
    }

    fn delay_us(&mut self, microseconds: u32) {
        self.delays_us.push(microseconds);
    }
}

fn run_hw(hw: &mut FakeHardware) -> cf::Report {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run(
        hw,
        &mut shadows,
        cf::RunOptions {
            device_id: cf::CMP40_DEVICE_ID,
        },
    )
}

fn gate_values(hw: &FakeHardware) -> [u32; cf::GATE_COUNT] {
    let mut out = [0u32; cf::GATE_COUNT];
    for (i, gate) in cf::GATES.iter().enumerate() {
        out[i] = *hw.mmio.get(&gate.addr).unwrap_or(&0);
    }
    out
}

// ---- config / identity gating -------------------------------------------

#[test]
fn plan_is_off_by_default_and_admits_only_1f0b() {
    assert_eq!(cf::plan(false, cf::CMP40_DEVICE_ID), cf::ArmPlan::Off);
    assert_eq!(cf::plan(false, 0x1f07), cf::ArmPlan::Off);
    assert_eq!(
        cf::plan(true, cf::CMP40_DEVICE_ID),
        cf::ArmPlan::Allowed {
            device_id: cf::CMP40_DEVICE_ID
        }
    );
    for other in [0x1f06u16, 0x1f07, 0x2189, 0x2504, 0x1f0b ^ 1] {
        assert_eq!(
            cf::plan(true, other),
            cf::ArmPlan::Refused(cf::Refuse::UnsupportedDevice(other)),
            "non-1f0b device {other:#06x} must be refused with zero writes"
        );
    }
}

#[test]
fn payload_sha_gate_rejects_wrong_length_and_foreign_bytes() {
    assert!(!cf::payload_sha256_matches(&[]));
    assert!(!cf::payload_sha256_matches(&[0u8; cf::PAYLOAD_BYTES]));
    let mut fake = vec![0u8; cf::PAYLOAD_BYTES];
    fake[0] = 0xAA;
    assert!(!cf::payload_sha256_matches(&fake));
    assert_eq!(cf::PAYLOAD_BYTES, 0xFA00);
}

// ---- minimal Gen3 happy path --------------------------------------------

#[test]
fn happy_path_resenses_clears_three_gen3_disables_applies_policy_tls_and_leaves_gates_open() {
    let mut hw = FakeHardware::new();
    let report = run_hw(&mut hw);

    assert_eq!(report.result, Ok(()));
    assert!(!hw.wrote_wdata, "FUSE_WDATA must never be written");
    assert!(!hw.wrote_cmd_write, "CMD_WRITE must never be issued");
    assert!(hw.wrote_masked_ff.is_empty());
    assert!(
        !hw.writes.iter().any(|&(_, v)| v == u32::MAX),
        "no 0xffffffff register write may be issued"
    );
    assert!(hw.debugctrl_sense_seen, "DEBUGCTRL bit5 must be set for the sense");
    assert_eq!(*hw.mmio.get(&cf::FUSE_DEBUGCTRL).unwrap(), 0);
    assert!(
        hw.writes
            .iter()
            .any(|&(a, v)| a == cf::FUSE_CTRL && v == cf::FUSE_CTRL_CMD_SENSE_CTRL),
        "CMD_SENSE_CTRL must be issued"
    );
    assert_eq!(report.shadows_restored, 4);
    assert_eq!(report.shadow_restore_failed, 0);
    assert_eq!(report.en_sw, 1);
    assert_eq!(report.disable_gen3, 0);
    assert_eq!(report.boot_gen23_dis, 0);
    assert_eq!(report.boot_gen3_dis, 0);
    assert_eq!(report.priv_sec_en, 1);
    assert_eq!(report.gsp_dbg_dis, 1);
    assert_eq!(report.sec2_scp & cf::SCP_CTL_STAT_DEBUG_MODE, 0);
    assert_eq!(report.gsp_scp & cf::SCP_CTL_STAT_DEBUG_MODE, 0);
    assert!(report.gpu_tls_set);
    assert!(report.port_tls_set);
    assert!(hw.delays_us.contains(&10) && hw.delays_us.contains(&200));

    // Masked Gen3 disables got zero, not restored pre-values.
    assert_eq!(*hw.mmio.get(&cf::FUSE_OPT_DISABLE_GEN3_SPEED).unwrap(), 0);
    assert_eq!(*hw.mmio.get(&cf::FUSE_OPT_PCIE_BOOT_GEN23_DIS).unwrap(), 0);
    assert_eq!(*hw.mmio.get(&cf::FUSE_OPT_PCIE_BOOT_GEN3_DIS).unwrap(), 0);

    // Minimal scope: deferred feature shadows are never written at all on
    // the normal path (no TTU, no speed-select clear, no TPC, no DEVID swap).
    for &(addr, value) in &hw.writes {
        assert_ne!(addr, DEFERRED_TTU, "RT/TTU is deferred");
        assert!(
            !(DEFERRED_SPEED_START..DEFERRED_SPEED_START + DEFERRED_SPEED_COUNT * 4)
                .contains(&addr),
            "SM speed-select is deferred"
        );
        assert_ne!(addr, DEFERRED_TPC_DISABLE, "+2 SM/TPC is deferred");
        assert_ne!(addr, DEFERRED_DEVID_OVR_DIS, "DEVID swap is deferred");
        assert_ne!(addr, DEFERRED_DEVIDA, "DEVID swap is deferred");
        assert_ne!(addr, DEFERRED_DEVIDB, "DEVID swap is deferred");
        let _ = value;
    }
    assert_eq!(*hw.mmio.get(&DEFERRED_TTU).unwrap(), 0);

    // Policy writes.
    assert_eq!(*hw.mmio.get(&cf::XVE_VSEC_HIERARCHY).unwrap(), 0x0000_0001);
    assert_eq!(*hw.mmio.get(&cf::XVE_PRIV_MISC1).unwrap(), 0x60b4_ad00);
    assert_eq!(*hw.mmio.get(&cf::XP3G_VAL0).unwrap(), 0);
    assert_eq!(*hw.mmio.get(&cf::XP3G_OVR0).unwrap(), 1);
    assert_eq!(*hw.mmio.get(&cf::XP_PL_CYA0).unwrap(), 0x0000_0000);
    assert_eq!(*hw.mmio.get(&cf::XP_LINK_CFG0).unwrap(), 0x000c_0000);
    assert_eq!(*hw.mmio.get(&cf::XP_PL_LINK_RATE).unwrap(), 0x0006_0000);
    assert_eq!(*hw.gpu_cfg.get(&(0x78 + 0x30)).unwrap() & 0xf, 3);
    assert_eq!(*hw.port_cfg.get(&(0x58 + 0x30)).unwrap() & 0xf, 3);
    assert_eq!(report.lcap, 0x0045_3d03);
    assert_eq!(report.lcap2, 0x0000_000e);

    // All PLM gates stay open (keep-open shape; host stage writes none).
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
    assert!(
        hw.writes
            .iter()
            .all(|&(a, _)| !cf::GATES.iter().any(|g| g.addr == a)),
        "host phase must not write any PLM gate: {:x?}",
        hw.writes
    );
    assert_eq!(*hw.mmio.get(&cf::TU10X_FEAT_PLM).unwrap(), 0xffff_ffff);
    assert_eq!(cf::GATE_COUNT, 3);
    assert!(!cf::GATES.iter().any(|g| g.addr == 0x0002_10dc));
}

#[test]
fn deferred_shadows_are_restored_to_pre_values_not_repurposed() {
    let mut hw = FakeHardware::new();
    hw.mutate_deferred = true;
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));

    // Sense changed the deferred shadows; the restore loop brings them back
    // to their pre-values, and no feature write repurposes them.
    assert_eq!(*hw.mmio.get(&DEFERRED_TTU).unwrap(), 0);
    for index in 0..DEFERRED_SPEED_COUNT {
        assert_eq!(
            *hw.mmio
                .get(&(DEFERRED_SPEED_START + index * 4))
                .unwrap(),
            6
        );
    }
    assert_eq!(*hw.mmio.get(&DEFERRED_TPC_DISABLE).unwrap(), 1);
    assert_eq!(*hw.mmio.get(&DEFERRED_DEVID_OVR_DIS).unwrap(), 1);
    assert_eq!(*hw.mmio.get(&DEFERRED_DEVIDA).unwrap(), 0x1f0b);
    assert_eq!(*hw.mmio.get(&DEFERRED_DEVIDB).unwrap(), 0x1f4b);

    for &(addr, value) in &hw.writes {
        if addr == DEFERRED_TTU {
            assert_eq!(value, 0, "TTU must only be restored, never enabled");
        }
        if (DEFERRED_SPEED_START..DEFERRED_SPEED_START + DEFERRED_SPEED_COUNT * 4)
            .contains(&addr)
        {
            assert_eq!(value, 6, "speed-select must only be restored, never cleared");
        }
        if addr == DEFERRED_TPC_DISABLE {
            assert_eq!(value, 1, "TPC disable must only be restored, never cleared");
        }
        if addr == DEFERRED_DEVID_OVR_DIS {
            assert_eq!(value, 1, "DEVID control must only be restored");
        }
        if addr == DEFERRED_DEVIDA {
            assert_eq!(value, 0x1f0b, "DEVIDA must only be restored, never swapped");
        }
        if addr == DEFERRED_DEVIDB {
            assert_eq!(value, 0x1f4b, "DEVIDB must only be restored, never swapped");
        }
    }
}

#[test]
fn tls_gpu_and_port_success_and_unsupported_conditions() {
    // old & 0x410 != 0 on the GPU endpoint: no TLS write, endpoint false.
    let mut hw = FakeHardware::new();
    hw.gpu_cfg.insert(0x78 + 0x30, 0x0000_0011);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));
    assert!(!report.gpu_tls_set);
    assert!(report.port_tls_set);
    assert_eq!(*hw.gpu_cfg.get(&(0x78 + 0x30)).unwrap(), 0x0000_0011);

    // write16 rejected by firmware: no read-back, endpoints false.
    let mut hw = FakeHardware::new();
    hw.tls_write_reject = true;
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));
    assert!(!report.gpu_tls_set);
    assert!(!report.port_tls_set);
    assert_eq!(*hw.gpu_cfg.get(&(0x78 + 0x30)).unwrap() & 0xf, 1);
    assert_eq!(*hw.port_cfg.get(&(0x58 + 0x30)).unwrap() & 0xf, 1);

    // stale read-back (write accepted but did not stick): endpoint false.
    let mut hw = FakeHardware::new();
    hw.tls_write_stale = true;
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));
    assert!(!report.gpu_tls_set);
    assert!(!report.port_tls_set);

    // Gen2-only upstream port: skipped/untouched, GPU endpoint still set.
    let mut hw = FakeHardware::new();
    hw.port_cfg.insert(0x58 + 0x0c, 0x0045_3d02);
    hw.port_cfg.insert(0x58 + 0x2c, 0x0000_0006);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));
    assert!(report.gpu_tls_set);
    assert!(!report.port_tls_set);
    assert_eq!(*hw.port_cfg.get(&(0x58 + 0x30)).unwrap() & 0xf, 1);

    // No PCIe capability: flags stay false, result still Ok (upstream).
    let mut hw = FakeHardware::new();
    hw.gpu_cfg.insert(0x34, 0);
    hw.port_cfg.insert(0x34, 0);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));
    assert!(!report.gpu_tls_set);
    assert!(!report.port_tls_set);
}

// ---- fault injection -----------------------------------------------------

#[test]
fn preflight_refuses_gates_not_all_open_and_non_1f0b_without_fuse_writes() {
    // One gate still closed.
    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::GATES[2].addr, 0xffff_ff8f);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::Preflight));
    assert!(
        hw.writes.iter().all(|&(a, _)| a != cf::GATES[2].addr),
        "closed gate must not be written by the refused preflight"
    );
    assert!(
        hw.writes.is_empty(),
        "preflight refusal must not write anything (no gate close): {:x?}",
        hw.writes
    );
    assert_eq!(*hw.mmio.get(&cf::GATES[2].addr).unwrap(), 0xffff_ff8f);
    assert!(!hw.debugctrl_sense_seen);

    // Non-1f0b defense in depth: gates open, no fuse or gate writes.
    let mut hw = FakeHardware::new();
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report = cf::run(
        &mut hw,
        &mut shadows,
        cf::RunOptions { device_id: 0x1f07 },
    );
    assert_eq!(report.result, Err(cf::Error::Preflight));
    assert!(
        hw.writes
            .iter()
            .all(|&(a, _)| !(0x0002_1000..0x0002_2000).contains(&a)),
        "no fuse-window writes on a refused device: {:x?}",
        hw.writes
    );
    assert!(
        hw.writes
            .iter()
            .all(|&(a, _)| !cf::GATES.iter().any(|g| g.addr == a)),
        "no gate writes on a refused device: {:x?}",
        hw.writes
    );

    // FUSE_CTRL busy / command nonzero refuses before any write.
    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::FUSE_CTRL, (4 << 16) | 1);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::Preflight));
    assert!(!hw.debugctrl_sense_seen);
}

#[test]
fn wdata_nonzero_refuses_and_leaves_gates_open() {
    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::FUSE_WDATA, 1);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::WdataNonZero));
    assert!(cf::Error::WdataNonZero.checkpoint().contains("FUSE_WDATA"));
    assert!(!hw.wrote_wdata);
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
    assert_eq!(report.en_sw_error_restored, Some(true));
    assert!(!hw.debugctrl_sense_seen, "must refuse before any sense");
}

#[test]
fn sense_timeout_and_bad_ctrl_restore_debugctrl_and_leaves_gates_open() {
    let mut hw = FakeHardware::new();
    hw.sense_timeout = true;
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::SenseTimeout));
    assert_eq!(*hw.mmio.get(&cf::FUSE_DEBUGCTRL).unwrap(), 0);
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
    assert_eq!(report.en_sw_error_restored, Some(true));

    let mut hw = FakeHardware::new();
    hw.sense_bad = true;
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::SenseFailed));
    assert_eq!(*hw.mmio.get(&cf::FUSE_DEBUGCTRL).unwrap(), 0);
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
}

#[test]
fn shadow_restore_readback_mismatch_fails_and_restores_en_sw_and_leaves_gates_open() {
    let mut hw = FakeHardware::new();
    hw.stuck_shadow = Some(0x0002_1410);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::ShadowRestore));
    assert_eq!(report.shadows_restored, 3);
    assert_eq!(report.shadow_restore_failed, 1);
    assert_eq!(*hw.mmio.get(&cf::FUSE_EN_SW_OVERRIDE).unwrap(), 0);
    assert_eq!(report.en_sw_error_restored, Some(true));
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
}

#[test]
fn shadow_verify_failures_fail_after_restore_and_leave_gates_open() {
    // Security shadow stuck low at pre=0: restore skips it, verify catches it.
    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::FUSE_OPT_PRIV_SEC_EN, 0);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::ShadowVerify));
    assert_eq!(report.priv_sec_en, 0);
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);

    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::FUSE_OPT_GSP_DEBUG_DIS, 0);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::ShadowVerify));
    assert_eq!(report.gsp_dbg_dis, 0);
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);

    let mut hw = FakeHardware::new();
    hw.force_debug_stuck = true;
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::ShadowVerify));
    assert_ne!(report.sec2_scp & cf::SCP_CTL_STAT_DEBUG_MODE, 0);
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
}

#[test]
fn policy_register_badf_fails_with_gates_open() {
    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::XVE_VSEC_HIERARCHY, 0xbadf_5040);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::PolicyUnreadable));
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
    assert_eq!(*hw.mmio.get(&cf::FUSE_EN_SW_OVERRIDE).unwrap(), 0);
}

#[test]
fn capability_not_persistent_fails_with_gates_open() {
    let mut hw = FakeHardware::new();
    hw.persist_lcap = false;
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::CapabilityNotPersistent));
    assert_eq!(report.lcap & 0xf, 1);
    assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
}

#[test]
fn native_state_fails_when_feat_plm_not_open_or_wpr2_wrong() {
    // Keep-open handoff requires the open 0xffffffff read-back.
    let mut hw = FakeHardware::new();
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));

    for closed in [0xffff_ff8f_u32, 0xffff_ffef] {
        let mut hw = FakeHardware::new();
        hw.mmio.insert(cf::TU10X_FEAT_PLM, closed);
        let report = run_hw(&mut hw);
        assert_eq!(report.result, Err(cf::Error::NativeState));
        assert_eq!(gate_values(&hw), [0xffff_ffff; cf::GATE_COUNT]);
    }

    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::WPR2_LO, 0x1111_0000);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::NativeState));

    let mut hw = FakeHardware::new();
    hw.mmio.insert(cf::GSP_CPU, 0);
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Err(cf::Error::NativeState));
}

#[test]
fn handoff_keeps_feat_plm_open_and_host_phase_never_writes_it() {
    let mut hw = FakeHardware::new();
    let report = run_hw(&mut hw);
    assert_eq!(report.result, Ok(()));
    assert_eq!(*hw.mmio.get(&cf::TU10X_FEAT_PLM).unwrap(), 0xffff_ffff);
    assert!(
        !hw.writes.iter().any(|&(a, _)| a == cf::TU10X_FEAT_PLM),
        "keep-open handoff: the fuse-shadow host phase must not close FEAT_PLM"
    );
}

// ---- register classification ---------------------------------------------

#[test]
fn bar_ready_classifies_expected_turing_boot0() {
    assert!(cf::bar_ready(0x1660_00a1));
    assert!(!cf::bar_ready(0x1720_00a1));
    assert!(!cf::bar_ready(0xffff_ffff));
    assert!(!cf::bar_ready(0xbadf_5040));
}

// ---- payload chain: gates stay open for the host phase -------------------

#[test]
fn falcgen_cmp40hx_six_write_chain_opens_feat_and_gates_and_terminal_leaves_them_open() {
    // Mirror of tools/falcgen --gate cmp40hx (aliases 40hx, cmp-gen3):
    // TU102 six-write stackpivot grammar with CMP40HX_WRITES. Keep in sync with
    // tools/falcgen/src/synth.rs (pinned by the 237cb5b0... golden test and
    // the ignored recipes6_probe six-write replay).
    let chain: [(u32, u32); 6] = [
        (0x0040_9650, 0xffff_ffff), // FEAT_PLM open (host writes SS0/SS1)
        (0x0002_10e0, 0xffff_ffff), // DEBUGCTRL_PLM
        (0x0008_8ab4, 0xffff_ffff), // XVE_B_PLM
        (0x0008_e1b0, 0xffff_ffff), // XP3G_PLM0
        (0x001f_a828, 0x0000_0000), // WPR2_HI down
        (0x001f_a824, 0x1fff_fe00), // WPR2_LO down
    ];
    assert!(!chain.iter().any(|&(a, _)| a == 0x0002_10dc));
    assert!(!chain.iter().any(|&(a, _)| a == 0x0040_9664 || a == 0x0040_966c));
    assert!(!chain
        .iter()
        .any(|&(a, v)| a == 0x0040_9650 && v == 0xffff_ff8f));
    let mut gpu = sim::FakeGpu::new_locked_cold(None);
    let rb = sim::run_payload_chain(&mut gpu, &chain);
    assert_eq!(rb, chain, "heavy-secure payload writes all land");
    assert_eq!(
        gpu.read(cf::TU10X_FEAT_PLM),
        0xffff_ffff,
        "FEAT_PLM stays open for the host selector phase"
    );
    for gate in cf::GATES {
        assert_eq!(gpu.read(gate.addr), 0xffff_ffff, "gate open for host phase");
    }
    assert_ne!(
        gpu.read(0x0002_10dc),
        0xffff_ffff,
        "FLOORSWEEP_PLM must not be opened in the minimal Gen3 cut"
    );
    assert_eq!(gpu.read(cf::WPR2_HI), 0);
    assert_eq!(gpu.read(cf::WPR2_LO), 0x1fff_fe00);

    // Stackpivot terminal cleanup (D27 PRI writes + mailbox park) does not
    // touch FEAT_PLM or the three gates.
    for &(off, val) in &[
        (0xD200u32, 0u32),
        (0xD100, 0x8E18),
        (0xD200, 0xC2),
        (0xD100, 0x8E08),
        (0x1000, 0),
        (0x10100, 0x101),
    ] {
        gpu.force_write(off, val);
    }
    assert_eq!(gpu.read(cf::TU10X_FEAT_PLM), 0xffff_ffff);
    for gate in cf::GATES {
        assert_eq!(
            gpu.read(gate.addr),
            0xffff_ffff,
            "terminal cleanup must not re-lock {}",
            gate.name
        );
    }
    assert_eq!(cf::plan(false, 0x1f0b), cf::ArmPlan::Off);
}


// ---- local TU106 1f07 reverse TPC probe --------------------------------

struct Fake2070 {
    mmio: BTreeMap<u32, u32>,
    sense_polls: u32,
    sense_timeout: bool,
    sense_bad: bool,
    stuck_status: bool,
    stuck_target: bool,
    stuck_shadow: Option<u32>,
    row0_zeroed: bool,
    wrote_wdata: bool,
    wrote_cmd_write: bool,
    writes: Vec<(u32, u32)>,
}

impl Fake2070 {
    fn new() -> Self {
        let mut mmio = BTreeMap::new();
        mmio.insert(0, 0x1660_00a1);
        for gate in cf::ALL_GATES {
            mmio.insert(gate.addr, 0xffff_ffff);
        }
        mmio.insert(cf::FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
        mmio.insert(cf::FUSE_WDATA, 0);
        mmio.insert(cf::FUSE_EN_SW_OVERRIDE, 0);
        mmio.insert(cf::FUSE_DEBUGCTRL, 0);
        // WDATA-probe baseline registers: stock WDATA gate closed, control
        // PLMs open, OPT_SECURE write-secure shadow = 1.
        mmio.insert(cf::FUSE_WDATA_PLM, 0xffff_ff8f);
        mmio.insert(cf::FUSE_CTRL_PLM, 0xffff_ffff);
        mmio.insert(cf::FUSE_OPT_PLM, 0xffff_ffff);
        mmio.insert(cf::FUSE_OPT_SECURE_WDATA_WR_SECURE, 1);
        mmio.insert(cf::FUSE_OPT_SECURE_CTRL_WR_SECURE, 0);
        mmio.insert(cf::FUSE_CRC_STATUS, 0x55);
        mmio.insert(cf::FUSE_ENABLE_PROGRAM_STATUS, 1);
        mmio.insert(cf::FUSE_DISABLE_PROGRAM_STATUS, 0);
        mmio.insert(cf::FUSE_DISABLE_SW_OVERRIDE_STATUS, 1);
        // Upstream PCIE_GEN3_CMP40HX_RESEARCH: the eight Row-0 security
        // shadows drop 1 -> 0 on sense and restore cleanly under EN_SW.
        for off in [
            0x0002_1410u32,
            cf::FUSE_OPT_PRIV_SEC_EN,
            0x0002_163c,
            0x0002_1640,
            0x0002_1644,
            0x0002_16fc,
            cf::FUSE_OPT_GSP_DEBUG_DIS,
            0x0002_1778,
        ] {
            mmio.insert(off, 1);
        }
        // Non-overridable Row-0 shadows (stock 0x4 / 0x1): sense-zero drops
        // them to 0 and EN_SW_OVERRIDE cannot write them back.
        mmio.insert(cf::FUSE_OPT_PRIVKEY_ACC_DIS, 4);
        mmio.insert(cf::FUSE_OPT_SFK_ACC_DIS, 1);
        // Upstream categories the restore loop must skip: PLM-blocked reads
        // and stock 0xffffffff values.
        mmio.insert(0x0002_1178, 0xbadf_510c);
        for off in [0x0002_1210u32, 0x0002_1214, 0x0002_121c, 0x0002_1238] {
            mmio.insert(off, 0xffff_ffff);
        }
        mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
        mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);
        // 36-SM stock bootstrap surface: GPC0..2 each 6 TPCs on.
        for gpc in 0..cf::TPC_GPC_COUNT {
            let (opt_dis, def, cp, ctrl, status) = cf::TPC_GPC_REGS[gpc];
            mmio.insert(opt_dis, 0);
            mmio.insert(def, 0);
            mmio.insert(cp, 0);
            mmio.insert(ctrl, 0);
            mmio.insert(status, 0);
        }
        Self {
            mmio,
            sense_polls: 0,
            sense_timeout: false,
            sense_bad: false,
            stuck_status: false,
            stuck_target: false,
            stuck_shadow: None,
            row0_zeroed: false,
            wrote_wdata: false,
            wrote_cmd_write: false,
            writes: Vec::new(),
        }
    }

    fn read(&mut self, offset: u32) -> u32 {
        if offset == cf::FUSE_CTRL && self.sense_polls > 0 {
            if self.sense_bad {
                return 0xbadf_5040;
            }
            self.sense_polls -= 1;
            if self.sense_polls == 0 {
                self.mmio.insert(cf::FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
            }
        }
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn write(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == cf::FUSE_WDATA {
            self.wrote_wdata = true;
        }
        if offset == cf::FUSE_CTRL && (value & cf::FUSE_CTRL_CMD_MASK) == FUSE_CTRL_CMD_WRITE {
            self.wrote_cmd_write = true;
        }
        if offset == cf::FUSE_CTRL && value == cf::FUSE_CTRL_CMD_SENSE_CTRL {
            let dbg = *self.mmio.get(&cf::FUSE_DEBUGCTRL).unwrap_or(&0);
            if dbg & cf::FUSE_DEBUGCTRL_SENSE_ZERO != 0 {
                // Row-0/1 sense clears the eight security shadows and drops
                // the two non-overridable Row-0 shadows to zero.
                for off in [
                    0x0002_1410u32,
                    cf::FUSE_OPT_PRIV_SEC_EN,
                    0x0002_163c,
                    0x0002_1640,
                    0x0002_1644,
                    0x0002_16fc,
                    cf::FUSE_OPT_GSP_DEBUG_DIS,
                    0x0002_1778,
                ] {
                    self.mmio.insert(off, 0);
                }
                self.mmio.insert(cf::FUSE_OPT_PRIVKEY_ACC_DIS, 0);
                self.mmio.insert(cf::FUSE_OPT_SFK_ACC_DIS, 0);
                self.row0_zeroed = true;
                self.mmio.insert(cf::SEC2_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
                self.mmio.insert(cf::GSP_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
            }
            self.sense_polls = if self.sense_timeout { 6000 } else { 8 };
            self.mmio.insert(cf::FUSE_CTRL, 0x0001_0003);
            return;
        }
        if self.row0_zeroed
            && matches!(
                offset,
                cf::FUSE_OPT_PRIVKEY_ACC_DIS | cf::FUSE_OPT_SFK_ACC_DIS
            )
        {
            return;
        }
        if self.stuck_shadow == Some(offset) {
            return;
        }
        let is_tpc_target = cf::TPC_GPC_REGS
            .iter()
            .any(|&(opt, _, _, ctrl, _)| offset == opt || offset == ctrl);
        if self.stuck_target && is_tpc_target {
            return;
        }
        self.mmio.insert(offset, value);
        if offset == cf::FUSE_OPT_SECURE_WDATA_WR_SECURE {
            // 2026-12-28 TU106 silicon (10de:1f07): an accepted write to the
            // secure WDATA shadow drives the paired FUSEWDATA_PLM write
            // nibble — 0 -> 0xffffffff, restore to 1 -> back to 0xffffff8f.
            let plm = self.mmio.get(&cf::FUSE_WDATA_PLM).copied().unwrap_or(0);
            if value == 0 {
                self.mmio.insert(cf::FUSE_WDATA_PLM, plm | 0x0000_0070);
            } else {
                self.mmio.insert(cf::FUSE_WDATA_PLM, plm & !0x0000_0070);
            }
        }
        if is_tpc_target && !self.stuck_status {
            for &(opt, _, _, ctrl, status) in &cf::TPC_GPC_REGS {
                let opt_v = *self.mmio.get(&opt).unwrap_or(&0);
                let ctrl_v = *self.mmio.get(&ctrl).unwrap_or(&0);
                self.mmio.insert(status, opt_v | ctrl_v);
            }
        }
        if self.mmio.get(&cf::FUSE_OPT_PRIV_SEC_EN).copied() == Some(1)
            && self.mmio.get(&cf::FUSE_OPT_GSP_DEBUG_DIS).copied() == Some(1)
        {
            self.mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
            self.mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);
        }
    }
}

impl cf::MmioIo for Fake2070 {
    fn read32(&mut self, offset: u32) -> u32 {
        self.read(offset)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.write(offset, value);
    }
}

impl cf::CmpIo for Fake2070 {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }
    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }
    fn delay_us(&mut self, _microseconds: u32) {}
}

fn run_tpc_masks(hw: &mut Fake2070, masks: [u32; cf::TPC_GPC_COUNT]) -> cf::TpcProbeReport {
    let (target_sms, _) = cf::tpc_mask_plan(masks).unwrap_or((0, 0));
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_probe(
        hw,
        &mut shadows,
        cf::TpcProbeOptions {
            device_id: cf::TU106_2070_DEVICE_ID,
            target_sms,
            masks,
        },
    )
}

fn run_tpc_target(hw: &mut Fake2070, target_sms: u32) -> cf::TpcProbeReport {
    let masks = cf::tpc_target_masks(target_sms)
        .map(|(m, _)| m)
        .unwrap_or([0; cf::TPC_GPC_COUNT]);
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_probe(
        hw,
        &mut shadows,
        cf::TpcProbeOptions {
            device_id: cf::TU106_2070_DEVICE_ID,
            target_sms,
            masks,
        },
    )
}

fn run_tpc(hw: &mut Fake2070) -> cf::TpcProbeReport {
    run_tpc_target(hw, 34)
}

fn run_wdata_probe(hw: &mut Fake2070) -> cf::WdataProbeReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_wdata_probe(hw, &mut shadows)
}

#[test]
fn wdata_probe_zero_write_accepts_reads_back_restores_and_never_touches_otp() {
    let mut hw = Fake2070::new();
    let report = run_wdata_probe(&mut hw);

    assert_eq!(report.result, Ok(()));
    assert_eq!(report.wdata_wr_secure_before, 1);
    assert!(report.write0_attempted);
    assert_eq!(report.wdata_wr_secure_write0_rb, 0);
    assert!(report.write0_accepted, "0x2148c write 0 must read back 0");
    assert_eq!(report.wdata_wr_secure_restored, 1);
    assert!(report.restored);
    assert_eq!(report.wdata, 0);
    assert_eq!(report.en_sw, 1);
    assert!(!cf::poison(report.fuse_ctrl_after));
    assert_eq!(report.fuse_ctrl_after & cf::FUSE_CTRL_CMD_MASK, 0);
    assert!(!hw.wrote_wdata, "FUSE_WDATA must never be written");
    assert!(!hw.wrote_cmd_write, "CMD_WRITE must never be issued");
    assert!(hw
        .writes
        .contains(&(cf::FUSE_OPT_SECURE_WDATA_WR_SECURE, 0)));
    assert!(hw
        .writes
        .contains(&(cf::FUSE_OPT_SECURE_WDATA_WR_SECURE, 1)));
    assert_eq!(
        *hw.mmio.get(&cf::FUSE_OPT_SECURE_WDATA_WR_SECURE).unwrap(),
        1,
        "target shadow must be restored to stock 1"
    );
    assert_eq!(
        *hw.mmio.get(&cf::FUSE_DEBUGCTRL).unwrap(),
        0,
        "DEBUGCTRL must be restored after the Row-0/1 sense"
    );
    assert_eq!(
        report.wdata_plm_before, 0xffff_ff8f,
        "stock FUSEWDATA_PLM starts at 0xffffff8f"
    );
    assert_eq!(
        report.wdata_plm_after_write0, 0xffff_ffff,
        "silicon 2026-12-28: accepted 0-write auto-opens FUSEWDATA_PLM"
    );
    assert_eq!(
        *hw.mmio.get(&cf::FUSE_WDATA_PLM).unwrap(),
        0xffff_ff8f,
        "FUSEWDATA_PLM must snap back once 0x2148c is restored to 1"
    );
    // The 0x210c0..0x210ff PLM-band scan must have been read-only: no probe
    // write ever lands inside the band.
    let band_end = cf::plm_band_offset(cf::FUSE_PLM_BAND_WORDS);
    assert!(
        hw.writes
            .iter()
            .all(|(off, _)| *off < cf::FUSE_PLM_BAND_START || *off >= band_end),
        "the PLM band scan must never write"
    );
}

#[test]
fn wdata_probe_plm_band_scan_is_read_only_and_tracks_wdata_pairing() {
    let mut hw = Fake2070::new();
    let report = run_wdata_probe(&mut hw);

    assert_eq!(report.result, Ok(()));
    let idx = ((cf::FUSE_WDATA_PLM - cf::FUSE_PLM_BAND_START) / 4) as usize;
    assert_eq!(cf::plm_band_offset(idx), cf::FUSE_WDATA_PLM);
    assert_eq!(
        report.plm_band_before[idx],
        0xffff_ff8f,
        "stock band must show FUSEWDATA_PLM at 0xffffff8f"
    );
    assert!(cf::plm_like(report.plm_band_before[idx]));
    assert!(cf::plm_like(0xffff_fffc), "0xfffffffc is a PLM encoding (L2/L3-read class)");
    assert!(cf::plm_like(0xffff_ffef), "0xffffffef is a PLM encoding (L0 write closed)");
    assert!(cf::plm_like(0xffff_ffff), "0xffffffff is an opened PLM");
    assert!(!cf::plm_like(0xbadf_5040), "badf poison is not a PLM");
    assert!(!cf::plm_like(0), "zero is not a PLM");
    assert!(cf::plm_candidate(0xffff_ff8f));
    assert!(cf::plm_candidate(0xffff_fffc));
    assert!(cf::plm_candidate(0xffff_ffff));
    assert!(!cf::plm_candidate(0x0000_000f), "small ints are not PLM candidates");
    assert!(!cf::plm_candidate(0x1234_567f), "top byte must be 0xff");
    // The write0 delta must show up only on the FUSEWDATA_PLM word.
    assert_eq!(
        report.plm_band_after_write0[idx], 0xffff_ffff,
        "accepted 0-write must auto-open the paired PLM in the band"
    );
    for (index, before) in report.plm_band_before.iter().enumerate() {
        let expected = if index == idx {
            0xffff_ffff
        } else {
            *before
        };
        assert_eq!(
            report.plm_band_after_write0[index],
            expected,
            "band word {index} must not change beyond the pairing"
        );
    }
    let band_end = cf::plm_band_offset(cf::FUSE_PLM_BAND_WORDS);
    assert!(
        hw.writes
            .iter()
            .all(|(off, _)| *off < cf::FUSE_PLM_BAND_START || *off >= band_end),
        "the PLM band scan must never write"
    );
    assert!(!hw.wrote_wdata, "FUSE_WDATA must never be written");
    assert!(!hw.wrote_cmd_write, "CMD_WRITE must never be issued");
}

#[test]
fn wdata_probe_reports_rejected_zero_readback_without_otp_writes() {
    let mut hw = Fake2070::new();
    hw.stuck_shadow = Some(cf::FUSE_OPT_SECURE_WDATA_WR_SECURE);
    let report = run_wdata_probe(&mut hw);

    assert_eq!(report.result, Ok(()));
    assert_eq!(report.wdata_wr_secure_write0_rb, 1);
    assert!(!report.write0_accepted, "rejected 0 must be reported as not accepted");
    assert_eq!(report.wdata_wr_secure_restored, 1);
    assert!(report.restored);
    assert!(!hw.wrote_wdata, "FUSE_WDATA must never be written");
    assert!(!hw.wrote_cmd_write, "CMD_WRITE must never be issued");
    let idx = ((cf::FUSE_WDATA_PLM - cf::FUSE_PLM_BAND_START) / 4) as usize;
    assert_eq!(
        report.plm_band_after_write0[idx],
        0xffff_ff8f,
        "rejected write0 must not open the paired FUSEWDATA_PLM in the band"
    );
}

#[test]
fn wdata_probe_refuses_nonzero_wdata_before_any_write() {
    let mut hw = Fake2070::new();
    hw.mmio.insert(cf::FUSE_WDATA, 1);
    let report = run_wdata_probe(&mut hw);

    assert_eq!(report.result, Err(cf::WdataProbeError::WdataNonZero));
    assert!(hw.writes.is_empty(), "preflight refusal must perform zero writes");
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_probe_plan_is_off_by_default_and_only_allows_1f07() {
    assert_eq!(
        cf::plan_tpc_probe(false, cf::TU106_2070_DEVICE_ID),
        cf::TpcArmPlan::Off
    );
    assert_eq!(
        cf::plan_tpc_probe(true, cf::TU106_2070_DEVICE_ID),
        cf::TpcArmPlan::Allowed {
            device_id: cf::TU106_2070_DEVICE_ID
        }
    );
    for other in [0x1f0bu16, 0x1f06, 0x2189, 0x2504, 0x1f07 ^ 1] {
        assert_eq!(
            cf::plan_tpc_probe(true, other),
            cf::TpcArmPlan::Refused(cf::Refuse::UnsupportedDevice(other))
        );
    }
}

#[test]
fn tpc_reverse_probe_disables_one_tpc_36_to_34_and_keeps_all_gates_open() {
    let mut hw = Fake2070::new();
    let report = run_tpc(&mut hw);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.active_tpcs_before, 18);
    assert_eq!(report.active_sms_before, 36);
    assert_eq!(report.active_tpcs_after, 17);
    assert_eq!(report.active_sms_after, 34);
    assert_eq!(report.target_sms, 34);
    assert_eq!(report.target_disabled_tpcs, 1);
    assert_eq!(report.target_masks, [1, 0, 0]);
    assert_eq!(report.status_before, [0, 0, 0]);
    assert_eq!(report.status_after, [1, 0, 0]);
    assert_eq!(report.opt_before, [0, 0, 0]);
    assert_eq!(report.ctrl_before, [0, 0, 0]);
    assert_eq!(report.opt_after, [1, 0, 0]);
    assert_eq!(report.ctrl_after, [1, 0, 0]);
    assert_eq!(report.en_sw, 1);
    assert_eq!(report.wdata, 0);
    assert_eq!(report.priv_sec_en, 1);
    assert_eq!(report.gsp_dbg_dis, 1);
    assert_eq!(report.sec2_scp & cf::SCP_CTL_STAT_DEBUG_MODE, 0);
    assert_eq!(report.gsp_scp & cf::SCP_CTL_STAT_DEBUG_MODE, 0);
    assert!(report.target_changed);
    assert_eq!(report.shadow_restore_failed, 0);
    assert_eq!(report.restore_failure_count, 0);
    assert_eq!(report.shadows_restored, 8);
    assert_eq!(report.non_overridable_dropped, 2);
    assert_eq!(report.non_overridable_after, [0, 0]);
    assert!(report.en_sw_forced);
    assert_eq!(report.en_sw_error_safe, None);
    assert!(!hw.wrote_wdata, "FUSE_WDATA must never be written");
    assert!(!hw.wrote_cmd_write, "CMD_WRITE must never be issued");
    assert!(
        !hw.writes.iter().any(|&(_, v)| v == u32::MAX),
        "no all-ones fuse-shadow write"
    );
    assert!(
        hw.writes
            .iter()
            .any(|&(a, v)| a == cf::FUSE_DEBUGCTRL && v & cf::FUSE_DEBUGCTRL_SENSE_ZERO != 0),
        "DEBUGCTRL bit5 sense-zero must be armed"
    );
    // All 8 gates stay open; host probe never writes a gate.
    for gate in cf::ALL_GATES {
        assert_eq!(hw.mmio.get(&gate.addr).copied(), Some(0xffff_ffff));
        assert!(
            hw.writes.iter().all(|&(a, _)| a != gate.addr),
            "probe must not write {}",
            gate.name
        );
    }
    // The eight Row-0 security shadows restored to their pre-sense values.
    for off in [
        0x0002_1410u32,
        cf::FUSE_OPT_PRIV_SEC_EN,
        0x0002_163c,
        0x0002_1640,
        0x0002_1644,
        0x0002_16fc,
        cf::FUSE_OPT_GSP_DEBUG_DIS,
        0x0002_1778,
    ] {
        assert_eq!(hw.mmio.get(&off).copied(), Some(1), "shadow {off:#x}");
    }
    // The two non-overridable Row-0 shadows stay 0 and are not written.
    assert_eq!(
        hw.mmio.get(&cf::FUSE_OPT_PRIVKEY_ACC_DIS).copied(),
        Some(0)
    );
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_SFK_ACC_DIS).copied(), Some(0));
    for off in [
        cf::FUSE_OPT_PRIVKEY_ACC_DIS,
        cf::FUSE_OPT_SFK_ACC_DIS,
    ] {
        assert!(
            hw.writes.iter().all(|&(a, _)| a != off),
            "non-overridable shadow {off:#x} must not be written"
        );
    }
}

#[test]
fn tpc_reverse_probe_refusals_write_nothing() {
    // Wrong device ID: preflight refuses before any MMIO write.
    for dev in [0x1f0b, 0x1f06, 0x2189] {
        let mut hw = Fake2070::new();
        let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
        let report = cf::run_tpc_probe(
            &mut hw,
            &mut shadows,
            cf::TpcProbeOptions {
                device_id: dev,
                target_sms: 34,
                masks: [1, 0, 0],
            },
        );
        assert_eq!(report.result, Err(cf::TpcError::Preflight));
        assert!(hw.writes.is_empty(), "refusal must be zero-write for {dev:#06x}");
    }

    // Any one of the 8 gates closed -> zero-write preflight refusal.
    let mut hw = Fake2070::new();
    hw.mmio.insert(cf::ALL_GATES[4].addr, 0xffff_ff8f);
    let report = run_tpc(&mut hw);
    assert_eq!(report.result, Err(cf::TpcError::Preflight));
    assert!(hw.writes.is_empty());

    // Already 34 SM / target bit set -> baseline refusal, zero writes.
    let mut hw = Fake2070::new();
    hw.mmio.insert(cf::FUSE_STATUS_OPT_TPC_GPC0, 1);
    let report = run_tpc(&mut hw);
    assert_eq!(report.result, Err(cf::TpcError::BaselineNot36));
    assert!(hw.writes.is_empty());

    // Nonzero FUSE_WDATA refuses before any write.
    let mut hw = Fake2070::new();
    hw.mmio.insert(cf::FUSE_WDATA, 1);
    let report = run_tpc(&mut hw);
    assert_eq!(report.result, Err(cf::TpcError::WdataNonZero));
    assert!(hw.writes.is_empty());

    // Invalid/out-of-range target SM values refuse with zero writes.
    for bad in [0u32, 17, 19, 35, 36, 100] {
        let mut hw = Fake2070::new();
        let report = run_tpc_target(&mut hw, bad);
        assert_eq!(report.result, Err(cf::TpcError::Preflight), "target {bad}");
        assert!(hw.writes.is_empty(), "target {bad} must be zero-write");
    }
}

#[test]
fn tpc_reverse_probe_error_path_restores_target_and_keeps_en_override_after_sense() {
    // STATUS does not track the write -> WriteFailed, wrapper restores target
    // shadows to 0. EN_SW_OVERRIDE is forced after Row-0 sense, so the error
    // path keeps it at 1 to preserve the restored security shadows.
    let mut hw = Fake2070::new();
    hw.stuck_status = true;
    let report = run_tpc(&mut hw);
    assert_eq!(report.result, Err(cf::TpcError::WriteFailed));
    assert_eq!(report.target_error_restored, Some(true));
    assert_eq!(report.en_sw_error_safe, Some(true));
    assert_eq!(report.en_sw, 1);
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC0_DISABLE).copied(), Some(0));
    assert_eq!(hw.mmio.get(&cf::FUSE_CTRL_OPT_TPC_GPC0).copied(), Some(0));
    assert_eq!(hw.mmio.get(&cf::FUSE_STATUS_OPT_TPC_GPC0).copied(), Some(0));
    assert_eq!(hw.mmio.get(&cf::FUSE_EN_SW_OVERRIDE).copied(), Some(1));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_PRIV_SEC_EN).copied(), Some(1));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GSP_DEBUG_DIS).copied(), Some(1));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_reverse_probe_shadow_failure_reports_offset_and_keeps_en_sw() {
    let mut hw = Fake2070::new();
    hw.stuck_shadow = Some(0x0002_1410);
    let report = run_tpc(&mut hw);
    assert_eq!(report.result, Err(cf::TpcError::ShadowRestore));
    assert_eq!(report.shadow_restore_failed, 1);
    assert_eq!(report.shadows_restored, 7);
    assert_eq!(report.restore_failure_count, 1);
    assert_eq!(
        report.restore_failures[0],
        cf::TpcShadowFailure {
            offset: 0x0002_1410,
            pre: 1,
            after: 0,
        }
    );
    assert_eq!(report.non_overridable_dropped, 2);
    assert_eq!(report.non_overridable_after, [0, 0]);
    assert!(report.en_sw_forced);
    assert_eq!(report.en_sw_error_safe, Some(true));
    assert_eq!(hw.mmio.get(&cf::FUSE_EN_SW_OVERRIDE).copied(), Some(1));
    assert!(!report.target_changed);
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC0_DISABLE).copied(), Some(0));
    assert_eq!(hw.mmio.get(&cf::FUSE_CTRL_OPT_TPC_GPC0).copied(), Some(0));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}


#[test]
fn tpc_probe_marker_parses_sm_and_explicit_gpc_tpc_selection() {
    let default = cf::parse_tpc_probe_marker(b"").unwrap();
    assert_eq!(default.target_sms, 34);
    assert_eq!(default.masks, [1, 0, 0]);
    assert_eq!(
        cf::parse_tpc_probe_marker(
            b"TPC reverse probe: GPC0.TPC0 36 -> 34 SM via volatile fuse shadow; remove to disable"
        )
        .unwrap(),
        default
    );

    let sm18 = cf::parse_tpc_probe_marker(b"sm=18\n").unwrap();
    assert_eq!(sm18.target_sms, 18);
    assert_eq!(sm18.masks, [0x15, 0x15, 0x15]);
    let sm18_comment = cf::parse_tpc_probe_marker(
        b"TPC reverse probe\r\nsm=18 # next boot\r\n",
    )
    .unwrap();
    assert_eq!(sm18_comment, sm18);
    assert_eq!(cf::parse_tpc_probe_marker(b"sm=34").unwrap(), default);

    let sm24 = cf::parse_tpc_probe_marker(b"sm=24\n").unwrap();
    assert_eq!(sm24.target_sms, 24);
    assert_eq!(sm24.masks, [0x5, 0x5, 0x5]);

    // Explicit GPC/TPC list: two cuts per GPC, none of them pair-mates.
    let cut = cf::parse_tpc_probe_marker(
        b"sm=24\r\ncut=GPC0.TPC0,GPC0.TPC2, GPC1.TPC0, GPC1.TPC2, GPC2.TPC0, GPC2.TPC2 # 24 SM\r\n",
    )
    .unwrap();
    assert_eq!(cut.target_sms, 24);
    assert_eq!(cut.masks, [0x5, 0x5, 0x5]);

    // Lowercase and numeric shorthand also work.
    let cut2 = cf::parse_tpc_probe_marker(b"cut=gpc0.tpc0,1.1,2.5\n").unwrap();
    assert_eq!(cut2.target_sms, 30);
    assert_eq!(cut2.masks, [0x1, 0x2, 0x20]);

    // Explicit masks equivalent to the cut list.
    let masked = cf::parse_tpc_probe_marker(
        b"mask=GPC0:0x5,GPC1:0x5,GPC2:0x5\n",
    )
    .unwrap();
    assert_eq!(masked, sm24);

    for bad in [
        &b"sm=17"[..],
        &b"sm=19"[..],
        &b"sm=36"[..],
        &b"sm=4"[..],
        &b"sm=abc"[..],
        &b"sm=18\nsm=34"[..],
    ] {
        assert!(
            matches!(cf::parse_tpc_probe_marker(bad), Err(cf::TpcMarkerError::InvalidTargetSms(_))),
            "marker {bad:?} must be refused"
        );
    }
    for bad in [
        &b"sm=18\ncut=GPC0.TPC0,GPC0.TPC2\n"[..], // conflict: cut implies 32 SM? (3 cuts? 2 cuts -> 32 SM)
        &b"cut=GPC0.TPC0,GPC0.TPC0\n"[..],      // duplicate
        &b"cut=GPC0.TPC6\n"[..],                // TPC out of range
        &b"cut=GPC3.TPC0\n"[..],                // GPC out of range
        &b"cut=\n"[..],
        &b"mask=GPC0:0x3f\n"[..],               // empties GPC0
        &b"mask=GPC0:0x40\n"[..],               // bit outside 6 TPCs
        &b"cut=GPC0.TPC0\nmask=GPC0:0x1\n"[..], // two selectors
    ] {
        assert!(
            matches!(
                cf::parse_tpc_probe_marker(bad),
                Err(cf::TpcMarkerError::InvalidSelection)
                    | Err(cf::TpcMarkerError::ConflictingTarget(_))
            ),
            "explicit marker {bad:?} must be refused"
        );
    }
    assert_eq!(cf::tpc_target_masks(34), Some(([1, 0, 0], 1)));
    assert_eq!(cf::tpc_target_masks(18), Some(([0x15, 0x15, 0x15], 9)));
    assert_eq!(cf::tpc_target_masks(20), Some(([0x15, 0x15, 0x5], 8)));
    assert_eq!(cf::tpc_target_masks(24), Some(([0x5, 0x5, 0x5], 6)));
    assert_eq!(cf::tpc_target_masks(36), None);
    assert_eq!(cf::tpc_target_masks(16), None);
}

#[test]
fn tpc_default_masks_never_empty_a_candidate_pes_pair() {
    // Every even target 18..=34: each 6-TPC GPC mask may cut at most one TPC
    // from any 2-TPC grouping under both candidate Turing PES layouts:
    // contiguous pairs {0,1}/{2,3}/{4,5} and modulo-3 {0,3}/{1,4}/{2,5}.
    for sm in (18..=34).step_by(2) {
        let (masks, _) = cf::tpc_target_masks(sm).unwrap();
        for mask in masks {
            assert_ne!(mask, 0x3f, "GPC must keep at least one active TPC");
            for pair in [
                [0u32, 1u32],
                [2, 3],
                [4, 5],
                [0, 3],
                [1, 4],
                [2, 5],
            ] {
                let bits = (1 << pair[0]) | (1 << pair[1]);
                assert_ne!(mask & bits, bits, "sm={sm} mask={mask:#x} empties pair {pair:?}");
            }
        }
    }
}

#[test]
fn tpc_reverse_probe_target_18_disables_nine_tpcs_across_three_gpcs() {
    let mut hw = Fake2070::new();
    let report = run_tpc_target(&mut hw, 18);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.target_sms, 18);
    assert_eq!(report.target_disabled_tpcs, 9);
    assert_eq!(report.target_masks, [0x15, 0x15, 0x15]);
    assert_eq!(report.active_tpcs_before, 18);
    assert_eq!(report.active_sms_before, 36);
    assert_eq!(report.active_tpcs_after, 9);
    assert_eq!(report.active_sms_after, 18);
    assert_eq!(report.status_before, [0, 0, 0]);
    assert_eq!(report.status_after, [0x15, 0x15, 0x15]);
    assert_eq!(report.opt_before, [0, 0, 0]);
    assert_eq!(report.ctrl_before, [0, 0, 0]);
    assert_eq!(report.opt_after, [0x15, 0x15, 0x15]);
    assert_eq!(report.ctrl_after, [0x15, 0x15, 0x15]);
    assert_eq!(report.en_sw, 1);
    assert_eq!(report.wdata, 0);
    assert_eq!(report.priv_sec_en, 1);
    assert_eq!(report.gsp_dbg_dis, 1);
    assert_eq!(report.sec2_scp & cf::SCP_CTL_STAT_DEBUG_MODE, 0);
    assert_eq!(report.gsp_scp & cf::SCP_CTL_STAT_DEBUG_MODE, 0);
    assert_eq!(report.shadows_restored, 8);
    assert_eq!(report.shadow_restore_failed, 0);
    assert_eq!(report.non_overridable_dropped, 2);
    assert_eq!(report.non_overridable_after, [0, 0]);
    assert!(report.en_sw_forced);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.writes.iter().any(|&(_, v)| v == u32::MAX));
    for gate in cf::ALL_GATES {
        assert_eq!(hw.mmio.get(&gate.addr).copied(), Some(0xffff_ffff));
        assert!(hw.writes.iter().all(|&(a, _)| a != gate.addr));
    }
}

#[test]
fn tpc_reverse_probe_target_24_cuts_two_per_gpc_without_emptying_a_pair() {
    let mut hw = Fake2070::new();
    let report = run_tpc_target(&mut hw, 24);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.target_sms, 24);
    assert_eq!(report.target_disabled_tpcs, 6);
    assert_eq!(report.target_masks, [0x5, 0x5, 0x5]);
    assert_eq!(report.active_tpcs_before, 18);
    assert_eq!(report.active_sms_before, 36);
    assert_eq!(report.active_tpcs_after, 12);
    assert_eq!(report.active_sms_after, 24);
    assert_eq!(report.status_after, [0x5, 0x5, 0x5]);
    assert_eq!(report.opt_after, [0x5, 0x5, 0x5]);
    assert_eq!(report.ctrl_after, [0x5, 0x5, 0x5]);
    assert_eq!(report.shadows_restored, 8);
    assert_eq!(report.shadow_restore_failed, 0);
    assert_eq!(report.en_sw, 1);
    assert_eq!(report.wdata, 0);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_reverse_probe_accepts_explicit_gpc_tpc_masks() {
    // Explicit file selection: GPC0.TPC0, GPC1.TPC1, GPC2.TPC5 -> [0x1, 0x2, 0x20],
    // 3 TPC disabled => 15 active TPC = 30 SM.
    let mut hw = Fake2070::new();
    let report = run_tpc_masks(&mut hw, [0x1, 0x2, 0x20]);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.target_sms, 30);
    assert_eq!(report.target_disabled_tpcs, 3);
    assert_eq!(report.target_masks, [0x1, 0x2, 0x20]);
    assert_eq!(report.active_tpcs_after, 15);
    assert_eq!(report.active_sms_after, 30);
    assert_eq!(report.status_after, [0x1, 0x2, 0x20]);
    assert_eq!(report.opt_after, [0x1, 0x2, 0x20]);
    assert_eq!(report.ctrl_after, [0x1, 0x2, 0x20]);
    assert_eq!(report.shadows_restored, 8);
    assert_eq!(report.en_sw, 1);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_reverse_probe_rejects_mask_target_mismatch_without_writes() {
    let mut hw = Fake2070::new();
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report = cf::run_tpc_probe(
        &mut hw,
        &mut shadows,
        cf::TpcProbeOptions {
            device_id: cf::TU106_2070_DEVICE_ID,
            target_sms: 24,
            masks: [0, 0, 0],
        },
    );
    assert_eq!(report.result, Err(cf::TpcError::Preflight));
    assert!(hw.writes.is_empty());
}

// ---- 20-series TPC unlock / lock-back core ------------------------------

struct FakeTpcEdit {
    mmio: BTreeMap<u32, u32>,
    gpcs: usize,
    width: u32,
    high_status: u32,
    sense_polls: u32,
    sense_timeout: bool,
    sense_bad: bool,
    stuck_status: bool,
    stuck_reg: Option<u32>,
    row0_zeroed: bool,
    wrote_wdata: bool,
    wrote_cmd_write: bool,
    writes: Vec<(u32, u32)>,
    /// Simulate a hardware GPC latch that opens when no non-DEF TPC disable
    /// bits remain in a GPC that started disabled.
    gpc_openable: bool,
    initial_gpc_off: u32,
    /// Model the hypothesis that GR_TOPO/RING_ENUM_GPC follow the live GPC
    /// latch only when OPT_GPC_DEFECTIVE is also cleared.
    topo_follows_gpc_def: bool,
    /// PRI ring command simulation knobs.
    ring_drop_cmd: bool,
    ring_timeout_cmd: bool,
    ring_fault_cmd: bool,
    ring_update_gpc: bool,
    ring_update_topo: bool,
    ring_selector_sticky: bool,
    ring_commands: Vec<u32>,
}

impl FakeTpcEdit {
    fn new(die_id: u32, gpcs: usize, width: u32, high_status: u32) -> Self {
        let mut mmio = BTreeMap::new();
        mmio.insert(0, (die_id << 20) | 0xa1);
        for gate in cf::ALL_GATES {
            mmio.insert(gate.addr, 0xffff_ffff);
        }
        mmio.insert(cf::FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
        mmio.insert(cf::FUSE_WDATA, 0);
        mmio.insert(cf::FUSE_EN_SW_OVERRIDE, 0);
        mmio.insert(cf::FUSE_DEBUGCTRL, 0);
        mmio.insert(cf::FUSE_STATUS_OPT_GPC, 0);
        mmio.insert(cf::FUSE_OPT_GPC_DISABLE, 0);
        mmio.insert(cf::FUSE_OPT_GPC_DISABLE_CP, 0);
        mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0);
        mmio.insert(cf::FUSE_CTRL_OPT_GPC, 0);
        for off in [
            0x0002_1410u32,
            cf::FUSE_OPT_PRIV_SEC_EN,
            0x0002_163c,
            0x0002_1640,
            0x0002_1644,
            0x0002_16fc,
            cf::FUSE_OPT_GSP_DEBUG_DIS,
            0x0002_1778,
        ] {
            mmio.insert(off, 1);
        }
        mmio.insert(cf::FUSE_OPT_PRIVKEY_ACC_DIS, 4);
        mmio.insert(cf::FUSE_OPT_SFK_ACC_DIS, 1);
        mmio.insert(0x0002_1178, 0xbadf_510c);
        for off in [0x0002_1210u32, 0x0002_1214, 0x0002_121c, 0x0002_1238] {
            mmio.insert(off, 0xffff_ffff);
        }
        mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
        mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);
        for gpc in 0..gpcs {
            let (opt, def, cp, ctrl, status) = cf::tpc_edit_regs(gpc);
            mmio.insert(opt, 0);
            mmio.insert(def, 0);
            mmio.insert(cp, 0);
            mmio.insert(ctrl, 0);
            mmio.insert(status, high_status & !((1u32 << width) - 1));
        }
        // PRI ringmaster / topology baseline (stock all-GPC shape; tests that
        // fuse off a GPC call set_gpc_off which updates the counts).
        mmio.insert(cf::RING_COMMAND_DATA, 0x53);
        mmio.insert(cf::RING_COMMAND, 0);
        mmio.insert(cf::RING_START_RESULTS, 1);
        mmio.insert(cf::RING_INTERRUPT_STATUS0, 0);
        mmio.insert(cf::RING_INTERRUPT_STATUS1, 0);
        mmio.insert(cf::RING_GLOBAL_CTL, 0);
        mmio.insert(cf::RING_DEBUG, 0);
        mmio.insert(cf::RING_ENUM_GPC, gpcs as u32);
        mmio.insert(cf::RING_ENUM_FBP, 4);
        mmio.insert(cf::RING_ENUM_LTC, 8);
        mmio.insert(cf::RING_ENUM_SYS, 1);
        mmio.insert(cf::RING_PRIV_LEVEL_MASK, 0xffff_ff8f);
        mmio.insert(cf::RING_RESET_PRIV_LEVEL_MASK, 0xffff_ff8f);
        mmio.insert(cf::GR_TOPO_STATUS, 0x0804_0000 | gpcs as u32);
        for index in 0..cf::RING_GPC_RS_MAP_COUNT {
            mmio.insert(cf::RING_GPC_RS_MAP_BASE + (index as u32) * 4, 0);
        }
        Self {
            mmio,
            gpcs,
            width,
            high_status,
            sense_polls: 0,
            sense_timeout: false,
            sense_bad: false,
            stuck_status: false,
            stuck_reg: None,
            row0_zeroed: false,
            wrote_wdata: false,
            wrote_cmd_write: false,
            writes: Vec::new(),
            gpc_openable: false,
            initial_gpc_off: 0,
            topo_follows_gpc_def: false,
            ring_drop_cmd: false,
            ring_timeout_cmd: false,
            ring_fault_cmd: false,
            ring_update_gpc: false,
            ring_update_topo: false,
            ring_selector_sticky: false,
            ring_commands: Vec::new(),
        }
    }

    fn tu106() -> Self {
        Self::new(0x166, 3, 6, 0)
    }
    fn tu104() -> Self {
        Self::new(0x164, 6, 4, 0x30)
    }
    fn tu102() -> Self {
        Self::new(0x162, 6, 6, 0)
    }
    fn tu116() -> Self {
        Self::new(0x168, 3, 4, 0x30)
    }

    fn refresh_status(&mut self, gpc: usize) {
        let (opt, def, cp, ctrl, status) = cf::tpc_edit_regs(gpc);
        if self.stuck_status {
            return;
        }
        let wmask = (1u32 << self.width) - 1;
        let o = *self.mmio.get(&opt).unwrap_or(&0);
        let c = *self.mmio.get(&ctrl).unwrap_or(&0);
        let d = *self.mmio.get(&def).unwrap_or(&0);
        let p = *self.mmio.get(&cp).unwrap_or(&0);
        let low = (o | c | d | p) & wmask;
        self.mmio.insert(status, (self.high_status & !wmask) | low);
    }

    fn refresh_gpc_status(&mut self) {
        if self.gpc_openable {
            let gd = *self.mmio.get(&cf::FUSE_OPT_GPC_DISABLE).unwrap_or(&0);
            let cp = *self.mmio.get(&cf::FUSE_OPT_GPC_DISABLE_CP).unwrap_or(&0);
            let def = *self.mmio.get(&cf::FUSE_OPT_GPC_DEFECTIVE).unwrap_or(&0);
            let mut sg = *self.mmio.get(&cf::FUSE_STATUS_OPT_GPC).unwrap_or(&0);
            for gpc in 0..cf::TPC_EDIT_MAX_GPC {
                if (self.initial_gpc_off >> gpc) & 1 != 0 {
                    if (gd | cp | def) & (1u32 << gpc) != 0 {
                        sg |= 1u32 << gpc;
                    } else {
                        sg &= !(1u32 << gpc);
                    }
                }
            }
            self.mmio.insert(cf::FUSE_STATUS_OPT_GPC, sg);
        }
        self.refresh_topology();
    }

    /// Either keep the boot-latched topology frozen, or model automatic
    /// refresh when both STATUS_OPT_GPC and OPT_GPC_DEFECTIVE clear.
    fn refresh_topology(&mut self) {
        if !self.topo_follows_gpc_def {
            return;
        }
        let status = *self.mmio.get(&cf::FUSE_STATUS_OPT_GPC).unwrap_or(&0);
        let def = *self.mmio.get(&cf::FUSE_OPT_GPC_DEFECTIVE).unwrap_or(&0);
        let mask = (1u32 << self.gpcs) - 1;
        let absent = (status | def) & mask;
        let active = self.gpcs as u32 - absent.count_ones();
        let gr = (*self.mmio.get(&cf::GR_TOPO_STATUS).unwrap_or(&0x0804_0000))
            & !0x1f
            | active;
        self.mmio.insert(cf::GR_TOPO_STATUS, gr);
        let en = (*self.mmio.get(&cf::RING_ENUM_GPC).unwrap_or(&0) & !0x1f)
            | active;
        self.mmio.insert(cf::RING_ENUM_GPC, en);
    }

    /// Mark a GPC as wholly fused off (`STATUS_OPT_GPC` bit) with all TPC
    /// slots disabled and optional DEF/CP bits preserved.
    fn set_gpc_off(&mut self, gpc: usize, def_bits: u32) {
        let wmask = (1u32 << self.width) - 1;
        let (opt, def, cp, ctrl, _) = cf::tpc_edit_regs(gpc);
        self.mmio.insert(opt, wmask);
        self.mmio.insert(ctrl, 0);
        self.mmio.insert(def, def_bits & wmask);
        self.mmio.insert(cp, def_bits & wmask);
        self.initial_gpc_off |= 1u32 << gpc;
        let gd = *self.mmio.get(&cf::FUSE_OPT_GPC_DISABLE).unwrap_or(&0);
        self.mmio.insert(cf::FUSE_OPT_GPC_DISABLE, gd | (1u32 << gpc));
        let gcp = *self.mmio.get(&cf::FUSE_OPT_GPC_DISABLE_CP).unwrap_or(&0);
        self.mmio.insert(cf::FUSE_OPT_GPC_DISABLE_CP, gcp | (1u32 << gpc));
        let sg = *self.mmio.get(&cf::FUSE_STATUS_OPT_GPC).unwrap_or(&0);
        self.mmio.insert(cf::FUSE_STATUS_OPT_GPC, sg | (1u32 << gpc));
        self.refresh_status(gpc);
        let gr = (*self.mmio.get(&cf::GR_TOPO_STATUS).unwrap_or(&0x0804_0000))
            & !0x1f
            | (self.gpcs as u32 - self.initial_gpc_off.count_ones());
        self.mmio.insert(cf::GR_TOPO_STATUS, gr);
        let en = (*self.mmio.get(&cf::RING_ENUM_GPC).unwrap_or(&0) & !0x1f)
            | (self.gpcs as u32 - self.initial_gpc_off.count_ones());
        self.mmio.insert(cf::RING_ENUM_GPC, en);
    }

    /// Mark `off_bits` as active/SKU-disabled and `def_bits` as defect-disabled.
    fn set_tpc_bits(&mut self, gpc: usize, off_bits: u32, def_bits: u32) {
        let (opt, def, cp, ctrl, _) = cf::tpc_edit_regs(gpc);
        let all = off_bits | def_bits;
        self.mmio.insert(opt, all);
        self.mmio.insert(ctrl, 0);
        self.mmio.insert(def, def_bits);
        self.mmio.insert(cp, def_bits);
        self.refresh_status(gpc);
    }

    fn read(&mut self, offset: u32) -> u32 {
        if offset == cf::FUSE_CTRL && self.sense_polls > 0 {
            if self.sense_bad {
                return 0xbadf_5040;
            }
            self.sense_polls -= 1;
            if self.sense_polls == 0 {
                self.mmio.insert(cf::FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
            }
        }
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn write(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == cf::FUSE_WDATA {
            self.wrote_wdata = true;
        }
        if offset == cf::FUSE_CTRL && (value & cf::FUSE_CTRL_CMD_MASK) == FUSE_CTRL_CMD_WRITE {
            self.wrote_cmd_write = true;
        }
        if offset == cf::FUSE_CTRL && value == cf::FUSE_CTRL_CMD_SENSE_CTRL {
            let dbg = *self.mmio.get(&cf::FUSE_DEBUGCTRL).unwrap_or(&0);
            if dbg & cf::FUSE_DEBUGCTRL_SENSE_ZERO != 0 {
                for off in [
                    0x0002_1410u32,
                    cf::FUSE_OPT_PRIV_SEC_EN,
                    0x0002_163c,
                    0x0002_1640,
                    0x0002_1644,
                    0x0002_16fc,
                    cf::FUSE_OPT_GSP_DEBUG_DIS,
                    0x0002_1778,
                ] {
                    self.mmio.insert(off, 0);
                }
                self.mmio.insert(cf::FUSE_OPT_PRIVKEY_ACC_DIS, 0);
                self.mmio.insert(cf::FUSE_OPT_SFK_ACC_DIS, 0);
                self.row0_zeroed = true;
                self.mmio.insert(cf::SEC2_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
                self.mmio.insert(cf::GSP_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
            }
            self.sense_polls = if self.sense_timeout { 6000 } else { 8 };
            self.mmio.insert(cf::FUSE_CTRL, 0x0001_0003);
            return;
        }
        if self.row0_zeroed
            && matches!(offset, cf::FUSE_OPT_PRIVKEY_ACC_DIS | cf::FUSE_OPT_SFK_ACC_DIS)
        {
            return;
        }
        if self.stuck_reg == Some(offset) {
            return;
        }
        if offset == cf::RING_COMMAND {
            let cmd = cf::ring_command_cmd(value);
            if value == 0 {
                if !self.ring_selector_sticky {
                    self.mmio.insert(offset, 0);
                }
                return;
            }
            if self.ring_drop_cmd {
                return;
            }
            if self.ring_timeout_cmd {
                self.mmio.insert(offset, value);
                self.ring_commands.push(value);
                return;
            }
            self.mmio.insert(offset, value & 0x3f0);
            self.ring_commands.push(value);
            if self.ring_fault_cmd {
                self.mmio.insert(cf::RING_INTERRUPT_STATUS0, 0x100);
            }
            if self.ring_update_gpc {
                self.mmio.insert(cf::RING_ENUM_GPC, self.gpcs as u32);
            }
            if self.ring_update_topo {
                let gr = *self.mmio.get(&cf::GR_TOPO_STATUS).unwrap_or(&0x0804_0000);
                self.mmio.insert(cf::GR_TOPO_STATUS, (gr & !0x1f) | self.gpcs as u32);
            }
            if cmd == cf::RING_CMD_ENUMERATE_AND_START_RING
                || cmd == cf::RING_CMD_NO_TAG_ENUMERATE_AND_START_RING
            {
                self.mmio.insert(cf::RING_START_RESULTS, 1);
            }
            return;
        }
        self.mmio.insert(offset, value);
        let mut edited_gpc = None;
        for gpc in 0..self.gpcs {
            let (opt, def, cp, ctrl, _) = cf::tpc_edit_regs(gpc);
            if offset == opt || offset == ctrl || offset == def || offset == cp {
                edited_gpc = Some(gpc);
            }
        }
        if let Some(gpc) = edited_gpc {
            self.refresh_status(gpc);
        }
        if matches!(
            offset,
            cf::FUSE_OPT_GPC_DISABLE
                | cf::FUSE_OPT_GPC_DISABLE_CP
                | cf::FUSE_OPT_GPC_DEFECTIVE
                | cf::FUSE_CTRL_OPT_GPC
        ) {
            self.refresh_gpc_status();
        }
        if self.mmio.get(&cf::FUSE_OPT_PRIV_SEC_EN).copied() == Some(1)
            && self.mmio.get(&cf::FUSE_OPT_GSP_DEBUG_DIS).copied() == Some(1)
        {
            self.mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
            self.mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);
        }
    }
}

impl cf::MmioIo for FakeTpcEdit {
    fn read32(&mut self, offset: u32) -> u32 {
        self.read(offset)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.write(offset, value);
    }
}

impl cf::CmpIo for FakeTpcEdit {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }
    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }
    fn delay_us(&mut self, _microseconds: u32) {}
}

fn run_tpc_edit(hw: &mut FakeTpcEdit, config: cf::TpcEditConfig) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config,
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

#[test]
fn tpc_edit_config_parses_auto_modes_and_explicit_positions() {
    // Empty unlock source (zero-byte legacy marker) defaults to safe all-off.
    let cfg = cf::parse_tpc_edit_config(Some(b""), None).unwrap();
    assert_eq!(cfg.auto, Some(cf::TpcAutoUnlock::OffOnly));
    assert_eq!(cfg.unlock, [0; 7]);
    assert_eq!(cfg.lock, [0; 7]);

    let cfg = cf::parse_tpc_edit_config(Some(b"all-off\n"), None).unwrap();
    assert_eq!(cfg.auto, Some(cf::TpcAutoUnlock::OffOnly));
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off-def"), None).unwrap();
    assert_eq!(cfg.auto, Some(cf::TpcAutoUnlock::OffAndDef));
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off+def"), None).unwrap();
    assert_eq!(cfg.auto, Some(cf::TpcAutoUnlock::OffAndDef));
    let cfg = cf::parse_tpc_edit_config(Some(b"all"), None).unwrap();
    assert_eq!(cfg.auto, Some(cf::TpcAutoUnlock::OffAndDef));

    // Explicit single tokens, lowercase, numeric shorthand, comments, and
    // the operator-friendly "GPC1,TPC4" two-token form.
    let cfg = cf::parse_tpc_edit_config(
        Some(b"# unlock\nGPC1.TPC4\nGPC0.TPC1 # note\nGPC2,TPC5\n"),
        Some(b"gpc2:tpc0, 1/2\r\n"),
    )
    .unwrap();
    assert_eq!(cfg.auto, None);
    assert_eq!(cfg.unlock, [0x2, 0x10, 0x20, 0, 0, 0, 0]);
    assert_eq!(cfg.lock, [0, 0x4, 0x1, 0, 0, 0, 0]);

    let cfg = cf::parse_tpc_edit_config(Some(b"1.4"), None).unwrap();
    assert_eq!(cfg.unlock, [0, 0x10, 0, 0, 0, 0, 0]);
    // GA102 has a seventh GPC: GPC6.TPC5 is accepted (GPC7 above is refused).
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC6.TPC5"), None).unwrap();
    assert_eq!(cfg.unlock, [0, 0, 0, 0, 0, 0, 0x20]);

    // Refusals: bad ranges, conflicting modes, overlap, modes in lock,
    // empty lock source.
    let _ = cf::parse_tpc_edit_config(Some(b""), Some(b"GPC0.TPC0")).unwrap();
    for bad in [
        &b"GPC7.TPC0"[..],
        &b"GPC0.TPC6"[..],
        &b"GPC0.TPCx"[..],
        &b"TPC4"[..],
        &b"all-off, GPC0.TPC0=on"[..],
    ] {
        assert_eq!(
            cf::parse_tpc_edit_config(Some(bad), None),
            Err(cf::TpcConfigError::InvalidSelection),
            "unlock {bad:?}"
        );
    }
    assert_eq!(
        cf::parse_tpc_edit_config(Some(b"all-off, all-off-def"), None),
        Err(cf::TpcConfigError::Conflict)
    );
    assert_eq!(
        cf::parse_tpc_edit_config(Some(b"GPC1.TPC4"), Some(b"GPC1.TPC4")),
        Err(cf::TpcConfigError::Conflict)
    );
    assert_eq!(
        cf::parse_tpc_edit_config(None, Some(b"all-off")),
        Err(cf::TpcConfigError::InvalidSelection)
    );
    assert_eq!(
        cf::parse_tpc_edit_config(None, Some(b"  \n# empty\n")),
        Err(cf::TpcConfigError::Empty)
    );
}

#[test]
fn tpc_edit_all_off_unlocks_active_disables_but_preserves_defects() {
    let mut hw = FakeTpcEdit::tu106();
    // GPC0.TPC0: SKU/OFF disable; GPC1.TPC2: protected DEF disable.
    hw.set_tpc_bits(0, 0x01, 0);
    hw.set_tpc_bits(1, 0, 0x04);
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.die_name, "TU106");
    assert_eq!(report.gpcs, 3);
    assert_eq!(report.width, 6);
    assert_eq!(report.active_tpcs_before, 16);
    assert_eq!(report.active_sms_before, 32);
    assert_eq!(report.resolved_unlock, [0x1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.resolved_lock, [0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_after, 17);
    assert_eq!(report.active_sms_after, 34);
    assert!(report.changed);
    // GPC0.TPC0 cleared in OPT; GPC1.TPC2 DEF shadows untouched.
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC0_DISABLE), Some(&0));
    assert_eq!(hw.mmio.get(&cf::FUSE_STATUS_OPT_TPC_GPC0), Some(&0));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC1_DISABLE), Some(&0x04));
    assert_eq!(hw.mmio.get(&(cf::FUSE_STATUS_OPT_TPC_GPC0 + 4)), Some(&0x04));
    assert_eq!(hw.mmio.get(&cf::TPC_EDIT_DEFECTIVE[1]), Some(&0x04));
    assert_eq!(hw.mmio.get(&cf::TPC_EDIT_DISABLE_CP[1]), Some(&0x04));
    assert_eq!(report.status_before, [1, 4, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_after, [0, 4, 0, 0, 0, 0, 0]);
    assert_eq!(report.en_sw, 1);
    assert_eq!(report.wdata, 0);
    assert_eq!(report.shadows_restored, 8);
    assert_eq!(report.shadow_restore_failed, 0);
    assert_eq!(report.non_overridable_dropped, 2);
    assert_eq!(report.non_overridable_after, [0, 0]);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    for gate in cf::ALL_GATES {
        assert_eq!(hw.mmio.get(&gate.addr), Some(&0xffff_ffff));
        assert!(hw.writes.iter().all(|&(a, _)| a != gate.addr));
    }
}

#[test]
fn tpc_edit_explicit_lock_overrides_auto_unlock_carve_out() {
    let mut hw = FakeTpcEdit::tu106();
    // GPC0.TPC0 and GPC0.TPC1 are SKU/OFF; GPC1.TPC2 is DEF.
    hw.set_tpc_bits(0, 0x03, 0);
    hw.set_tpc_bits(1, 0, 0x04);
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), Some(b"GPC0.TPC0")).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    // Explicit lock carves GPC0.TPC0 out of the auto all-off unlock; TPC1 is
    // still unlocked and the DEF bit stays protected.
    assert_eq!(report.resolved_unlock, [0x02, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.resolved_lock, [0x01, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_before, [0x03, 0x04, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_after, [0x01, 0x04, 0, 0, 0, 0, 0]);
    assert_eq!(report.opt_after, [0x01, 0x04, 0, 0, 0, 0, 0]);
    assert_eq!(report.ctrl_after, [0x01, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_before, 15);
    assert_eq!(report.active_tpcs_after, 16);
    assert_eq!(report.active_sms_after, 32);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_all_off_def_unlocks_defects_too() {
    let mut hw = FakeTpcEdit::tu106();
    hw.set_tpc_bits(0, 0x01, 0);
    hw.set_tpc_bits(1, 0, 0x04);
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off-def"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.active_tpcs_before, 16);
    assert_eq!(report.resolved_unlock, [0x1, 0x4, 0, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_after, 18);
    assert_eq!(report.active_sms_after, 36);
    for gpc in 0..3 {
        assert_eq!(report.opt_after[gpc], 0);
        assert_eq!(report.ctrl_after[gpc], 0);
        assert_eq!(report.def_after[gpc], 0);
        assert_eq!(report.cp_after[gpc], 0);
        assert_eq!(report.status_after[gpc], 0);
    }
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_explicit_unlock_and_lock_toggle_specific_tpcs() {
    let mut hw = FakeTpcEdit::tu106();
    hw.set_tpc_bits(0, 0, 0x01); // GPC0.TPC0 DEF-disabled
    let cfg = cf::parse_tpc_edit_config(
        Some(b"GPC0.TPC0"),
        Some(b"GPC2.TPC5"),
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.resolved_unlock, [0x1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.resolved_lock, [0, 0, 0x20, 0, 0, 0, 0]);
    assert_eq!(report.status_before, [1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_after, [0, 0, 0x20, 0, 0, 0, 0]);
    assert_eq!(report.opt_after, [0, 0, 0x20, 0, 0, 0, 0]);
    assert_eq!(report.ctrl_after, [0, 0, 0x20, 0, 0, 0, 0]);
    assert_eq!(report.def_after, [0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.cp_after, [0, 0, 0, 0, 0, 0, 0]);
    // One defect unlocked and one active TPC locked: active count unchanged.
    assert_eq!(report.active_tpcs_before, 17);
    assert_eq!(report.active_tpcs_after, 17);
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC2_DISABLE), Some(&0x20));
    assert_eq!(hw.mmio.get(&(cf::FUSE_CTRL_OPT_TPC_GPC0 + 8)), Some(&0x20));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}


#[test]
fn tpc_edit_tu104_six_gpcs_four_tpc_and_hardwired_status_high_bits() {
    let mut hw = FakeTpcEdit::tu104();
    // TU104 KO shape: GPC3 fused off (STATUS_OPT_GPC bit3), every live GPC
    // has GPC.TPC0 SKU-disabled (low STATUS bit0, bits [5:4] hardwired 1).
    hw.mmio.insert(cf::FUSE_STATUS_OPT_GPC, 0x8);
    for gpc in 0..6 {
        if gpc == 3 {
            let (opt, _, _, ctrl, status) = cf::tpc_edit_regs(gpc);
            hw.mmio.insert(opt, 0x0f);
            hw.mmio.insert(ctrl, 0);
            hw.mmio.insert(status, 0x3f);
        } else {
            hw.set_tpc_bits(gpc, 0x01, 0);
        }
    }
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.die_name, "TU104");
    assert_eq!(report.gpcs, 6);
    assert_eq!(report.width, 4);
    assert_eq!(report.active_tpcs_before, 3 * 5);
    assert_eq!(report.active_tpcs_after, 4 * 5);
    assert_eq!(report.active_sms_before, 30);
    assert_eq!(report.active_sms_after, 40);
    // GPC3 (disabled) was left untouched; live GPCs cleared low bit while
    // preserving STATUS bits [5:4] = 0x30.
    assert_eq!(report.resolved_unlock, [0x1, 0x1, 0x1, 0, 0x1, 0x1, 0]);
    assert_eq!(report.status_after, [0x30, 0x30, 0x30, 0x3f, 0x30, 0x30, 0]);
    for gpc in [0usize, 1, 2, 4, 5] {
        assert_eq!(report.opt_after[gpc], 0);
        assert_eq!(report.ctrl_after[gpc], 0);
    }
    assert_eq!(report.opt_after[3], 0x0f);
    assert_eq!(report.status_after[3], 0x3f);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_tu102_uses_gpc5_register_geometry() {
    let mut hw = FakeTpcEdit::tu102();
    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC5.TPC5")).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.die_name, "TU102");
    assert_eq!(report.gpcs, 6);
    assert_eq!(report.width, 6);
    assert_eq!(report.active_tpcs_before, 36);
    assert_eq!(report.active_tpcs_after, 35);
    assert_eq!(report.active_sms_after, 70);
    assert_eq!(report.status_after[5], 0x20);
    let (opt, def, cp, ctrl, status) = cf::tpc_edit_regs(5);
    assert_eq!(opt, cf::FUSE_OPT_TPC_GPC0_DISABLE + 20);
    assert_eq!(def, 0x0002_15ac);
    assert_eq!(cp, 0x0002_14cc);
    assert_eq!(ctrl, cf::FUSE_CTRL_OPT_TPC_GPC0 + 20);
    assert_eq!(status, cf::FUSE_STATUS_OPT_TPC_GPC0 + 20);
    assert_eq!(hw.mmio.get(&opt), Some(&0x20));
    assert_eq!(hw.mmio.get(&ctrl), Some(&0x20));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_gpc_unlock_config_parses_and_refuses_empty_or_bad_tokens() {
    let cfg = cf::parse_tpc_edit_config_with_gpc(
        None,
        None,
        Some(b"# experimental\nGPC0\nGPC1, GPC2\n"),
    )
    .unwrap();
    assert_eq!(cfg.gpc_unlock, [true, true, true, false, false, false, false]);

    assert_eq!(
        cf::parse_tpc_edit_config_with_gpc(None, None, Some(b"  \n# empty\n")),
        Err(cf::TpcConfigError::Empty)
    );
    for bad in [
        &b"GPC7"[..],
        &b"GPC0+def"[..],
        &b"GPC0:def"[..],
        &b"GPC0+foo"[..],
        &b"GPC0.TPC1"[..],
        &b"TPC0"[..],
    ] {
        assert_eq!(
            cf::parse_tpc_edit_config_with_gpc(None, None, Some(bad)),
            Err(cf::TpcConfigError::InvalidSelection),
            "gpc_unlock {bad:?}"
        );
    }
}

#[test]
fn tpc_edit_gpc_unlock_requires_the_target_gpc_to_be_status_off() {
    let mut hw = FakeTpcEdit::tu104();
    let cfg = cf::parse_tpc_edit_config_with_gpc(None, None, Some(b"GPC3")).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::InvalidSelection));
    assert!(hw.writes.is_empty());
}

#[test]
fn tpc_edit_gpc_unlock_fails_and_restores_if_status_opt_gpc_stays_off() {
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01); // TPC0 DEF, TPC1..5 SKU/OFF
    let cfg = cf::parse_tpc_edit_config_with_gpc(None, None, Some(b"GPC0")).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::GpcStillOff));
    assert_eq!(report.resolved_unlock, [0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_before[0], 0x3f);
    assert_eq!(report.stat_gpc_before, 0x01);
    assert_eq!(report.stat_gpc_after, 0x01);
    assert!(report.readback_valid);
    assert_eq!(report.readback_status[0], 0x3f);
    assert_eq!(report.readback_stat_gpc, 0x01);
    assert_eq!(report.readback_gpc_disable, 0x00);
    assert_eq!(report.readback_gpc_disable_cp, 0x00);
    assert_eq!(report.active_tpcs_before, 30);
    assert_eq!(report.active_tpcs_after, 30);
    assert_eq!(report.gpc_disable_before, 0x01);
    assert_eq!(report.gpc_disable_after, 0x01);
    assert_eq!(report.gpc_disable_cp_after, 0x01);
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE_CP), Some(&0x01));
    assert_eq!(report.target_error_restored, Some(true));
    // Rollback restored the pre-edit TPC shadows (including DEF/CP bits).
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC0_DISABLE), Some(&0x3f));
    assert_eq!(hw.mmio.get(&cf::TPC_EDIT_DEFECTIVE[0]), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::TPC_EDIT_DISABLE_CP[0]), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_STATUS_OPT_TPC_GPC0), Some(&0x3f));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    // Pure GPC availability never writes any GPC0 TPC shadow.
    for off in [
        cf::FUSE_OPT_TPC_GPC0_DISABLE,
        cf::FUSE_CTRL_OPT_TPC_GPC0,
        cf::TPC_EDIT_DEFECTIVE[0],
        cf::TPC_EDIT_DISABLE_CP[0],
    ] {
        assert!(
            !hw.writes.iter().any(|&(a, _)| a == off),
            "pure gpc_unlock wrote TPC shadow {off:#x}"
        );
    }
}

#[test]
fn tpc_edit_gpc_unlock_pure_zero_tpc_is_refused() {
    // Pure `GPC0`: clears only GPC-level availability latches; every GPC0
    // TPC shadow stays untouched (active TPC count stays 30) and the new
    // GpcWithoutTpc guard now refuses handoff/rolls back (T10 hard-hang).
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.topo_follows_gpc_def = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc(None, None, Some(b"GPC0")).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::GpcWithoutTpc));
    assert_eq!(report.resolved_unlock, [0, 0, 0, 0, 0, 0, 0]);
    // Rollback restores GPC-level latches; TPC shadows were never written.
    assert_eq!(report.opt_after[0], 0x3f);
    assert_eq!(report.def_after[0], 0x01);
    assert_eq!(report.cp_after[0], 0x01);
    assert_eq!(report.status_after[0], 0x3f);
    assert_eq!(report.stat_gpc_before, 0x01);
    assert_eq!(report.stat_gpc_after, 0x01);
    assert_eq!(report.gpc_defective_before, 0x01);
    assert_eq!(report.gpc_defective_after, 0x01);
    assert_eq!(report.gpc_disable_before, 0x01);
    assert_eq!(report.gpc_disable_after, 0x01);
    assert_eq!(report.gpc_disable_cp_after, 0x01);
    assert_eq!(report.readback_stat_gpc, 0x00);
    assert_eq!(report.readback_status[0], 0x3f);
    assert_eq!(report.readback_gr_topo & 0x1f, 6);
    assert_eq!(report.readback_ring_enum_gpc & 0x1f, 6);
    assert_eq!(report.active_tpcs_before, 30);
    assert_eq!(report.active_tpcs_after, 30);
    assert_eq!(report.active_sms_after, 60);
    assert_eq!(report.target_error_restored, Some(true));
    // GPC-level CTRL is written to commit the GPC availability transition;
    // no GPC0 TPC shadow (OPT/CTRL/DEF/CP) may be written by this arm.
    assert!(hw
        .writes
        .iter()
        .any(|&(off, val)| off == cf::FUSE_CTRL_OPT_GPC && val == 0));
    for off in [
        cf::FUSE_OPT_TPC_GPC0_DISABLE,
        cf::FUSE_CTRL_OPT_TPC_GPC0,
        cf::TPC_EDIT_DEFECTIVE[0],
        cf::TPC_EDIT_DISABLE_CP[0],
    ] {
        assert!(
            !hw.writes.iter().any(|&(a, _)| a == off),
            "pure gpc_unlock wrote TPC shadow {off:#x}"
        );
    }
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE_CP), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DEFECTIVE), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC0_DISABLE), Some(&0x3f));
    assert_eq!(hw.mmio.get(&cf::FUSE_STATUS_OPT_TPC_GPC0), Some(&0x3f));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_gpc_unlock_requires_tpc_unlock_to_enable_tpc_units() {
    // Comparative arm: the same GPC0 availability unlock combined with
    // `tpc_unlock = all-off` opens the healthy TPC1..5 (33 TPC / 66 SM);
    // `all-off-def` also opens the DEF/CP-marked TPC0 (36 TPC / 72 SM).
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.topo_follows_gpc_def = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        Some(b"all-off"),
        None,
        Some(b"GPC0"),
        None,
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.resolved_unlock, [0x3e, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.opt_after[0], 0x01);
    assert_eq!(report.def_after[0], 0x01);
    assert_eq!(report.cp_after[0], 0x01);
    assert_eq!(report.status_after[0], 0x01);
    assert_eq!(report.stat_gpc_after, 0x00);
    assert_eq!(report.active_tpcs_before, 30);
    assert_eq!(report.active_tpcs_after, 35);
    assert_eq!(report.active_sms_after, 70);
    assert!(hw
        .writes
        .iter()
        .any(|&(off, val)| off == cf::FUSE_CTRL_OPT_TPC_GPC0 && val == 0));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);

    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.topo_follows_gpc_def = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        Some(b"all-off-def"),
        None,
        Some(b"GPC0"),
        None,
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.resolved_unlock, [0x3f, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.opt_after[0], 0);
    assert_eq!(report.def_after[0], 0);
    assert_eq!(report.cp_after[0], 0);
    assert_eq!(report.status_after[0], 0);
    assert_eq!(report.stat_gpc_after, 0);
    assert_eq!(report.gpc_defective_after, 0);
    assert_eq!(report.active_tpcs_after, 36);
    assert_eq!(report.active_sms_after, 72);
    assert_eq!(report.readback_ring_enum_gpc & 0x1f, 6);
    assert_eq!(report.readback_gr_topo & 0x1f, 6);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);

    // Minimal positive case: one explicit healthy TPC keeps GPC0 non-empty.
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.topo_follows_gpc_def = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        Some(b"GPC0.TPC1"),
        None,
        Some(b"GPC0"),
        None,
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.resolved_unlock, [0x02, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_after[0], 0x3d);
    assert_eq!(report.active_tpcs_before, 30);
    assert_eq!(report.active_tpcs_after, 31);
    assert_eq!(report.active_sms_after, 62);
    assert_eq!(report.stat_gpc_after, 0);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_gpc_unlock_fails_when_topology_latches_stay_stale() {
    // The measured T10 Code-43 shape: shadows/STATUS clear but the boot
    // latched GR/RING counts stay at 5. No ring_enum steps configured, so
    // the stage must fail and restore instead of handing Windows a mismatch.
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.gpc_openable = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc(None, None, Some(b"GPC0")).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::RingCountStale));
    assert!(report.readback_valid);
    assert_eq!(report.resolved_unlock, [0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.gpc_defective_before, 0);
    assert_eq!(report.gpc_defective_after, 0);
    assert_eq!(report.readback_status[0], 0x3f);
    assert_eq!(report.readback_stat_gpc, 0);
    assert_eq!(report.status_after[0], 0x3f);
    assert_eq!(report.active_tpcs_before, 30);
    assert_eq!(report.active_tpcs_after, 30);
    assert_eq!(report.readback_gr_topo & 0x1f, 5);
    assert_eq!(report.readback_ring_enum_gpc & 0x1f, 5);
    assert!(!report.ring_ran);
    assert_eq!(report.target_error_restored, Some(true));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE_CP), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DEFECTIVE), Some(&0));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC0_DISABLE), Some(&0x3f));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ring_enum_gpc_command_refreshes_stale_topology() {
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.ring_update_gpc = true;
    hw.ring_update_topo = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        None,
        None,
        Some(b"GPC0"),
        Some(b"gpc3"),
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::GpcWithoutTpc));
    assert!(report.ring_ran);
    assert!(!report.ring_skipped_already);
    assert_eq!(report.resolved_unlock, [0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.readback_status[0], 0x3f);
    assert_eq!(report.readback_stat_gpc, 0);
    assert_eq!(report.status_after[0], 0x3f);
    assert_eq!(report.stat_gpc_after, 0x01);
    assert_eq!(report.active_tpcs_before, 30);
    assert_eq!(report.active_tpcs_after, 30);
    assert_eq!(report.target_error_restored, Some(true));
    assert_eq!(report.ring_steps_run, 1);
    let step = report.ring_steps[0];
    assert_eq!(step.cmd, cf::RING_CMD_GPC_ENUMERATE);
    assert_eq!(step.cmd, 0x43);
    assert_eq!(step.write_readback, 0x40);
    assert!(step.accepted);
    assert!(!step.timeout);
    assert_eq!(step.polls, 1);
    assert!(step.selector_restore_ok);
    assert_eq!(step.selector_restore_rb, 0);
    assert_eq!(report.ring_final.enum_gpc & 0x1f, 6);
    assert_eq!(report.ring_final.gr_topo & 0x1f, 6);
    assert_eq!(report.readback_ring_enum_gpc & 0x1f, 6);
    assert_eq!(report.readback_gr_topo & 0x1f, 6);
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DISABLE_CP), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GPC_DEFECTIVE), Some(&0x01));
    assert!(hw
        .writes
        .iter()
        .any(|&(off, val)| off == cf::RING_COMMAND && val == 0x43));
    assert!(hw
        .writes
        .iter()
        .any(|&(off, val)| off == cf::RING_COMMAND && val == 0));
    assert_eq!(hw.ring_commands, vec![0x43]);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ring_enum_is_skipped_when_topology_already_follows() {
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.topo_follows_gpc_def = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        None,
        None,
        Some(b"GPC0"),
        Some(b"gpc3,start4"),
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::GpcWithoutTpc));
    assert!(!report.ring_ran);
    assert!(report.ring_skipped_already);
    assert_eq!(report.ring_steps_run, 0);
    assert!(hw.ring_commands.is_empty());
    assert!(!hw.writes.iter().any(|&(off, _)| off == cf::RING_COMMAND));
    assert_eq!(report.target_error_restored, Some(true));
}

#[test]
fn tpc_edit_ring_enum_rejected_when_command_write_does_not_latch() {
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.ring_drop_cmd = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        None,
        None,
        Some(b"GPC0"),
        Some(b"gpc3"),
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::RingRejected));
    assert!(report.ring_ran);
    assert_eq!(report.ring_steps_run, 1);
    assert!(!report.ring_steps[0].accepted);
    assert_eq!(report.ring_steps[0].write_readback, 0);
    assert!(!report.ring_selector_restored);
    assert_eq!(report.target_error_restored, Some(true));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ring_enum_fault_stops_sequence_without_retry() {
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.ring_fault_cmd = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        None,
        None,
        Some(b"GPC0"),
        Some(b"gpc3,start4"),
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::RingFault));
    assert!(report.ring_ran);
    assert_eq!(report.ring_steps_run, 1);
    assert_eq!(report.ring_steps[0].interrupt_status0, 0x100);
    assert!(report.ring_steps[0].selector_restore_ok);
    assert!(report.ring_selector_restored);
    assert_eq!(hw.ring_commands, vec![0x43]);
    assert_eq!(hw.mmio.get(&cf::RING_COMMAND), Some(&0));
    assert_eq!(report.target_error_restored, Some(true));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ring_enum_timeout_leaves_busy_command_untouched() {
    let mut hw = FakeTpcEdit::tu102();
    hw.set_gpc_off(0, 0x01);
    hw.mmio.insert(cf::FUSE_OPT_GPC_DEFECTIVE, 0x01);
    hw.gpc_openable = true;
    hw.ring_timeout_cmd = true;
    hw.refresh_gpc_status();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        None,
        None,
        Some(b"GPC0"),
        Some(b"gpc3"),
    )
    .unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::RingTimeout));
    assert!(report.ring_ran);
    assert_eq!(report.ring_steps_run, 1);
    assert!(report.ring_steps[0].timeout);
    assert_eq!(report.ring_steps[0].polls, cf::RING_COMMAND_POLLS);
    assert!(!report.ring_selector_restored);
    assert_eq!(hw.ring_commands, vec![0x43]);
    assert_eq!(hw.mmio.get(&cf::RING_COMMAND), Some(&0x43));
    assert!(!hw
        .writes
        .iter()
        .any(|&(off, val)| off == cf::RING_COMMAND && val == 0));
    assert_eq!(report.target_error_restored, Some(true));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ring_enum_requires_gpc_unlock_and_parses_tokens() {
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        None,
        None,
        Some(b"GPC0"),
        Some(b"# order
GPC3, gpc3_notag, all3, start4, gpc5
"),
    );
    // Five distinct commands exceed the 4-step budget -> invalid.
    assert_eq!(cfg, Err(cf::TpcConfigError::InvalidSelection));
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(
        None,
        None,
        Some(b"GPC0"),
        Some(b"gpc3,start4"),
    )
    .unwrap();
    assert_eq!(cfg.ring_enum.count, 2);
    assert_eq!(
        cfg.ring_enum.commands,
        [0x43, 0x04, 0, 0]
    );
    assert_eq!(
        cf::parse_tpc_edit_config_with_gpc_ring(None, None, Some(b"GPC0"), Some(b"bogus")),
        Err(cf::TpcConfigError::InvalidSelection)
    );
    assert_eq!(
        cf::parse_tpc_edit_config_with_gpc_ring(
            None,
            None,
            Some(b"GPC0"),
            Some(b"gpc3,gpc3")
        ),
        Err(cf::TpcConfigError::Conflict)
    );
    assert_eq!(
        cf::parse_tpc_edit_config_with_gpc_ring(None, None, Some(b"GPC0"), Some(b"  # x
")),
        Err(cf::TpcConfigError::Empty)
    );

    // ring_enum without gpc_unlock is refused before any write.
    let mut hw = FakeTpcEdit::tu102();
    let cfg = cf::parse_tpc_edit_config_with_gpc_ring(None, None, None, Some(b"gpc3")).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::RingUnsupported));
    assert!(hw.writes.is_empty());
}

#[test]
fn tpc_edit_has_no_pci_id_gate_tu116_die_also_works() {
    // Explicitly no device-ID gate: the stage keys off PMC_BOOT_0's die and
    // the register state, so a TU116 (16-series) die with open gates works.
    let mut hw = FakeTpcEdit::tu116();
    hw.set_tpc_bits(2, 0x02, 0);
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.die_name, "TU116");
    assert_eq!(report.gpcs, 3);
    assert_eq!(report.width, 4);
    assert_eq!(report.active_tpcs_before, 11);
    assert_eq!(report.active_tpcs_after, 12);
    assert_eq!(report.status_after[2], 0x30);
    assert_eq!(hw.mmio.get(&(cf::FUSE_OPT_TPC_GPC0_DISABLE + 8)), Some(&0));
}

#[test]
fn tpc_edit_refusals_are_zero_write() {
    // Unknown die: no writes.
    let mut hw = FakeTpcEdit::new(0x172, 3, 6, 0);
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::Preflight));
    assert!(hw.writes.is_empty());

    // Required gate closed (FLOORSWEEP_PLM): zero writes.
    let mut hw = FakeTpcEdit::tu106();
    hw.mmio.insert(cf::ALL_GATES[4].addr, 0xffff_ff8f);
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::Preflight));
    assert!(hw.writes.is_empty());

    // Nonzero FUSE_WDATA: zero writes.
    let mut hw = FakeTpcEdit::tu106();
    hw.mmio.insert(cf::FUSE_WDATA, 1);
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::WdataNonZero));
    assert!(hw.writes.is_empty());

    // Selection beyond the die (GPC3 on TU106): zero writes.
    let mut hw = FakeTpcEdit::tu106();
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC3.TPC0"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::InvalidSelection));
    assert!(hw.writes.is_empty());

    // Explicit target in a GPC-disabled group: zero writes.
    let mut hw = FakeTpcEdit::tu104();
    hw.mmio.insert(cf::FUSE_STATUS_OPT_GPC, 0x8);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC3.TPC0"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::InvalidSelection));
    assert!(hw.writes.is_empty());

    // Lock that would empty a live GPC: zero writes.
    let mut hw = FakeTpcEdit::tu106();
    let mut cfg = cf::TpcEditConfig::empty();
    cfg.lock[0] = 0x3f;
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::WouldEmptyGpc));
    assert!(hw.writes.is_empty());

    // No-op request on an already fully-active card: Ok, changed=false,
    // and no sense/MMIO writes at all.
    let mut hw = FakeTpcEdit::tu106();
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert!(!report.changed);
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_error_path_restores_target_shadows_and_keeps_en_sw() {
    let mut hw = FakeTpcEdit::tu106();
    hw.set_tpc_bits(0, 0x01, 0);
    hw.stuck_status = true; // STATUS never follows the write -> VerifyTarget
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::VerifyTarget));
    assert_eq!(report.target_error_restored, Some(true));
    assert_eq!(report.en_sw_error_safe, Some(true));
    assert_eq!(report.en_sw, 1);
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_TPC_GPC0_DISABLE), Some(&0x01));
    assert_eq!(hw.mmio.get(&cf::FUSE_CTRL_OPT_TPC_GPC0), Some(&0));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_PRIV_SEC_EN), Some(&1));
    assert_eq!(hw.mmio.get(&cf::FUSE_OPT_GSP_DEBUG_DIS), Some(&1));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_parse_accepts_tx_ini_style_values_and_empty_unlock_default() {
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), Some(b"GPC1.TPC4,GPC2.TPC0")).unwrap();
    assert_eq!(cfg.auto, Some(cf::TpcAutoUnlock::OffOnly));
    assert_eq!(cfg.lock, [0, 0x10, 0x01, 0, 0, 0, 0]);
    // Explicit unlock combined with auto mode is allowed.
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off, GPC1.TPC4"), None).unwrap();
    assert_eq!(cfg.auto, Some(cf::TpcAutoUnlock::OffOnly));
    assert_eq!(cfg.unlock, [0, 0x10, 0, 0, 0, 0, 0]);
}

// ---- Ada AD107 TPC lock-back core (fuse-shadow mirror extends to 0x82xxxx) --

struct FakeAdaTpcEdit {
    layout: cf::TpcDieLayout,
    mmio: BTreeMap<u32, u32>,
    cmd_polls: u32,
    row0_zeroed: bool,
    sense_zero_works: bool,
    resense_readonly: bool,
    wrote_wdata: bool,
    wrote_cmd_write: bool,
    writes: Vec<(u32, u32)>,
}

impl FakeAdaTpcEdit {
    const SECURITY_SHADOWS: [u32; 7] = [
        0x0082_0410,
        0x0082_0434,
        0x0082_063c,
        0x0082_0640,
        0x0082_0644,
        0x0082_06fc,
        0x0082_074c,
    ];
    const RESTING_ADDR: u32 = 0x033f;
    const ROW0: u32 = 0x24d5_5e87;

    fn new() -> Self {
        let layout = cf::tpc_die_layout(0x1970_00a1).expect("AD107 layout");
        let mut mmio = BTreeMap::new();
        mmio.insert(0, 0x1970_00a1);
        for gate in cf::ADA_TPC_GATES {
            mmio.insert(gate.addr, 0xffff_ffff);
        }
        // Stock-open controller PLMs (not required gates; logged by loader).
        mmio.insert(0x0082_00f8, 0xffff_ffff);
        mmio.insert(0x0082_00fc, 0xffff_ffff);
        mmio.insert(cf::ADA_FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
        mmio.insert(cf::ADA_FUSE_ADDR, Self::RESTING_ADDR);
        mmio.insert(cf::ADA_FUSE_DATA, 0);
        mmio.insert(cf::ADA_FUSE_WDATA, 0);
        mmio.insert(cf::ADA_FUSE_FUSETIME_RD1, 0x0003_0303);
        mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, 0x0000_001e);
        mmio.insert(cf::ADA_FUSE_PRIV2INTFC, 0);
        mmio.insert(cf::ADA_FUSE_IFF_RECORD, 0x033f_02ff);
        mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
        mmio.insert(cf::ADA_FUSE_ENABLE_FUSE_PROG_STATUS, 1);
        mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 1);
        mmio.insert(cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN, 0);
        mmio.insert(cf::ADA_FUSE_OPT_FEATURE_FUSES_OVERRIDE_DISABLE, 0);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_WDATA_WR_SECURE, 1);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_CTRL_WR_SECURE, 0);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_DEBUGCTRL_WR_SECURE, 0);
        mmio.insert(cf::ADA_FUSE_OPT_DEBUG_SW_OVR_EN, 0);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE, 1);
        mmio.insert(cf::ADA_FUSE_EN_SW_OVERRIDE, 1);
        mmio.insert(cf::ADA_FUSE_DEBUGCTRL, 0x0040_0000);
        mmio.insert(cf::ADA_FUSE_STATUS_OPT_GPC, 0xff8);
        for off in Self::SECURITY_SHADOWS {
            mmio.insert(off, 1);
        }
        mmio.insert(cf::ADA_FUSE_OPT_PRIVKEY_ACC_DIS, 4);
        mmio.insert(cf::ADA_FUSE_OPT_SFK_ACC_DIS, 1);
        mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
        mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);
        for gpc in 0..layout.gpcs {
            let (opt, def, cp, ctrl, status) = cf::tpc_edit_regs_for(layout, gpc);
            mmio.insert(opt, 0);
            mmio.insert(def, 0);
            mmio.insert(cp, 0);
            mmio.insert(ctrl, 0);
            // AD107 reports the 4-TPC sentinel bits [5:4] in every GPC.
            mmio.insert(status, 0x30);
        }
        Self {
            layout,
            mmio,
            cmd_polls: 0,
            row0_zeroed: false,
            sense_zero_works: true,
            resense_readonly: false,
            wrote_wdata: false,
            wrote_cmd_write: false,
            writes: Vec::new(),
        }
    }

    fn refresh_status(&mut self, gpc: usize) {
        let (opt, def, cp, ctrl, status) = cf::tpc_edit_regs_for(self.layout, gpc);
        let wmask = self.layout.width_mask();
        let o = *self.mmio.get(&opt).unwrap_or(&0);
        let c = *self.mmio.get(&ctrl).unwrap_or(&0);
        let d = *self.mmio.get(&def).unwrap_or(&0);
        let p = *self.mmio.get(&cp).unwrap_or(&0);
        let low = (o | c | d | p) & wmask;
        self.mmio.insert(status, (0x30 & !wmask) | low);
    }

    /// Model the six-write SEC2 payload's heavy-secure writes before the
    /// verify-only host stage: OPT_TPC_GPC0_DISABLE=opt0, CTRL_OPT GPC0/1.
    fn apply_payload_lock(&mut self, opt0: u32, ctrl0: u32, ctrl1: u32) {
        self.mmio.insert(cf::ADA_TPC_OPT_DISABLE_BASE, opt0);
        self.mmio.insert(cf::ADA_TPC_CTRL_OPT_BASE, ctrl0);
        self.mmio.insert(cf::ADA_TPC_CTRL_OPT_BASE + 4, ctrl1);
        self.refresh_status(0);
        self.refresh_status(1);
    }

    fn read(&mut self, offset: u32) -> u32 {
        if offset == cf::ADA_FUSE_CTRL && self.cmd_polls > 0 {
            self.cmd_polls -= 1;
            if self.cmd_polls == 0 {
                self.mmio.insert(cf::ADA_FUSE_CTRL, cf::FUSE_CTRL_STATE_IDLE);
            }
        }
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn write(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == cf::ADA_FUSE_WDATA {
            self.wrote_wdata = true;
        }
        if offset == cf::ADA_FUSE_CTRL && (value & cf::FUSE_CTRL_CMD_MASK) == FUSE_CTRL_CMD_WRITE {
            self.wrote_cmd_write = true;
        }
        if offset == cf::ADA_FUSE_CTRL {
            if value == 0 {
                self.cmd_polls = 0;
                self.mmio.insert(offset, cf::FUSE_CTRL_STATE_IDLE);
                return;
            }
            if value == cf::ADA_FUSE_CMD_READ {
                let addr = *self.mmio.get(&cf::ADA_FUSE_ADDR).unwrap_or(&0);
                let dbg = *self.mmio.get(&cf::ADA_FUSE_DEBUGCTRL).unwrap_or(&0);
                let data = if dbg & cf::FUSE_DEBUGCTRL_SENSE_ZERO != 0 {
                    0
                } else if addr == 0 {
                    Self::ROW0
                } else {
                    0x4000_0000 ^ addr
                };
                self.mmio.insert(cf::ADA_FUSE_DATA, data);
                self.cmd_polls = 8;
                self.mmio.insert(offset, 0x0001_0001);
                return;
            }
            if value == cf::FUSE_CTRL_CMD_SENSE_CTRL {
                let dbg = *self.mmio.get(&cf::ADA_FUSE_DEBUGCTRL).unwrap_or(&0);
                if self.sense_zero_works && dbg & cf::FUSE_DEBUGCTRL_SENSE_ZERO != 0 {
                    for off in Self::SECURITY_SHADOWS {
                        self.mmio.insert(off, 0);
                    }
                    self.mmio.insert(cf::ADA_FUSE_OPT_PRIVKEY_ACC_DIS, 0);
                    self.mmio.insert(cf::ADA_FUSE_OPT_SFK_ACC_DIS, 0);
                    self.mmio.insert(cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE, 0);
                    self.mmio
                        .insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 0);
                    self.row0_zeroed = true;
                    self.mmio
                        .insert(cf::SEC2_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
                    self.mmio
                        .insert(cf::GSP_SCP_CTL_STAT, cf::SCP_CTL_STAT_DEBUG_MODE | 2);
                }
                self.cmd_polls = 8;
                self.mmio.insert(offset, 0x0001_0003);
                return;
            }
        }
        // Before the Row-0/1 sense (DSOV=1) a read-only resense shadow drops
        // the probe's write-0; after the sense the override is live, so the
        // loader's restore-to-1 is accepted.
        if offset == cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE
            && self.resense_readonly
            && value == 0
        {
            return;
        }
        if self.row0_zeroed
            && matches!(
                offset,
                cf::ADA_FUSE_OPT_PRIVKEY_ACC_DIS | cf::ADA_FUSE_OPT_SFK_ACC_DIS
            )
        {
            return;
        }
        let mut edited_gpc = None;
        for gpc in 0..self.layout.gpcs {
            let (opt, def, cp, ctrl, _) = cf::tpc_edit_regs_for(self.layout, gpc);
            if offset == opt || offset == ctrl || offset == def || offset == cp {
                edited_gpc = Some(gpc);
            }
        }
        // DSOV=1 (no successful Row-0/1 sense) silently drops the TPC shadow
        // writes on silicon; model that so a failed sense cannot look green.
        if edited_gpc.is_some() && !self.row0_zeroed {
            return;
        }
        self.mmio.insert(offset, value);
        if let Some(gpc) = edited_gpc {
            self.refresh_status(gpc);
        }
        if self.mmio.get(&cf::ADA_FUSE_OPT_PRIV_SEC_EN).copied() == Some(1)
            && self.mmio.get(&cf::ADA_FUSE_OPT_GSP_DEBUG_DIS).copied() == Some(1)
        {
            self.mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
            self.mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);
        }
    }
}

impl cf::MmioIo for FakeAdaTpcEdit {
    fn read32(&mut self, offset: u32) -> u32 {
        self.read(offset)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.write(offset, value);
    }
}

impl cf::CmpIo for FakeAdaTpcEdit {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }
    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }
    fn delay_us(&mut self, _microseconds: u32) {}
}

fn run_tpc_edit_ada(hw: &mut FakeAdaTpcEdit, config: cf::TpcEditConfig) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config,
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

#[test]
fn tpc_edit_ad107_accepts_payload_applied_ctrl_lock_verify_only() {
    let mut hw = FakeAdaTpcEdit::new();
    assert_eq!(cf::FUSE_SHADOW_COUNT, 960);
    assert_eq!(
        cf::tpc_edit_regs_for(hw.layout, 0),
        (
            cf::ADA_TPC_OPT_DISABLE_BASE,
            cf::ADA_TPC_DEFECTIVE[0],
            cf::ADA_TPC_DISABLE_CP[0],
            cf::ADA_TPC_CTRL_OPT_BASE,
            cf::ADA_TPC_STATUS_OPT_BASE,
        )
    );
    // Round-5 payload shape: GPC0 gets both OPT and CTRL bits, GPC1 gets
    // the CTRL_OPT bit. STATUS mirrors the OR of both planes.
    hw.apply_payload_lock(0x4, 0x4, 0x4);
    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC0.TPC2,GPC1.TPC2")).unwrap();
    let report = run_tpc_edit_ada(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.die_name, "AD107");
    assert_eq!(report.gpcs, 3);
    assert_eq!(report.width, 4);
    assert_eq!(report.resolved_unlock, [0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.resolved_lock, [0x4, 0x4, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_before, [0x34, 0x34, 0x30, 0, 0, 0, 0]);
    assert_eq!(report.status_after, [0x34, 0x34, 0x30, 0, 0, 0, 0]);
    assert_eq!(report.opt_before, [0x4, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.ctrl_before, [0x4, 0x4, 0, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_before, 10);
    assert_eq!(report.active_tpcs_after, 10);
    assert_eq!(report.active_sms_before, 20);
    assert_eq!(report.active_sms_after, 20);
    assert!(!report.changed);
    assert!(report.ada_payload_lock);
    assert_eq!(report.en_sw, 1);
    assert_eq!(report.wdata, 0);
    assert_eq!(report.priv_sec_en, 1);
    assert_eq!(report.gsp_dbg_dis, 1);
    assert_eq!(report.dis_sw_override, 1);
    assert_eq!(report.ada_resense_disable, 1);
    assert_eq!(report.ada_fuse_ctrl, cf::FUSE_CTRL_STATE_IDLE);
    assert_eq!(report.ada_debugctrl, 0x0040_0000);
    assert!(!report.ada_probe.ran);
    assert!(hw.writes.is_empty()); // verify-only: zero host writes
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_CTRL), Some(&cf::FUSE_CTRL_STATE_IDLE));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_DEBUGCTRL), Some(&0x0040_0000));
    let gate_addrs: Vec<u32> = cf::ADA_TPC_GATES.iter().map(|g| g.addr).collect();
    assert_eq!(gate_addrs, vec![0x0082_3804]);
    for gate in cf::ADA_TPC_GATES {
        assert_eq!(hw.mmio.get(&gate.addr), Some(&0xffff_ffff));
        assert!(hw.writes.iter().all(|&(a, _)| a != gate.addr));
    }
}

#[test]
fn tpc_edit_ad107_accepts_ctrl_only_payload_write() {
    let mut hw = FakeAdaTpcEdit::new();
    // Without the OPT A/B write, the CTRL_OPT plane alone must satisfy the
    // proof and mirror into STATUS for both GPCs.
    hw.apply_payload_lock(0, 0x4, 0x4);
    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC0.TPC2,GPC1.TPC2")).unwrap();
    let report = run_tpc_edit_ada(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.status_before, [0x34, 0x34, 0x30, 0, 0, 0, 0]);
    assert_eq!(report.opt_before, [0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.ctrl_before, [0x4, 0x4, 0, 0, 0, 0, 0]);
    assert!(report.ada_payload_lock);
    assert!(hw.writes.is_empty());
}

#[test]
fn tpc_edit_ad107_reads_resense_disable_probe_without_gating() {
    // Round-6 payload adds a heavy-secure 0x821058=0 write in place of the
    // inert OPT A/B probe. The host stage only reads it back: a 0 or 1 must
    // neither satisfy nor fail the TPC lock proof, and no host writes occur.
    let mut hw = FakeAdaTpcEdit::new();
    hw.apply_payload_lock(0, 0x4, 0x4);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE, 0);
    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC0.TPC2,GPC1.TPC2")).unwrap();
    let report = run_tpc_edit_ada(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert!(report.ada_payload_lock);
    assert_eq!(report.ada_resense_disable, 0);
    assert_eq!(report.ada_fuse_ctrl, cf::FUSE_CTRL_STATE_IDLE);
    assert_eq!(report.ada_debugctrl, 0x0040_0000);
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ad107_rejects_partial_or_unproven_payload_lock() {
    // GPC1 never got the payload write: STATUS stays 0x30 and the host stage
    // must report AdaPayloadNotApplied without attempting a sense or write.
    let mut hw = FakeAdaTpcEdit::new();
    hw.apply_payload_lock(0x4, 0x4, 0);
    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC0.TPC2,GPC1.TPC2")).unwrap();
    let report = run_tpc_edit_ada(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::AdaPayloadNotApplied));
    assert_eq!(report.status_before, [0x34, 0x30, 0x30, 0, 0, 0, 0]);
    assert_eq!(report.status_after, [0x34, 0x30, 0x30, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_after, 11);
    assert!(report.changed);
    assert!(!report.ada_payload_lock);
    assert!(!report.ada_probe.ran);
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);

    // STATUS mirror set but neither CTRL nor OPT carries the lock bit: not
    // accepted as payload proof (readback is the only verdict).
    let mut hw = FakeAdaTpcEdit::new();
    hw.mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE, 0x34);
    hw.mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE + 4, 0x34);
    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC0.TPC2,GPC1.TPC2")).unwrap();
    let report = run_tpc_edit_ada(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::AdaPayloadNotApplied));
    assert!(hw.writes.is_empty());
}

#[test]
fn tpc_edit_ad107_zero_sense_noop_does_not_green_targets() {
    // Historical round-4 failure mode: DSOV=1 drops host target writes and
    // CMD_SENSE_CTRL is a no-op. The verify-only Ada stage must not write at
    // all and must refuse the missing payload lock.
    let mut hw = FakeAdaTpcEdit::new();
    hw.sense_zero_works = false;
    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC0.TPC2,GPC1.TPC2")).unwrap();
    let report = run_tpc_edit_ada(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::AdaPayloadNotApplied));
    assert_eq!(report.dis_sw_override, 1);
    assert_eq!(report.status_after, [0x30, 0x30, 0x30, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_after, 12);
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_OPT_DISABLE_BASE), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_CTRL_OPT_BASE), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_CTRL), Some(&cf::FUSE_CTRL_STATE_IDLE));
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ad107_refuses_unlock_and_closed_gates_zero_write() {
    let mut hw = FakeAdaTpcEdit::new();
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit_ada(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::UnlockUnsupported));
    assert!(hw.writes.is_empty());

    let cfg = cf::parse_tpc_edit_config(None, Some(b"GPC0.TPC2")).unwrap();
    for gate in cf::ADA_TPC_GATES {
        let mut hw = FakeAdaTpcEdit::new();
        hw.mmio.insert(gate.addr, 0xffff_ff8f); // required PLM stock-closed
        let report = run_tpc_edit_ada(&mut hw, cfg);
        assert_eq!(
            report.result,
            Err(cf::TpcEditError::Preflight),
            "gate {} {:#x}",
            gate.name,
            gate.addr
        );
        assert!(hw.writes.is_empty(), "gate {} {:#x}", gate.name, gate.addr);
    }
}

// ---- Experimental GA102 host TPC probe (issue #169, 10de:2208) -------------

struct FakeGa102TpcEdit {
    layout: cf::TpcDieLayout,
    mmio: BTreeMap<u32, u32>,
    cmd_polls: u32,
    row0_zeroed: bool,
    sense_effective: bool,
    sense_ignores_resense_bit: bool,
    resense_readonly: bool,
    priv2_busy_polls: u32,
    priv2_busy_left: u32,
    self_trig_left: u32,
    toctou_accept_targets: bool,
    wrote_wdata: bool,
    wrote_cmd_write: bool,
    writes: Vec<(u32, u32)>,
}

impl FakeGa102TpcEdit {
    fn new(payload_gpc0_cleared: bool, resense_cleared: bool, sense_effective: bool) -> Self {
        let layout = cf::tpc_die_layout(0xb720_00a1).expect("GA102 layout");
        let mut mmio = BTreeMap::new();
        mmio.insert(0, 0xb720_00a1);
        for gate in cf::GA10X_TPC_GATES {
            mmio.insert(gate.addr, 0xffff_ffff);
        }
        mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
        mmio.insert(cf::ADA_FUSE_ADDR, 0x23f);
        mmio.insert(cf::ADA_FUSE_DATA, 0);
        mmio.insert(cf::ADA_FUSE_WDATA, 0);
        mmio.insert(cf::ADA_FUSE_EN_SW_OVERRIDE, 1);
        mmio.insert(cf::ADA_FUSE_DEBUGCTRL, 0);
        mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 1);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE, if resense_cleared { 0 } else { 1 });
        mmio.insert(cf::ADA_FUSE_OPT_PRIV_SEC_EN, 1);
        mmio.insert(cf::ADA_FUSE_OPT_GSP_DEBUG_DIS, 1);
        mmio.insert(cf::ADA_FUSE_OPT_PRIVKEY_ACC_DIS, 4);
        mmio.insert(cf::ADA_FUSE_OPT_SFK_ACC_DIS, 1);
        mmio.insert(cf::ADA_FUSE_STATUS_OPT_GPC, 0);
        mmio.insert(cf::SEC2_SCP_CTL_STAT, 0x0000_0002);
        mmio.insert(cf::GSP_SCP_CTL_STAT, 0x0000_0002);
        for gpc in 0..layout.gpcs {
            let (opt, def, cp, ctrl, status) = cf::tpc_edit_regs_for(layout, gpc);
            let cut = match gpc {
                0 => if payload_gpc0_cleared { 0 } else { 1 },
                1 => 1,
                _ => 0,
            };
            mmio.insert(opt, cut);
            mmio.insert(def, 0);
            mmio.insert(cp, 0);
            mmio.insert(ctrl, 0);
            mmio.insert(status, cut);
        }
        Self {
            layout,
            mmio,
            cmd_polls: 0,
            row0_zeroed: false,
            sense_effective,
            sense_ignores_resense_bit: false,
            resense_readonly: true,
            priv2_busy_polls: 0,
            priv2_busy_left: 0,
            self_trig_left: 0,
            toctou_accept_targets: false,
            wrote_wdata: false,
            wrote_cmd_write: false,
            writes: Vec::new(),
        }
    }

    fn refresh_status(&mut self, gpc: usize) {
        let (opt, def, cp, ctrl, status) = cf::tpc_edit_regs_for(self.layout, gpc);
        let wmask = self.layout.width_mask();
        let o = *self.mmio.get(&opt).unwrap_or(&0);
        let c = *self.mmio.get(&ctrl).unwrap_or(&0);
        let d = *self.mmio.get(&def).unwrap_or(&0);
        let p = *self.mmio.get(&cp).unwrap_or(&0);
        self.mmio.insert(status, (o | c | d | p) & wmask);
    }

    fn read(&mut self, offset: u32) -> u32 {
        if offset == cf::ADA_FUSE_CTRL && self.self_trig_left > 0 {
            let left = self.self_trig_left;
            self.self_trig_left -= 1;
            let state = if left > 36 {
                5
            } else if left > 24 {
                6
            } else if left > 12 {
                7
            } else {
                8
            };
            if self.self_trig_left == 0 {
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
            }
            return state << 16;
        }
        if offset == cf::ADA_FUSE_CTRL && self.priv2_busy_left > 0 {
            self.priv2_busy_left -= 1;
            if self.priv2_busy_left == 0 {
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
            }
        }
        if offset == cf::ADA_FUSE_CTRL && self.cmd_polls > 0 {
            self.cmd_polls -= 1;
            if self.cmd_polls == 0 {
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
            }
        }
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn write(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == cf::ADA_FUSE_DEBUGCTRL
            && (value & cf::GA10X_TOCTOU_TRIGGER) == cf::GA10X_TOCTOU_TRIGGER
            && self.self_trig_left == 0
            && self
                .mmio
                .get(&cf::ADA_FUSE_CTRL)
                .map(|&v| v == 0xe004_0000)
                .unwrap_or(false)
        {
            self.self_trig_left = 48;
        }
        if offset == cf::ADA_FUSE_PRIV2INTFC
            && (value & 0x2) != 0
            && self.priv2_busy_polls > 0
            && self.priv2_busy_left == 0
        {
            self.priv2_busy_left = self.priv2_busy_polls;
            self.mmio.insert(offset, value);
            self.mmio.insert(cf::ADA_FUSE_CTRL, 0x8001_0002);
            return;
        }
        if offset == cf::ADA_FUSE_WDATA {
            self.wrote_wdata = true;
        }
        if offset == cf::ADA_FUSE_CTRL && (value & cf::FUSE_CTRL_CMD_MASK) == 2 {
            self.wrote_cmd_write = true;
        }
        if offset == cf::ADA_FUSE_CTRL {
            if value == cf::ADA_FUSE_CMD_READ {
                let dbg = *self.mmio.get(&cf::ADA_FUSE_DEBUGCTRL).unwrap_or(&0);
                let data = if (dbg & cf::FUSE_DEBUGCTRL_SENSE_ZERO) != 0 {
                    0
                } else {
                    0x1234_5678
                };
                self.mmio.insert(cf::ADA_FUSE_DATA, data);
                self.cmd_polls = 6;
                self.mmio.insert(offset, 0x0001_0001);
                return;
            }
            if value == cf::FUSE_CTRL_CMD_SENSE_CTRL {
                let dbg = *self.mmio.get(&cf::ADA_FUSE_DEBUGCTRL).unwrap_or(&0);
                let resense = *self.mmio.get(&cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE).unwrap_or(&1);
                if self.sense_effective
                    && (resense == 0 || self.sense_ignores_resense_bit)
                    && (dbg & cf::FUSE_DEBUGCTRL_SENSE_ZERO) != 0
                {
                    // Row-0/1 sense clears the security shadows and DSOV;
                    // the loader must restore the shadows, then verify DSOV
                    // before touching any target shadow.
                    self.mmio.insert(cf::ADA_FUSE_OPT_PRIV_SEC_EN, 0);
                    self.mmio.insert(cf::ADA_FUSE_OPT_GSP_DEBUG_DIS, 0);
                    self.mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 0);
                    self.row0_zeroed = true;
                    self.cmd_polls = 8;
                    self.mmio.insert(offset, 0x0001_0003);
                } else {
                    // FUSE_CTRL=3 is a no-op while the resense gate is
                    // closed (or the host sense path is ineffective).
                    self.mmio.insert(offset, 0xe004_0000);
                }
                return;
            }
            if self.cmd_polls == 0 {
                self.mmio.insert(offset, 0xe004_0000);
            }
            return;
        }
        if offset == cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE && self.resense_readonly {
            return;
        }
        if offset == cf::ADA_FUSE_DEBUGCTRL
            && *self
                .mmio
                .get(&cf::ADA_FUSE_OPT_SECURE_DEBUGCTRL_WR_SECURE)
                .unwrap_or(&0)
                != 0
        {
            // wsec_dbg=1 blocks PL0 writes to FUSE_DEBUGCTRL on GA102.
            return;
        }
        if self.row0_zeroed
            && matches!(
                offset,
                cf::ADA_FUSE_OPT_PRIVKEY_ACC_DIS | cf::ADA_FUSE_OPT_SFK_ACC_DIS
            )
        {
            return;
        }
        let mut edited_gpc = None;
        for gpc in 0..self.layout.gpcs {
            let (opt, def, cp, ctrl, _) = cf::tpc_edit_regs_for(self.layout, gpc);
            if offset == opt || offset == ctrl || offset == def || offset == cp {
                edited_gpc = Some(gpc);
            }
        }
        let dsov_clear = *self.mmio.get(&cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS).unwrap_or(&1) == 0;
        if edited_gpc.is_some()
            && !self.row0_zeroed
            && !dsov_clear
            && !self.toctou_accept_targets
        {
            // DSOV=1 silently drops target shadow writes on GA10x.
            return;
        }
        self.mmio.insert(offset, value);
        if let Some(gpc) = edited_gpc {
            self.refresh_status(gpc);
        }
    }
}

impl cf::MmioIo for FakeGa102TpcEdit {
    fn read32(&mut self, offset: u32) -> u32 {
        self.read(offset)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.write(offset, value);
    }
}

impl cf::CmpIo for FakeGa102TpcEdit {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }
    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }
    fn delay_us(&mut self, _microseconds: u32) {}
}

fn run_tpc_edit_ga102(hw: &mut FakeGa102TpcEdit, config: cf::TpcEditConfig) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config,
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_sense_probe(
    hw: &mut FakeGa102TpcEdit,
    config: cf::TpcEditConfig,
) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config,
            ga10x_sense_probe: true,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_dbg_probe(
    hw: &mut FakeGa102TpcEdit,
    reshift: bool,
) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: true,
            ga10x_reshift_probe: reshift,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_priv2_probe(hw: &mut FakeGa102TpcEdit) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: true,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_ro_probe(hw: &mut FakeGa102TpcEdit) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: true,
            ga10x_reshift_probe: true,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: true,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_toctou_probe(hw: &mut FakeGa102TpcEdit) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: true,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_p2t_probe(hw: &mut FakeGa102TpcEdit) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: true,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_midcmd_probe(hw: &mut FakeGa102TpcEdit) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: true,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_r21_probe(hw: &mut FakeGa102TpcEdit) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: true,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_r22_recon<IO: cf::CmpIo>(hw: &mut IO) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: true,
            ga10x_r23_vrmwr: false,
        },
    )
}

fn run_tpc_edit_ga102_r23_vrmwr<IO: cf::CmpIo>(hw: &mut IO) -> cf::TpcEditReport {
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    cf::run_tpc_edit(
        hw,
        &mut shadows,
        cf::TpcEditOptions {
            config: cf::TpcEditConfig::empty(),
            ga10x_sense_probe: false,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: true,
        },
    )
}

#[test]
fn tpc_edit_ga102_dbg_probe_writes_only_debug_enables_and_restores() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    let report = run_tpc_edit_ga102_dbg_probe(&mut hw, false);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_dbg_probe;
    assert!(p.ran);
    assert!(!p.reshift_requested);
    assert!(!p.rshift_ran);
    assert_eq!(p.dsov_before, 1);
    assert_eq!(p.dsov_after, 1);
    assert_eq!(p.en_sw_before, 1);
    assert_eq!(p.en_sw_after, 1);
    assert_eq!(p.resense_disable, 1);
    assert!(p.feat_tested);
    assert_eq!(p.feat_before, 0);
    assert_eq!(p.feat_write, 1);
    assert_eq!(p.feat_rb, 1);
    assert!(p.feat_stuck);
    assert_eq!(p.feat_restored, 0);
    assert!(p.sw_tested);
    assert_eq!(p.sw_before, 0);
    assert_eq!(p.sw_write, 1);
    assert_eq!(p.sw_rb, 1);
    assert!(p.sw_stuck);
    assert_eq!(p.sw_restored, 0);
    assert!(p.restored_ok);
    assert_eq!(
        hw.writes,
        vec![
            (cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN, 1),
            (cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN, 0),
            (cf::ADA_FUSE_OPT_DEBUG_SW_OVR_EN, 1),
            (cf::ADA_FUSE_OPT_DEBUG_SW_OVR_EN, 0),
        ]
    );
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    assert!(hw.writes.iter().all(|&(off, _)| {
        off != cf::ADA_FUSE_WDATA
            && off != cf::ADA_FUSE_CTRL
            && !cf::GA10X_TPC_GATES.iter().any(|g| g.addr == off)
    }));
}

#[test]
fn tpc_edit_ga102_dbg_probe_reshift_is_bounded_and_restores() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    let report = run_tpc_edit_ga102_dbg_probe(&mut hw, true);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_dbg_probe;
    assert!(p.ran);
    assert!(p.reshift_requested);
    assert!(p.rshift_ran);
    assert_eq!(p.rshift_rail_before, 0);
    assert_eq!(p.rshift_cya_before, 0);
    assert_eq!(p.rshift_cya_write, 2);
    assert_eq!(p.rshift_cya_rb, 2);
    assert!(p.rshift_cya_stuck);
    assert!(p.rshift_trigger_attempted);
    assert_eq!(p.rshift_trigger_write, 1);
    assert_eq!(p.rshift_polls, 500);
    assert!(p.rshift_saw_not_done);
    assert_eq!(p.rshift_rail_restored, 0);
    assert_eq!(p.rshift_cya_restored, 0);
    assert!(p.restored_ok);
    assert_eq!(
        hw.writes,
        vec![
            (cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN, 1),
            (cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN, 0),
            (cf::ADA_FUSE_OPT_DEBUG_SW_OVR_EN, 1),
            (cf::ADA_FUSE_OPT_DEBUG_SW_OVR_EN, 0),
            (cf::GA10X_FUSE_RESHIFT_GPC_CTRL_CYA, 2),
            (cf::GA10X_FUSE_RESHIFT_GPC_RAIL, 1),
            (cf::GA10X_FUSE_RESHIFT_GPC_RAIL, 0),
            (cf::GA10X_FUSE_RESHIFT_GPC_CTRL_CYA, 0),
        ]
    );
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    assert!(hw.writes.iter().all(|&(off, _)| {
        off != cf::ADA_FUSE_CTRL
            && !cf::GA10X_TPC_GATES.iter().any(|g| g.addr == off)
    }));
}

#[test]
fn tpc_edit_ga102_priv2_probe_runs_all_cases_and_restores() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_FUSEWDATA_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SBFE_GA10X, 1);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SECURE_WDATA_WR_SECURE, 1);
    hw.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_5555);
    hw.mmio.insert(cf::ADA_FUSE_DEBUGCTRL, 0x20);
    let report = run_tpc_edit_ga102_priv2_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_priv2_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert_eq!(p.plm_e0, 0xffff_ffff);
    assert_eq!(p.plm_f4, 0xffff_ffff);
    assert_eq!(p.plm_f8, 0xffff_ffff);
    assert_eq!(p.plm_fc, 0xffff_ffff);
    assert_eq!(p.entry_ctrl, 0xe004_0000);
    assert_eq!(p.entry_crc, 0x0000_5555);
    assert_eq!(p.entry_dsov, 1);
    assert_eq!(p.entry_resense, 1);
    assert_eq!(p.entry_debugctrl, 0x20);
    assert_eq!(p.entry_opt0, 1);
    assert_eq!(p.entry_opt1, 1);
    assert_eq!(p.case_count, 4);
    assert!(p.gate_tests_ran);
    for i in 0..4 {
        let c = p.cases[i];
        assert_eq!(c.polls, cf::GA10X_PRIV2_POLL_IDLE, "case {i}");
        assert!(!c.saw_nonidle, "case {i}");
        assert_eq!(c.states_mask, 1 << 4, "case {i}");
        assert_eq!(c.crc_after, 0x0000_5555, "case {i}");
        assert_eq!(c.dsov_after, 1, "case {i}");
        assert_eq!(c.resense_after, 1, "case {i}");
        assert_eq!(c.opt0_after, 1, "case {i}");
        assert_eq!(c.opt1_after, 1, "case {i}");
        assert!(!c.saw_dsov_zero, "case {i}");
        assert!(!c.saw_tpc_changed, "case {i}");
        assert!(!c.saw_record_done, "case {i}");
        assert!(!c.activity, "case {i}");
    }
    assert_eq!(p.cases[0].debug_mask, 0);
    assert_eq!(p.cases[0].debugctrl_mask_rb, 0x20);
    assert_eq!(p.cases[0].priv2_write, 0x2);
    assert_eq!(p.cases[0].priv2_rb, 0x2);
    assert_eq!(p.cases[1].debug_mask, 0);
    assert_eq!(p.cases[1].debugctrl_mask_rb, 0x20);
    assert_eq!(p.cases[1].priv2_write, 0x3);
    assert_eq!(p.cases[1].priv2_rb, 0x3);
    assert_eq!(p.cases[2].debug_mask, 0x80);
    assert_eq!(p.cases[2].debugctrl_mask_rb, 0xA0);
    assert_eq!(p.cases[2].priv2_write, 0x3);
    assert_eq!(p.cases[2].priv2_rb, 0x3);
    assert_eq!(p.cases[3].debug_mask, 0x0001_8081);
    assert_eq!(p.cases[3].debugctrl_mask_rb, 0x0001_80A1);
    assert_eq!(p.cases[3].priv2_write, 0x3);
    assert_eq!(p.cases[3].priv2_rb, 0x3);
    assert_eq!(p.sbfe_rb, 0);
    assert_eq!(p.sbfe_restored, 1);
    assert_eq!(p.priv_sec_rb, 0);
    assert_eq!(p.priv_sec_restored, 1);
    assert_eq!(p.wdata_sec_rb, 0);
    assert_eq!(p.wdata_sec_restored, 1);
    assert_eq!(p.debugctrl_restored, 0x20);
    assert_eq!(p.priv2_restored, 0);
    assert_eq!(p.ctrl_final, 0xe004_0000);
    assert_eq!(p.final_dsov, 1);
    assert_eq!(p.final_resense, 1);
    assert_eq!(p.final_opt0, 1);
    assert_eq!(p.final_opt1, 1);
    assert!(p.restored_ok);
    assert_eq!(
        hw.writes,
        vec![
            (cf::ADA_FUSE_PRIV2INTFC, 0x2),
            (cf::ADA_FUSE_PRIV2INTFC, 0),
            (cf::ADA_FUSE_PRIV2INTFC, 0x3),
            (cf::ADA_FUSE_PRIV2INTFC, 0),
            (cf::ADA_FUSE_DEBUGCTRL, 0xA0),
            (cf::ADA_FUSE_PRIV2INTFC, 0x3),
            (cf::ADA_FUSE_PRIV2INTFC, 0),
            (cf::ADA_FUSE_DEBUGCTRL, 0x20),
            (cf::ADA_FUSE_DEBUGCTRL, 0x0001_80A1),
            (cf::ADA_FUSE_PRIV2INTFC, 0x3),
            (cf::ADA_FUSE_PRIV2INTFC, 0),
            (cf::ADA_FUSE_DEBUGCTRL, 0x20),
            (cf::ADA_FUSE_OPT_SBFE_GA10X, 0),
            (cf::ADA_FUSE_OPT_SBFE_GA10X, 1),
            (cf::ADA_FUSE_OPT_PRIV_SEC_EN, 0),
            (cf::ADA_FUSE_OPT_PRIV_SEC_EN, 1),
            (cf::ADA_FUSE_OPT_SECURE_WDATA_WR_SECURE, 0),
            (cf::ADA_FUSE_OPT_SECURE_WDATA_WR_SECURE, 1),
        ]
    );
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_priv2_probe_skips_when_debug_plm_closed() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_DEBUGCTRL_PLM, 0xffff_ff8f);
    let report = run_tpc_edit_ga102_priv2_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_priv2_probe;
    assert!(p.ran);
    assert!(!p.gate_ready);
    assert_eq!(p.plm_e0, 0xffff_ff8f);
    assert_eq!(p.case_count, 0);
    assert!(!p.gate_tests_ran);
    assert!(p.restored_ok);
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_priv2_probe_extends_poll_and_stops_on_activity() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_FUSEWDATA_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SBFE_GA10X, 1);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SECURE_WDATA_WR_SECURE, 1);
    hw.priv2_busy_polls = 10;
    let report = run_tpc_edit_ga102_priv2_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_priv2_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert_eq!(p.case_count, 1);
    assert!(!p.gate_tests_ran);
    let c = p.cases[0];
    assert_eq!(c.priv2_write, 0x2);
    assert_eq!(c.priv2_rb, 0x2);
    assert_eq!(c.polls, cf::GA10X_PRIV2_POLL_ACTIVE);
    assert!(c.saw_nonidle);
    assert_eq!(c.states_mask, (1 << 1) | (1 << 4));
    assert_eq!(c.ctrl_after, 0xe004_0000);
    assert!(!c.saw_record_done);
    assert!(c.activity);
    assert_eq!(p.debugctrl_restored, 0);
    assert_eq!(p.priv2_restored, 0);
    assert_eq!(p.ctrl_final, 0xe004_0000);
    assert!(p.restored_ok);
    assert_eq!(
        hw.writes,
        vec![
            (cf::ADA_FUSE_PRIV2INTFC, 0x2),
            (cf::ADA_FUSE_PRIV2INTFC, 0),
        ]
    );
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_ro_probe_scans_read_only_registers_and_restores_reshift() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_FUSEWDATA_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::GA10X_FUSE_FUSETESTRDATA, 0x2);
    hw.mmio.insert(cf::GA10X_FUSE_ADDR54, 0x1111_1111);
    hw.mmio.insert(cf::GA10X_FUSE_ADDR58, 0x2222_2222);
    hw.mmio.insert(cf::GA10X_FUSE_OPT_SECURE_RESHIFT_GPC_RAIL_WR_SECURE, 1);
    hw.mmio.insert(cf::GA10X_FUSE_RESHIFT_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::GA10X_FUSE_RESHIFT_CYA_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::GA10X_FUSE_RESHIFT_GPC_RAIL, 0x2);
    hw.mmio.insert(cf::GA10X_FUSE_RESHIFT_GPC_CTRL_CYA, 0x1);
    let report = run_tpc_edit_ga102_ro_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_ro_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert_eq!(p.entry_ctrl, 0xe004_0000);
    assert_eq!(p.entry_crc, 0);
    assert_eq!(p.entry_dsov, 1);
    assert_eq!(p.entry_resense, 1);
    assert_eq!(p.entry_debugctrl, 0);
    assert_eq!(p.entry_futest, 2);
    assert_eq!(p.entry_addr, 0x23f);
    assert_eq!(p.addr54, 0x1111_1111);
    assert_eq!(p.addr58, 0x2222_2222);
    assert_eq!(p.rwl_write, 0x2);
    assert_eq!(p.rwl_rb, 0x2);
    assert!(p.rwl_latched);
    assert_eq!(p.rir_nonzero, 8);
    assert_eq!(p.rir_nonzero_low16, 8);
    assert_eq!(p.rir_rows, [0x1234_5678; 8]);
    assert_eq!(p.mid_row_addr_rb, [0x240, 0x2ff]);
    assert_eq!(p.mid_rows, [0x1234_5678; 2]);
    assert_eq!(p.mid_row_futest, [2, 2]);
    assert_eq!(p.hi_nonzero, 256);
    assert_eq!(p.hi_nonzero_low16, 256);
    assert_eq!(p.hi_first_row, 0x300);
    assert_eq!(p.hi_first_val, 0x1234_5678);
    assert_ne!(p.hi_fnv, 0);
    assert_eq!(p.cmd_errors, 0);
    assert_eq!(p.mask_count, 5);
    for (i, &mask) in cf::GA10X_RO_MASKS.iter().enumerate() {
        let c = p.mask_cases[i];
        assert_eq!(c.mask, mask);
        assert_eq!(c.debugctrl_rb, mask);
        assert_eq!(c.futest_rdata, 2);
    }
    assert_eq!(p.margin_mask, cf::GA10X_DEBUGCTRL_MARGIN_READ);
    assert_eq!(p.margin_debugctrl_rb, 1);
    assert_eq!(p.margin_row0, 0x1234_5678);
    assert_eq!(p.margin_futest, 2);
    assert_eq!(p.margin_ctrl, 0xe004_0000);
    assert_eq!(p.debugctrl_restored, 0);
    assert_eq!(p.addr_restored, 0x23f);
    assert_eq!(p.futest_final, 2);
    assert_eq!(p.ctrl_final, 0xe004_0000);
    assert_eq!(p.dsov_after, 1);
    assert_eq!(p.resense_after, 1);
    assert_eq!(p.opt0_after, 1);
    assert_eq!(p.opt1_after, 1);
    assert_eq!(p.stat0_after, 1);
    assert_eq!(p.stat1_after, 1);
    assert!(p.restored_ok);

    let d = report.ga10x_dbg_probe;
    assert!(d.ran);
    assert!(d.reshift_requested);
    assert!(d.rshift_ran);
    assert_eq!(d.rshift_wr_secure, 1);
    assert_eq!(d.rshift_plm, 0xffff_ffff);
    assert_eq!(d.rshift_cya_plm, 0xffff_ffff);
    assert_eq!(d.rshift_rail_before, 0x2);
    assert_eq!(d.rshift_cya_before, 0x1);
    assert_eq!(d.rshift_cya_write, 0x3);
    assert_eq!(d.rshift_cya_rb, 0x3);
    assert!(d.rshift_cya_stuck);
    assert!(d.rshift_trigger_attempted);
    assert_eq!(d.rshift_trigger_write, 0x3);
    assert_eq!(d.rshift_polls, 500);
    assert!(!d.rshift_saw_not_done);
    assert_eq!(d.rshift_rail_restored, 0x2);
    assert_eq!(d.rshift_cya_restored, 0x1);
    assert!(d.restored_ok);

    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    let allowed = [
        cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN,
        cf::ADA_FUSE_OPT_DEBUG_SW_OVR_EN,
        cf::ADA_FUSE_DEBUGCTRL,
        cf::ADA_FUSE_ADDR,
        cf::ADA_FUSE_CTRL,
        cf::GA10X_FUSE_RESHIFT_GPC_CTRL_CYA,
        cf::GA10X_FUSE_RESHIFT_GPC_RAIL,
    ];
    assert!(
        hw.writes.iter().all(|&(off, _)| allowed.contains(&off)),
        "unexpected register write in RO probe"
    );
}

#[test]
fn tpc_edit_ga102_toctou_probe_tries_target_writes_during_resense_and_detects_drop() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_FUSETIME_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, 1);
    hw.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
    let report = run_tpc_edit_ga102_toctou_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_toctou_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert_eq!(p.entry_rd2, 1);
    assert_eq!(p.rd2_write, cf::GA10X_TOCTOU_RD2);
    assert_eq!(p.rd2_rb, cf::GA10X_TOCTOU_RD2);
    assert_eq!(p.case_count, 13);
    assert!(!p.positive_seen);
    for i in 0..13 {
        let c = p.cases[i];
        assert!(c.triggered, "case {i}");
        assert!(!c.timed_out, "case {i}");
        assert_eq!(c.ctrl_after_trigger, 0x0005_0000, "case {i}");
        assert_eq!(c.dbg_rb, cf::GA10X_TOCTOU_TRIGGER, "case {i}");
        assert_eq!(c.states_mask, 0x1f0, "case {i}");
        assert!(c.polls >= 60, "case {i}");
        assert_eq!(c.ctrl_end, 0xe004_0000, "case {i}");
        assert_eq!(c.dsov_end, 1, "case {i}");
        assert_eq!(c.resense_end, 1, "case {i}");
        assert_eq!(c.opt0_end, 1, "case {i}");
        assert_eq!(c.opt1_end, 1, "case {i}");
        assert_eq!(c.stat0_end, 1, "case {i}");
        assert_eq!(c.stat1_end, 1, "case {i}");
        assert_eq!(c.crc_end, 0x4555, "case {i}");
        assert!(!c.saw_dsov_zero, "case {i}");
        assert!(!c.saw_resense_zero, "case {i}");
        assert!(!c.saw_opt0_zero, "case {i}");
        assert!(!c.saw_opt1_zero, "case {i}");
        assert!(!c.saw_stat0_zero, "case {i}");
        assert!(!c.saw_stat1_zero, "case {i}");
        assert!(!c.positive, "case {i}");
        let state_writes: u32 = c.state_write_counts.iter().sum();
        assert_eq!(state_writes, c.write_count, "case {i}");
    }
    assert!(!p.cases[0].wrote);
    assert_eq!(p.cases[0].injection_poll, 0);
    for i in 1..9 {
        assert!(p.cases[i].wrote, "case {i}");
        assert_eq!(p.cases[i].opt0_after_write, 1, "case {i}");
        assert_eq!(p.cases[i].opt1_after_write, 1, "case {i}");
    }
    assert_eq!(p.cases[1].injection_state, 5);
    assert_eq!(p.cases[1].injection_poll, 1);
    assert_eq!(p.cases[2].injection_state, 5);
    assert_eq!(p.cases[3].injection_state, 6);
    assert_eq!(p.cases[4].injection_state, 7);
    assert_eq!(p.cases[5].injection_state, 8);
    assert_eq!(p.cases[6].injection_state, 4);
    assert_eq!(p.cases[6].injection_poll, 48);
    assert_eq!(p.cases[7].injection_state, 4);
    assert_eq!(p.cases[7].injection_poll, 63);
    assert_eq!(p.cases[8].injection_state, 5);
    assert_eq!(p.cases[8].injection_poll, 1);
    assert!(p.cases[8].write_count > 1);
    assert!(p.cases[8].state_write_counts[4] > 0);

    // Gap-closing modes: immediate write before any FUSE_CTRL read, and three
    // every-poll hammer runs that must write in every observed state 4..8.
    assert!(p.cases[9].wrote);
    assert_eq!(p.cases[9].injection_poll, 0);
    assert_eq!(p.cases[9].injection_state, 5);
    assert_eq!(p.cases[9].write_count, 1);
    for i in 10..13 {
        let c = p.cases[i];
        assert!(c.triggered, "case {i}");
        assert!(c.wrote, "case {i}");
        assert_eq!(c.injection_state, 5, "case {i}");
        assert_eq!(c.injection_poll, 1, "case {i}");
        assert!(c.write_count > 10, "case {i}");
        for st in 4..=8 {
            assert!(c.state_write_counts[st] > 0, "case {i} state {st}");
        }
        assert_eq!(c.opt0_after_write, 1, "case {i}");
        assert_eq!(c.opt1_after_write, 1, "case {i}");
    }
    assert_eq!(p.debugctrl_restored, 0);
    assert_eq!(p.addr_restored, 0x23f);
    assert_eq!(p.rd2_restored, 1);
    assert_eq!(p.ctrl_final, 0xe004_0000);
    assert_eq!(p.crc_final, 0x4555);
    assert_eq!(p.dsov_final, 1);
    assert_eq!(p.resense_final, 1);
    assert_eq!(p.opt0_final, 1);
    assert_eq!(p.opt1_final, 1);
    assert_eq!(p.stat0_final, 1);
    assert_eq!(p.stat1_final, 1);
    assert!(p.restored_ok);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    let allowed = [
        cf::ADA_FUSE_DEBUGCTRL,
        cf::ADA_FUSE_ADDR,
        cf::ADA_FUSE_FUSETIME_RD2,
        cf::ADA_TPC_OPT_DISABLE_BASE,
        cf::ADA_TPC_OPT_DISABLE_BASE + 4,
    ];
    assert!(
        hw.writes.iter().all(|&(off, _)| allowed.contains(&off)),
        "unexpected register write in TOCTOU probe"
    );
}

#[test]
fn tpc_edit_ga102_toctou_probe_flags_and_preserves_accepted_target_write() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_FUSETIME_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, 1);
    hw.toctou_accept_targets = true;
    let report = run_tpc_edit_ga102_toctou_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_toctou_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert!(p.positive_seen);
    assert_eq!(p.case_count, 2);
    assert!(!p.cases[0].positive);
    assert!(!p.cases[0].wrote);
    let c = p.cases[1];
    assert_eq!(c.mode, 1);
    assert!(c.triggered);
    assert!(c.wrote);
    assert_eq!(c.injection_state, 5);
    assert_eq!(c.injection_poll, 1);
    assert_eq!(c.opt0_after_write, 0);
    assert_eq!(c.opt1_after_write, 0);
    assert!(c.saw_opt0_zero);
    assert!(c.saw_opt1_zero);
    assert_eq!(c.opt0_end, 0);
    assert_eq!(c.opt1_end, 0);
    assert_eq!(c.stat0_end, 0);
    assert_eq!(c.stat1_end, 0);
    assert!(c.positive);
    assert_eq!(p.opt0_final, 0);
    assert_eq!(p.opt1_final, 0);
    assert_eq!(p.stat0_final, 0);
    assert_eq!(p.stat1_final, 0);
    assert_eq!(p.dsov_final, 1);
    assert!(p.restored_ok);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_p2t_probe_pulses_then_target_writes_and_restores() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_FUSEWDATA_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, 1);
    hw.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
    let report = run_tpc_edit_ga102_p2t_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_p2t_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert_eq!(p.entry_rd2, 1);
    assert_eq!(p.rd2_write, cf::GA10X_TOCTOU_RD2);
    assert_eq!(p.rd2_rb, cf::GA10X_TOCTOU_RD2);
    assert_eq!(p.case_count, 8);
    assert!(!p.positive_seen);
    for i in 0..8 {
        let c = p.cases[i];
        assert!(c.triggered, "case {i}");
        assert!(c.wrote_target, "case {i}");
        assert_eq!(c.opt0_after_write, 1, "case {i}");
        assert_eq!(c.opt1_after_write, 1, "case {i}");
        assert_eq!(c.dsov_after, 1, "case {i}");
        assert_eq!(c.resense_after, 1, "case {i}");
        assert_eq!(c.stat0_after, 1, "case {i}");
        assert_eq!(c.stat1_after, 1, "case {i}");
        assert_eq!(c.opt0_end, 1, "case {i}");
        assert_eq!(c.opt1_end, 1, "case {i}");
        assert_eq!(c.stat0_end, 1, "case {i}");
        assert_eq!(c.stat1_end, 1, "case {i}");
        assert_eq!(c.dsov_end, 1, "case {i}");
        assert_eq!(c.ctrl_end, 0xe004_0000, "case {i}");
        assert!(!c.positive, "case {i}");
    }
    let expected_pulses = [0u32, 1, 2, 3, 1, 3, 1, 3];
    let expected_en_sw0 = [false, false, false, false, true, true, false, false];
    let expected_mid = [false, false, false, false, false, false, true, true];
    for i in 0..8 {
        let c = p.cases[i];
        assert_eq!(c.pulse, expected_pulses[i], "case {i}");
        assert_eq!(c.en_sw_zero, expected_en_sw0[i], "case {i}");
        assert_eq!(c.mid_sense, expected_mid[i], "case {i}");
        if expected_pulses[i] != 0 {
            assert_eq!(c.pulse_rb, expected_pulses[i], "case {i}");
        } else {
            assert_eq!(c.pulse_rb, 0, "case {i}");
        }
        if expected_mid[i] {
            assert_eq!(c.ctrl_after_pulse, 0x0005_0000, "case {i}");
        } else {
            assert_eq!(c.ctrl_after_pulse, 0xe004_0000, "case {i}");
        }
    }
    assert_eq!(p.debugctrl_restored, 0);
    assert_eq!(p.addr_restored, 0x23f);
    assert_eq!(p.rd2_restored, 1);
    assert_eq!(p.en_sw_restored, 1);
    assert_eq!(p.priv2_restored, 0);
    assert_eq!(p.ctrl_final, 0xe004_0000);
    assert_eq!(p.dsov_final, 1);
    assert_eq!(p.resense_final, 1);
    assert_eq!(p.opt0_final, 1);
    assert_eq!(p.opt1_final, 1);
    assert_eq!(p.stat0_final, 1);
    assert_eq!(p.stat1_final, 1);
    assert!(p.restored_ok);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    let allowed = [
        cf::ADA_FUSE_DEBUGCTRL,
        cf::ADA_FUSE_ADDR,
        cf::ADA_FUSE_FUSETIME_RD2,
        cf::ADA_FUSE_PRIV2INTFC,
        cf::ADA_FUSE_EN_SW_OVERRIDE,
        cf::ADA_TPC_OPT_DISABLE_BASE,
        cf::ADA_TPC_OPT_DISABLE_BASE + 4,
    ];
    assert!(
        hw.writes.iter().all(|&(off, _)| allowed.contains(&off)),
        "unexpected register write in P2T probe"
    );
}

#[test]
fn tpc_edit_ga102_midcmd_probe_injects_only_commands_or_wdata_staging_and_restores() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_FUSEWDATA_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, 1);
    hw.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
    hw.mmio.insert(cf::SWIFF_CANARY_REG, 0xc0de_3001);
    let report = run_tpc_edit_ga102_midcmd_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_midcmd_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert_eq!(p.entry_rd2, 1);
    assert_eq!(p.rd2_write, cf::GA10X_TOCTOU_RD2);
    assert_eq!(p.rd2_rb, cf::GA10X_TOCTOU_RD2);
    assert_eq!(p.entry_canary, 0xc0de_3001);
    assert_eq!(p.entry_fuserdata, 0);
    assert_eq!(p.case_count, 6);
    assert!(!p.positive_seen);

    let expected_kinds = [1u32, 2, 3, 1, 2, 3];
    for i in 0..6 {
        let c = p.cases[i];
        assert!(c.triggered, "case {i}");
        assert!(c.injected, "case {i}");
        assert_eq!(c.kind, expected_kinds[i], "case {i}");
        assert_eq!(c.at_state7, i >= 3, "case {i}");
        if i < 3 {
            assert_eq!(c.inject_state, 5, "case {i}");
            assert_eq!(c.inject_poll, 1, "case {i}");
        } else {
            assert_eq!(c.inject_state, 7, "case {i}");
            assert_eq!(c.inject_poll, 24, "case {i}");
        }
        assert_eq!(c.states_mask & 0x1f0, 0x1f0, "case {i}");
        assert_eq!(c.dsov_end, 1, "case {i}");
        assert_eq!(c.resense_end, 1, "case {i}");
        assert_eq!(c.opt0_end, 1, "case {i}");
        assert_eq!(c.opt1_end, 1, "case {i}");
        assert_eq!(c.stat0_end, 1, "case {i}");
        assert_eq!(c.stat1_end, 1, "case {i}");
        assert_eq!(c.ctrl_end, 0xe004_0000, "case {i}");
        assert_eq!(c.canary_end, 0xc0de_3001, "case {i}");
        // CMD_READ fills FUSERDATA with the fake row value and it persists
        // across later cases; later reads of FUSERDATA therefore stay non-zero.
        assert_eq!(c.fuserdata_end, 0x1234_5678, "case {i}");
        if c.kind == 1 {
            assert_eq!(c.fuserdata_after_inject, 0x1234_5678, "case {i}");
        }
        assert!(!c.saw_dsov_zero, "case {i}");
        assert!(!c.saw_opt_zero, "case {i}");
        assert!(!c.saw_stat_zero, "case {i}");
        assert!(!c.saw_canary_changed, "case {i}");
        assert!(!c.timed_out, "case {i}");
        assert!(!c.positive, "case {i}");
        if c.kind == 3 {
            assert_eq!(c.wdata_end, cf::SWIFF_STAGEA_CANARY_OP, "case {i}");
        } else {
            assert_eq!(c.wdata_end, 0, "case {i}");
        }
    }

    assert_eq!(p.debugctrl_restored, 0);
    assert_eq!(p.addr_restored, 0x23f);
    assert_eq!(p.rd2_restored, 1);
    assert_eq!(p.ctrl_final, 0xe004_0000);
    assert_eq!(p.dsov_final, 1);
    assert_eq!(p.resense_final, 1);
    assert_eq!(p.opt0_final, 1);
    assert_eq!(p.opt1_final, 1);
    assert_eq!(p.stat0_final, 1);
    assert_eq!(p.stat1_final, 1);
    assert_eq!(p.fuserdata_final, 0x1234_5678);
    assert_eq!(p.canary_final, 0xc0de_3001);
    assert_eq!(p.wdata_final, 0);
    assert!(p.restored_ok);

    // FUSEWDATA staging is allowed but no CMD_WRITE or target write may occur.
    assert!(hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    let allowed = [
        cf::ADA_FUSE_DEBUGCTRL,
        cf::ADA_FUSE_ADDR,
        cf::ADA_FUSE_FUSETIME_RD2,
        cf::ADA_FUSE_WDATA,
        cf::ADA_FUSE_CTRL,
    ];
    assert!(
        hw.writes.iter().all(|&(off, _)| allowed.contains(&off)),
        "unexpected register write in mid-sense command probe"
    );
    assert!(
        hw.writes.iter().all(|&(off, value)| {
            off != cf::ADA_FUSE_CTRL
                || value == cf::ADA_FUSE_CMD_READ
                || value == cf::FUSE_CTRL_CMD_SENSE_CTRL
                || value == 0
        }),
        "only CMD_READ, CMD_SENSE_CTRL, or drain-to-idle writes are permitted"
    );
}

#[test]
fn tpc_edit_ga102_r21_probe_steps_a_to_e_and_restores() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_RECONFIG_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::GA10X_FUSE_FUSETIME_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::GA10X_FUSE_CLAMP_EN_RESET_CONTROL_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD1, 0x0001_0101);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, 1);
    hw.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
    hw.mmio.insert(cf::GA10X_FUSE_OPT_IST_DISABLE_DEBUG_FEATURES, 1);
    hw.mmio.insert(cf::GA10X_FUSE_OPT_IST_DISABLE, 1);
    hw.mmio.insert(cf::GA10X_FUSE_OPT_IST_PRI_FILLER_WR_SECURE, 1);
    hw.mmio.insert(cf::GA10X_FUSE_DISABLE_EXTEND_OPT_TPC_GPC0, 0);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR, 0);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR_SCPM_CTRL, 0x3000_0711);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR_SCPM_MON, 0);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR_POD_CTRL, 0);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR_POD_MON, 0x0402_ab21);

    let report = run_tpc_edit_ga102_r21_probe(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_r21_probe;
    assert!(p.ran);
    assert!(p.gate_ready);
    assert_eq!(p.resense_case_count, 3);
    assert_eq!(p.d1_rd1_rb, 0x0001_0001);
    assert_eq!(p.d1_row127_ok, [true, true, true]);
    assert_eq!(p.d2_rd2_rb, cf::GA10X_TOCTOU_RD2);
    assert!(p.s7_injected);
    assert_eq!(p.s7_attempts, 1);
    assert!(p.scpm_ran);
    assert_eq!(p.scpm_after_clr, 0x3000_0710);
    assert_eq!(p.scpm_restored, 0x3000_0711);
    assert_eq!(p.dis_ext0_before, 0);
    assert_eq!(p.dis_ext0_wr1_rb, 1);
    assert_eq!(p.dis_ext0_restored, 0);
    assert_eq!(p.debugctrl_restored, 0);
    assert_eq!(p.addr_restored, 0x23f);
    assert_eq!(p.rd1_restored, 0x0001_0101);
    assert_eq!(p.rd2_restored, 1);
    assert_eq!(p.ctrl_final, 0xe004_0000);
    assert_eq!(p.dsov_final, 1);
    assert_eq!(p.opt0_final, 1);
    assert_eq!(p.opt1_final, 1);
    assert!(!p.positive_seen);
    assert!(p.restored_ok);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    assert!(
        !hw.writes
            .iter()
            .any(|&(off, _)| off == cf::GA10X_FUSE_SECURITY_MONITOR_POD_CTRL
                || off == cf::GA10X_FUSE_CLAMP_EN_RESET_CONTROL),
        "Steps A..E must never write POD_CTRL or CLAMP_EN_RESET_CONTROL"
    );
    assert!(
        hw.writes.iter().all(|&(off, val)| {
            off != cf::GA10X_FUSE_SECURITY_MONITOR_SCPM_CTRL || (val & (1u32 << 31)) == 0
        }),
        "SCPM_CTRL bit 31 (FAULT_OVERRIDE_VALUE) must never be set"
    );
}

#[test]
fn tpc_edit_ga102_r21_clamp_step_toggles_and_restores() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::GA10X_FUSE_CLAMP_EN_RESET_CONTROL_PLM, 0xffff_ffff);
    hw.mmio.insert(cf::GA10X_FUSE_CLAMP_EN_RESET_CONTROL, 1);
    hw.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR, 0);

    let c = cf::run_ga10x_r21_clamp_step(&mut hw);
    assert!(c.ran);
    assert_eq!(c.clamp_before, 1);
    assert_eq!(c.clamp_after_wr0, 0);
    assert!(c.target_attempted);
    assert_eq!(c.opt0_wr0_rb, 1);
    assert_eq!(c.opt1_wr0_rb, 1);
    assert_eq!(c.clamp_restored, 1);
    assert_eq!(c.ctrl_final, 0xe004_0000);
    assert_eq!(c.dsov_final, 1);
    assert!(!c.positive);
    assert!(c.restored_ok);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    let allowed = [
        cf::GA10X_FUSE_CLAMP_EN_RESET_CONTROL,
        cf::ADA_TPC_OPT_DISABLE_BASE,
        cf::ADA_TPC_OPT_DISABLE_BASE + 4,
    ];
    assert!(
        hw.writes.iter().all(|&(off, _)| allowed.contains(&off)),
        "unexpected register write in Step F clamp step"
    );
}

#[test]
fn tpc_edit_ga102_r22_recon_reads_all_blocks_and_bitbangs_pmbus_ro() {
    struct FakeI2c2Host {
        inner: FakeGa102TpcEdit,
        prev_scl: bool,
        prev_sda: bool,
        scl_out: bool,
        sda_out: bool,
        ovr_en: bool,
        slave_sda_low: bool,
        active: bool,
        phase: u8, // 0=addr, 1=cmd_or_write, 2=read_tx
        bit_idx: u8,
        shift_in: u8,
        addr7: u8,
        cmd: u8,
        tx_bytes: [u8; 2],
        tx_len: usize,
        tx_pos: usize,
        tx_byte: u8,
        ack_phase: bool,
        saw_write_payload: bool,
    }
    impl FakeI2c2Host {
        fn new() -> Self {
            let mut inner = FakeGa102TpcEdit::new(false, false, false);
            inner.mmio.insert(cf::GA10X_PMGR_I2C2_PLM, 0xffff_ffff);
            inner.mmio.insert(cf::GA10X_PMGR_SPI_PLM, 0xffff_ffcf);
            inner.mmio.insert(cf::GA10X_PMGR_I2C2_BASE, 0x0000_0000);
            inner.mmio.insert(cf::GA10X_PMGR_I2C2_BASE + 4, 0x0000_0020);
            inner.mmio.insert(cf::GA10X_PMGR_I2C2_BASE + 8, 0x010a_011d);
            inner.mmio.insert(cf::GA10X_PMGR_I2C2_OVERRIDE, 0x0000_0033);
            inner.mmio.insert(cf::GA10X_PJTAG_BASE, 0xbadf_1100);
            inner.mmio.insert(cf::GA10X_PJTAG_BASE + 0x40, 0xffff_ff8f);
            inner.mmio.insert(0x0011_8f78, 0xffff_ffff);
            inner.mmio.insert(0x0011_8f00, 0x0f78_0400);
            inner.mmio.insert(cf::GA10X_R22_CLK_FUSE_ADDRS[0], 1);
            inner.mmio.insert(cf::GA10X_R22_CLK_FUSE_ADDRS[2], 1);
            inner.mmio.insert(cf::GA10X_THERM_VID0_PLM, 0x0000_008f);
            Self {
                inner,
                prev_scl: true,
                prev_sda: true,
                scl_out: true,
                sda_out: true,
                ovr_en: false,
                slave_sda_low: false,
                active: false,
                phase: 0,
                bit_idx: 0,
                shift_in: 0,
                addr7: 0,
                cmd: 0,
                tx_bytes: [0; 2],
                tx_len: 0,
                tx_pos: 0,
                tx_byte: 0,
                ack_phase: false,
                saw_write_payload: false,
            }
        }
        fn load_mp2888a_reg(&mut self, cmd: u8) {
            let (val, len) = match cmd {
                0x78 => (0x0000u16, 1),
                0x79 => (0x0000u16, 2),
                0x01 => (0x0080u16, 1),
                0x13 => (0x0000u16, 1),
                0x20 => (0x0000u16, 1),
                0x21 => (0x01a0u16, 2),
                0x1f => (0x0080u16, 2),
                0x24 => (0x0240u16, 2),
                0x8b => (0x0152u16, 2),
                0x9b => (0x1234u16, 2),
                0xbb => (0x0190u16, 2),
                0xe1 => (0x000au16, 2), // bit4=0 => PWM-VID mode
                0xe2 => (0x0042u16, 2),
                _ => (0xffffu16, 2),
            };
            let le = val.to_le_bytes();
            self.tx_bytes = le;
            self.tx_len = len;
            self.tx_pos = 0;
            self.tx_byte = self.tx_bytes[0];
        }
        fn step_bus(&mut self, val: u32) {
            self.ovr_en = (val & 4) != 0;
            if !self.ovr_en {
                self.scl_out = true;
                self.sda_out = true;
                self.slave_sda_low = false;
                self.active = false;
                self.prev_scl = true;
                self.prev_sda = true;
                return;
            }
            let scl = (val & 1) != 0;
            let sda = (val & 2) != 0;
            // Detect START (SDA high->low while SCL high)
            if self.prev_scl && scl && self.prev_sda && !sda {
                self.active = true;
                self.phase = 0;
                self.bit_idx = 0;
                self.shift_in = 0;
                self.ack_phase = false;
                self.slave_sda_low = false;
            } else if self.prev_scl && scl && !self.prev_sda && sda {
                // STOP (SDA low->high while SCL high)
                self.active = false;
                self.slave_sda_low = false;
                self.ack_phase = false;
            } else if self.active {
                // Rising edge of SCL: sample master data / master ACK
                if !self.prev_scl && scl {
                    if self.phase == 2 {
                        if self.ack_phase {
                            // Master ACK (sda==0) -> next byte; NACK -> idle
                            if !sda && self.tx_pos + 1 < self.tx_len {
                                self.tx_pos += 1;
                                self.tx_byte = self.tx_bytes[self.tx_pos];
                            } else {
                                self.active = false;
                            }
                        }
                    } else if !self.ack_phase {
                        self.shift_in = (self.shift_in << 1) | if sda { 1 } else { 0 };
                        self.bit_idx += 1;
                    }
                }
                // Falling edge of SCL: update slave SDA drive
                if self.prev_scl && !scl {
                    if self.phase == 2 {
                        if self.ack_phase {
                            self.ack_phase = false;
                            self.bit_idx = 0;
                            if self.active {
                                self.slave_sda_low = (self.tx_byte & 0x80) == 0;
                            } else {
                                self.slave_sda_low = false;
                            }
                        } else {
                            self.bit_idx += 1;
                            if self.bit_idx < 8 {
                                self.slave_sda_low =
                                    ((self.tx_byte >> (7 - self.bit_idx)) & 1) == 0;
                            } else {
                                // Release SDA for master ACK/NACK
                                self.slave_sda_low = false;
                                self.ack_phase = true;
                            }
                        }
                    } else if self.ack_phase {
                        self.ack_phase = false;
                        self.slave_sda_low = false;
                        self.bit_idx = 0;
                        if self.phase == 0 {
                            let is_read = (self.shift_in & 1) != 0;
                            self.addr7 = self.shift_in >> 1;
                            if is_read && (self.addr7 == 0x20 || self.addr7 == 0x40) {
                                self.phase = 2;
                                self.load_mp2888a_reg(self.cmd);
                                self.slave_sda_low = (self.tx_byte & 0x80) == 0;
                            } else if !is_read && self.addr7 == 0x20 {
                                self.phase = 1;
                            } else {
                                self.active = false;
                            }
                        } else if self.phase == 1 {
                            self.cmd = self.shift_in;
                            // Any second data byte after cmd would be a VRM write!
                            self.phase = 3;
                        } else if self.phase == 3 {
                            self.saw_write_payload = true;
                        }
                        self.shift_in = 0;
                    } else if self.bit_idx == 8 {
                        self.ack_phase = true;
                        let ack = if self.phase == 0 {
                            let a = self.shift_in >> 1;
                            a == 0x20 || a == 0x40
                        } else {
                            self.addr7 == 0x20
                        };
                        self.slave_sda_low = ack;
                    }
                }
            }
            self.scl_out = scl;
            self.sda_out = sda;
            self.prev_scl = scl;
            self.prev_sda = sda;
        }
    }
    impl cf::MmioIo for FakeI2c2Host {
        fn read32(&mut self, offset: u32) -> u32 {
            if offset == cf::GA10X_PMGR_I2C2_OVERRIDE {
                let scl_in = if self.scl_out { 0x10 } else { 0 };
                let sda_in = if self.sda_out && !self.slave_sda_low {
                    0x20
                } else {
                    0
                };
                let low = (if self.ovr_en { 4 } else { 0 })
                    | (if self.sda_out { 2 } else { 0 })
                    | (if self.scl_out { 1 } else { 0 });
                return low | scl_in | sda_in;
            }
            self.inner.read(offset)
        }
        fn write32(&mut self, offset: u32, value: u32) {
            if offset == cf::GA10X_PMGR_I2C2_OVERRIDE {
                self.inner.writes.push((offset, value));
                self.step_bus(value);
                return;
            }
            self.inner.write(offset, value);
        }
    }
    impl cf::CmpIo for FakeI2c2Host {
        fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
            u32::MAX
        }
        fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
            false
        }
        fn delay_us(&mut self, _microseconds: u32) {}
    }

    let mut hw = FakeI2c2Host::new();
    let report = run_tpc_edit_ga102_r22_recon(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_r22_recon;
    assert!(p.ran);
    assert_eq!(p.clk_fuses[0], 1);
    assert_eq!(p.clk_fuses[2], 1);
    assert_eq!(p.pjtag_words[0], 0xbadf_1100);
    assert_eq!(p.pjtag_words[16], 0xffff_ff8f);
    assert_eq!(p.sci_plm_f78, 0xffff_ffff);
    assert!(p.i2c_scan_ran);
    assert!(p.i2c_bus_controllable);
    assert_eq!(p.i2c_acked_count, 2);
    assert_eq!(p.i2c_acked_addrs[0], 0x20);
    assert_eq!(p.i2c_acked_addrs[1], 0x40);
    assert_eq!(p.pmbus_count, 1);
    let s = p.pmbus[0];
    assert_eq!(s.addr7, 0x20);
    assert_eq!(s.ok_mask, 0x1fff);
    assert_eq!(s.operation, 0x80);
    assert_eq!(s.write_protect, 0x00);
    assert_eq!(s.vout_command, 0x01a0);
    assert_eq!(s.vout_min, 0x0080);
    assert_eq!(s.vout_max, 0x0240);
    assert_eq!(s.read_vout, 0x0152);
    assert_eq!(s.mfr_revision, 0x1234);
    assert_eq!(s.mfr_vboot, 0x0190);
    assert_eq!(s.mfr_vr_cfg1, 0x000a);
    assert_eq!(s.mfr_vr_cfg2, 0x0042);
    assert_eq!(p.i2c_ovr_restored & 0x07, 0x03);
    assert!(p.restored_ok);
    assert!(!hw.saw_write_payload, "ZERO PMBus data writes permitted!");
    assert!(!hw.inner.wrote_wdata);
    assert!(!hw.inner.wrote_cmd_write);
    assert!(
        hw.inner
            .writes
            .iter()
            .all(|&(off, _)| off == cf::GA10X_PMGR_I2C2_OVERRIDE),
        "Round-22 recon must write ONLY PMGR_I2C2_OVERRIDE"
    );
}

#[test]
fn tpc_edit_ga102_r23_vrmwr_tests_pwmvid_shadow_write_and_refuses_pmbus_mode() {
    struct FakeR23I2cHost {
        inner: FakeGa102TpcEdit,
        prev_scl: bool,
        prev_sda: bool,
        scl_out: bool,
        sda_out: bool,
        ovr_en: bool,
        slave_sda_low: bool,
        active: bool,
        phase: u8, // 0=addr, 1=cmd, 2=read_tx, 3=wr_lo, 4=wr_hi
        bit_idx: u8,
        shift_in: u8,
        addr7: u8,
        cmd: u8,
        wr_lo: u8,
        tx_bytes: [u8; 2],
        tx_len: usize,
        tx_pos: usize,
        tx_byte: u8,
        ack_phase: bool,
        cfg1_25: u16,
        cfg1_27: u16,
        vcmd_25: u16,
        vcmd_27: u16,
        forbidden_writes: Vec<(u8, u8)>,
    }
    impl FakeR23I2cHost {
        fn new(cfg1_25: u16, cfg1_27: u16) -> Self {
            let mut inner = FakeGa102TpcEdit::new(false, false, false);
            inner.mmio.insert(cf::GA10X_PMGR_I2C2_PLM, 0xffff_ffff);
            inner.mmio.insert(cf::GA10X_PMGR_I2C2_OVERRIDE, 0x0000_0033);
            Self {
                inner,
                prev_scl: true,
                prev_sda: true,
                scl_out: true,
                sda_out: true,
                ovr_en: false,
                slave_sda_low: false,
                active: false,
                phase: 0,
                bit_idx: 0,
                shift_in: 0,
                addr7: 0,
                cmd: 0,
                wr_lo: 0,
                tx_bytes: [0; 2],
                tx_len: 0,
                tx_pos: 0,
                tx_byte: 0,
                ack_phase: false,
                cfg1_25,
                cfg1_27,
                vcmd_25: 0x007e,
                vcmd_27: 0x007e,
                forbidden_writes: Vec::new(),
            }
        }
        fn load_reg(&mut self, addr7: u8, cmd: u8) {
            let (val, len) = match (addr7, cmd) {
                (0x25, 0xe1) => (self.cfg1_25, 2),
                (0x27, 0xe1) => (self.cfg1_27, 2),
                (0x25, 0x21) => (self.vcmd_25, 2),
                (0x27, 0x21) => (self.vcmd_27, 2),
                (_, 0x8b) => (0x02efu16, 2),
                (_, 0x13) => (0x0063u16, 1),
                (_, 0x40) => (0x00f0u16, 2),
                (_, 0x44) => (0x0028u16, 2),
                (_, 0x45) => (0x0080u16, 1),
                (_, 0x79) => (0x2c02u16, 2),
                _ => (0xffffu16, 2),
            };
            self.tx_bytes = val.to_le_bytes();
            self.tx_len = len;
            self.tx_pos = 0;
            self.tx_byte = self.tx_bytes[0];
        }
        fn step_bus(&mut self, val: u32) {
            self.ovr_en = (val & 4) != 0;
            if !self.ovr_en {
                self.scl_out = true;
                self.sda_out = true;
                self.slave_sda_low = false;
                self.active = false;
                self.prev_scl = true;
                self.prev_sda = true;
                return;
            }
            let scl = (val & 1) != 0;
            let sda = (val & 2) != 0;
            if self.prev_scl && scl && self.prev_sda && !sda {
                self.active = true;
                self.phase = 0;
                self.bit_idx = 0;
                self.shift_in = 0;
                self.ack_phase = false;
                self.slave_sda_low = false;
            } else if self.prev_scl && scl && !self.prev_sda && sda {
                self.active = false;
                self.slave_sda_low = false;
                self.ack_phase = false;
            } else if self.active {
                if !self.prev_scl && scl {
                    if self.phase == 2 {
                        if self.ack_phase {
                            if !sda && self.tx_pos + 1 < self.tx_len {
                                self.tx_pos += 1;
                                self.tx_byte = self.tx_bytes[self.tx_pos];
                            } else {
                                self.active = false;
                            }
                        }
                    } else if !self.ack_phase {
                        self.shift_in = (self.shift_in << 1) | if sda { 1 } else { 0 };
                        self.bit_idx += 1;
                    }
                }
                if self.prev_scl && !scl {
                    if self.phase == 2 {
                        if self.ack_phase {
                            self.ack_phase = false;
                            self.bit_idx = 0;
                            self.slave_sda_low = self.active && (self.tx_byte & 0x80) == 0;
                        } else {
                            self.bit_idx += 1;
                            if self.bit_idx < 8 {
                                self.slave_sda_low =
                                    ((self.tx_byte >> (7 - self.bit_idx)) & 1) == 0;
                            } else {
                                self.slave_sda_low = false;
                                self.ack_phase = true;
                            }
                        }
                    } else if self.ack_phase {
                        self.ack_phase = false;
                        self.slave_sda_low = false;
                        self.bit_idx = 0;
                        match self.phase {
                            0 => {
                                let is_read = (self.shift_in & 1) != 0;
                                self.addr7 = self.shift_in >> 1;
                                if is_read && (self.addr7 == 0x25 || self.addr7 == 0x27) {
                                    self.phase = 2;
                                    self.load_reg(self.addr7, self.cmd);
                                    self.slave_sda_low = (self.tx_byte & 0x80) == 0;
                                } else if !is_read && (self.addr7 == 0x25 || self.addr7 == 0x27) {
                                    self.phase = 1;
                                } else {
                                    self.active = false;
                                }
                            }
                            1 => {
                                self.cmd = self.shift_in;
                                self.phase = 3;
                            }
                            3 => {
                                self.wr_lo = self.shift_in;
                                self.phase = 4;
                            }
                            4 => {
                                let word = u16::from_le_bytes([self.wr_lo, self.shift_in]);
                                if self.cmd == 0x21 && self.addr7 == 0x25 {
                                    self.vcmd_25 = word;
                                } else if self.cmd == 0x21 && self.addr7 == 0x27 {
                                    self.vcmd_27 = word;
                                } else {
                                    self.forbidden_writes.push((self.addr7, self.cmd));
                                }
                                self.active = false;
                            }
                            _ => self.active = false,
                        }
                        self.shift_in = 0;
                    } else if self.bit_idx == 8 {
                        self.ack_phase = true;
                        let ack = if self.phase == 0 {
                            let a = self.shift_in >> 1;
                            a == 0x25 || a == 0x27
                        } else {
                            self.addr7 == 0x25 || self.addr7 == 0x27
                        };
                        self.slave_sda_low = ack;
                    }
                }
            }
            self.scl_out = scl;
            self.sda_out = sda;
            self.prev_scl = scl;
            self.prev_sda = sda;
        }
    }
    impl cf::MmioIo for FakeR23I2cHost {
        fn read32(&mut self, offset: u32) -> u32 {
            if offset == cf::GA10X_PMGR_I2C2_OVERRIDE {
                let scl_in = if self.scl_out { 0x10 } else { 0 };
                let sda_in = if self.sda_out && !self.slave_sda_low {
                    0x20
                } else {
                    0
                };
                let low = (if self.ovr_en { 4 } else { 0 })
                    | (if self.sda_out { 2 } else { 0 })
                    | (if self.scl_out { 1 } else { 0 });
                return low | scl_in | sda_in;
            }
            self.inner.read(offset)
        }
        fn write32(&mut self, offset: u32, value: u32) {
            if offset == cf::GA10X_PMGR_I2C2_OVERRIDE {
                self.inner.writes.push((offset, value));
                self.step_bus(value);
                return;
            }
            self.inner.write(offset, value);
        }
    }
    impl cf::CmpIo for FakeR23I2cHost {
        fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
            u32::MAX
        }
        fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
            false
        }
        fn delay_us(&mut self, _microseconds: u32) {}
    }

    // 1) Normal PWM-VID mode on 0x25 (0xc2ea) and 0x27 (0xc2e6): both latch & restore 0x21.
    let mut hw = FakeR23I2cHost::new(0xc2ea, 0xc2e6);
    let report = run_tpc_edit_ga102_r23_vrmwr(&mut hw);
    assert_eq!(report.result, Ok(()));
    let p = report.ga10x_r23_vrmwr;
    assert!(p.ran);
    assert!(p.controllable);
    assert!(p.restored_ok);
    for (idx, addr) in [(0, 0x25u8), (1, 0x27u8)] {
        let s = p.slots[idx];
        assert_eq!(s.addr7, addr);
        assert!(s.pre_ok);
        assert!(!s.pmbus_mode_before);
        assert!(s.write_attempted);
        assert!(s.write_acked);
        assert_eq!(s.vcmd_before, 0x007e);
        assert_eq!(s.vcmd_test, 0x007c);
        assert_eq!(s.vcmd_after_wr, 0x007c);
        assert!(s.write_latched);
        assert!(s.restore_acked);
        assert_eq!(s.vcmd_restored, 0x007e);
        assert_eq!(s.rvout_before, 0x02ef);
        assert_eq!(s.rvout_after_wr, 0x02ef);
        assert_eq!(s.rvout_restored, 0x02ef);
        assert!(s.slot_restored_ok);
    }
    assert!(hw.forbidden_writes.is_empty());
    assert!(
        hw.inner
            .writes
            .iter()
            .all(|&(off, _)| off == cf::GA10X_PMGR_I2C2_OVERRIDE),
        "Round-23 must write ONLY PMGR_I2C2_OVERRIDE"
    );

    // 2) Safety gate: if bit 4 (PMBus mode) is set on 0x25, refuse write!
    let mut hw2 = FakeR23I2cHost::new(0xc2fa, 0xc2e6);
    let report2 = run_tpc_edit_ga102_r23_vrmwr(&mut hw2);
    assert_eq!(report2.result, Ok(()));
    assert!(!report2.ga10x_r23_vrmwr.slots[0].write_attempted);
    assert!(report2.ga10x_r23_vrmwr.slots[1].write_attempted);
}

#[test]
fn tpc_edit_ga102_layout_and_payload_direct_target_noop() {
    let layout = cf::tpc_die_layout(0xb720_00a1).expect("GA102");
    assert_eq!(layout.name, "GA102");
    assert_eq!(layout.die_id, 0xb72);
    assert_eq!(layout.gpcs, 7);
    assert_eq!(layout.tpcs_per_gpc, 6);
    assert_eq!(layout.full_tpcs(), 42);
    assert_eq!(layout.full_sms(), 84);
    assert_eq!(
        cf::tpc_edit_regs_for(layout, 6),
        (
            0x0082_0778,
            cf::GA10X_TPC_DEFECTIVE[6],
            cf::GA10X_TPC_DISABLE_CP[6],
            0x0082_0850,
            0x0082_0c50,
        )
    );

    // Payload's heavy-secure GPC0.TPC0 write already landed: OPT GPC0=0 and
    // the effective STATUS shows 41 active TPCs; the host stage verifies
    // without issuing any write/sense.
    let mut hw = FakeGa102TpcEdit::new(true, false, false);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.die_name, "GA102");
    assert_eq!(report.gpcs, 7);
    assert_eq!(report.width, 6);
    assert_eq!(report.status_before, [0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.opt_before, [0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.resolved_unlock, [1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_before, 41);
    assert_eq!(report.active_tpcs_after, 41);
    assert_eq!(report.ada_resense_disable, 1);
    assert!(!report.changed);
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_resense_blocked_when_payload_clear_rejected() {
    // Payload's 0x821058=0 was rejected (still 1): an explicit unlock must
    // stop at the readback gate with zero writes (no DEBUGCTRL/FUSE_CTRL,
    // no target writes).
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseBlocked));
    assert_eq!(report.status_before, [1, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.ada_resense_disable, 1);
    assert_eq!(report.active_tpcs_before, 40);
    assert_eq!(report.active_tpcs_after, 40);
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_resense_clears_dsov_then_unlocks_gpc0_tpc0() {
    // Payload cleared 0x821058 to 0 and left GPC0.TPC0 disabled; the host
    // Row-0/1 sense works, DSOV clears, and the target write lands.
    let mut hw = FakeGa102TpcEdit::new(false, true, true);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.die_name, "GA102");
    assert_eq!(report.resolved_unlock, [1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_before, [1, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_after, [0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.opt_before, [1, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.opt_after, [0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.active_tpcs_before, 40);
    assert_eq!(report.active_tpcs_after, 41);
    assert_eq!(report.active_sms_before, 80);
    assert_eq!(report.active_sms_after, 82);
    assert!(report.changed);
    assert!(report.target_changed);
    assert!(report.en_sw_forced);
    assert_eq!(report.en_sw, 1);
    assert_eq!(report.dis_sw_override, 0);
    assert_eq!(report.ada_resense_disable, 0);
    assert_eq!(report.fuse_ctrl_sense_polls, 8);
    assert!(report.fuse_ctrl_sense_saw_nonidle);
    assert!(report.shadows_changed_by_sense >= 2);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_PRIV_SEC_EN), Some(&1));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_GSP_DEBUG_DIS), Some(&1));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_OPT_DISABLE_BASE), Some(&0));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    assert!(hw
        .writes
        .iter()
        .any(|&(a, v)| a == cf::ADA_TPC_OPT_DISABLE_BASE && v == 0));
    assert!(hw
        .writes
        .iter()
        .any(|&(a, _)| a == cf::ADA_FUSE_DEBUGCTRL));
    assert!(hw
        .writes
        .iter()
        .any(|&(a, v)| a == cf::ADA_FUSE_CTRL && v == cf::FUSE_CTRL_CMD_SENSE_CTRL));
}

#[test]
fn tpc_edit_ga102_resense_unlocks_both_opt_cuts_with_whole_gpc4_cut() {
    // Matches both known RTX 3080/3080 Ti GA102 field states:
    // STATUS/OPT = [1,1,0,0,0x3f,0,0] (GPC0.TPC0 + GPC1.TPC0 OPT cuts and
    // whole-GPC4 disable). Resense clears DSOV, so both selected cuts unlock:
    // 34 -> 36 TPC / 68 -> 72 SM; GPC4's 6 disabled TPCs stay untouched.
    let mut hw = FakeGa102TpcEdit::new(false, true, true);
    let (opt4, _def4, _cp4, ctrl4, status4) = cf::tpc_edit_regs_for(hw.layout, 4);
    hw.mmio.insert(opt4, 0x3f);
    hw.mmio.insert(ctrl4, 0);
    hw.mmio.insert(status4, 0x3f);
    hw.mmio.insert(cf::ADA_FUSE_STATUS_OPT_GPC, 1 << 4);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0,GPC1.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.resolved_unlock, [1, 1, 0, 0, 0, 0, 0]);
    assert_eq!(report.status_before, [1, 1, 0, 0, 0x3f, 0, 0]);
    assert_eq!(report.status_after, [0, 0, 0, 0, 0x3f, 0, 0]);
    assert_eq!(report.opt_before, [1, 1, 0, 0, 0x3f, 0, 0]);
    assert_eq!(report.opt_after, [0, 0, 0, 0, 0x3f, 0, 0]);
    assert_eq!(report.active_tpcs_before, 34);
    assert_eq!(report.active_tpcs_after, 36);
    assert_eq!(report.active_sms_before, 68);
    assert_eq!(report.active_sms_after, 72);
    assert_eq!(report.stat_gpc_before, 1 << 4);
    assert_eq!(report.stat_gpc_after, 1 << 4);
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_OPT_DISABLE_BASE), Some(&0));
    assert_eq!(hw.mmio.get(&(cf::ADA_TPC_OPT_DISABLE_BASE + 4)), Some(&0));
    assert_eq!(hw.mmio.get(&opt4), Some(&0x3f));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_resense_noop_blocks_target_writes() {
    // 0x821058=0 but the host sense is a no-op (FUSE_CTRL stays IDLE, DSOV
    // stays 1): refuse before any target shadow write.
    let mut hw = FakeGa102TpcEdit::new(false, true, false);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseNoEffect));
    assert_eq!(report.dis_sw_override, 1);
    assert!(!report.fuse_ctrl_sense_saw_nonidle);
    assert_eq!(report.shadows_changed_by_sense, 0);
    assert_eq!(report.status_after, [1, 1, 0, 0, 0, 0, 0]);
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_OPT_DISABLE_BASE), Some(&1));
    assert!(hw
        .writes
        .iter()
        .all(|&(a, _)| a != cf::ADA_TPC_OPT_DISABLE_BASE
            && a != cf::ADA_TPC_CTRL_OPT_BASE));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_refuses_auto_and_closed_gate_zero_write() {
    let mut hw = FakeGa102TpcEdit::new(false, true, true);
    let cfg = cf::parse_tpc_edit_config(Some(b"all-off"), None).unwrap();
    let report = run_tpc_edit_ga102(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::UnlockUnsupported));
    assert!(hw.writes.is_empty());

    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    for gate in cf::GA10X_TPC_GATES {
        let mut hw = FakeGa102TpcEdit::new(false, true, true);
        hw.mmio.insert(gate.addr, 0xffff_ff8f);
        let report = run_tpc_edit_ga102(&mut hw, cfg);
        assert_eq!(
            report.result,
            Err(cf::TpcEditError::Preflight),
            "gate {} {:#x}",
            gate.name,
            gate.addr
        );
        assert!(hw.writes.is_empty(), "gate {} {:#x}", gate.name, gate.addr);
    }
}

#[test]
fn tpc_edit_ga102_sense_probe_runs_controller_probe_and_sense_noop_when_resense_locked() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseNoEffect));
    assert!(report.ada_probe.ran);
    assert_eq!(report.ada_probe.fuse_addr_before, 0x23f);
    assert_eq!(report.ada_probe.fuse_addr_restored, 0x23f);
    assert_eq!(report.ada_probe.read_data, 0x1234_5678);
    assert_eq!(report.ada_probe.zero_read_data, 0);
    assert_eq!(report.ada_probe.resense_disable, 1);
    assert_eq!(report.ada_probe.resense_write0_rb, 1);
    assert_eq!(report.dis_sw_override, 1);
    assert_eq!(report.shadows_changed_by_sense, 0);
    assert!(report.fuse_ctrl_sense_polls >= 6);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
    assert!(hw
        .writes
        .iter()
        .all(|&(a, _)| a != cf::ADA_TPC_OPT_DISABLE_BASE && a != cf::ADA_TPC_CTRL_OPT_BASE));
}

#[test]
fn tpc_edit_ga102_sense_probe_unlocks_when_sense_clears_dsov_despite_resense_bit() {
    let mut hw = FakeGa102TpcEdit::new(false, false, true);
    hw.sense_ignores_resense_bit = true;
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert!(report.ada_probe.ran);
    assert_eq!(report.active_tpcs_before, 40);
    assert_eq!(report.active_tpcs_after, 41);
    assert_eq!(report.active_sms_after, 82);
    assert_eq!(report.dis_sw_override, 0);
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_OPT_DISABLE_BASE), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_PRIV_SEC_EN), Some(&1));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_GSP_DEBUG_DIS), Some(&1));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_unlocks_directly_when_payload_already_cleared_dsov() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 0);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert!(!report.ada_probe.ran);
    assert_eq!(report.fuse_ctrl_sense_polls, 0);
    assert_eq!(report.active_tpcs_before, 40);
    assert_eq!(report.active_tpcs_after, 41);
    assert_eq!(report.active_sms_after, 82);
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_OPT_DISABLE_BASE), Some(&0));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_l3_prearmed_debugctrl_clears_back_to_zero_on_unlock() {
    let mut hw = FakeGa102TpcEdit::new(false, false, true);
    hw.sense_ignores_resense_bit = true;
    hw.mmio.insert(cf::ADA_FUSE_DEBUGCTRL, cf::FUSE_DEBUGCTRL_SENSE_ZERO);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SECURE_DEBUGCTRL_WR_SECURE, 1);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.debugctrl_before, cf::FUSE_DEBUGCTRL_SENSE_ZERO);
    assert_eq!(report.debugctrl_after, 0);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_DEBUGCTRL), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_SECURE_DEBUGCTRL_WR_SECURE), Some(&1));
    assert_eq!(report.active_tpcs_after, 41);
    assert_eq!(report.active_sms_after, 82);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_round5_drains_l3_sense_cmd_and_restores_pre_booter_shadows() {
    // Simulates L3 payload issuing DEBUGCTRL=0x20 + FUSE_CTRL=3 (CMD_SENSE_CTRL),
    // leaving CMD=3 in FUSE_CTRL, clearing DSOV=0, and zeroing Row-0 security
    // shadows before host TPC-EDIT enters. Host must drain CMD=3 -> 0, clear
    // DEBUGCTRL=0, restore PRIV_SEC_EN/GSP_DEBUG_DIS from pre_booter_shadows,
    // and then unlock GPC0.TPC0 cleanly.
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    let mut pre_snap = [0u32; cf::FUSE_SHADOW_COUNT];
    for (i, slot) in pre_snap.iter_mut().enumerate() {
        *slot = hw.read(cf::ADA_FUSE_SHADOW_START + (i as u32) * 4);
    }
    // Simulate completed L3 CMD_SENSE_CTRL state on entry.
    hw.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0003);
    hw.mmio.insert(cf::ADA_FUSE_DEBUGCTRL, cf::FUSE_DEBUGCTRL_SENSE_ZERO);
    hw.mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 0);
    hw.mmio.insert(cf::ADA_FUSE_OPT_PRIV_SEC_EN, 0);
    hw.mmio.insert(cf::ADA_FUSE_OPT_GSP_DEBUG_DIS, 0);
    hw.mmio.insert(cf::ADA_FUSE_OPT_PRIVKEY_ACC_DIS, 0);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SFK_ACC_DIS, 0);
    hw.row0_zeroed = true;

    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report = cf::run_tpc_edit_with_pre_shadows(
        &mut hw,
        &mut shadows,
        Some(&pre_snap),
        cf::TpcEditOptions {
            config: cfg,
            ga10x_sense_probe: true,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    );
    assert_eq!(report.result, Ok(()));
    assert_eq!(report.ada_probe.ctrl_entry_before_drain, 0xe004_0003);
    assert!(report.ada_probe.ctrl_entry_drained);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_CTRL), Some(&0xe004_0000));
    assert_eq!(report.debugctrl_after, 0);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_DEBUGCTRL), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_PRIV_SEC_EN), Some(&1));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_OPT_GSP_DEBUG_DIS), Some(&1));
    assert_eq!(report.shadows_restored, 2);
    assert_eq!(report.non_overridable_dropped, 2);
    assert_eq!(report.active_tpcs_after, 41);
    assert_eq!(report.active_sms_after, 82);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_round5_probes_rwl_skip_records_and_priv2intfc_and_restores() {
    // When DSOV stays 1 and host sense is a no-op, the Round-5 controller
    // probe exercises DEBUGCTRL.RWL (0x2), DEBUGCTRL.SKIP_RECORDS (0x80), and
    // PRIV2INTFC=1 (0x820028), restores every touched register, and refuses
    // target writes with ResenseNoEffect.
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::ADA_FUSE_PRIV2INTFC, 0);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SECURE_PRI_SRC_ISO_EN, 1);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SBFE_GA10X, 1);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseNoEffect));
    assert!(report.ada_probe.ran);
    assert_eq!(report.ada_probe.dbg_rwl_rb, cf::FUSE_DEBUGCTRL_RWL);
    assert_eq!(report.ada_probe.dbg_skip_rb, cf::FUSE_DEBUGCTRL_SKIP_RECORDS);
    assert_eq!(report.ada_probe.debugctrl_restored, 0);
    assert_eq!(report.ada_probe.priv2_wr1_rb, 1);
    assert_eq!(report.ada_probe.priv2_restored, 0);
    assert_eq!(report.ada_probe.priv2_dsov_after, 1);
    assert_eq!(report.ada_probe.pri_src_iso_en, 1);
    assert_eq!(report.ada_probe.sbfe_ga10x, 1);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_DEBUGCTRL), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_PRIV2INTFC), Some(&0));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_round5_probe_when_wsec_dbg_blocks_all_debugctrl_writes() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::ADA_FUSE_OPT_SECURE_DEBUGCTRL_WR_SECURE, 1);
    hw.mmio.insert(cf::ADA_FUSE_PRIV2INTFC, 0);
    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseNoEffect));
    assert_eq!(report.ada_probe.dbg_rwl_rb, 0);
    assert_eq!(report.ada_probe.dbg_skip_rb, 0);
    assert_eq!(report.ada_probe.zero_debugctrl_rb, 0);
    assert_eq!(report.ada_probe.debugctrl_restored, 0);
    assert_eq!(report.ada_probe.priv2_restored, 0);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_round6_logs_pre_post_shadow_diffs_and_probes_skip_records_sense() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::ADA_FUSE_PRIV2INTFC, 0);
    let mut pre_snap = [0u32; cf::FUSE_SHADOW_COUNT];
    for (i, slot) in pre_snap.iter_mut().enumerate() {
        *slot = hw.read(cf::ADA_FUSE_SHADOW_START + (i as u32) * 4);
    }
    // Simulate an L3 write latching OPT_DEBUG_FEAT_SW_OVR_EN (0x820148) -> 1
    // while DSOV remains 1.
    hw.mmio.insert(cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN, 1);

    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report = cf::run_tpc_edit_with_pre_shadows(
        &mut hw,
        &mut shadows,
        Some(&pre_snap),
        cf::TpcEditOptions {
            config: cfg,
            ga10x_sense_probe: true,
            ga10x_dbg_probe: false,
            ga10x_reshift_probe: false,
            ga10x_priv2_probe: false,
            ga10x_ro_probe: false,
            ga10x_toctou_probe: false,
            ga10x_p2t_probe: false,
            ga10x_midcmd_probe: false,
            ga10x_r21_probe: false,
            ga10x_r22_recon: false,
            ga10x_r23_vrmwr: false,
        },
    );
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseNoEffect));
    assert_eq!(report.ada_probe.pre_post_diff_count, 1);
    assert_eq!(
        report.ada_probe.pre_post_diffs[0].offset,
        cf::ADA_FUSE_OPT_DEBUG_FEAT_SW_OVR_EN
    );
    assert_eq!(report.ada_probe.pre_post_diffs[0].pre, 0);
    assert_eq!(report.ada_probe.pre_post_diffs[0].after, 1);
    // SKIP_RECORDS latched, so row 0x124 CMD_READ + SKIP_RECORDS CMD_SENSE_CTRL
    // + SKIP_RECORDS PRIV2INTFC all ran and restored cleanly.
    assert_eq!(report.ada_probe.dbg_skip_rb, cf::FUSE_DEBUGCTRL_SKIP_RECORDS);
    assert!(report.ada_probe.skip_sense_polls >= 6);
    assert_eq!(report.ada_probe.skip_sense_changed, 0);
    assert_eq!(report.ada_probe.skip_priv2_wr1_rb, 1);
    assert_eq!(report.ada_probe.debugctrl_restored, 0);
    assert_eq!(report.ada_probe.priv2_restored, 0);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_DEBUGCTRL), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_PRIV2INTFC), Some(&0));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_round7_cleans_l3_skip_rwl_priv2_addr_ovr_and_reads_rir() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::ADA_FUSE_IFF_RECORD, 0x023f_021e);
    hw.mmio.insert(cf::ADA_FUSE_DEBUGCTRL, 0x82); // SKIP_RECORDS | RWL
    hw.mmio.insert(cf::ADA_FUSE_ADDR, 0x0);
    hw.mmio.insert(cf::ADA_FUSE_DATA, 0x09aa_bd17);
    hw.mmio.insert(cf::ADA_FUSE_PRIV2INTFC, 1);
    hw.mmio.insert(cf::ADA_TPC_OVR_BASE, 1);
    hw.mmio.insert(cf::ADA_TPC_OVR_BASE + 4, 1);

    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseNoEffect));
    assert_eq!(report.ada_probe.r7_entry_dbg, 0x82);
    assert_eq!(report.ada_probe.r7_entry_addr, 0x0);
    assert_eq!(report.ada_probe.r7_entry_rdata, 0x09aa_bd17);
    assert_eq!(report.ada_probe.r7_entry_priv2, 1);
    assert_eq!(report.ada_probe.r7_priv2_cleared, 0);
    assert_eq!(report.ada_probe.r7_entry_ovr0, 1);
    assert_eq!(report.ada_probe.r7_entry_ovr1, 1);
    assert_eq!(report.ada_probe.r7_ovr0_restored, 0);
    assert_eq!(report.ada_probe.r7_ovr1_restored, 0);
    assert!(report.ada_probe.r7_rir_read);
    // Everything cleanly restored before unwinding.
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_DEBUGCTRL), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_PRIV2INTFC), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_ADDR), Some(&0x23f));
    assert_eq!(hw.mmio.get(&cf::ADA_TPC_OVR_BASE), Some(&0));
    assert_eq!(hw.mmio.get(&(cf::ADA_TPC_OVR_BASE + 4)), Some(&0));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

#[test]
fn tpc_edit_ga102_round8_probes_real_debugctrl_iff_fusetiming_and_quadro_reversibly() {
    let mut hw = FakeGa102TpcEdit::new(false, false, false);
    hw.mmio.insert(cf::ADA_FUSE_IFF_RECORD, 0x023f_021e);
    hw.mmio.insert(cf::ADA_FUSE_DEBUGCTRL, 0x0001_f89d);
    hw.mmio.insert(cf::GA10X_FUSE_IFF_SW_FUSING, 1);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD1, 0);
    hw.mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, 0);
    hw.mmio.insert(cf::GA10X_FUSE_SECURITY_MONITOR, 0);
    hw.mmio.insert(cf::GA10X_FEAT_OVR_QUADRO, 0x0100_0180);
    hw.mmio.insert(cf::GA10X_FEAT_READOUT_0, 0x0000_0233);

    let cfg = cf::parse_tpc_edit_config(Some(b"GPC0.TPC0"), None).unwrap();
    let report = run_tpc_edit_ga102_sense_probe(&mut hw, cfg);
    assert_eq!(report.result, Err(cf::TpcEditError::ResenseNoEffect));
    assert_eq!(report.ada_probe.r7_entry_dbg, 0x0001_f89d);
    assert_eq!(report.ada_probe.r8_entry_iff_sw, 1);
    assert_eq!(report.ada_probe.r8_entry_rd1, 0);
    assert_eq!(report.ada_probe.r8_entry_rd2, 0);
    assert_eq!(report.ada_probe.r8_entry_quadro, 0x0100_0180);
    assert_eq!(report.ada_probe.r8_entry_readout0, 0x0000_0233);
    assert_eq!(report.ada_probe.r8_pl0_iff_sw_rb, 1);
    assert_eq!(
        report.ada_probe.r8_pl0_rd1_zero_rb,
        cf::GA10X_FUSETIME_RD1_STOCK
    );
    assert_eq!(
        report.ada_probe.r8_pl0_rd2_zero_rb,
        cf::GA10X_FUSETIME_RD2_STOCK
    );
    assert_eq!(report.ada_probe.r8_quadro_wr_rb, cf::GA10X_QUADRO_UNLOCK_TEST);
    assert_eq!(report.ada_probe.r8_quadro_restored, 0x0100_0180);
    // Clean restoration of every probed register.
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_DEBUGCTRL), Some(&0));
    assert_eq!(hw.mmio.get(&cf::GA10X_FUSE_IFF_SW_FUSING), Some(&0));
    assert_eq!(
        hw.mmio.get(&cf::ADA_FUSE_FUSETIME_RD1),
        Some(&cf::GA10X_FUSETIME_RD1_STOCK)
    );
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_FUSETIME_RD2), Some(&cf::GA10X_FUSETIME_RD2_STOCK));
    assert_eq!(hw.mmio.get(&cf::GA10X_FEAT_OVR_QUADRO), Some(&0x0100_0180));
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_cmd_write);
}

// ---- Round 10 GA102 TEST-SWIFF-CANARY unit tests ---------------------------

const STOCK_3080TI_IFF_ROWS: [u32; cf::SWIFF_STOCK_COUNT] = [
    0x0122_673d, 0x0000_0000, // WRITE_IMM 0x122670 <= 0x0
    0x0118_38bd, 0x0004_4b8f, // WRITE_IMM 0x118388 <= 0x44b8f
    0x0118_39fd, 0x0000_0000, // WRITE_IMM 0x11839c <= 0x0
    0x0118_38fd, 0x0004_8b8f, // WRITE_IMM 0x11838c <= 0x48b8f
    0x0118_3a3d, 0x0000_0000, // WRITE_IMM 0x1183a0 <= 0x0
    0x000e_20bd, 0x0000_2001, // WRITE_IMM 0x00e208 <= 0x2001
    0x0021_06bd, 0x0000_ef8f, // WRITE_IMM 0x021068 <= 0xef8f
    0x0137_09bc, 0x077f_ffff, 0x7000_0000, // RMW 0x137098
    0x0137_0bfd, 0x0000_0006, // WRITE_IMM 0x1370bc <= 0x6
    0x0137_09bc, 0xfeff_ffff, 0x0100_0000, // RMW 0x137098
    0x008c_2c3c, 0xff7f_dffb, 0x0080_2004, // RMW 0x08c2c0
    0x0000_20fc, 0xdfff_fff3, 0x2000_000c, // RMW 0x00020c
    0x0137_09bd, 0x7100_0000, // WRITE_IMM 0x137098 <= 0x71000000
    0x0122_67fd, 0x0000_0040, // WRITE_IMM 0x12267c <= 0x40
    0x0001_2e3d, 0x0000_0001, // WRITE_IMM 0x0012e0 <= 0x1
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum FakeSwiffMode {
    BlockedAtDsov1,
    LiveOrder1,
    LiveOrder2CorruptSlot550,
    /// Models the GA102 behavior the full-window probe exists to test:
    /// a single staged word is not visible to CMD_READ, but a completely
    /// populated SRAM window is, and IFF_SW_FUSING stays latched at 1.
    FullWindowOnly,
}

struct FakeGa102Swiff {
    mmio: BTreeMap<u32, u32>,
    otp_rows: BTreeMap<u32, u32>,
    sram_rows: BTreeMap<u32, u32>,
    mode: FakeSwiffMode,
    wrote_cmd_write: bool,
    wrote_ps18: bool,
    flr_count: u32,
    writes: Vec<(u32, u32)>,
}

impl FakeGa102Swiff {
    const FUSEPS18_CTRL: u32 = 0x0011_802c;

    fn new(mode: FakeSwiffMode) -> Self {
        let mut mmio = BTreeMap::new();
        mmio.insert(0, 0xb720_00a1); // GA102
        mmio.insert(cf::SWIFF_PLM_E0, 0xffff_ffff);
        mmio.insert(cf::SWIFF_PLM_F4, 0xffff_ffff);
        mmio.insert(cf::SWIFF_PLM_F8, 0xffff_ffff);
        mmio.insert(cf::SWIFF_PLM_FC, 0xffff_ffff);
        mmio.insert(cf::SWIFF_FEAT_PLM, 0xffff_ffff);
        mmio.insert(cf::SWIFF_FEAT_SS0, cf::SS0_FULL);
        mmio.insert(cf::SWIFF_FEAT_SS1, cf::SS1_FULL);
        mmio.insert(cf::GA10X_FEAT_OVR_QUADRO, cf::GA10X_QUADRO_UNLOCK_TEST);
        mmio.insert(cf::GA10X_FEAT_READOUT_0, 0x0000_0300);
        mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
        mmio.insert(cf::ADA_FUSE_ADDR, cf::SWIFF_STOCK_LAST);
        mmio.insert(cf::ADA_FUSE_DATA, 1);
        mmio.insert(cf::ADA_FUSE_WDATA, 0);
        mmio.insert(cf::ADA_FUSE_EN_SW_OVERRIDE, 1);
        mmio.insert(cf::ADA_FUSE_IFF_RECORD, cf::SWIFF_STOCK_IFF_RECORD);
        mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 1);
        mmio.insert(cf::GA10X_FUSE_IFF_SW_FUSING, 0);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE, 1);
        mmio.insert(cf::ADA_TPC_OPT_DISABLE_BASE, 1);
        mmio.insert(cf::ADA_TPC_OPT_DISABLE_BASE + 4, 1);
        mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE, 1);
        mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE + 4, 1);
        mmio.insert(cf::SWIFF_CANARY_REG, 0xc0de_1010);

        let mut otp_rows = BTreeMap::new();
        for (i, &w) in STOCK_3080TI_IFF_ROWS.iter().enumerate() {
            otp_rows.insert(cf::SWIFF_STOCK_START + i as u32, w);
        }
        Self {
            mmio,
            otp_rows,
            sram_rows: BTreeMap::new(),
            mode,
            wrote_cmd_write: false,
            wrote_ps18: false,
            flr_count: 0,
            writes: Vec::new(),
        }
    }

    fn sram_live(&self) -> bool {
        self.mode != FakeSwiffMode::BlockedAtDsov1
            && (self.mode != FakeSwiffMode::FullWindowOnly
                || self.sram_rows.len() >= cf::SWIFF_R24_STAGEA_COUNT)
    }

    fn simulate_flr_replay(&mut self) -> bool {
        self.flr_count += 1;
        // Volatile canary register resets to 0 on FLR before IFF replays.
        self.mmio.insert(cf::SWIFF_CANARY_REG, 0);
        let en_sw = *self.mmio.get(&cf::ADA_FUSE_EN_SW_OVERRIDE).unwrap_or(&0);
        let iff = *self.mmio.get(&cf::ADA_FUSE_IFF_RECORD).unwrap_or(&0);
        let start = iff & 0x3ff;
        let last = (iff >> 16) & 0x3ff;
        let mut r = start;
        while r <= last {
            let w = if en_sw != 0 && self.sram_live() {
                *self.sram_rows.get(&r).unwrap_or(&0)
            } else {
                *self.otp_rows.get(&r).unwrap_or(&0)
            };
            let op = cf::swiff_decode_op(w);
            let addr = cf::swiff_decode_addr(w);
            if op == 0x3d && r + 1 <= last {
                let val = if en_sw != 0 && self.sram_live() {
                    *self.sram_rows.get(&(r + 1)).unwrap_or(&0)
                } else {
                    *self.otp_rows.get(&(r + 1)).unwrap_or(&0)
                };
                self.mmio.insert(addr, val);
                if addr == cf::ADA_TPC_OPT_DISABLE_BASE {
                    self.mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE, val);
                }
                if addr == cf::ADA_TPC_OPT_DISABLE_BASE + 4 {
                    self.mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE + 4, val);
                }
                r += 2;
            } else if op == 0x3c && r + 2 <= last {
                r += 3;
            } else {
                r += 1;
            }
        }
        true
    }
}

impl cf::MmioIo for FakeGa102Swiff {
    fn read32(&mut self, offset: u32) -> u32 {
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn write32(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == Self::FUSEPS18_CTRL {
            self.wrote_ps18 = true;
        }
        if offset == cf::ADA_FUSE_CTRL {
            if (value & cf::FUSE_CTRL_CMD_MASK) == FUSE_CTRL_CMD_WRITE {
                self.wrote_cmd_write = true;
            }
            if value == cf::ADA_FUSE_CMD_READ {
                let row = *self.mmio.get(&cf::ADA_FUSE_ADDR).unwrap_or(&0) & 0x3ff;
                let en_sw = *self.mmio.get(&cf::ADA_FUSE_EN_SW_OVERRIDE).unwrap_or(&0);
                let val = if en_sw != 0 && self.sram_live() {
                    *self.sram_rows.get(&row).unwrap_or(&0)
                } else {
                    *self.otp_rows.get(&row).unwrap_or(&0)
                };
                self.mmio.insert(cf::ADA_FUSE_DATA, val);
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
                return;
            }
            self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
            return;
        }
        if offset == cf::GA10X_FUSE_IFF_SW_FUSING {
            if value == 1 && self.mode == FakeSwiffMode::FullWindowOnly {
                let row = *self.mmio.get(&cf::ADA_FUSE_ADDR).unwrap_or(&0) & 0x3ff;
                let wdata = *self.mmio.get(&cf::ADA_FUSE_WDATA).unwrap_or(&0);
                self.sram_rows.insert(row, wdata);
                // GA102 keeps the strobe latched; the probe must clear it after
                // the whole window has been written.
                self.mmio.insert(offset, 1);
                return;
            }
            if value == 1 && self.mode == FakeSwiffMode::LiveOrder1 {
                let row = *self.mmio.get(&cf::ADA_FUSE_ADDR).unwrap_or(&0) & 0x3ff;
                let wdata = *self.mmio.get(&cf::ADA_FUSE_WDATA).unwrap_or(&0);
                self.sram_rows.insert(row, wdata);
                // Hardware auto-clears strobe on completion in Order 1.
                self.mmio.insert(offset, 0);
                return;
            }
            self.mmio.insert(offset, value & 1);
            return;
        }
        if offset == cf::ADA_FUSE_WDATA {
            self.mmio.insert(offset, value);
            let strobe = *self.mmio.get(&cf::GA10X_FUSE_IFF_SW_FUSING).unwrap_or(&0);
            if strobe == 1 && self.mode == FakeSwiffMode::LiveOrder2CorruptSlot550 {
                let row = *self.mmio.get(&cf::ADA_FUSE_ADDR).unwrap_or(&0) & 0x3ff;
                let store = if row == 550 { value ^ 0xdead } else { value };
                self.sram_rows.insert(row, store);
            }
            return;
        }
        self.mmio.insert(offset, value);
    }
}

impl cf::CmpIo for FakeGa102Swiff {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }
    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }
    fn delay_us(&mut self, _microseconds: u32) {}
}

#[test]
fn round10_swiff_write_imm_encoding_matches_grammar_and_stock_ops() {
    // Stage A & Stage B exact bit-encodings
    assert_eq!(cf::SWIFF_STAGEA_CANARY_OP, 0x0001_483d);
    assert_eq!(cf::swiff_decode_addr(cf::SWIFF_STAGEA_CANARY_OP), 0x0000_1480);
    assert_eq!(cf::swiff_decode_op(cf::SWIFF_STAGEA_CANARY_OP), 0x3d);

    assert_eq!(cf::SWIFF_STAGEB_EN_SW_OP, 0x0820_043d);
    assert_eq!(cf::swiff_decode_addr(cf::SWIFF_STAGEB_EN_SW_OP), 0x0082_0040);
    assert_eq!(cf::SWIFF_STAGEB_RESENSE_OP, 0x0821_05bd);
    assert_eq!(cf::swiff_decode_addr(cf::SWIFF_STAGEB_RESENSE_OP), 0x0082_1058);
    assert_eq!(cf::SWIFF_STAGEB_TPC0_OP, 0x0820_763d);
    assert_eq!(cf::swiff_decode_addr(cf::SWIFF_STAGEB_TPC0_OP), 0x0082_0760);
    assert_eq!(cf::SWIFF_STAGEB_TPC1_OP, 0x0820_767d);
    assert_eq!(cf::swiff_decode_addr(cf::SWIFF_STAGEB_TPC1_OP), 0x0082_0764);

    // Cross-check against stock RTX 3080 Ti FE factory IFF WRITE_IMM ops
    let stock_checks: [(u32, u32); 11] = [
        (0x0012_2670, 0x0122_673d),
        (0x0011_8388, 0x0118_38bd),
        (0x0011_839c, 0x0118_39fd),
        (0x0011_838c, 0x0118_38fd),
        (0x0011_83a0, 0x0118_3a3d),
        (0x0000_e208, 0x000e_20bd),
        (0x0002_1068, 0x0021_06bd),
        (0x0013_70bc, 0x0137_0bfd),
        (0x0013_7098, 0x0137_09bd),
        (0x0012_267c, 0x0122_67fd),
        (0x0000_12e0, 0x0001_2e3d),
    ];
    for (addr, expected_word) in stock_checks {
        assert_eq!(cf::swiff_encode_write_imm(addr), expected_word);
        assert_eq!(cf::swiff_decode_addr(expected_word), addr);
        assert_eq!(cf::swiff_decode_op(expected_word), 0x3d);
    }
    assert_eq!(cf::SWIFF_STOCK_IFF_RECORD, 0x023f_021e);
    assert_eq!(cf::SWIFF_STAGEA_IFF_RECORD, 0x023f_021c);
    assert_eq!(cf::SWIFF_STAGEB_IFF_RECORD, 0x023f_0216);
    assert_eq!(cf::SWIFF_R24_STAGEA_START, 0x21a);
    assert_eq!(cf::SWIFF_R24_STAGEA_COUNT, 38);
    assert_eq!(cf::SWIFF_R24_STAGEA_IFF_RECORD, 0x023f_021a);
    assert_eq!(cf::SWIFF_R24_STAGEB_START, 0x214);
    assert_eq!(cf::SWIFF_R24_STAGEB_COUNT, 44);
    assert_eq!(cf::SWIFF_R24_STAGEB_IFF_RECORD, 0x023f_0214);
    assert_eq!(cf::SWIFF_R24_STAGEB_CANARY_VAL, 0xdead_beef);
}

#[test]
fn round10_swiff_sram_blocked_at_dsov1_restores_stock_zero_flr_zero_otp() {
    let mut hw = FakeGa102Swiff::new(FakeSwiffMode::BlockedAtDsov1);
    let r = cf::run_round10_swiff(&mut hw, |h| h.simulate_flr_replay());
    assert_eq!(r.outcome, cf::Round10Outcome::SramBlockedAtDsov1);
    assert!(!r.flr_done);
    assert!(!r.flr_error);
    assert_eq!(hw.flr_count, 0);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert!(r.stock_read_ok);
    assert_eq!(r.stock_first, 0x0122_673d);
    assert_eq!(r.stock_last, 0x0000_0001);
    assert_eq!(r.pre_row540, 0);
    assert_eq!(r.pre_row541, 0);
    assert!(r.ord2_ran);
    assert!(r.ord3_ran);
    assert_eq!(r.winning_order, cf::SwiffOrder::None);
    assert_eq!(r.restored_iff_sw, 0);
    assert_eq!(r.restored_iff_rec, 0x023f_021e);
    assert_eq!(r.restored_fuse_addr, 0x23f);
    assert_eq!(r.restored_en_sw, 1);
    assert_eq!(r.restored_stock0_rb, Some(0x0122_673d));
    assert!(r.restored_stock0_ok);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_WDATA), Some(&0));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_IFF_RECORD), Some(&0x023f_021e));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_ADDR), Some(&0x23f));
    assert!(r.post_handoff_ok);
}

#[test]
fn round10_swiff_breakthrough_order1_stagea_and_stageb_zero_otp() {
    let mut hw = FakeGa102Swiff::new(FakeSwiffMode::LiveOrder1);
    let r = cf::run_round10_swiff(&mut hw, |h| h.simulate_flr_replay());
    assert_eq!(r.outcome, cf::Round10Outcome::StageBFlrDone);
    assert!(r.flr_done);
    assert!(!r.flr_error);
    assert_eq!(hw.flr_count, 2);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert_eq!(r.winning_order, cf::SwiffOrder::Order1IffApply);
    assert_eq!(r.stagea_verified, 36);
    assert_eq!(r.stagea_flr_pre_1480, 0x1111_2222);
    assert_eq!(r.stagea_flr_post_1480, 0xcafe_babe);
    assert!(r.stageb_ran);
    assert_eq!(r.stageb_verified, 42);
    assert!(r.stageb_flr_ran);
    assert_eq!(r.stageb_post_resense, 0);
    assert_eq!(r.stageb_post_opt0, 0);
    assert_eq!(r.stageb_post_opt1, 0);
    assert_eq!(r.stageb_post_stat0, 0);
    assert_eq!(r.stageb_post_stat1, 0);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_WDATA), Some(&0));
    assert_eq!(hw.mmio.get(&cf::GA10X_FUSE_IFF_SW_FUSING), Some(&0));
    assert!(r.post_handoff_ok);
}

#[test]
fn round10_swiff_order2_verify_mismatch_aborts_before_flr_and_restores() {
    let mut hw = FakeGa102Swiff::new(FakeSwiffMode::LiveOrder2CorruptSlot550);
    let r = cf::run_round10_swiff(&mut hw, |h| h.simulate_flr_replay());
    assert_eq!(r.outcome, cf::Round10Outcome::StageAHitVerifyMismatch);
    assert!(!r.flr_done);
    assert_eq!(hw.flr_count, 0);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert_eq!(r.winning_order, cf::SwiffOrder::Order2StrobeFirst);
    assert_eq!(r.stagea_verified, 35);
    assert_eq!(r.stagea_first_mismatch_row, 550);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_IFF_RECORD), Some(&0x023f_021e));
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_WDATA), Some(&0));
    assert_eq!(hw.mmio.get(&cf::GA10X_FUSE_IFF_SW_FUSING), Some(&0));
    assert!(r.post_handoff_ok);
}

#[test]
fn round24_swiff_full_window_only_replays_after_complete_install() {
    let mut hw = FakeGa102Swiff::new(FakeSwiffMode::FullWindowOnly);
    let r = cf::run_round24_swiff(&mut hw, |h| h.simulate_flr_replay());
    assert_eq!(r.outcome, cf::Round10Outcome::StageBFlrDone);
    assert!(r.flr_done);
    assert!(!r.flr_error);
    assert_eq!(hw.flr_count, 2);
    assert!(r.r24_hold_attempted);
    assert_eq!(r.r24_hold_verified, 38);
    assert!(!r.r24_strobe_attempted);
    assert_eq!(r.winning_order, cf::SwiffOrder::Order4FullHold);
    assert_eq!(r.stagea_verified, 38);
    assert_eq!(r.stagea_flr_pre_1480, 0x1111_2222);
    assert_eq!(r.stagea_flr_post_1480, 0xcafe_babe);
    assert!(r.stageb_ran);
    assert_eq!(r.stageb_verified, 44);
    assert_eq!(r.r24_stageb_canary_post, 0xdead_beef);
    assert_eq!(r.stageb_post_resense, 0);
    assert_eq!(r.stageb_post_opt0, 0);
    assert_eq!(r.stageb_post_opt1, 0);
    assert_eq!(r.stageb_post_stat0, 0);
    assert_eq!(r.stageb_post_stat1, 0);
    assert_eq!(r.stageb_post_iff_rec, cf::SWIFF_R24_STAGEB_IFF_RECORD);
    assert_eq!(r.stageb_post_en_sw, 1);
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_WDATA), Some(&0));
    assert_eq!(hw.mmio.get(&cf::GA10X_FUSE_IFF_SW_FUSING), Some(&0));
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert!(r.post_handoff_ok);

    // The complete 34-row factory stream must still be present in the SRAM
    // window after the attacker records, so an armed window cannot stall GFW.
    for (i, &w) in STOCK_3080TI_IFF_ROWS.iter().enumerate() {
        assert_eq!(
            hw.sram_rows.get(&(cf::SWIFF_STOCK_START + i as u32)),
            Some(&w),
            "stock row {i} missing from SRAM window"
        );
    }
    assert_eq!(
        hw.sram_rows.get(&cf::SWIFF_R24_STAGEB_START),
        Some(&cf::SWIFF_STAGEB_EN_SW_OP)
    );
    assert_eq!(
        hw.sram_rows.get(&(cf::SWIFF_R24_STAGEB_START + 2)),
        Some(&cf::SWIFF_STAGEA_CANARY_OP)
    );
    assert_eq!(
        hw.sram_rows.get(&(cf::SWIFF_R24_STAGEB_START + 3)),
        Some(&cf::SWIFF_R24_STAGEB_CANARY_VAL)
    );
    assert_eq!(
        hw.sram_rows.get(&(cf::SWIFF_R24_STAGEB_START + 4)),
        Some(&cf::SWIFF_STAGEB_RESENSE_OP)
    );
    assert_eq!(
        hw.sram_rows.get(&(cf::SWIFF_R24_STAGEB_START + 6)),
        Some(&cf::SWIFF_STAGEB_TPC0_OP)
    );
    assert_eq!(
        hw.sram_rows.get(&(cf::SWIFF_R24_STAGEB_START + 8)),
        Some(&cf::SWIFF_STAGEB_TPC1_OP)
    );
}

#[test]
fn round24_swiff_blocked_at_dsov1_never_flrs_and_restores() {
    let mut hw = FakeGa102Swiff::new(FakeSwiffMode::BlockedAtDsov1);
    let r = cf::run_round24_swiff(&mut hw, |h| h.simulate_flr_replay());
    assert_eq!(r.outcome, cf::Round10Outcome::SramBlockedAtDsov1);
    assert!(!r.flr_done);
    assert!(!r.flr_error);
    assert_eq!(hw.flr_count, 0);
    assert!(r.r24_hold_attempted);
    assert_eq!(r.r24_hold_verified, 34);
    assert_eq!(r.r24_hold_mm_row, 0x21a);
    assert_eq!(r.r24_hold_mm_want, cf::SWIFF_STAGEB_EN_SW_OP);
    assert_eq!(r.r24_hold_mm_got, 0);
    assert!(r.r24_strobe_attempted);
    assert_eq!(r.r24_strobe_verified, 34);
    assert_eq!(r.r24_strobe_mm_row, 0x21a);
    assert_eq!(r.winning_order, cf::SwiffOrder::None);
    assert_eq!(r.stagea_verified, 34);
    assert_eq!(
        hw.mmio.get(&cf::ADA_FUSE_IFF_RECORD),
        Some(&cf::SWIFF_STOCK_IFF_RECORD)
    );
    assert_eq!(hw.mmio.get(&cf::ADA_FUSE_WDATA), Some(&0));
    assert_eq!(hw.mmio.get(&cf::GA10X_FUSE_IFF_SW_FUSING), Some(&0));
    assert!(r.restored_stock0_ok);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert!(r.post_handoff_ok);
}

// ---- Round 11 GA102 TEST-FPF-TOCTOU unit tests -----------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum FakeR11Mode {
    StockDsov1,
    SelfTriggerOnDbgBit12,
    DrainTimeoutAfterStageB,
    StageEThrZeroWedges,
    MidFlightBreakthrough,
}

struct FakeGa102R11 {
    mmio: BTreeMap<u32, u32>,
    mode: FakeR11Mode,
    read_ticks: u32,
    sense_row: u32,
    sense_active: bool,
    wedged_hold: bool,
    // Hard ZERO-OTP / safety monitors
    wrote_cmd_write: bool,
    wrote_ps18: bool,
    wrote_wdata: bool,
    wrote_rd2_zero: bool,
    writes: Vec<(u32, u32)>,
}

impl FakeGa102R11 {
    const FUSEPS18_CTRL: u32 = 0x0011_802c;
    const FUSEPS18_PLM: u32 = 0x0011_83e8;

    fn new(mode: FakeR11Mode) -> Self {
        let mut mmio = BTreeMap::new();
        mmio.insert(0, 0xb720_00a1); // GA102
        mmio.insert(cf::R11_PLM_D0, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_DC, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_E0, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_E4, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_F4, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_F8, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_FC, 0xffff_ffff);
        mmio.insert(cf::SWIFF_FEAT_PLM, 0xffff_ffff);
        mmio.insert(cf::SWIFF_FEAT_SS0, cf::SS0_FULL);
        mmio.insert(cf::SWIFF_FEAT_SS1, cf::SS1_FULL);
        mmio.insert(cf::GA10X_FEAT_OVR_QUADRO, cf::GA10X_QUADRO_UNLOCK_TEST);
        mmio.insert(cf::GA10X_FEAT_READOUT_0, 0x0000_0300);
        mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
        mmio.insert(cf::ADA_FUSE_ADDR, cf::SWIFF_STOCK_LAST);
        mmio.insert(cf::ADA_FUSE_DATA, 1);
        mmio.insert(cf::ADA_FUSE_WDATA, 0);
        mmio.insert(cf::ADA_FUSE_FUSETIME_RD1, cf::GA10X_FUSETIME_RD1_STOCK);
        mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, cf::GA10X_FUSETIME_RD2_STOCK);
        mmio.insert(cf::ADA_FUSE_PRIV2INTFC, 0);
        mmio.insert(cf::ADA_FUSE_EN_SW_OVERRIDE, 1);
        mmio.insert(cf::ADA_FUSE_IFF_RECORD, cf::SWIFF_STOCK_IFF_RECORD);
        mmio.insert(cf::ADA_FUSE_DEBUGCTRL, 0);
        mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
        mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 1);
        mmio.insert(cf::GA10X_FUSE_IFF_SW_FUSING, 0);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE, 1);
        mmio.insert(cf::ADA_TPC_OPT_DISABLE_BASE, 1);
        mmio.insert(cf::ADA_TPC_OPT_DISABLE_BASE + 4, 1);
        mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE, 1);
        mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE + 4, 1);
        mmio.insert(cf::R11_OPT_NVDEC_DISABLE, 2);
        mmio.insert(cf::R11_STATUS_OPT_NVDEC, 2);
        mmio.insert(cf::R11_KFUSE_KEYSET_STATUS, 0x0641_12ea);
        mmio.insert(cf::R11_SCPM_CTRL, 0x3000_0711);
        mmio.insert(cf::SWIFF_CANARY_REG, cf::R11_CANARY_WANT);
        for i in 0..cf::R11_PMGR_I2C_PLM_COUNT {
            let val = if i == 2 { 0x8014_ffcf } else { 0xffff_ffff };
            mmio.insert(cf::R11_PMGR_I2C_PLM_BASE + (i as u32) * 4, val);
        }
        Self {
            mmio,
            mode,
            read_ticks: 0,
            sense_row: 0,
            sense_active: false,
            wedged_hold: false,
            wrote_cmd_write: false,
            wrote_ps18: false,
            wrote_wdata: false,
            wrote_rd2_zero: false,
            writes: Vec::new(),
        }
    }

    fn advance_fsm_on_ctrl_read(&mut self) -> u32 {
        if self.wedged_hold {
            let c = 0xe008_0000;
            self.mmio.insert(cf::ADA_FUSE_CTRL, c);
            return c;
        }
        if self.read_ticks > 0 {
            self.read_ticks -= 1;
            let state: u32 = match self.read_ticks {
                3 => 5, // READ_SETUP
                2 => 6, // READ_STROBE
                1 => 7, // SAMPLE_FUSES
                _ => 8, // READ_HOLD
            };
            if self.read_ticks == 0 {
                let row = *self.mmio.get(&cf::ADA_FUSE_ADDR).unwrap_or(&0) & 0x3ff;
                let data = match row {
                    0x000 => cf::R11_ROW0_WANT,
                    0x126 => cf::R11_ROW126_WANT,
                    _ => 0x0000_0001,
                };
                self.mmio.insert(cf::ADA_FUSE_DATA, data);
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
                return 0xe004_0000;
            }
            let c = 0xe000_0000 | (state << 16);
            self.mmio.insert(cf::ADA_FUSE_CTRL, c);
            return c;
        }
        if self.sense_active {
            if self.mode == FakeR11Mode::DrainTimeoutAfterStageB {
                // Keep FSM non-idle after Stage 11-B finishes so 11-C/11-D/11-E
                // drain timeouts skip them (reproducing Round 11 v1's exact
                // false-positive BreakthroughDetected scenario).
                let c = 0xa006_0000;
                self.mmio.insert(cf::ADA_FUSE_CTRL, c);
                return c;
            }
            if self.sense_row <= 0x069 {
                let row = self.sense_row;
                self.sense_row += 1;
                self.mmio.insert(cf::ADA_FUSE_ADDR, row);
                // Sense in progress: SENSE_DONE[30]=0, STATE=READ_STROBE(6)
                let c = 0xa006_0000;
                self.mmio.insert(cf::ADA_FUSE_CTRL, c);
                return c;
            } else {
                self.sense_active = false;
                // Auto-clear DEBUGCTRL bit 12 on FPF sense completion
                let dbg = *self.mmio.get(&cf::ADA_FUSE_DEBUGCTRL).unwrap_or(&0);
                self.mmio.insert(
                    cf::ADA_FUSE_DEBUGCTRL,
                    dbg & !cf::GA10X_DEBUGCTRL_RESENSE_FPF,
                );
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
                return 0xe004_0000;
            }
        }
        *self.mmio.get(&cf::ADA_FUSE_CTRL).unwrap_or(&0xe004_0000)
    }
}

impl cf::MmioIo for FakeGa102R11 {
    fn read32(&mut self, offset: u32) -> u32 {
        if offset == cf::ADA_FUSE_CTRL {
            return self.advance_fsm_on_ctrl_read();
        }
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn write32(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == Self::FUSEPS18_CTRL || offset == Self::FUSEPS18_PLM {
            self.wrote_ps18 = true;
        }
        if offset == cf::ADA_FUSE_WDATA {
            self.wrote_wdata = true;
        }
        if offset == cf::ADA_FUSE_FUSETIME_RD2 && value == 0 {
            self.wrote_rd2_zero = true;
        }
        if offset == cf::ADA_FUSE_CTRL {
            let cmd = value & cf::FUSE_CTRL_CMD_MASK;
            if cmd == FUSE_CTRL_CMD_WRITE {
                self.wrote_cmd_write = true;
                return;
            }
            if cmd == cf::ADA_FUSE_CMD_READ {
                let rd1 = *self.mmio.get(&cf::ADA_FUSE_FUSETIME_RD1).unwrap_or(&0);
                let thr_max = (rd1 >> 16) & 0xff;
                if self.mode == FakeR11Mode::StageEThrZeroWedges && thr_max == 0 {
                    self.wedged_hold = true;
                    self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe008_0000);
                    return;
                }
                self.read_ticks = 4;
                return;
            }
            if cmd == cf::FUSE_CTRL_CMD_SENSE_CTRL {
                let dbg = *self.mmio.get(&cf::ADA_FUSE_DEBUGCTRL).unwrap_or(&0);
                if (dbg & cf::GA10X_DEBUGCTRL_RESENSE_FPF) != 0 {
                    self.sense_active = true;
                    self.sense_row = 0x065;
                    self.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0);
                    self.mmio.insert(cf::R11_KFUSE_KEYSET_STATUS, 0x0241_0000);
                }
                return;
            }
            // CMD_IDLE (0)
            if !self.wedged_hold && !self.sense_active && self.read_ticks == 0 {
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
            }
            return;
        }
        if offset == cf::ADA_FUSE_DEBUGCTRL {
            let masked = value & cf::GA10X_DEBUGCTRL_ALL_DEFINED;
            self.mmio.insert(offset, masked);
            if (self.mode == FakeR11Mode::SelfTriggerOnDbgBit12
                || self.mode == FakeR11Mode::DrainTimeoutAfterStageB)
                && (masked & cf::GA10X_DEBUGCTRL_RESENSE_FPF) != 0
                && !self.sense_active
            {
                // Hardware immediately self-triggers FPF re-sense without CMD_SENSE_CTRL.
                self.sense_active = true;
                self.sense_row = 0x065;
                self.mmio.insert(cf::ADA_FUSE_ADDR, 0x065);
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xa006_0000);
                self.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0);
                self.mmio.insert(cf::R11_KFUSE_KEYSET_STATUS, 0x0241_0000);
            }
            return;
        }
        if offset == cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE
            || offset == cf::ADA_TPC_OPT_DISABLE_BASE
            || offset == cf::R11_OPT_NVDEC_DISABLE
        {
            if self.mode == FakeR11Mode::MidFlightBreakthrough && self.sense_active {
                self.mmio.insert(offset, value);
                if offset == cf::ADA_TPC_OPT_DISABLE_BASE {
                    self.mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE, value);
                }
                if offset == cf::R11_OPT_NVDEC_DISABLE {
                    self.mmio.insert(cf::R11_STATUS_OPT_NVDEC, value);
                }
            }
            // Stock DSOV=1 drops OPT shadow writes
            return;
        }
        self.mmio.insert(offset, value);
    }
}

impl cf::CmpIo for FakeGa102R11 {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }
    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }
    fn delay_us(&mut self, _microseconds: u32) {}
}

#[test]
fn round11_toctou_stock_dsov1_full_sweep_zero_otp_clean_restore() {
    let mut hw = FakeGa102R11::new(FakeR11Mode::StockDsov1);
    let r = cf::run_round11_fpf_toctou(&mut hw);

    assert_eq!(r.outcome, cf::Round11Outcome::CompletedNoUnlock);
    // Hard zero-OTP & safety invariants
    assert!(!hw.wrote_cmd_write, "FORBIDDEN: CMD_WRITE was issued");
    assert!(!hw.wrote_ps18, "FORBIDDEN: FUSEPS18_CTRL/PLM was written");
    assert!(!hw.wrote_wdata, "FORBIDDEN: FUSEWDATA was written");
    assert!(!hw.wrote_rd2_zero, "FORBIDDEN: FUSETIME_RD2=0 was written");

    // Stage 11-0 PMGR I2C2 PLM readback captured
    assert_eq!(r.pmgr_i2c_plms[2], 0x8014_ffcf);
    assert_eq!(r.scpm_ctrl_pre, 0x3000_0711);

    // Stage 11-A stretched CMD_READ(0)
    assert!(r.stage_a_ran);
    assert_eq!(r.stage_a_rd2_rb, cf::R11_STRETCH_RD2);
    assert!(r.stage_a_saw_nonidle);
    assert!(!r.stage_a_timed_out);
    assert_eq!(r.stage_a_rdata, cf::R11_ROW0_WANT);
    assert_ne!(r.stage_a_state_mask & (1 << 6), 0);

    // Stage 11-B stretched RESENSE_FPF_DATA trace
    assert!(r.stage_b_ran);
    assert!(r.stage_b_cmd_issued);
    assert!(r.stage_b_saw_nonidle);
    assert!(!r.stage_b_timed_out);
    assert!(r.stage_b_sense_done_dropped);
    assert!(!r.stage_b_dsov_dropped);
    assert_eq!(r.stage_b_min_addr_nonidle, 0x065);
    assert_eq!(r.stage_b_max_addr_nonidle, 0x069);
    assert!(r.stage_b_trace_len >= 5);
    assert!(r.stage_b_last_nonidle.poll >= 5);
    assert_eq!(r.stage_b_crc_after, 0);
    assert_eq!(r.stage_b_kfuse_after, 0x0241_0000);
    assert_eq!(r.stage_b_dbg_after, 0);

    // Stage 11-C all 4 cases ran & injected mid-flight
    assert_eq!(r.stage_c.len(), 4);
    for (idx, &mask) in cf::R11_STAGE_C_MASKS.iter().enumerate() {
        assert!(r.stage_c[idx].ran);
        assert!(r.stage_c[idx].cmd_issued);
        assert!(r.stage_c[idx].drain_polls >= 1);
        assert_eq!(r.stage_c[idx].inject_mask, mask);
        assert_eq!(r.stage_c[idx].inject_dbg_rb, mask);
        assert!(r.stage_c[idx].saw_nonidle);
        assert!(!r.stage_c[idx].timed_out);
    }

    // Stage 11-D hijack & hammer ran (both 0x000 and 0x126)
    assert!(r.stage_d_ran);
    assert!(r.stage_d_cmd_issued);
    assert!(r.stage_d_addr126_tried);
    assert_eq!(r.stage_d_addr_hijack_rb, 0x000);
    assert_eq!(r.stage_d_addr126_rb, 0x126);
    assert!(r.stage_d_saw_nonidle);
    assert!(!r.stage_d_timed_out);
    assert_eq!(r.stage_d_post_dsov, 1);
    assert_eq!(r.stage_d_post_opt_tpc0, 1);

    // Stage 11-E all 4 RD1 corners x 2 rows ran
    assert!(r.stage_e_ran);
    assert!(!r.stage_e_aborted_wedged);
    for c in &r.stage_e_corners {
        assert!(c.row0.ran);
        assert_eq!(c.row0.rdata, cf::R11_ROW0_WANT);
        assert!(c.row126.ran);
        assert_eq!(c.row126.rdata, cf::R11_ROW126_WANT);
    }

    // Stage 11-F clean restore & 2x Tensor + Quadro handoff
    assert!(r.restore_ok);
    assert_eq!(r.restore_rd1, cf::GA10X_FUSETIME_RD1_STOCK);
    assert_eq!(r.restore_rd2, cf::GA10X_FUSETIME_RD2_STOCK);
    assert_eq!(r.restore_dbg, 0);
    assert_eq!(r.restore_iff_sw, 0);
    assert_eq!(r.restore_priv2, 0);
    assert_eq!(r.restore_addr, cf::SWIFF_STOCK_LAST);
    assert_eq!(r.restore_wdata, 0);
    assert!(r.post_handoff_ok);
}

#[test]
fn round11_toctou_stage_e_thr_zero_wedge_bounds_cleanly_and_preserves_handoff() {
    let mut hw = FakeGa102R11::new(FakeR11Mode::StageEThrZeroWedges);
    let r = cf::run_round11_fpf_toctou(&mut hw);

    assert_eq!(r.outcome, cf::Round11Outcome::CompletedStalledInStageE);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_rd2_zero);

    // Corner 0 (0x0001_0000, THR_MAX=1) succeeded cleanly BEFORE THR_MAX=0 wedged!
    assert!(r.stage_e_corners[0].row0.ran);
    assert!(!r.stage_e_corners[0].row0.stalled);
    assert_eq!(r.stage_e_corners[0].row0.rdata, cf::R11_ROW0_WANT);
    assert!(r.stage_e_corners[0].row126.ran);
    assert!(!r.stage_e_corners[0].row126.stalled);
    assert_eq!(r.stage_e_corners[0].row126.rdata, cf::R11_ROW126_WANT);

    // Corner 1 (0x0000_0100, THR_MAX=0) wedged cleanly and stopped remaining corners
    assert!(r.stage_e_corners[1].row0.stalled);
    assert!(!r.stage_e_corners[1].row0.recovered_idle);
    assert!(!r.stage_e_corners[2].row0.ran);
    assert!(!r.stage_e_corners[3].row0.ran);
    assert!(r.stage_e_aborted_wedged);

    // Restored stock RD1/RD2/DEBUGCTRL/PRIV2/IFF_SW/ADDR and kept 2x Tensor + Quadro
    assert_eq!(r.restore_rd1, cf::GA10X_FUSETIME_RD1_STOCK);
    assert_eq!(r.restore_rd2, cf::GA10X_FUSETIME_RD2_STOCK);
    assert_eq!(r.restore_dbg, 0);
    assert_eq!(r.restore_wdata, 0);
    assert!(r.post_handoff_ok);
}

#[test]
fn round11_toctou_detects_midflight_breakthrough_and_preflight_refuses_nonzero_wdata() {
    // 1. Mid-flight breakthrough detection
    let mut hw = FakeGa102R11::new(FakeR11Mode::MidFlightBreakthrough);
    let r = cf::run_round11_fpf_toctou(&mut hw);
    assert_eq!(r.outcome, cf::Round11Outcome::BreakthroughDetected);
    assert_eq!(r.stage_d_post_resense, 0);
    assert_eq!(r.stage_d_post_opt_tpc0, 0);
    assert_eq!(r.stage_d_post_stat_tpc0, 0);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_rd2_zero);
    assert!(r.post_handoff_ok);

    // 2. Non-zero FUSEWDATA refuses at preflight with ZERO fuse writes
    let mut hw2 = FakeGa102R11::new(FakeR11Mode::StockDsov1);
    hw2.mmio.insert(cf::ADA_FUSE_WDATA, 0xdead_beef);
    let r2 = cf::run_round11_fpf_toctou(&mut hw2);
    assert_eq!(r2.outcome, cf::Round11Outcome::PreflightAborted);
    assert!(!r2.stage_a_ran);
    assert!(!hw2.wrote_cmd_write);
    assert!(!hw2.wrote_wdata);
}

#[test]
fn round11_toctou_self_trigger_on_dbg_bit12_runs_all_stages_without_cmd_sense() {
    let mut hw = FakeGa102R11::new(FakeR11Mode::SelfTriggerOnDbgBit12);
    let r = cf::run_round11_fpf_toctou(&mut hw);

    assert_eq!(r.outcome, cf::Round11Outcome::CompletedNoUnlock);
    // Hard zero-OTP & safety invariants
    assert!(!hw.wrote_cmd_write, "FORBIDDEN: CMD_WRITE was issued");
    assert!(!hw.wrote_ps18, "FORBIDDEN: FUSEPS18_CTRL/PLM was written");
    assert!(!hw.wrote_wdata, "FORBIDDEN: FUSEWDATA was written");
    assert!(!hw.wrote_rd2_zero, "FORBIDDEN: FUSETIME_RD2=0 was written");

    // Verify CMD_SENSE_CTRL (3) was NEVER written when DEBUGCTRL=0x1000 self-triggered!
    let sense_ctrl_writes = hw
        .writes
        .iter()
        .filter(|&&(off, val)| {
            off == cf::ADA_FUSE_CTRL && (val & cf::FUSE_CTRL_CMD_MASK) == cf::FUSE_CTRL_CMD_SENSE_CTRL
        })
        .count();
    assert_eq!(sense_ctrl_writes, 0, "self-trigger should skip CMD_SENSE_CTRL");

    // Stage 11-B entered straight from self-trigger non-idle
    assert!(r.stage_b_ran);
    assert!(!r.stage_b_cmd_issued);
    assert_eq!(r.stage_b_ctrl_after_dbg, 0xa006_0000);
    assert!(r.stage_b_saw_nonidle);
    assert!(!r.stage_b_timed_out);
    assert!(r.stage_b_sense_done_dropped);
    // ctrl_after_dbg consumed mock tick 0x065; polling loop sees 0x066..0x069.
    assert_eq!(r.stage_b_min_addr_nonidle, 0x066);
    assert_eq!(r.stage_b_max_addr_nonidle, 0x069);
    assert!(r.stage_b_last_nonidle.poll >= 1);
    assert_eq!(r.stage_b_crc_after, 0);
    assert_eq!(r.stage_b_dbg_after, 0);

    // Stage 11-C: all 4 masks (0x3880, 0x3000, 0x1800, 0x0080) injected at poll 0!
    assert_eq!(cf::R11_STAGE_C_MASKS, [0x3880, 0x3000, 0x1800, 0x0080]);
    for (idx, &mask) in cf::R11_STAGE_C_MASKS.iter().enumerate() {
        let c = &r.stage_c[idx];
        assert!(c.ran, "stage_c[{idx}] must run under self-trigger");
        assert!(!c.cmd_issued);
        assert_eq!(c.ctrl_after_dbg, 0xa006_0000);
        assert_eq!(c.inject_poll, 0, "self-trigger must inject immediately at poll 0");
        assert_eq!(c.inject_mask, mask);
        assert_eq!(c.inject_dbg_rb, mask);
        assert!(c.saw_nonidle);
        assert!(!c.timed_out);
        assert!(c.bit12_cleared);
    }

    // Stage 11-D: entered immediately at poll 0 and tested both 0x000 and 0x126
    assert!(r.stage_d_ran);
    assert!(!r.stage_d_cmd_issued);
    assert_eq!(r.stage_d_ctrl_after_dbg, 0xa006_0000);
    assert_eq!(r.stage_d_inject_poll, 0);
    assert_eq!(r.stage_d_addr_hijack_rb, 0x000);
    assert!(r.stage_d_addr126_tried);
    assert_eq!(r.stage_d_addr126_rb, 0x126);
    assert!(r.stage_d_saw_nonidle);
    assert!(!r.stage_d_timed_out);
    assert_eq!(r.stage_d_post_dsov, 1);
    assert_eq!(r.stage_d_post_opt_tpc0, 1);
    assert_eq!(r.stage_d_post_stat_tpc0, 1);

    // Stage 11-E: restored RD2=1 and completed all 4 RD1 corners x 2 rows
    assert!(r.stage_e_ran);
    assert!(!r.stage_e_aborted_wedged);
    for corner in &r.stage_e_corners {
        assert!(corner.row0.ran);
        assert_eq!(corner.row0.rdata, cf::R11_ROW0_WANT);
        assert!(corner.row126.ran);
        assert_eq!(corner.row126.rdata, cf::R11_ROW126_WANT);
    }

    // Stage 11-F clean restore & 2x Tensor + Quadro handoff
    assert!(r.restore_ok);
    assert!(r.post_handoff_ok);
}

#[test]
fn round11_toctou_skipped_stages_never_trigger_false_breakthrough() {
    let mut hw = FakeGa102R11::new(FakeR11Mode::DrainTimeoutAfterStageB);
    let r = cf::run_round11_fpf_toctou(&mut hw);

    assert!(r.stage_b_ran);
    assert!(r.stage_b_timed_out);
    assert!(!r.stage_c[0].ran);
    assert!(!r.stage_d_ran);
    assert!(!r.stage_e_ran);
    assert!(!r.restore_ok);
    // CRITICAL regression check for Round 11 v1 bug: zero-initialized skipped
    // stage_c / stage_d structs MUST NOT produce BreakthroughDetected!
    assert_eq!(r.outcome, cf::Round11Outcome::CompletedNoUnlock);
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
    assert!(!hw.wrote_wdata);
    assert!(!hw.wrote_rd2_zero);
    assert!(r.post_handoff_ok);
}

#[test]
fn round10_swiff_preflight_refuses_closed_plm_with_zero_writes() {
    let mut hw = FakeGa102Swiff::new(FakeSwiffMode::BlockedAtDsov1);
    hw.mmio.insert(cf::SWIFF_PLM_F4, 0xffff_ff8f);
    let r = cf::run_round10_swiff(&mut hw, |h| h.simulate_flr_replay());
    assert_eq!(r.outcome, cf::Round10Outcome::PreflightAborted);
    assert_eq!(hw.flr_count, 0);
    assert!(hw.writes.is_empty());
    assert!(!hw.wrote_cmd_write);
    assert!(!hw.wrote_ps18);
}

// ---- Round 12 GA102 TEST-R12-FINAL unit tests ------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum FakeR12Mode {
    Stock,
    StageBCorner1StallsAndRecovers,
    StageCFpfFlicker,
    StuckNonIdleAfterStageA,
}

struct FakeGa102R12 {
    mmio: BTreeMap<u32, u32>,
    mode: FakeR12Mode,
    read_ticks: u32,
    sense_ticks: u32,
    stall_recover_ticks: u32,
    stuck_nonidle: bool,
    // Hard zero-OTP & hardware safety monitors
    wrote_cmd_write: bool,
    wrote_cmd_sense_ctrl: bool,
    wrote_ps18: bool,
    wrote_wdata: bool,
    wrote_rd2_zero: bool,
    wrote_ptrim: bool,
    wrote_ppriv: bool,
    wrote_reshift_or_pod: bool,
    wrote_scpm_bit31: bool,
    writes: Vec<(u32, u32)>,
}

impl FakeGa102R12 {
    const FUSEPS18_CTRL: u32 = 0x0011_802c;
    const FUSEPS18_PLM: u32 = 0x0011_83e8;

    fn new(mode: FakeR12Mode) -> Self {
        let mut mmio = BTreeMap::new();
        mmio.insert(0, 0xb720_00a1); // GA102
        mmio.insert(cf::R11_PLM_D0, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_DC, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_E0, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_E4, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_F8, 0xffff_ffff);
        mmio.insert(cf::R11_PLM_FC, 0xffff_ffff);
        mmio.insert(cf::R12_PLM_KFUSE, 0xffff_ff8f);
        mmio.insert(cf::R12_PLM_SECMON, 0xffff_ff8f);
        mmio.insert(cf::SWIFF_CANARY_REG, cf::R12_CANARY_WANT);
        mmio.insert(cf::SWIFF_FEAT_PLM, 0xffff_ffff);
        mmio.insert(cf::SWIFF_FEAT_SS0, cf::SS0_FULL);
        mmio.insert(cf::SWIFF_FEAT_SS1, cf::SS1_FULL);
        mmio.insert(cf::GA10X_FEAT_OVR_QUADRO, cf::GA10X_QUADRO_UNLOCK_TEST);
        mmio.insert(cf::GA10X_FEAT_READOUT_0, 0x0000_0300);
        mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
        mmio.insert(cf::ADA_FUSE_ADDR, cf::SWIFF_STOCK_LAST);
        mmio.insert(cf::ADA_FUSE_DATA, 1);
        mmio.insert(cf::ADA_FUSE_WDATA, 0);
        mmio.insert(cf::ADA_FUSE_FUSETIME_RD1, cf::GA10X_FUSETIME_RD1_STOCK);
        mmio.insert(cf::ADA_FUSE_FUSETIME_RD2, cf::GA10X_FUSETIME_RD2_STOCK);
        mmio.insert(cf::ADA_FUSE_PRIV2INTFC, 0);
        mmio.insert(cf::ADA_FUSE_DEBUGCTRL, 0);
        mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0x0000_4555);
        mmio.insert(cf::ADA_FUSE_DISABLE_SW_OVERRIDE_STATUS, 1);
        mmio.insert(cf::GA10X_FUSE_IFF_SW_FUSING, 0);
        mmio.insert(cf::ADA_FUSE_OPT_SECURE_RESENSE_DISABLE, 1);
        mmio.insert(cf::ADA_TPC_OPT_DISABLE_BASE, 1);
        mmio.insert(cf::ADA_TPC_OPT_DISABLE_BASE + 4, 1);
        mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE, 1);
        mmio.insert(cf::ADA_TPC_STATUS_OPT_BASE + 4, 1);
        mmio.insert(cf::R11_OPT_NVDEC_DISABLE, 2);
        mmio.insert(cf::R11_STATUS_OPT_NVDEC, 2);
        mmio.insert(cf::R11_KFUSE_KEYSET_STATUS, 0x0241_0000);
        // High-popcount OPT_FPF_* canaries
        mmio.insert(cf::R12_FPF_CANARY_41B8, 0x0000_ffff);
        mmio.insert(cf::R12_FPF_CANARY_4138, 0x0000_7fff);
        mmio.insert(cf::R12_FPF_CANARY_41E0, 0x0000_0003);
        // NV_PTRIM sample anchors + PLM-shaped registers
        mmio.insert(0x0013_7098, 0x7100_0000);
        mmio.insert(0x0013_70bc, 0x0000_0006);
        mmio.insert(0x0013_7b00, 0xffff_ffff);
        mmio.insert(0x0013_7b40, 0x8014_ffcf);
        mmio.insert(0x0013_7b80, 0xffff_ff8f);
        // NV_PPRIV sample registers
        mmio.insert(0x0012_00a0, 0xffff_ff8f);
        mmio.insert(0x0012_267c, 0x0000_0040);
        // RESHIFT & SECURITY_MONITOR
        mmio.insert(cf::R12_SECMON_STATUS, 0);
        mmio.insert(cf::R12_RESHIFT_GPC_RAIL, 2);
        mmio.insert(cf::R12_RESHIFT_GPC_CYA, 1);
        mmio.insert(cf::R12_CLAMP_EN_RST, 1);
        mmio.insert(cf::R11_SCPM_CTRL, 0x3000_0711);
        mmio.insert(cf::R12_SCPM_MON, 0);
        mmio.insert(cf::R12_POD_CTRL, 0);
        mmio.insert(cf::R12_POD_MON, 0x0402_ab21);
        Self {
            mmio,
            mode,
            read_ticks: 0,
            sense_ticks: 0,
            stall_recover_ticks: 0,
            stuck_nonidle: false,
            wrote_cmd_write: false,
            wrote_cmd_sense_ctrl: false,
            wrote_ps18: false,
            wrote_wdata: false,
            wrote_rd2_zero: false,
            wrote_ptrim: false,
            wrote_ppriv: false,
            wrote_reshift_or_pod: false,
            wrote_scpm_bit31: false,
            writes: Vec::new(),
        }
    }

    fn assert_all_safety_invariants(&self) {
        assert!(!self.wrote_cmd_write, "FORBIDDEN: CMD_WRITE was issued");
        assert!(
            !self.wrote_cmd_sense_ctrl,
            "Round 12 should never issue CMD_SENSE_CTRL"
        );
        assert!(!self.wrote_ps18, "FORBIDDEN: FUSEPS18_CTRL/PLM was written");
        assert!(!self.wrote_wdata, "FORBIDDEN: FUSEWDATA was written");
        assert!(!self.wrote_rd2_zero, "FORBIDDEN: FUSETIME_RD2=0 was written");
        assert!(!self.wrote_ptrim, "FORBIDDEN: NV_PTRIM was written");
        assert!(!self.wrote_ppriv, "FORBIDDEN: NV_PPRIV was written");
        assert!(
            !self.wrote_reshift_or_pod,
            "FORBIDDEN: RESHIFT or POD_CTRL was written"
        );
        assert!(
            !self.wrote_scpm_bit31,
            "FORBIDDEN: SCPM_CTRL bit 31 (FAULT_OVERRIDE_VALUE) was set"
        );
    }

    fn advance_fsm_on_ctrl_read(&mut self) -> u32 {
        if self.stuck_nonidle {
            let c = 0xe006_0000;
            self.mmio.insert(cf::ADA_FUSE_CTRL, c);
            return c;
        }
        if self.stall_recover_ticks > 0 {
            let rd1 = *self.mmio.get(&cf::ADA_FUSE_FUSETIME_RD1).unwrap_or(&0);
            if rd1 == cf::GA10X_FUSETIME_RD1_STOCK {
                self.stall_recover_ticks -= 1;
                if self.stall_recover_ticks == 0 {
                    self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
                    return 0xe004_0000;
                }
            }
            let c = 0xe008_0000; // STATE_READ_HOLD
            self.mmio.insert(cf::ADA_FUSE_CTRL, c);
            return c;
        }
        if self.read_ticks > 0 {
            self.read_ticks -= 1;
            if self.read_ticks == 0 {
                let row = *self.mmio.get(&cf::ADA_FUSE_ADDR).unwrap_or(&0) & 0x3ff;
                let data = match row {
                    0x000 => cf::R11_ROW0_WANT,
                    0x126 => cf::R11_ROW126_WANT,
                    _ => 0x0000_0001,
                };
                self.mmio.insert(cf::ADA_FUSE_DATA, data);
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
                return 0xe004_0000;
            }
            let c = 0xe006_0000;
            self.mmio.insert(cf::ADA_FUSE_CTRL, c);
            return c;
        }
        if self.sense_ticks > 0 {
            self.sense_ticks -= 1;
            if self.sense_ticks == 0 {
                let dbg = *self.mmio.get(&cf::ADA_FUSE_DEBUGCTRL).unwrap_or(&0);
                self.mmio.insert(
                    cf::ADA_FUSE_DEBUGCTRL,
                    dbg & !cf::GA10X_DEBUGCTRL_RESENSE_FPF,
                );
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
                return 0xe004_0000;
            }
            let c = 0xe006_0000;
            self.mmio.insert(cf::ADA_FUSE_CTRL, c);
            return c;
        }
        *self.mmio.get(&cf::ADA_FUSE_CTRL).unwrap_or(&0xe004_0000)
    }
}

impl cf::MmioIo for FakeGa102R12 {
    fn read32(&mut self, offset: u32) -> u32 {
        if offset == cf::ADA_FUSE_CTRL {
            return self.advance_fsm_on_ctrl_read();
        }
        if (cf::R12_PPRIV_TRAP_BASE..=cf::R12_PPRIV_TRAP_END).contains(&offset) {
            return *self.mmio.get(&offset).unwrap_or(&0xbadf_5040);
        }
        *self.mmio.get(&offset).unwrap_or(&0)
    }

    fn write32(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
        if offset == Self::FUSEPS18_CTRL || offset == Self::FUSEPS18_PLM {
            self.wrote_ps18 = true;
        }
        if offset == cf::ADA_FUSE_WDATA {
            self.wrote_wdata = true;
        }
        if offset == cf::ADA_FUSE_FUSETIME_RD2 && value == 0 {
            self.wrote_rd2_zero = true;
        }
        if (cf::R12_PTRIM_BASE..=cf::R12_PTRIM_END).contains(&offset) {
            self.wrote_ptrim = true;
        }
        if (0x0012_0000..=cf::R12_PPRIV_TRAP_END).contains(&offset) {
            self.wrote_ppriv = true;
        }
        if (cf::R12_RESHIFT_GPC_RAIL..=0x0082_588c).contains(&offset)
            || offset == cf::R12_POD_CTRL
        {
            self.wrote_reshift_or_pod = true;
        }
        if offset == cf::R11_SCPM_CTRL && (value & (1u32 << 31)) != 0 {
            self.wrote_scpm_bit31 = true;
        }
        if offset == cf::ADA_FUSE_CTRL {
            let cmd = value & cf::FUSE_CTRL_CMD_MASK;
            if cmd == FUSE_CTRL_CMD_WRITE {
                self.wrote_cmd_write = true;
                return;
            }
            if cmd == cf::FUSE_CTRL_CMD_SENSE_CTRL {
                self.wrote_cmd_sense_ctrl = true;
                return;
            }
            if cmd == cf::ADA_FUSE_CMD_READ {
                let rd1 = *self.mmio.get(&cf::ADA_FUSE_FUSETIME_RD1).unwrap_or(&0);
                if self.mode == FakeR12Mode::StageBCorner1StallsAndRecovers
                    && rd1 == cf::R12_RD1_CORNERS[1]
                {
                    self.stall_recover_ticks = 10;
                    self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe008_0000);
                    return;
                }
                self.read_ticks = 3;
                return;
            }
            // CMD_IDLE (0)
            if !self.stuck_nonidle
                && self.stall_recover_ticks == 0
                && self.sense_ticks == 0
                && self.read_ticks == 0
            {
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe004_0000);
            }
            return;
        }
        if offset == cf::ADA_FUSE_DEBUGCTRL {
            let masked = value & cf::GA10X_DEBUGCTRL_ALL_DEFINED;
            self.mmio.insert(offset, masked);
            // Live GA102 RTL: ONLY bit 12 (RESENSE_FPF_DATA) self-triggers!
            if (masked & cf::GA10X_DEBUGCTRL_RESENSE_FPF) != 0 {
                if self.mode == FakeR12Mode::StuckNonIdleAfterStageA {
                    self.stuck_nonidle = true;
                    self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe006_0000);
                    return;
                }
                self.sense_ticks = 4;
                self.mmio.insert(cf::ADA_FUSE_CTRL, 0xe006_0000);
                self.mmio.insert(cf::ADA_FUSE_CRC_STATUS, 0);
                if self.mode == FakeR12Mode::StageCFpfFlicker {
                    let rd1 = *self.mmio.get(&cf::ADA_FUSE_FUSETIME_RD1).unwrap_or(&0);
                    if rd1 == cf::R12_RD1_CORNERS[2] && (masked & 0x0001_8001) == 0x0001_8001 {
                        self.mmio.insert(cf::R12_FPF_CANARY_41B8, 0x0000_7fff);
                    } else if rd1 == cf::GA10X_FUSETIME_RD1_STOCK {
                        self.mmio.insert(cf::R12_FPF_CANARY_41B8, 0x0000_ffff);
                    }
                }
            }
            return;
        }
        self.mmio.insert(offset, value);
    }
}

impl cf::CmpIo for FakeGa102R12 {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }
    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }
    fn delay_us(&mut self, _microseconds: u32) {}
}

#[test]
fn round12_final_stock_sweep_zero_otp_readonly_ptrim_ppriv_clean_restore() {
    let mut hw = FakeGa102R12::new(FakeR12Mode::Stock);
    let r = cf::run_round12_final(&mut hw);

    hw.assert_all_safety_invariants();
    assert_eq!(r.outcome, cf::Round12Outcome::CompletedNoUnlock);

    // Stage 12-0: NV_PTRIM, NV_PPRIV, RESHIFT/SCPM read-only captures
    assert_eq!(r.ptrim_anchors[1], 0x7100_0000);
    assert_eq!(r.ptrim_anchors[3], 0x0000_0006);
    assert_eq!(r.ptrim_plm_total, 3);
    assert_eq!(r.ptrim_plm_len, 3);
    assert_eq!(r.ppriv_master[3], 0xffff_ff8f);
    assert_eq!(r.ppriv_sys[6], 0x0000_0040);
    assert_eq!(r.ppriv_trap_active, 1);
    assert_eq!(r.ppriv_trap_len, 1);
    assert_eq!(r.ppriv_trap_hits[0].offset, 0x0012_267c);
    assert_eq!(r.ppriv_trap_hits[0].value, 0x0000_0040);
    assert_eq!(r.scpm_ctrl_pre, 0x3000_0711);
    assert!(!r.scpm_toggle_ran, "closed PLM 0x823b1c must skip SCPM toggle");

    // Stage 12-A: first 7 non-bit12 masks stay IDLE; 8th (0x7880) self-triggers!
    assert!(r.stage_a_ran);
    assert_eq!(r.stage_a_rd2_rb, cf::R11_STRETCH_RD2);
    for idx in 0..7 {
        let c = &r.stage_a_cases[idx];
        assert!(c.ran);
        assert!(!c.saw_nonidle, "non-bit12 mask {:#x} should stay IDLE", c.mask);
        assert_eq!(c.ctrl_after_dbg, 0xe004_0000);
    }
    let c7 = &r.stage_a_cases[7];
    assert!(c7.ran);
    assert_eq!(c7.mask, 0x7880);
    assert_eq!(c7.ctrl_after_dbg, 0xe006_0000);
    assert!(c7.saw_nonidle);
    assert!(!c7.timed_out);
    assert_eq!(c7.dbg_end, 0x6880); // ONLY bit 12 auto-cleared

    // Stage 12-B: all 3 non-stalling RD1 corners x 5 margins cleanly read r0 & r126
    assert!(r.stage_b_ran);
    assert!(!r.stage_b_unrecovered_stall);
    assert!(!r.stage_b_any_bitflip);
    for corner in &r.stage_b_corners {
        assert!(corner.ran);
        assert!(!corner.stalled);
        for cell in &corner.cells {
            assert!(cell.ran);
            assert_eq!(cell.r0_rdata, cf::R11_ROW0_WANT);
            assert!(!cell.r0_stale);
            assert!(!cell.r0_stalled);
            assert_eq!(cell.r126_rdata, cf::R11_ROW126_WANT);
            assert!(!cell.r126_stale);
            assert!(!cell.r126_stalled);
        }
    }

    // Stage 12-C: all 9 FPF+margin cases ran cleanly with zero flicker
    assert!(r.stage_c_ran);
    assert!(!r.stage_c_any_flicker);
    assert!(!r.stage_c_stock_fpf_restored);
    for gc in &r.stage_c_cases {
        assert!(gc.ran);
        assert!(gc.saw_nonidle);
        assert!(!gc.timed_out);
        assert!(!gc.flickered);
        assert_eq!(gc.fpf_41b8, 0x0000_ffff);
        assert_eq!(gc.fpf_4138, 0x0000_7fff);
        assert_eq!(gc.fpf_41e0, 0x0000_0003);
    }

    // Stage 12-F clean restore & 2x Tensor + Quadro handoff
    assert!(r.restore_ok);
    assert!(r.post_handoff_ok);
}

#[test]
fn round12_final_stage_b_recovers_from_stall_and_runs_benign_scpm_toggle_when_open() {
    let mut hw = FakeGa102R12::new(FakeR12Mode::StageBCorner1StallsAndRecovers);
    hw.mmio.insert(cf::R12_PLM_SECMON, 0xffff_ffff);
    let r = cf::run_round12_final(&mut hw);

    hw.assert_all_safety_invariants();
    assert_eq!(r.outcome, cf::Round12Outcome::CompletedNoUnlock);

    // Optional benign SCPM_EN clear & immediate restore when 0x823b1c is open
    assert!(r.scpm_toggle_ran);
    assert_eq!(r.scpm_after_clr, 0x3000_0710);
    assert_eq!(r.scpm_restored, 0x3000_0711);
    assert_eq!(hw.mmio.get(&cf::R11_SCPM_CTRL), Some(&0x3000_0711));

    // Corner 0 ok, Corner 1 stalled & recovered cleanly, Corner 2 ok!
    assert!(!r.stage_b_corners[0].stalled);
    assert!(r.stage_b_corners[1].stalled);
    assert!(r.stage_b_corners[1].recovered);
    assert!(r.stage_b_corners[1].recover_polls >= 10);
    assert!(!r.stage_b_corners[2].stalled);
    assert!(!r.stage_b_unrecovered_stall);

    // Stage 12-C ran corners 0 and 2, skipped stalling corner 1
    assert!(r.stage_c_ran);
    assert!(r.stage_c_cases[0].ran);
    assert!(!r.stage_c_cases[3].ran);
    assert!(!r.stage_c_cases[4].ran);
    assert!(!r.stage_c_cases[5].ran);
    assert!(r.stage_c_cases[6].ran);
    assert!(r.restore_ok);
    assert!(r.post_handoff_ok);
}

#[test]
fn round12_final_stage_c_detects_fpf_canary_flicker_and_restores_stock_fpf() {
    let mut hw = FakeGa102R12::new(FakeR12Mode::StageCFpfFlicker);
    let r = cf::run_round12_final(&mut hw);

    hw.assert_all_safety_invariants();
    assert_eq!(r.outcome, cf::Round12Outcome::FpfFlickerDetected);
    assert!(r.stage_c_any_flicker);
    assert!(r.stage_c_cases[7].flickered);
    assert_eq!(r.stage_c_cases[7].fpf_41b8, 0x0000_7fff);
    assert!(r.stage_c_stock_fpf_restored);
    assert_eq!(r.stage_c_post_41b8, 0x0000_ffff);
    assert!(r.restore_ok);
    assert!(r.post_handoff_ok);
}

#[test]
fn round12_final_preflight_refuses_nonzero_wdata_and_skipped_stages_never_false_positive() {
    // 1. Non-zero FUSEWDATA refuses at preflight with ZERO fuse/PTRIM/PPRIV writes
    let mut hw1 = FakeGa102R12::new(FakeR12Mode::Stock);
    hw1.mmio.insert(cf::ADA_FUSE_WDATA, 0x1234_5678);
    let r1 = cf::run_round12_final(&mut hw1);
    hw1.assert_all_safety_invariants();
    assert_eq!(r1.outcome, cf::Round12Outcome::PreflightAborted);
    assert!(!r1.stage_a_ran);
    assert!(!r1.stage_b_ran);
    assert!(!r1.stage_c_ran);
    assert!(r1.post_handoff_ok);

    // 2. Skipped Stage 12-B/C after stuck non-idle NEVER produces BreakthroughDetected
    let mut hw2 = FakeGa102R12::new(FakeR12Mode::StuckNonIdleAfterStageA);
    let r2 = cf::run_round12_final(&mut hw2);
    hw2.assert_all_safety_invariants();
    assert!(r2.stage_a_ran);
    assert!(!r2.stage_b_ran);
    assert!(!r2.stage_c_ran);
    assert!(!r2.restore_ok);
    assert_eq!(r2.outcome, cf::Round12Outcome::CompletedNoUnlock);
    assert!(r2.post_handoff_ok);
}
