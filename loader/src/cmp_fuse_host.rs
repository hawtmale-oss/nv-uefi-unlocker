//! Loader-side adapter for the Turing CMP 40HX volatile fuse-shadow stage.
//!
//! The pure logic lives in `loader/src/cmp_fuse_core.rs` (host-tested via
//! `sim/tests/cmp_fuse.rs` with the `#[path]` include pattern); this module
//! only supplies the UEFI wiring: BAR0 MMIO through `TxGpu`,
//! GPU/upstream-port PCI config access through `PciIo`, `boot::stall`
//! delays, readback logging and the English runtime log lines. No PLM gate
//! is closed (FEAT_PLM and the three Gen3 gates stay open at handoff).
//! Compiled only in `--features tx` builds.
#![allow(dead_code)]

use crate::cmp_fuse_core as cf;
use core::time::Duration;
use log::info;
use uefi::boot::{
    self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol, SearchType,
};
use uefi::Identify;

use crate::pci::PciIo;
use crate::tx::TxGpu;

/// Raw BAR0 view (no PCI config, no logging of every read: the 960-shadow
/// scan stays quiet).
struct DirectMmio<'a, 'b>(&'a TxGpu<'b>);

impl cf::MmioIo for DirectMmio<'_, '_> {
    fn read32(&mut self, offset: u32) -> u32 {
        self.0.read32_raw(offset)
    }

    fn write32(&mut self, offset: u32, value: u32) {
        self.0.write32(offset, value);
    }
}

impl cf::CmpIo for DirectMmio<'_, '_> {
    fn config_read(&mut self, _target: cf::PciTarget, _offset: u8) -> u32 {
        u32::MAX
    }

    fn config_write16(&mut self, _target: cf::PciTarget, _offset: u8, _value: u16) -> bool {
        false
    }

    fn delay_us(&mut self, microseconds: u32) {
        boot::stall(Duration::from_micros(u64::from(microseconds)));
    }
}

fn open_proto(handle: uefi::Handle) -> Option<ScopedProtocol<PciIo>> {
    let proto = unsafe {
        boot::open_protocol::<PciIo>(
            OpenProtocolParams {
                handle,
                agent: boot::image_handle(),
                controller: None,
            },
            OpenProtocolAttributes::GetProtocol,
        )
    };
    proto.ok()
}

/// Read a DWORD config word, treating firmware failure or the all-ones
/// sentinel as unavailable (matches the pure module's `u32::MAX` contract).
fn cfg_word(pci: &PciIo, offset: u32) -> Option<u32> {
    pci.config_try_read_u32(offset).filter(|&v| v != u32::MAX)
}

/// Walk the legacy capability list and return `(offset, port_type)` for the
/// PCI Express capability (ID 0x10, version >= 2, offset <= 0xcc, cycle
/// guarded). Mirrors the pure module's walk; used only to validate that the
/// bridge is a root port (type 4) or root complex event collector (type 6).
fn pcie_cap_with_type(pci: &PciIo) -> Option<(u8, u8)> {
    let cap_ptr = cfg_word(pci, 0x34)?;
    let mut offset = (cap_ptr & 0xff) as u8;
    let mut seen = 0u64;
    for _ in 0..48 {
        if offset == 0 {
            break;
        }
        if !(0x40..=0xfc).contains(&offset) || offset & 3 != 0 {
            return None;
        }
        let bit = 1u64 << (offset / 4);
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
        let header = cfg_word(pci, u32::from(offset))?;
        if header & 0xff == 0x10 {
            if offset > 0xcc || ((header >> 16) & 0xf) < 2 {
                return None;
            }
            return Some((offset, ((header >> 20) & 0xf) as u8));
        }
        offset = ((header >> 8) & 0xff) as u8;
    }
    None
}

/// Upstream bridge discovery guard: only the target GPU and its own functions
/// may sit on the GPU's leaf bus (upstream `gen2::leaf_bus` semantics).
fn leaf_bus_ok(gpu_loc: (usize, usize, usize, usize)) -> Result<(), &'static str> {
    let (seg, bus, dev, fun) = gpu_loc;
    let handles = boot::locate_handle_buffer(SearchType::ByProtocol(&PciIo::GUID))
        .map_err(|_| "PciIo handle enumeration failed")?;
    for handle in handles.iter() {
        let Some(pci) = open_proto(*handle) else {
            continue;
        };
        let Some(loc) = pci.get_location() else {
            continue;
        };
        if loc.0 != seg || loc.1 != bus {
            continue;
        }
        let vendor = pci.config_read_u16(0);
        if vendor == 0xffff || vendor == 0x0000 {
            continue;
        }
        if vendor != 0x10de || loc.2 != dev {
            return Err("another device shares the GPU leaf bus");
        }
        let header = pci.config_read_u32(0x0c);
        if (header >> 16) & 0x7f != 0 {
            return Err("non-endpoint function on the GPU leaf bus");
        }
        let class = pci.config_read_u32(0x08) >> 24;
        if loc.3 != fun && (class == 1 || class == 6) {
            return Err("bridge/legacy function on the GPU leaf bus");
        }
    }
    Ok(())
}

/// Locate and open the GPU's immediate upstream PCI-to-PCI bridge. Returns the
/// opened PciIo and its location. Failure is non-fatal: the host phase simply
/// skips the port-side LnkCtl2.TLS seed (upstream semantics).
fn find_upstream_port(
    gpu: &PciIo,
) -> Result<(ScopedProtocol<PciIo>, (usize, usize, usize, usize)), &'static str> {
    let Some(gpu_loc) = gpu.get_location() else {
        return Err("GPU location unavailable");
    };
    let (seg, gpu_bus, _, _) = gpu_loc;
    if gpu_bus == 0 {
        return Err("GPU on bus 0 (no immediate upstream port)");
    }
    leaf_bus_ok(gpu_loc)?;
    let handles = boot::locate_handle_buffer(SearchType::ByProtocol(&PciIo::GUID))
        .map_err(|_| "PciIo handle enumeration failed")?;
    let mut chosen: Option<((usize, usize, usize, usize), uefi::Handle, u32)> = None;
    for handle in handles.iter() {
        let Some(pci) = open_proto(*handle) else {
            continue;
        };
        let Some(loc) = pci.get_location() else {
            continue;
        };
        if loc.0 != seg {
            continue;
        }
        let vendor = pci.config_read_u16(0);
        if vendor == 0xffff || vendor == 0x0000 {
            continue;
        }
        if pci.config_read_u8(0x0e) & 0x7f != 1 {
            continue;
        }
        let class = (pci.config_read_u32(0x08) >> 16) & 0xffff;
        if class != 0x0604 {
            continue;
        }
        let buses = pci.config_read_u32(0x18);
        let pri = buses & 0xff;
        let sec = (buses >> 8) & 0xff;
        let sub = (buses >> 16) & 0xff;
        if pri != loc.1 as u32 || sec != gpu_bus as u32 || sub != gpu_bus as u32 {
            continue;
        }
        // Root port / root complex event collector only (upstream gen2::discover).
        let Some((_cap, port_type)) = pcie_cap_with_type(&pci) else {
            continue;
        };
        if port_type != 4 && port_type != 6 {
            continue;
        }
        let id = pci.config_read_u32(0);
        match chosen {
            Some((old_loc, _, old_id)) => {
                if old_loc != loc || old_id != id {
                    return Err("multiple upstream bridge candidates");
                }
            }
            None => chosen = Some((loc, *handle, id)),
        }
    }
    let Some((loc, handle, id)) = chosen else {
        return Err("no upstream port found");
    };
    let proto = open_proto(handle).ok_or("upstream port reopen failed")?;
    info!(
        "CMP-FUSE: upstream port {:04x}:{:02x}:{:02x}.{} id={id:#010x} (parent bridge of GPU bus {gpu_bus:02x})",
        loc.0, loc.1, loc.2, loc.3
    );
    Ok((proto, loc))
}

struct PciCmpBackend<'a, 'b> {
    gpu: &'a TxGpu<'b>,
    port: Option<ScopedProtocol<PciIo>>,
}

impl<'a, 'b> PciCmpBackend<'a, 'b> {
    fn new(gpu: &'a TxGpu<'b>) -> Self {
        let port = match find_upstream_port(gpu.pci) {
            Ok((proto, _loc)) => Some(proto),
            Err(why) => {
                info!(
                    "CMP-FUSE: upstream port unavailable ({why}) - port LnkCtl2.TLS seed skipped"
                );
                None
            }
        };
        Self { gpu, port }
    }

    fn pci_for(&self, target: cf::PciTarget) -> Option<&PciIo> {
        match target {
            cf::PciTarget::Gpu => Some(self.gpu.pci),
            cf::PciTarget::UpstreamPort => self.port.as_deref(),
        }
    }
}

impl cf::MmioIo for PciCmpBackend<'_, '_> {
    fn read32(&mut self, offset: u32) -> u32 {
        self.gpu.read32_raw(offset)
    }

    fn write32(&mut self, offset: u32, value: u32) {
        self.gpu.write32(offset, value);
    }
}

impl cf::CmpIo for PciCmpBackend<'_, '_> {
    fn config_read(&mut self, target: cf::PciTarget, offset: u8) -> u32 {
        let Some(pci) = self.pci_for(target) else {
            return u32::MAX;
        };
        match pci.config_try_read_u32(u32::from(offset)) {
            Some(v) if v != u32::MAX => v,
            _ => u32::MAX,
        }
    }

    fn config_write16(&mut self, target: cf::PciTarget, offset: u8, value: u16) -> bool {
        let Some(pci) = self.pci_for(target) else {
            return false;
        };
        pci.cfg_write_u16_checked(u32::from(offset), value)
    }

    fn delay_us(&mut self, microseconds: u32) {
        boot::stall(Duration::from_micros(u64::from(microseconds)));
    }
}

fn log_gates_open(gpu: &TxGpu) {
    for gate in cf::GATES {
        let value = gpu.read32_raw(gate.addr);
        info!(
            "CMP-FUSE: GATE_KEEP_OPEN {} addr={:#010x} value={:#010x}",
            gate.name, gate.addr, value
        );
    }
}

fn log_report(report: &cf::Report) {
    info!(
        "CMP-FUSE: SHADOWS restored={} failed={} en={:#x} g3={:#x} g23={:#x} bg3={:#x} priv_sec={:#x} gsp_dbg={:#x} scp_sec2={:#010x} scp_gsp={:#010x} wdata={:#x}",
        report.shadows_restored,
        report.shadow_restore_failed,
        report.en_sw,
        report.disable_gen3,
        report.boot_gen23_dis,
        report.boot_gen3_dis,
        report.priv_sec_en,
        report.gsp_dbg_dis,
        report.sec2_scp,
        report.gsp_scp,
        report.wdata
    );
    info!(
        "CMP-FUSE: RESULT {:?} LCAP={:#010x} LCAP2={:#010x} VSEC={:#010x} XP0={:#010x} gpu_tls={} port_tls={} en_sw_error_restore={:?}",
        report.result,
        report.lcap,
        report.lcap2,
        report.vsec,
        report.xp0,
        report.gpu_tls_set,
        report.port_tls_set,
        report.en_sw_error_restored
    );
    if let Err(error) = report.result {
        info!(
            "CMP-FUSE: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        );
    }
}

fn log_all_gates(gpu: &TxGpu, prefix: &str) {
    for gate in cf::ALL_GATES {
        let value = gpu.read32_raw(gate.addr);
        info!(
            "{prefix}: GATE_KEEP_OPEN {} addr={:#010x} value={:#010x} open_bit={}",
            gate.name,
            gate.addr,
            value,
            cf::gate_open(value)
        );
    }
}

fn log_ada_gates(gpu: &TxGpu, prefix: &str) {
    for gate in cf::ADA_OPTB_PLM_WORDS {
        let value = gpu.read32_raw(gate.addr);
        info!(
            "{prefix}: ADA_GATE {} addr={:#010x} value={:#010x} open_bit={}",
            gate.name,
            gate.addr,
            value,
            cf::gate_open(value)
        );
    }
    let feat = gpu.read32_raw(0x0082_3804);
    info!(
        "{prefix}: ADA_GATE FEAT_OVR_PLM addr=0x00823804 value={feat:#010x} open_bit={}",
        cf::gate_open(feat)
    );
}

/// Read-only PLM-candidate scan over the fuse-controller and resense/OPT_SECURE
/// windows (`0x820000..0x8200ff` and `0x821000..0x8210ff`). The 0x8210xx block
/// hosts SECURE_FUSE_RESENSE_DISABLE (0x821058) and XV2CLK_RETIME_DISABLE
/// (0x821064), which sit outside the 960-shadow window; a PLM-like word there
/// may be the still-unidentified gate rejecting writes to the resense latch.
/// Candidate hits and per-range read/badf counts are logged; nothing is written.
fn log_resense_plm_scan(gpu: &TxGpu, prefix: &str) {
    let ranges: [(&str, u32, usize); 2] = [
        ("FUSE", 0x0082_0000, 64),
        ("RESENSE", 0x0082_1000, 64),
    ];
    for (label, start, words) in ranges {
        let end = start + (words as u32) * 4;
        let mut hits = 0u32;
        let mut readable = 0u32;
        let mut priv_badf = 0u32;
        let mut undecoded = 0u32;
        let mut offset = start;
        while offset < end {
            let value = gpu.read32_raw(offset);
            if cf::poison(value) {
                if value == 0xbadf_5040 {
                    priv_badf += 1;
                } else if value == 0xbadf_1100 {
                    undecoded += 1;
                }
            } else {
                readable += 1;
                if cf::plm_candidate(value) {
                    hits += 1;
                    info!(
                        "{prefix}: PLMSCAN {label} off={:#010x} value={:#010x}",
                        offset, value
                    );
                }
            }
            offset += 4;
        }
        info!(
            "{prefix}: PLMSCAN {label} range={:#010x}..{:#010x} readable={} plm_candidates={} badf5040={} badf1100={} (read-only)",
            start, end - 4, readable, hits, priv_badf, undecoded
        );
    }
    info!(
        "{prefix}: RESENSE-REGS SECURE_FUSE_RESENSE_DISABLE(0x821058)={:#010x} XV2CLK_RETIME_DISABLE(0x821064)={:#010x}",
        gpu.read32_raw(0x0082_1058),
        gpu.read32_raw(0x0082_1064)
    );
    info!(
        "{prefix}: FEAT2-PLMS 0x823800={:#010x} 0x823b00..1c=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}]",
        gpu.read32_raw(0x0082_3800),
        gpu.read32_raw(0x0082_3b00),
        gpu.read32_raw(0x0082_3b04),
        gpu.read32_raw(0x0082_3b08),
        gpu.read32_raw(0x0082_3b0c),
        gpu.read32_raw(0x0082_3b10),
        gpu.read32_raw(0x0082_3b14),
        gpu.read32_raw(0x0082_3b18),
        gpu.read32_raw(0x0082_3b1c)
    );
    info!(
        "{prefix}: FUSE-SEC-REGS dbg_feat_ovr(0x820148)={:#010x} dbg_ovr(0x820e20)={:#010x} wdata_sec(0x82048c)={:#010x} ctrl_sec(0x8205b4)={:#010x} dbg_sec(0x820b7c)={:#010x} feat_ovr_dis(0x8203f0)={:#010x} pri_src_iso(0x820410)={:#010x} sbfe(0x820314)={:#010x}",
        gpu.read32_raw(0x0082_0148),
        gpu.read32_raw(0x0082_0e20),
        gpu.read32_raw(0x0082_048c),
        gpu.read32_raw(0x0082_05b4),
        gpu.read32_raw(0x0082_0b7c),
        gpu.read32_raw(0x0082_03f0),
        gpu.read32_raw(0x0082_0410),
        gpu.read32_raw(0x0082_0314)
    );
    info!(
        "{prefix}: FUSE-CTL-MISC 0x820028={:#010x} 0x82005c={:#010x} 0x820068={:#010x} 0x82006c={:#010x} 0x820088={:#010x} 0x823b20..3c=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}]",
        gpu.read32_raw(0x0082_0028),
        gpu.read32_raw(0x0082_005c),
        gpu.read32_raw(0x0082_0068),
        gpu.read32_raw(0x0082_006c),
        gpu.read32_raw(0x0082_0088),
        gpu.read32_raw(0x0082_3b20),
        gpu.read32_raw(0x0082_3b24),
        gpu.read32_raw(0x0082_3b28),
        gpu.read32_raw(0x0082_3b2c),
        gpu.read32_raw(0x0082_3b30),
        gpu.read32_raw(0x0082_3b34),
        gpu.read32_raw(0x0082_3b38),
        gpu.read32_raw(0x0082_3b3c)
    );
    info!(
        "{prefix}: NONFUSE-PLMS wpr=[{:#010x},{:#010x},{:#010x}] fbpa=[{:#010x},{:#010x},{:#010x}] xve=[{:#010x},{:#010x},{:#010x}] xp3g={:#010x} pmu=[{:#010x},{:#010x},{:#010x},{:#010x}] gfw={:#010x} ring=[{:#010x},{:#010x}] pmgr=[{:#010x},{:#010x},{:#010x}]",
        gpu.read32_raw(0x001f_a7c4),
        gpu.read32_raw(0x001f_a7c8),
        gpu.read32_raw(0x001f_a7cc),
        gpu.read32_raw(0x009a_0148),
        gpu.read32_raw(0x009a_014c),
        gpu.read32_raw(0x009a_0554),
        gpu.read32_raw(0x0008_8ab4),
        gpu.read32_raw(0x0008_8ff4),
        gpu.read32_raw(0x0008_8ff8),
        gpu.read32_raw(0x0008_e1b0),
        gpu.read32_raw(0x0010_0b10),
        gpu.read32_raw(0x0010_0b38),
        gpu.read32_raw(0x0010_0b84),
        gpu.read32_raw(0x0010_0b9c),
        gpu.read32_raw(0x0011_8128),
        gpu.read32_raw(0x0012_00a0),
        gpu.read32_raw(0x0012_00a4),
        gpu.read32_raw(0x0000_e5c4),
        gpu.read32_raw(0x0000_e2b0),
        gpu.read32_raw(0x0000_e2b4)
    );
    // Read-only unmask scan across 0x822000..0x8237fc (1536 words; baseline
    // Round 2 had 0 nonzero readable words and 1440 badf5040 words).
    let mut u_readable = 0u32;
    let mut u_nonzero = 0u32;
    let mut u_badf5040 = 0u32;
    let mut u_badf1100 = 0u32;
    let mut u_logged = 0u32;
    let mut off = 0x0082_2000u32;
    while off < 0x0082_3800 {
        let v = gpu.read32_raw(off);
        if cf::poison(v) {
            if v == 0xbadf_5040 {
                u_badf5040 += 1;
            } else if v == 0xbadf_1100 {
                u_badf1100 += 1;
            }
        } else {
            u_readable += 1;
            if v != 0 {
                u_nonzero += 1;
                if u_logged < 16 {
                    u_logged += 1;
                    info!("{prefix}: UNMASK-HIT off={off:#010x} value={v:#010x}");
                }
            }
        }
        off += 4;
    }
    info!(
        "{prefix}: UNMASK-SCAN range=0x00822000..0x008237fc readable={u_readable} nonzero={u_nonzero} badf5040={u_badf5040} badf1100={u_badf1100} (read-only)"
    );
}

fn log_tpc_report(report: &cf::TpcProbeReport) {
    info!(
        "TPC-PROBE: TARGET sms={} disabled_tpcs={} masks=[{:#x},{:#x},{:#x}]",
        report.target_sms,
        report.target_disabled_tpcs,
        report.target_masks[0],
        report.target_masks[1],
        report.target_masks[2]
    );
    info!(
        "TPC-PROBE: SHADOWS restored={} failed={} non_overridable_dropped={} non_overridable_after=[{:#x},{:#x}] EN_SW {:#x} -> {:#x} (forced={})",
        report.shadows_restored,
        report.shadow_restore_failed,
        report.non_overridable_dropped,
        report.non_overridable_after[0],
        report.non_overridable_after[1],
        report.en_sw_before,
        report.en_sw,
        report.en_sw_forced
    );
    info!(
        "TPC-PROBE: TARGET REGS OPT before=[{:#x},{:#x},{:#x}] after=[{:#x},{:#x},{:#x}] CTRL before=[{:#x},{:#x},{:#x}] after=[{:#x},{:#x},{:#x}]",
        report.opt_before[0],
        report.opt_before[1],
        report.opt_before[2],
        report.opt_after[0],
        report.opt_after[1],
        report.opt_after[2],
        report.ctrl_before[0],
        report.ctrl_before[1],
        report.ctrl_before[2],
        report.ctrl_after[0],
        report.ctrl_after[1],
        report.ctrl_after[2]
    );
    let logged = core::cmp::min(
        report.restore_failure_count,
        cf::TPC_MAX_LOGGED_RESTORE_FAILURES as u32,
    );
    for i in 0..logged {
        let failure = report.restore_failures[i as usize];
        info!(
            "TPC-PROBE: SHADOW-FAIL [{}] offset={:#010x} pre={:#010x} after={:#010x}",
            i, failure.offset, failure.pre, failure.after
        );
    }
    if report.restore_failure_count > logged {
        info!(
            "TPC-PROBE: SHADOW-FAIL ... +{} more",
            report.restore_failure_count - logged
        );
    }
    info!(
        "TPC-PROBE: TPC STATUS before GPC0={:#x} GPC1={:#x} GPC2={:#x} active_tpcs={} active_sms={} | after GPC0={:#x} GPC1={:#x} GPC2={:#x} active_tpcs={} active_sms={} (target {} SM)",
        report.status_before[0],
        report.status_before[1],
        report.status_before[2],
        report.active_tpcs_before,
        report.active_sms_before,
        report.status_after[0],
        report.status_after[1],
        report.status_after[2],
        report.active_tpcs_after,
        report.active_sms_after,
        report.target_sms
    );
    info!(
        "TPC-PROBE: SECURITY priv_sec={:#x} gsp_dbg={:#x} sec2_scp={:#010x} gsp_scp={:#010x} wdata={:#x} en_sw_error_safe={:?} target_error_restore={:?}",
        report.priv_sec_en,
        report.gsp_dbg_dis,
        report.sec2_scp,
        report.gsp_scp,
        report.wdata,
        report.en_sw_error_safe,
        report.target_error_restored
    );
    match report.result {
        Ok(()) => info!(
            "TPC-PROBE: RESULT OK - target {} SM ({} TPC disabled) in volatile fuse shadow: active TPC {} -> {}, SM {} -> {}; EN_SW_OVERRIDE=1 and all 8 PLM gates stay open for OS handoff",
            report.target_sms,
            report.target_disabled_tpcs,
            report.active_tpcs_before,
            report.active_tpcs_after,
            report.active_sms_before,
            report.active_sms_after
        ),
        Err(error) => info!(
            "TPC-PROBE: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

/// Run the opt-in local RTX 2070 (10de:1f07) reverse TPC probe after the
/// payload/selector verification, before signature restore and handoff.
/// Success leaves the requested per-GPC masks in the volatile fuse shadow
/// with EN_SW_OVERRIDE=1 and all 8 PLM gates open; never writes FUSE_WDATA
/// and never issues CMD_WRITE. Failure restores the target OPT/CTRL shadows;
/// after the Row-0/1 sense it keeps EN_SW_OVERRIDE=1 so the restored security
/// shadows stay active, otherwise restores the entry value. Returns ETpcProbe
/// for the canonical failure unwind.
pub fn run_tpc_probe(
    gpu: &TxGpu,
    options: cf::TpcProbeOptions,
) -> Result<(), crate::tx::TxError> {
    let masks = options.masks;
    info!(
        "TPC-PROBE: BEGIN local TU106 10de:1f07 reverse TPC shadow test (target {} SM, masks=[{:#x},{:#x},{:#x}]; FUSE_WDATA=0, no OTP write; all 8 PLM gates stay open)",
        options.target_sms, masks[0], masks[1], masks[2]
    );
    let mut io = DirectMmio(gpu);
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report = cf::run_tpc_probe(&mut io, &mut shadows, options);
    log_tpc_report(&report);
    log_all_gates(gpu, "TPC-PROBE");
    match report.result {
        Ok(()) => Ok(()),
        Err(_) => Err(crate::tx::TxError::ETpcProbe),
    }
}

fn log_wdata_probe_report(report: &cf::WdataProbeReport) {
    info!(
        "WDATA-PROBE: DIE id=0x{:03x} | PRE CTRL={:#010x} DEBUGCTRL={:#010x} EN_SW={:#010x} WDATA={:#010x}",
        report.die_id,
        report.fuse_ctrl_before,
        report.debugctrl_before,
        report.en_sw_before,
        report.wdata
    );
    info!(
        "WDATA-PROBE: TARGET 0x2148c before={:#010x} write0_rb={:#010x} (accepted={}) restored={:#010x} (restored_ok={})",
        report.wdata_wr_secure_before,
        report.wdata_wr_secure_write0_rb,
        report.write0_accepted,
        report.wdata_wr_secure_restored,
        report.restored
    );
    info!(
        "WDATA-PROBE: PLM FUSEWDATA_PLM(0x210f4) before={:#010x} after_write0={:#010x} after_restore={:#010x} | FUSECTRL_PLM={:#010x} FUSEOPT_PLM={:#010x}",
        report.wdata_plm_before,
        report.wdata_plm_after_write0,
        report.wdata_plm_after_restore,
        report.ctrl_plm,
        report.opt_plm
    );
    info!(
        "WDATA-PROBE: STATE CTRL_WR_SECURE={:#010x} CRC={:#010x} EFP={:#010x} DFP={:#010x} DSOV={:#010x} | CTRL after={:#010x} DEBUGCTRL after={:#010x} EN_SW after={:#010x} WDATA after={:#010x}",
        report.ctrl_wr_secure,
        report.crc_status,
        report.efp_status,
        report.dfp_status,
        report.dsov_status,
        report.fuse_ctrl_after,
        report.debugctrl_after,
        report.en_sw,
        report.wdata
    );
    // Read-only 0x210c0..0x210ff PLM-band scan, before and immediately after
    // the write0. Bit i of the masks maps to register 0x210c0 + 4*i.
    info!(
        "WDATA-PROBE: PLMSCAN before [0x210c0..0x210ff] = {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} | {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x}",
        report.plm_band_before[0],
        report.plm_band_before[1],
        report.plm_band_before[2],
        report.plm_band_before[3],
        report.plm_band_before[4],
        report.plm_band_before[5],
        report.plm_band_before[6],
        report.plm_band_before[7],
        report.plm_band_before[8],
        report.plm_band_before[9],
        report.plm_band_before[10],
        report.plm_band_before[11],
        report.plm_band_before[12],
        report.plm_band_before[13],
        report.plm_band_before[14],
        report.plm_band_before[15]
    );
    info!(
        "WDATA-PROBE: PLMSCAN after_write0 = {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} | {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x} {:#010x}",
        report.plm_band_after_write0[0],
        report.plm_band_after_write0[1],
        report.plm_band_after_write0[2],
        report.plm_band_after_write0[3],
        report.plm_band_after_write0[4],
        report.plm_band_after_write0[5],
        report.plm_band_after_write0[6],
        report.plm_band_after_write0[7],
        report.plm_band_after_write0[8],
        report.plm_band_after_write0[9],
        report.plm_band_after_write0[10],
        report.plm_band_after_write0[11],
        report.plm_band_after_write0[12],
        report.plm_band_after_write0[13],
        report.plm_band_after_write0[14],
        report.plm_band_after_write0[15]
    );
    let mut plm_like_mask = 0u16;
    let mut changed_mask = 0u16;
    for index in 0..cf::FUSE_PLM_BAND_WORDS {
        if cf::plm_like(report.plm_band_before[index]) {
            plm_like_mask |= 1 << index;
        }
        if report.plm_band_before[index] != report.plm_band_after_write0[index] {
            changed_mask |= 1 << index;
        }
    }
    info!(
        "WDATA-PROBE: PLMSCAN plm_like_mask={:#06x} changed_after_write0_mask={:#06x} (bit i = word 0x210c0+4*i, band never written)",
        plm_like_mask, changed_mask
    );
    info!(
        "WDATA-PROBE: SHADOWS restored={} failed={} first_failure=[off={:#010x} pre={:#010x} after={:#010x}] en_sw_error_safe={:?} target_error_restored={:?}",
        report.shadows_restored,
        report.shadow_restore_failed,
        report.restore_failure_offset,
        report.restore_failure_pre,
        report.restore_failure_after,
        report.en_sw_error_safe,
        report.target_error_restored
    );
    match report.result {
        Ok(()) => info!(
            "WDATA-PROBE: RESULT OK (write0_accepted={}) - FUSE_WDATA was never written, CMD_WRITE was never issued, 0x2148c restored to stock 1 and all targets are volatile shadow only",
            report.write0_accepted
        ),
        Err(error) => info!(
            "WDATA-PROBE: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

/// Scan the fuse block's non-band halves for any further PLM template word:
/// low bank 0x21000..0x210bf and the 0x820xxx mirror 0x820000..0x8200ff.
/// No write is issued here.
fn log_plm_candidates(gpu: &TxGpu) {
    let ranges: [(&str, u32, u32); 2] = [
        ("LOW", 0x0002_1000, 0x0002_10c0),
        ("HIGH", 0x0082_0000, 0x0082_0100),
    ];
    for (label, start, end) in ranges {
        let mut hits = 0u32;
        let mut readable = 0u32;
        let mut priv_badf = 0u32;
        let mut undecoded = 0u32;
        let mut offset = start;
        while offset < end {
            let value = gpu.read32_raw(offset);
            if cf::poison(value) {
                if value == 0xbadf_5040 {
                    priv_badf += 1;
                } else if value == 0xbadf_1100 {
                    undecoded += 1;
                }
            } else {
                readable += 1;
                if cf::plm_candidate(value) {
                    hits += 1;
                    info!(
                        "WDATA-PROBE: PLMCAND {} off={:#010x} value={:#010x}",
                        label, offset, value
                    );
                }
            }
            offset += 4;
        }
        info!(
            "WDATA-PROBE: PLMCAND_SUMMARY {} range={:#010x}..{:#010x} readable={} plm_candidates={} badf5040={} badf1100={} (read-only)",
            label, start, end - 4, readable, hits, priv_badf, undecoded
        );
    }
    info!(
        "WDATA-PROBE: PLMCAND_TARGET 0x210d0_after_payload={:#010x}",
        gpu.read32_raw(0x0002_10d0)
    );
}

/// Run the opt-in Turing-only `OPT_SECURE_FUSE_WDATA_WR_SECURE` probe:
/// re-sense Row-0/1, write 0 to 0x2148c, read it back and observe
/// `FUSEWDATA_PLM`, then restore 0x2148c=1. Never writes `FUSE_WDATA` and
/// never issues `CMD_WRITE`; all changes are volatile shadows.
pub fn run_wdata_probe(gpu: &TxGpu) -> Result<(), crate::tx::TxError> {
    info!(
        "WDATA-PROBE: BEGIN Turing fuse-shadow preflight (Row-0/1 re-sense -> 0x2148c=0 readback -> restore 1; FUSE_WDATA=0, no CMD_WRITE, no OTP write, all PLM gates stay open)"
    );
    let mut io = DirectMmio(gpu);
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report = cf::run_wdata_probe(&mut io, &mut shadows);
    log_wdata_probe_report(&report);
    log_plm_candidates(gpu);
    log_all_gates(gpu, "WDATA-PROBE");
    match report.result {
        Ok(()) => Ok(()),
        Err(_) => Err(crate::tx::TxError::EWdataProbe),
    }
}

fn log_ring_snapshot(prefix: &str, snap: &cf::RingSnapshot) {
    info!(
        "TPC-EDIT: {prefix} RING_COMMAND={:#x} CMD={:#x} BC_GRP={:#x} DATA={:#x} START={:#x} INTR0={:#x} INTR1={:#x} GCTL={:#x} DEBUG={:#x} rs_map_state={} rs_map_timeout={} rs_map_status={:#x} ENUM_GPC={:#x} ENUM_FBP={:#x} ENUM_LTC={:#x} ENUM_SYS={:#x} RING_PLM={:#x} RING_RESET_PLM={:#x} GR_TOPO={:#x}",
        snap.command,
        cf::ring_command_cmd(snap.command),
        cf::ring_command_group(snap.command),
        snap.command_data,
        snap.start_results,
        snap.interrupt_status0,
        snap.interrupt_status1,
        snap.global_ctl,
        snap.debug,
        (snap.debug >> 28) & 0x7,
        (snap.debug >> 24) & 0xf,
        snap.debug & 0xfff,
        snap.enum_gpc,
        snap.enum_fbp,
        snap.enum_ltc,
        snap.enum_sys,
        snap.priv_level_mask,
        snap.reset_priv_level_mask,
        snap.gr_topo
    );
    info!(
        "TPC-EDIT: {prefix} GPC_RS_MAP=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}]",
        snap.gpc_rs_map[0],
        snap.gpc_rs_map[1],
        snap.gpc_rs_map[2],
        snap.gpc_rs_map[3],
        snap.gpc_rs_map[4],
        snap.gpc_rs_map[5],
        snap.gpc_rs_map[6],
        snap.gpc_rs_map[7],
        snap.gpc_rs_map[8],
        snap.gpc_rs_map[9],
        snap.gpc_rs_map[10],
        snap.gpc_rs_map[11]
    );
}

fn log_ga10x_priv2_probe_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_priv2_probe;
    info!(
        "TPC-EDIT: GA10X-PRIV2 ENTRY plms=[e0={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} en_sw={:#010x} debugctrl={:#010x} sbfe={:#010x} priv_sec={:#010x} wdata_sec={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}]",
        p.plm_e0,
        p.plm_f4,
        p.plm_f8,
        p.plm_fc,
        p.entry_ctrl,
        p.entry_crc,
        p.entry_dsov,
        p.entry_resense,
        p.entry_en_sw,
        p.entry_debugctrl,
        p.entry_sbfe,
        p.entry_priv_sec,
        p.entry_wdata_sec,
        p.entry_opt0,
        p.entry_opt1,
        p.entry_stat0,
        p.entry_stat1
    );
    info!(
        "TPC-EDIT: GA10X-PRIV2 PLAN gate_ready={} case_count={} (cases: 0=PRIV2INTFC 0x2, 1=0x3, 2=DEBUGCTRL 0x80+0x3, 3=DEBUGCTRL 0x18081+0x3; poll <= 5000 x 20us, extended to 50000 only if FUSE_CTRL leaves IDLE; stop on first activity)",
        p.gate_ready, p.case_count
    );
    let n = core::cmp::min(p.case_count as usize, cf::GA10X_PRIV2_CASES);
    for i in 0..n {
        let c = &p.cases[i];
        info!(
            "TPC-EDIT: GA10X-PRIV2 CASE {} debug_mask={:#010x} debugctrl_mask_rb={:#010x} priv2_write={:#010x} priv2_rb={:#010x} polls={} saw_nonidle={} states_mask={:#010x} ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] saw_dsov_zero={} saw_tpc_changed={} saw_record_done={} activity={}",
            i,
            c.debug_mask,
            c.debugctrl_mask_rb,
            c.priv2_write,
            c.priv2_rb,
            c.polls,
            c.saw_nonidle,
            c.states_mask,
            c.ctrl_after,
            c.crc_after,
            c.dsov_after,
            c.resense_after,
            c.opt0_after,
            c.opt1_after,
            c.stat0_after,
            c.stat1_after,
            c.saw_dsov_zero,
            c.saw_tpc_changed,
            c.saw_record_done,
            c.activity
        );
    }
    info!(
        "TPC-EDIT: GA10X-PRIV2 GATE-TESTS ran={} sbfe=0->{:#010x}->{:#010x} priv_sec=0->{:#010x}->{:#010x} wdata_sec=0->{:#010x}->{:#010x}",
        p.gate_tests_ran,
        p.sbfe_rb,
        p.sbfe_restored,
        p.priv_sec_rb,
        p.priv_sec_restored,
        p.wdata_sec_rb,
        p.wdata_sec_restored
    );
    info!(
        "TPC-EDIT: GA10X-PRIV2 FINAL ctrl={:#010x} debugctrl_restored={:#010x} priv2_restored={:#010x} dsov={:#010x} resense={:#010x} en_sw={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] restored_ok={}",
        p.ctrl_final,
        p.debugctrl_restored,
        p.priv2_restored,
        p.final_dsov,
        p.final_resense,
        p.final_en_sw,
        p.final_opt0,
        p.final_opt1,
        p.final_stat0,
        p.final_stat1,
        p.restored_ok
    );
    match report.result {
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - GA10X-PRIV2-PROBE completed; restored_ok=true; no TPC target, FUSE_WDATA, FUSE_CTRL command, or OTP write was performed"
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

fn log_ga10x_ro_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_ro_probe;
    info!(
        "TPC-EDIT: GA10X-RO ENTRY plms=[e0={:#010x} f8={:#010x}] ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} debugctrl={:#010x} futest={:#010x} addr={:#010x} rdata={:#010x} iff={:#010x} addr54={:#010x} addr58={:#010x}",
        p.plm_e0,
        p.plm_f8,
        p.entry_ctrl,
        p.entry_crc,
        p.entry_dsov,
        p.entry_resense,
        p.entry_debugctrl,
        p.entry_futest,
        p.entry_addr,
        p.entry_rdata,
        p.entry_iff,
        p.addr54,
        p.addr58
    );
    info!(
        "TPC-EDIT: GA10X-RO GATE gate_ready={} rwl_write={:#010x} rwl_rb={:#010x} rwl_latched={}",
        p.gate_ready, p.rwl_write, p.rwl_rb, p.rwl_latched
    );
    info!(
        "TPC-EDIT: GA10X-RO RIR rows=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}] nonzero={} nonzero_low16={}",
        p.rir_rows[0],
        p.rir_rows[1],
        p.rir_rows[2],
        p.rir_rows[3],
        p.rir_rows[4],
        p.rir_rows[5],
        p.rir_rows[6],
        p.rir_rows[7],
        p.rir_nonzero,
        p.rir_nonzero_low16
    );
    for (i, &row) in cf::GA10X_RO_MID_ROWS.iter().enumerate() {
        info!(
            "TPC-EDIT: GA10X-RO MID[{}] row={:#05x} addr_rb={:#010x} data={:#010x} futest={:#010x}",
            i,
            row,
            p.mid_row_addr_rb[i],
            p.mid_rows[i],
            p.mid_row_futest[i]
        );
    }
    info!(
        "TPC-EDIT: GA10X-RO HI range=0x300..0x3ff count=256 nonzero={} nonzero_low16={} first_row={:#05x} first_val={:#010x} fnv={:#010x}",
        p.hi_nonzero, p.hi_nonzero_low16, p.hi_first_row, p.hi_first_val, p.hi_fnv
    );
    let n = core::cmp::min(p.mask_count as usize, cf::GA10X_RO_CASES);
    for i in 0..n {
        let c = p.mask_cases[i];
        info!(
            "TPC-EDIT: GA10X-RO MASK[{}] mask={:#010x} debugctrl_rb={:#010x} futest={:#010x}",
            i, c.mask, c.debugctrl_rb, c.futest_rdata
        );
    }
    info!(
        "TPC-EDIT: GA10X-RO MARGIN mask={:#010x} debugctrl_rb={:#010x} row0={:#010x} futest={:#010x} ctrl={:#010x} cmd_errors={}",
        p.margin_mask,
        p.margin_debugctrl_rb,
        p.margin_row0,
        p.margin_futest,
        p.margin_ctrl,
        p.cmd_errors
    );
    info!(
        "TPC-EDIT: GA10X-RO FINAL ctrl={:#010x} debugctrl_restored={:#010x} addr_restored={:#010x} futest={:#010x} dsov={:#010x} resense={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] restored_ok={} cmd_errors={}",
        p.ctrl_final,
        p.debugctrl_restored,
        p.addr_restored,
        p.futest_final,
        p.dsov_after,
        p.resense_after,
        p.opt0_after,
        p.opt1_after,
        p.stat0_after,
        p.stat1_after,
        p.restored_ok,
        p.cmd_errors
    );
}

fn ga10x_toctou_mode_name(mode: u32) -> &'static str {
    match mode {
        0 => "diag-no-write",
        1 => "first-nonidle",
        2 => "state5-read-setup",
        3 => "state6-read-strobe",
        4 => "state7-sample-fuses",
        5 => "state8-read-hold",
        6 => "first-idle",
        7 => "post-idle-control",
        8 => "hammer-32+idle",
        9 => "immediate-write-no-ctrl-read",
        10..=12 => "all-poll-hammer",
        _ => "unknown",
    }
}

fn log_ga10x_toctou_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_toctou_probe;
    info!(
        "TPC-EDIT: GA10X-TOCTOU ENTRY plms=[d0={:#010x} e0={:#010x} e4={:#010x} f8={:#010x} fc={:#010x}] ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} debugctrl={:#010x} addr={:#010x} rd1={:#010x} rd2={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}]",
        p.plm_d0,
        p.plm_e0,
        p.plm_e4,
        p.plm_f8,
        p.plm_fc,
        p.entry_ctrl,
        p.entry_crc,
        p.entry_dsov,
        p.entry_resense,
        p.entry_debugctrl,
        p.entry_addr,
        p.entry_rd1,
        p.entry_rd2,
        p.entry_opt0,
        p.entry_opt1,
        p.entry_stat0,
        p.entry_stat1
    );
    info!(
        "TPC-EDIT: GA10X-TOCTOU PLAN gate_ready={} rd2_write={:#010x} rd2_rb={:#010x} case_count={} (modes 0=diag, 1=first-nonidle, 2..5=FUSE_CTRL states 5..8, 6=first-idle, 7=post-idle, 8=hammer/32+first-idle; target writes OPT_TPC_GPC0/1=0 during window; no OTP/FUSE_WDATA/CMD_WRITE)",
        p.gate_ready, p.rd2_write, p.rd2_rb, p.case_count
    );
    let n = core::cmp::min(p.case_count as usize, cf::GA10X_TOCTOU_CASES);
    for i in 0..n {
        let c = p.cases[i];
        info!(
            "TPC-EDIT: GA10X-TOCTOU CASE {} mode={} ({}) triggered={} wrote={} write_count={} inj_state={} inj_poll={} ctrl0={:#010x} dbg_rb={:#010x} opt_after_write=[{:#010x},{:#010x}] saw=[dsov0={} res0={} opt0_0={} opt1_0={} stat0_0={} stat1_0={}] states_mask={:#010x} polls={} timed_out={} end=[ctrl={:#010x} dbg={:#010x} dsov={:#010x} res={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] crc={:#010x}] positive={}",
            i,
            c.mode,
            ga10x_toctou_mode_name(c.mode),
            c.triggered,
            c.wrote,
            c.write_count,
            c.injection_state,
            c.injection_poll,
            c.ctrl_after_trigger,
            c.dbg_rb,
            c.opt0_after_write,
            c.opt1_after_write,
            c.saw_dsov_zero,
            c.saw_resense_zero,
            c.saw_opt0_zero,
            c.saw_opt1_zero,
            c.saw_stat0_zero,
            c.saw_stat1_zero,
            c.states_mask,
            c.polls,
            c.timed_out,
            c.ctrl_end,
            c.dbg_end,
            c.dsov_end,
            c.resense_end,
            c.opt0_end,
            c.opt1_end,
            c.stat0_end,
            c.stat1_end,
            c.crc_end,
            c.positive
        );
        info!(
            "TPC-EDIT: GA10X-TOCTOU TRACE {} state_writes=[4:{},5:{},6:{},7:{},8:{}] state_first=[4:{},5:{},6:{},7:{},8:{}] state_last=[4:{},5:{},6:{},7:{},8:{}]",
            i,
            c.state_write_counts[4],
            c.state_write_counts[5],
            c.state_write_counts[6],
            c.state_write_counts[7],
            c.state_write_counts[8],
            c.state_first_poll[4],
            c.state_first_poll[5],
            c.state_first_poll[6],
            c.state_first_poll[7],
            c.state_first_poll[8],
            c.state_last_poll[4],
            c.state_last_poll[5],
            c.state_last_poll[6],
            c.state_last_poll[7],
            c.state_last_poll[8]
        );
    }
    info!(
        "TPC-EDIT: GA10X-TOCTOU FINAL ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] debugctrl_restored={:#010x} addr_restored={:#010x} rd2_restored={:#010x} positive_seen={} restored_ok={}",
        p.ctrl_final,
        p.crc_final,
        p.dsov_final,
        p.resense_final,
        p.opt0_final,
        p.opt1_final,
        p.stat0_final,
        p.stat1_final,
        p.debugctrl_restored,
        p.addr_restored,
        p.rd2_restored,
        p.positive_seen,
        p.restored_ok
    );
    match report.result {
        Ok(()) if p.positive_seen => info!(
            "TPC-EDIT: RESULT OK - GA10X-TOCTOU-PROBE completed with positive flag; inspect CASE/FINAL and post-FLR TPC STATUS/OPT"
        ),
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - GA10X-TOCTOU-PROBE completed; restored_ok=true; no DSOV/OPT/STATUS window observed and every mid-flight target write was dropped"
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

fn log_ga10x_p2t_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_p2t_probe;
    info!(
        "TPC-EDIT: GA10X-P2T ENTRY plms=[d0={:#010x} e0={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} en_sw={:#010x} debugctrl={:#010x} addr={:#010x} rd1={:#010x} rd2={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}]",
        p.plm_d0,
        p.plm_e0,
        p.plm_f4,
        p.plm_f8,
        p.plm_fc,
        p.entry_ctrl,
        p.entry_crc,
        p.entry_dsov,
        p.entry_resense,
        p.entry_en_sw,
        p.entry_debugctrl,
        p.entry_addr,
        p.entry_rd1,
        p.entry_rd2,
        p.entry_opt0,
        p.entry_opt1,
        p.entry_stat0,
        p.entry_stat1
    );
    info!(
        "TPC-EDIT: GA10X-P2T PLAN gate_ready={} rd2_write={:#010x} rd2_rb={:#010x} case_count={} (0=control, 1/2/3=pulse 1/2/3, 4=pulse1+EN_SW0, 5=pulse3+EN_SW0, 6/7=mid-resense pulse1/3)",
        p.gate_ready, p.rd2_write, p.rd2_rb, p.case_count
    );
    let n = core::cmp::min(p.case_count as usize, cf::GA10X_P2T_CASES);
    for i in 0..n {
        let c = p.cases[i];
        info!(
            "TPC-EDIT: GA10X-P2T CASE {} mode={} pulse={:#x} en_sw_zero={} mid_sense={} triggered={} wrote_target={} pulse_rb={:#010x} ctrl_after_pulse={:#010x} opt_after_write=[{:#010x},{:#010x}] after=[dsov={:#010x} res={:#010x} stat=[{:#010x},{:#010x}]] end=[opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] dsov={:#010x} ctrl={:#010x}] positive={}",
            i,
            c.mode,
            c.pulse,
            c.en_sw_zero,
            c.mid_sense,
            c.triggered,
            c.wrote_target,
            c.pulse_rb,
            c.ctrl_after_pulse,
            c.opt0_after_write,
            c.opt1_after_write,
            c.dsov_after,
            c.resense_after,
            c.stat0_after,
            c.stat1_after,
            c.opt0_end,
            c.opt1_end,
            c.stat0_end,
            c.stat1_end,
            c.dsov_end,
            c.ctrl_end,
            c.positive
        );
    }
    info!(
        "TPC-EDIT: GA10X-P2T FINAL ctrl={:#010x} dsov={:#010x} resense={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] debugctrl_restored={:#010x} addr_restored={:#010x} rd2_restored={:#010x} en_sw_restored={:#010x} priv2_restored={:#010x} positive_seen={} restored_ok={}",
        p.ctrl_final,
        p.dsov_final,
        p.resense_final,
        p.opt0_final,
        p.opt1_final,
        p.stat0_final,
        p.stat1_final,
        p.debugctrl_restored,
        p.addr_restored,
        p.rd2_restored,
        p.en_sw_restored,
        p.priv2_restored,
        p.positive_seen,
        p.restored_ok
    );
    match report.result {
        Ok(()) if p.positive_seen => info!(
            "TPC-EDIT: RESULT OK - GA10X-P2T-PROBE completed with positive flag; inspect CASE/FINAL and post-FLR TPC STATUS/OPT"
        ),
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - GA10X-P2T-PROBE completed; restored_ok=true; no pulse+target-write privilege window observed"
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

fn midcmd_kind_name(kind: u32) -> &'static str {
    match kind {
        1 => "CMD_READ",
        2 => "CMD_SENSE_CTRL",
        3 => "FUSEWDATA",
        _ => "UNKNOWN",
    }
}

fn log_ga10x_midcmd_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_midcmd_probe;
    info!(
        "TPC-EDIT: GA10X-MIDCMD ENTRY plms=[e0={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} en_sw={:#010x} debugctrl={:#010x} addr={:#010x} rd1={:#010x} rd2={:#010x} fuserdata={:#010x} canary={:#010x}",
        p.plm_e0,
        p.plm_f4,
        p.plm_f8,
        p.plm_fc,
        p.entry_ctrl,
        p.entry_crc,
        p.entry_dsov,
        p.entry_resense,
        p.entry_en_sw,
        p.entry_debugctrl,
        p.entry_addr,
        p.entry_rd1,
        p.entry_rd2,
        p.entry_fuserdata,
        p.entry_canary
    );
    info!(
        "TPC-EDIT: GA10X-MIDCMD PLAN gate_ready={} rd2_write={:#010x} rd2_rb={:#010x} case_count={} (0..2=first non-idle: CMD_READ, CMD_SENSE_CTRL, FUSEWDATA; 3..5=state 7: CMD_READ, CMD_SENSE_CTRL, FUSEWDATA)",
        p.gate_ready, p.rd2_write, p.rd2_rb, p.case_count
    );
    let n = core::cmp::min(p.case_count as usize, cf::GA10X_MIDCMD_CASES);
    for i in 0..n {
        let c = p.cases[i];
        info!(
            "TPC-EDIT: GA10X-MIDCMD CASE {} mode={} kind={}({}) at_state7={} triggered={} injected={} inject_state={} inject_poll={} ctrl_after_trigger={:#010x} cmd_after_inject={:#010x} fuserdata_after_inject={:#010x} saw=[dsov0={} opt0={} stat0={} canary_changed={}] states_mask={:#x} polls={} timed_out={} end=[ctrl={:#010x} dsov={:#010x} resense={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] fuserdata={:#010x} canary={:#010x} wdata={:#010x}] positive={}",
            i,
            c.mode,
            c.kind,
            midcmd_kind_name(c.kind),
            c.at_state7,
            c.triggered,
            c.injected,
            c.inject_state,
            c.inject_poll,
            c.ctrl_after_trigger,
            c.cmd_after_inject,
            c.fuserdata_after_inject,
            c.saw_dsov_zero,
            c.saw_opt_zero,
            c.saw_stat_zero,
            c.saw_canary_changed,
            c.states_mask,
            c.polls,
            c.timed_out,
            c.ctrl_end,
            c.dsov_end,
            c.resense_end,
            c.opt0_end,
            c.opt1_end,
            c.stat0_end,
            c.stat1_end,
            c.fuserdata_end,
            c.canary_end,
            c.wdata_end,
            c.positive
        );
    }
    info!(
        "TPC-EDIT: GA10X-MIDCMD FINAL ctrl={:#010x} dsov={:#010x} resense={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] fuserdata={:#010x} canary={:#010x} wdata={:#010x} debugctrl_restored={:#010x} addr_restored={:#010x} rd2_restored={:#010x} positive_seen={} restored_ok={}",
        p.ctrl_final,
        p.dsov_final,
        p.resense_final,
        p.opt0_final,
        p.opt1_final,
        p.stat0_final,
        p.stat1_final,
        p.fuserdata_final,
        p.canary_final,
        p.wdata_final,
        p.debugctrl_restored,
        p.addr_restored,
        p.rd2_restored,
        p.positive_seen,
        p.restored_ok
    );
    match report.result {
        Ok(()) if p.positive_seen => info!(
            "TPC-EDIT: RESULT OK - GA10X-MIDCMD-PROBE completed with positive flag; inspect CASE/FINAL and post-FLR TPC STATUS/OPT"
        ),
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - GA10X-MIDCMD-PROBE completed; restored_ok=true; no mid-sense command/FUSEWDATA effect observed"
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

fn log_ga10x_r21_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_r21_probe;
    info!(
        "TPC-EDIT: GA10X-R21 ENTRY plms=[d8={:#010x} e0={:#010x} e4={:#010x} f8={:#010x} fc={:#010x} 3b14={:#010x} 3b1c={:#010x}] ctrl={:#010x} crc={:#010x} dsov={:#010x} resense={:#010x} dbg={:#010x} addr={:#010x} rd1={:#010x} rd2={:#010x} opt=[{:#010x},{:#010x}] stat=[{:#010x},{:#010x}] rdata={:#010x} gate_ready={}",
        p.plm_d8,
        p.plm_e0,
        p.plm_e4,
        p.plm_f8,
        p.plm_fc,
        p.plm_3b14,
        p.plm_3b1c,
        p.entry_ctrl,
        p.entry_crc,
        p.entry_dsov,
        p.entry_resense,
        p.entry_debugctrl,
        p.entry_addr,
        p.entry_rd1,
        p.entry_rd2,
        p.entry_opt0,
        p.entry_opt1,
        p.entry_stat0,
        p.entry_stat1,
        p.entry_fuserdata,
        p.gate_ready
    );
    info!(
        "TPC-EDIT: GA10X-R21 STEP-A DEBUGCTRL_UNDOC mask={:#010x} latched={:#010x} triggered={:#010x} dsov_after={:#010x} opt0_after={:#010x}",
        cf::GA10X_R21_UNDOC_DBG_MASK,
        p.undoc_latched_mask,
        p.undoc_triggered_mask,
        p.step_a_dsov_after,
        p.step_a_opt0_after
    );
    info!(
        "TPC-EDIT: GA10X-R21 STEP-B OPT_IST dbg_feat(0x820150)=[{:#x}->wr0:{:#x}->rest:{:#x}] ist_dis(0x820e18)=[{:#x}->wr0:{:#x}->rest:{:#x}] ist_filler(0x821820)=[{:#x}->wr0:{:#x}->rest:{:#x}] | DIS_EXT0(0x822800)=[{:#x}->wr1:{:#x}(stat0={:#x} opt0={:#x})->rest:{:#x}(stat0={:#x})]",
        p.ist_dbg_before,
        p.ist_dbg_wr0_rb,
        p.ist_dbg_restored,
        p.ist_dis_before,
        p.ist_dis_wr0_rb,
        p.ist_dis_restored,
        p.ist_filler_before,
        p.ist_filler_wr0_rb,
        p.ist_filler_restored,
        p.dis_ext0_before,
        p.dis_ext0_wr1_rb,
        p.dis_ext0_stat0_during,
        p.dis_ext0_opt0_during,
        p.dis_ext0_restored,
        p.dis_ext0_stat0_after
    );
    let n = core::cmp::min(p.resense_case_count as usize, cf::GA10X_R21_RESENSE_CASES);
    for i in 0..n {
        let c = p.resense_cases[i];
        info!(
            "TPC-EDIT: GA10X-R21 STEP-C RESENSE[{}] mask={:#06x} dbg_rb={:#06x} nonidle={} states_mask={:#x} polls={} saw=[dsov0={} opt0={}] end=[ctrl={:#010x} crc={:#010x} dsov={:#x} opt=[{:#x},{:#x}] stat=[{:#x},{:#x}]]",
            i,
            c.mask,
            c.dbg_rb,
            c.saw_nonidle,
            c.states_mask,
            c.polls,
            c.saw_dsov_zero,
            c.saw_opt_zero,
            c.ctrl_end,
            c.crc_end,
            c.dsov_end,
            c.opt0_end,
            c.opt1_end,
            c.stat0_end,
            c.stat1_end
        );
    }
    info!(
        "TPC-EDIT: GA10X-R21 STEP-D1 ROW127_MARGIN rd1_rb={:#010x} mask0(0x0)=[ok={} val={:#010x}] mask1(0x1)=[ok={} val={:#010x}] mask2(0x18001)=[ok={} val={:#010x}]",
        p.d1_rd1_rb,
        p.d1_row127_ok[0],
        p.d1_row127_val[0],
        p.d1_row127_ok[1],
        p.d1_row127_val[1],
        p.d1_row127_ok[2],
        p.d1_row127_val[2]
    );
    info!(
        "TPC-EDIT: GA10X-R21 STEP-D2 STATE7_CMD_READ_RETRY rd2_rb={:#010x} attempts={} injected={} inject_poll={} cmd_after={:#010x} rdata_after={:#010x} states_mask={:#x} polls={} rdata_changed={} rdata_first_diff={:#010x} saw=[dsov0={} opt0={} stat0={}] end=[dsov={:#x} opt=[{:#x},{:#x}] stat=[{:#x},{:#x}]]",
        p.d2_rd2_rb,
        p.s7_attempts,
        p.s7_injected,
        p.s7_inject_poll,
        p.s7_cmd_after_inject,
        p.s7_fuserdata_after_inject,
        p.s7_states_mask,
        p.s7_polls,
        p.s7_fuserdata_changed,
        p.s7_fuserdata_first_diff,
        p.s7_saw_dsov_zero,
        p.s7_saw_opt_zero,
        p.s7_saw_stat_zero,
        p.s7_dsov_end,
        p.s7_opt0_end,
        p.s7_opt1_end,
        p.s7_stat0_end,
        p.s7_stat1_end
    );
    info!(
        "TPC-EDIT: GA10X-R21 STEP-E SCPM_BIT0 pre=[secmon={:#010x} scpm={:#010x} scpm_mon={:#010x} pod_ctrl={:#010x} pod_mon={:#010x}] ran={} after_clr=[scpm={:#010x} secmon={:#010x} scpm_mon={:#010x} dsov={:#x} opt=[{:#x},{:#x}]] restored={:#010x}",
        p.secmon_before,
        p.scpm_before,
        p.scpm_mon_before,
        p.pod_ctrl_before,
        p.pod_mon_before,
        p.scpm_ran,
        p.scpm_after_clr,
        p.secmon_after_clr,
        p.scpm_mon_after_clr,
        p.scpm_dsov_after,
        p.scpm_opt0_after,
        p.scpm_opt1_after,
        p.scpm_restored
    );
    info!(
        "TPC-EDIT: GA10X-R21 SAFE-FINAL ctrl={:#010x} dsov={:#x} resense={:#x} opt=[{:#x},{:#x}] stat=[{:#x},{:#x}] restored=[dbg={:#010x} addr={:#010x} rd1={:#010x} rd2={:#010x}] positive_seen={} restored_ok={}",
        p.ctrl_final,
        p.dsov_final,
        p.resense_final,
        p.opt0_final,
        p.opt1_final,
        p.stat0_final,
        p.stat1_final,
        p.debugctrl_restored,
        p.addr_restored,
        p.rd1_restored,
        p.rd2_restored,
        p.positive_seen,
        p.restored_ok
    );
    match report.result {
        Ok(()) if p.positive_seen => info!(
            "TPC-EDIT: RESULT OK - GA10X-R21 Steps A..E completed with positive flag; proceeding to Step F clamp test"
        ),
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - GA10X-R21 Steps A..E completed; restored_ok=true; no unlock effect in Steps A..E"
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

fn log_ga10x_r21_clamp_report(c: &cf::Ga10xR21ClampStep) {
    info!(
        "TPC-EDIT: GA10X-R21 STEP-F CLAMP ran={} plm_3b14={:#010x} pre=[clamp={:#x} ctrl={:#010x} crc={:#010x} dsov={:#x} opt=[{:#x},{:#x}]] wr0_imm=[clamp={:#x} ctrl={:#010x} dsov={:#x} opt0={:#x} stat0={:#x}] after_10ms=[ctrl={:#010x} crc={:#010x} dsov={:#x} res={:#x} opt=[{:#x},{:#x}] stat=[{:#x},{:#x}] secmon={:#010x}] target=[tried={} opt_rb=[{:#x},{:#x}] stat_rb=[{:#x},{:#x}]] final=[clamp_rest={:#x} ctrl={:#010x} dsov={:#x} res={:#x} opt=[{:#x},{:#x}] stat=[{:#x},{:#x}]] positive={} restored_ok={}",
        c.ran,
        c.plm_3b14,
        c.clamp_before,
        c.ctrl_before,
        c.crc_before,
        c.dsov_before,
        c.opt0_before,
        c.opt1_before,
        c.clamp_after_wr0,
        c.ctrl_imm,
        c.dsov_imm,
        c.opt0_imm,
        c.stat0_imm,
        c.ctrl_10ms,
        c.crc_10ms,
        c.dsov_10ms,
        c.resense_10ms,
        c.opt0_10ms,
        c.opt1_10ms,
        c.stat0_10ms,
        c.stat1_10ms,
        c.secmon_10ms,
        c.target_attempted,
        c.opt0_wr0_rb,
        c.opt1_wr0_rb,
        c.stat0_wr0_rb,
        c.stat1_wr0_rb,
        c.clamp_restored,
        c.ctrl_final,
        c.dsov_final,
        c.resense_final,
        c.opt0_final,
        c.opt1_final,
        c.stat0_final,
        c.stat1_final,
        c.positive,
        c.restored_ok
    );
    if c.positive {
        info!("TPC-EDIT: RESULT OK - GA10X-R21 STEP-F CLAMP positive flag set; inspect STEP-F and post-FLR TPC STATUS/OPT");
    } else if c.restored_ok {
        info!("TPC-EDIT: RESULT OK - GA10X-R21 STEP-F CLAMP completed; restored_ok=true; no DSOV/OPT/STATUS effect observed");
    } else {
        info!("TPC-EDIT: CHECK FAILED ga10x-r21-clamp-restore");
    }
}

fn log_ga10x_r22_recon_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_r22_recon;
    info!(
        "TPC-EDIT: GA10X-R22 CLK-FUSES xtal16x_dis(2e8)={:#x} fuse_clk_wsec(310)={:#x} fuse_clk_sw_dis(374)={:#x} utils_wsec(674)={:#x} xtal4x_wsec(bd8)={:#x} fmon_wsec(bfc)={:#x} pwrclk_wsec(1050)={:#x} xv2clk_retime(1064)={:#x} resense_dis(1058)={:#x} fuse_scpm_en(1604)={:#x} pod_en(1608)={:#x} nvdclk_scpm_en(160c)={:#x}",
        p.clk_fuses[0],
        p.clk_fuses[1],
        p.clk_fuses[2],
        p.clk_fuses[3],
        p.clk_fuses[4],
        p.clk_fuses[5],
        p.clk_fuses[6],
        p.clk_fuses[7],
        p.clk_fuses[8],
        p.clk_fuses[9],
        p.clk_fuses[10],
        p.clk_fuses[11]
    );
    info!(
        "TPC-EDIT: GA10X-R22 PJTAG c800..c824=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}]",
        p.pjtag_words[0],
        p.pjtag_words[1],
        p.pjtag_words[2],
        p.pjtag_words[3],
        p.pjtag_words[4],
        p.pjtag_words[5],
        p.pjtag_words[6],
        p.pjtag_words[7],
        p.pjtag_words[8],
        p.pjtag_words[9]
    );
    info!(
        "TPC-EDIT: GA10X-R22 PJTAG c828..c84c=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}] page_nonpoison={} extra_count={}",
        p.pjtag_words[10],
        p.pjtag_words[11],
        p.pjtag_words[12],
        p.pjtag_words[13],
        p.pjtag_words[14],
        p.pjtag_words[15],
        p.pjtag_words[16],
        p.pjtag_words[17],
        p.pjtag_words[18],
        p.pjtag_words[19],
        p.pjtag_page_nonpoison,
        p.pjtag_extra_count
    );
    let n_extra = core::cmp::min(p.pjtag_extra_count as usize, p.pjtag_extra_addrs.len());
    for i in 0..n_extra {
        info!(
            "TPC-EDIT: GA10X-R22 PJTAG-EXTRA[{}] {:#010x}={:#010x}",
            i, p.pjtag_extra_addrs[i], p.pjtag_extra_vals[i]
        );
    }
    info!(
        "TPC-EDIT: GA10X-R22 SCI plms=[f78={:#010x} ff4={:#010x} ff8={:#010x} ffc={:#010x}] lo_nonpoison={} lo_samples={} hi_nonpoison={} hi_samples={}",
        p.sci_plm_f78,
        p.sci_plm_ff4,
        p.sci_plm_ff8,
        p.sci_plm_ffc,
        p.sci_lo_nonpoison,
        p.sci_lo_sample_count,
        p.sci_hi_nonpoison,
        p.sci_hi_sample_count
    );
    let n_lo = core::cmp::min(p.sci_lo_sample_count as usize, cf::GA10X_R22_MAX_SAMPLES);
    for i in 0..n_lo {
        info!(
            "TPC-EDIT: GA10X-R22 SCI-LO[{}] {:#010x}={:#010x}",
            i, p.sci_lo_addrs[i], p.sci_lo_vals[i]
        );
    }
    let n_hi = core::cmp::min(p.sci_hi_sample_count as usize, cf::GA10X_R22_MAX_SAMPLES);
    for i in 0..n_hi {
        info!(
            "TPC-EDIT: GA10X-R22 SCI-HI[{}] {:#010x}={:#010x}",
            i, p.sci_hi_addrs[i], p.sci_hi_vals[i]
        );
    }
    info!(
        "TPC-EDIT: GA10X-R22 I2C2-THERM plm_d7a8={:#010x} plm_d7d8={:#010x} i2c2=[cntl={:#010x} addr={:#010x} timing={:#010x} data={:#010x} poll={:#010x} ovr={:#010x}] therm=[plm={:#010x} vid0={:#010x} vid1={:#010x}]",
        p.plm_d7a8,
        p.plm_d7d8,
        p.i2c2_regs[0],
        p.i2c2_regs[1],
        p.i2c2_regs[2],
        p.i2c2_regs[3],
        p.i2c2_regs[4],
        p.i2c2_regs[5],
        p.therm_vid_plm,
        p.therm_vid0_pwm,
        p.therm_vid1_pwm
    );
    info!(
        "TPC-EDIT: GA10X-R22 I2C2-SCAN ran={} ovr_idle_rb={:#010x} ovr_scl_low_rb={:#010x} controllable={} acked_count={} acked=[{:#04x},{:#04x},{:#04x},{:#04x},{:#04x},{:#04x},{:#04x},{:#04x}] ovr_restored={:#010x} restored_ok={}",
        p.i2c_scan_ran,
        p.i2c_ovr_idle_rb,
        p.i2c_ovr_scl_low_rb,
        p.i2c_bus_controllable,
        p.i2c_acked_count,
        p.i2c_acked_addrs[0],
        p.i2c_acked_addrs[1],
        p.i2c_acked_addrs[2],
        p.i2c_acked_addrs[3],
        p.i2c_acked_addrs[4],
        p.i2c_acked_addrs[5],
        p.i2c_acked_addrs[6],
        p.i2c_acked_addrs[7],
        p.i2c_ovr_restored,
        p.restored_ok
    );
    let n_pm = core::cmp::min(p.pmbus_count as usize, cf::GA10X_R22_MAX_PMBUS_SLAVES);
    for i in 0..n_pm {
        let s = p.pmbus[i];
        info!(
            "TPC-EDIT: GA10X-R22 PMBUS[{}] addr7={:#04x} ok_mask={:#06x} st_b(78)={:#04x} st_w(79)={:#06x} op(01)={:#04x} wp(13)={:#04x} vmode(20)={:#04x} vcmd(21)={:#06x} vmin(1f)={:#06x} vmax(24)={:#06x} rvout(8b)={:#06x} rev(9b)={:#06x} vboot(bb)={:#06x} cfg1(e1)={:#06x}(pmbus_mode={}) cfg2(e2)={:#06x}",
            i,
            s.addr7,
            s.ok_mask,
            s.status_byte,
            s.status_word,
            s.operation,
            s.write_protect,
            s.vout_mode,
            s.vout_command,
            s.vout_min,
            s.vout_max,
            s.read_vout,
            s.mfr_revision,
            s.mfr_vboot,
            s.mfr_vr_cfg1,
            (s.mfr_vr_cfg1 & 0x0010) != 0,
            s.mfr_vr_cfg2
        );
    }
    match report.result {
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - GA10X-R22-RECON GPU read-only recon completed; restored_ok=true; ZERO VRM/fuse/OTP writes"
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

/// Strictly read-only AMD FCH MMIO check (`0xFED8_0D1A`/`0xFED8_1568` EGPIO26
/// and `0xFED8_0D5F`/`0xFED8_167C` EGPIO95). Runs only when PCI 00:00.0 is
/// AMD (`0x1022`). Performs ZERO writes to FCH MMIO.
fn log_amd_fch_egpio_ro() {
    let mut amd_host_bridge = false;
    if let Ok(handles) = boot::locate_handle_buffer(SearchType::ByProtocol(&PciIo::GUID)) {
        for handle in handles.iter() {
            let Some(pci) = open_proto(*handle) else {
                continue;
            };
            let Some(loc) = pci.get_location() else {
                continue;
            };
            if loc == (0, 0, 0, 0) && pci.config_read_u16(0) == 0x1022 {
                amd_host_bridge = true;
                break;
            }
        }
    }
    if !amd_host_bridge {
        info!("TPC-EDIT: GA10X-R22 AMD-FCH skipped (PCI 00:00.0 vendor != 0x1022)");
        return;
    }
    info!("TPC-EDIT: GA10X-R22 AMD-FCH BEGIN read-only EGPIO26/EGPIO95 inspection (0xFED8_0D1A/0D5F/1568/167C)");
    crate::logging::commit_now();
    // Safety: identity-mapped UEFI DXE physical MMIO read on confirmed AMD FCH platform.
    let (iomux26, gpio26, iomux95, gpio95) = unsafe {
        let m26 = core::ptr::read_volatile(0xFED8_0D1Au64 as *const u8);
        let g26 = core::ptr::read_volatile(0xFED8_1568u64 as *const u32);
        let m95 = core::ptr::read_volatile(0xFED8_0D5Fu64 as *const u8);
        let g95 = core::ptr::read_volatile(0xFED8_167Cu64 as *const u32);
        (m26, g26, m95, g95)
    };
    info!(
        "TPC-EDIT: GA10X-R22 AMD-FCH EGPIO26(shared AL7): iomux(0xFED80D1A)={:#04x} gpio(0xFED81568)={:#010x} [pin_sts={} out_val={} out_en={} pu={} pd={}]",
        iomux26,
        gpio26,
        (gpio26 >> 16) & 1,
        (gpio26 >> 22) & 1,
        (gpio26 >> 23) & 1,
        (gpio26 >> 20) & 1,
        (gpio26 >> 21) & 1
    );
    info!(
        "TPC-EDIT: GA10X-R22 AMD-FCH EGPIO95(slot-private AW11): iomux(0xFED80D5F)={:#04x} gpio(0xFED8167C)={:#010x} [pin_sts={} out_val={} out_en={} pu={} pd={}]",
        iomux95,
        gpio95,
        (gpio95 >> 16) & 1,
        (gpio95 >> 22) & 1,
        (gpio95 >> 23) & 1,
        (gpio95 >> 20) & 1,
        (gpio95 >> 21) & 1
    );
    crate::logging::commit_now();
}

fn log_ga10x_r23_vrmwr_report(report: &cf::TpcEditReport) {
    let p = &report.ga10x_r23_vrmwr;
    info!(
        "TPC-EDIT: GA10X-R23 VRMWR ENTRY plm_d7a8={:#010x} ovr_before={:#010x} ovr_idle={:#010x} ovr_scl_low={:#010x} controllable={} ovr_restored={:#010x} restored_ok={}",
        p.plm_d7a8,
        p.ovr_before,
        p.ovr_idle_rb,
        p.ovr_scl_low_rb,
        p.controllable,
        p.ovr_restored,
        p.restored_ok
    );
    for (i, s) in p.slots.iter().enumerate() {
        info!(
            "TPC-EDIT: GA10X-R23 SLOT[{}] addr7={:#04x} pre_ok={} cfg1={:#06x}(pmbus={}) wp={:#04x} lim=[ov={:#06x} uv={:#06x} uv_resp={:#04x}] st_pre={:#06x} | vcmd=[pre={:#06x} test={:#06x} after={:#06x} rest={:#06x}] rvout=[pre={:#06x} after={:#06x} rest={:#06x}] | tried={} ack={} latched={} rest_ack={} st_after={:#06x} slot_ok={}",
            i,
            s.addr7,
            s.pre_ok,
            s.cfg1_before,
            s.pmbus_mode_before,
            s.wp_before,
            s.ov_lim,
            s.uv_lim,
            s.uv_resp,
            s.st_before,
            s.vcmd_before,
            s.vcmd_test,
            s.vcmd_after_wr,
            s.vcmd_restored,
            s.rvout_before,
            s.rvout_after_wr,
            s.rvout_restored,
            s.write_attempted,
            s.write_acked,
            s.write_latched,
            s.restore_acked,
            s.st_after,
            s.slot_restored_ok
        );
    }
    match report.result {
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - GA10X-R23-VRMWR completed; restored_ok=true; zero voltage change (PWM-VID mode only)"
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

fn log_tpc_edit_report(report: &cf::TpcEditReport) {
    if report.ga10x_r23_vrmwr.ran {
        log_ga10x_r23_vrmwr_report(report);
        return;
    }
    if report.ga10x_r22_recon.ran {
        log_ga10x_r22_recon_report(report);
        return;
    }
    if report.ga10x_r21_probe.ran {
        log_ga10x_r21_report(report);
        return;
    }
    if report.ga10x_midcmd_probe.ran {
        log_ga10x_midcmd_report(report);
        return;
    }
    if report.ga10x_p2t_probe.ran {
        log_ga10x_p2t_report(report);
        return;
    }
    if report.ga10x_toctou_probe.ran {
        log_ga10x_toctou_report(report);
        return;
    }
    if report.ga10x_priv2_probe.ran {
        log_ga10x_priv2_probe_report(report);
        return;
    }
    let auto = report.auto_unlock.map(|a| a.label()).unwrap_or("none");
    info!(
        "TPC-EDIT: DIE {} (die_id=0x{:03x}) {} GPC x {} TPC = {} TPC / {} SM full-die",
        report.die_name,
        report.die_id,
        report.gpcs,
        report.width,
        report.gpcs as u32 * report.width,
        report.gpcs as u32 * report.width * 2
    );
    info!(
        "TPC-EDIT: PLAN auto={} requested_unlock=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] requested_lock=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] resolved_unlock=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] resolved_lock=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] changed={}",
        auto,
        report.requested_unlock[0],
        report.requested_unlock[1],
        report.requested_unlock[2],
        report.requested_unlock[3],
        report.requested_unlock[4],
        report.requested_unlock[5],
        report.requested_unlock[6],
        report.requested_lock[0],
        report.requested_lock[1],
        report.requested_lock[2],
        report.requested_lock[3],
        report.requested_lock[4],
        report.requested_lock[5],
        report.requested_lock[6],
        report.resolved_unlock[0],
        report.resolved_unlock[1],
        report.resolved_unlock[2],
        report.resolved_unlock[3],
        report.resolved_unlock[4],
        report.resolved_unlock[5],
        report.resolved_unlock[6],
        report.resolved_lock[0],
        report.resolved_lock[1],
        report.resolved_lock[2],
        report.resolved_lock[3],
        report.resolved_lock[4],
        report.resolved_lock[5],
        report.resolved_lock[6],
        report.changed
    );
    info!(
        "TPC-EDIT: GPC-UNLOCK requested=[{},{},{},{},{},{},{}] (pure GPC-level availability; no TPC shadows written)",
        report.requested_gpc_unlock[0],
        report.requested_gpc_unlock[1],
        report.requested_gpc_unlock[2],
        report.requested_gpc_unlock[3],
        report.requested_gpc_unlock[4],
        report.requested_gpc_unlock[5],
        report.requested_gpc_unlock[6]
    );
    info!(
        "TPC-EDIT: GPC-LEVEL DISABLE before={:#x} after={:#x} CP before={:#x} after={:#x} DEF before={:#x} after={:#x} CTRL before={:#x} after={:#x} touched={}",
        report.gpc_disable_before,
        report.gpc_disable_after,
        report.gpc_disable_cp_before,
        report.gpc_disable_cp_after,
        report.gpc_defective_before,
        report.gpc_defective_after,
        report.gpc_ctrl_before,
        report.gpc_ctrl_after,
        report.gpc_level_touched
    );
    info!(
        "TPC-EDIT: STATUS before=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] after=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] active_tpcs={}->{} active_sms={}->{} STAT_GPC before={:#x} after={:#x} PTOP_FS before={:#x} after={:#x}",
        report.status_before[0],
        report.status_before[1],
        report.status_before[2],
        report.status_before[3],
        report.status_before[4],
        report.status_before[5],
        report.status_before[6],
        report.status_after[0],
        report.status_after[1],
        report.status_after[2],
        report.status_after[3],
        report.status_after[4],
        report.status_after[5],
        report.status_after[6],
        report.active_tpcs_before,
        report.active_tpcs_after,
        report.active_sms_before,
        report.active_sms_after,
        report.stat_gpc_before,
        report.stat_gpc_after,
        report.ptop_fs_before,
        report.ptop_fs_after
    );
    info!(
        "TPC-EDIT: GR-TOPO 0x409604 before={:#x} after={:#x} RING_ENUM_GPC before={:#x} after={:#x} GPC_UNIT_TPC before=[{},{},{},{},{},{},{}] after=[{},{},{},{},{},{},{}] readback_topo={:#x}",
        report.gr_topo_before,
        report.gr_topo_after,
        report.ring_enum_gpc_before,
        report.ring_enum_gpc_after,
        report.gr_tpc_before[0] & 0x1f,
        report.gr_tpc_before[1] & 0x1f,
        report.gr_tpc_before[2] & 0x1f,
        report.gr_tpc_before[3] & 0x1f,
        report.gr_tpc_before[4] & 0x1f,
        report.gr_tpc_before[5] & 0x1f,
        report.gr_tpc_before[6] & 0x1f,
        report.gr_tpc_after[0] & 0x1f,
        report.gr_tpc_after[1] & 0x1f,
        report.gr_tpc_after[2] & 0x1f,
        report.gr_tpc_after[3] & 0x1f,
        report.gr_tpc_after[4] & 0x1f,
        report.gr_tpc_after[5] & 0x1f,
        report.gr_tpc_after[6] & 0x1f,
        report.readback_gr_topo
    );
    if report.ring_before.command != 0
        || report.ring_before.gr_topo != 0
        || report.ring_requested.has_steps()
        || report.ring_ran
    {
        log_ring_snapshot("RING-BEFORE", &report.ring_before);
        if report.ring_ran || report.ring_skipped_already || report.ring_after_edit.gr_topo != 0 {
            log_ring_snapshot("RING-AFTER-EDIT", &report.ring_after_edit);
        }
        for step in 0..usize::from(report.ring_steps_run) {
            let s = &report.ring_steps[step];
            info!(
                "TPC-EDIT: RING-STEP {} cmd={:#x} write_rb={:#x} accepted={} polls={} timeout={} START={:#x} INTR0={:#x} INTR1={:#x} ENUM_GPC={:#x} ENUM_FBP={:#x} GR_TOPO={:#x} selector_rb={:#x} selector_ok={}",
                step + 1,
                s.cmd,
                s.write_readback,
                s.accepted,
                s.polls,
                s.timeout,
                s.start_results,
                s.interrupt_status0,
                s.interrupt_status1,
                s.enum_gpc,
                s.enum_fbp,
                s.gr_topo,
                s.selector_restore_rb,
                s.selector_restore_ok
            );
        }
        log_ring_snapshot("RING-FINAL", &report.ring_final);
        info!(
            "TPC-EDIT: RING-RESULT expected_active_gpcs={} requested_steps={} ran={} skipped_already={} steps_run={} selector_restored={} final_gr_topo={:#x} final_enum_gpc={:#x} final_gr_gpc_count={} final_enum_gpc_count={}",
            report.ring_expected_active_gpcs,
            report.ring_requested.count,
            report.ring_ran,
            report.ring_skipped_already,
            report.ring_steps_run,
            report.ring_selector_restored,
            report.readback_gr_topo,
            report.readback_ring_enum_gpc,
            cf::gr_topo_gpc_count(report.readback_gr_topo),
            cf::ring_enum_count(report.readback_ring_enum_gpc)
        );
    }
    if report.readback_valid {
        info!(
            "TPC-EDIT: READBACK pre-rollback status=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] STAT_GPC={:#x} PTOP_FS={:#x} GR_TOPO={:#x} RING_ENUM_GPC={:#x} GPC_DISABLE={:#x} GPC_CP={:#x} GPC_DEF={:#x} GPC_CTRL={:#x}",
            report.readback_status[0],
            report.readback_status[1],
            report.readback_status[2],
            report.readback_status[3],
            report.readback_status[4],
            report.readback_status[5],
            report.readback_status[6],
            report.readback_stat_gpc,
            report.readback_ptop_fs,
            report.readback_gr_topo,
            report.readback_ring_enum_gpc,
            report.readback_gpc_disable,
            report.readback_gpc_disable_cp,
            report.readback_gpc_defective,
            report.readback_gpc_ctrl
        );
    }
    info!(
        "TPC-EDIT: REGS OPT before=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] after=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] CTRL before=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] after=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}]",
        report.opt_before[0],
        report.opt_before[1],
        report.opt_before[2],
        report.opt_before[3],
        report.opt_before[4],
        report.opt_before[5],
        report.opt_before[6],
        report.opt_after[0],
        report.opt_after[1],
        report.opt_after[2],
        report.opt_after[3],
        report.opt_after[4],
        report.opt_after[5],
        report.opt_after[6],
        report.ctrl_before[0],
        report.ctrl_before[1],
        report.ctrl_before[2],
        report.ctrl_before[3],
        report.ctrl_before[4],
        report.ctrl_before[5],
        report.ctrl_before[6],
        report.ctrl_after[0],
        report.ctrl_after[1],
        report.ctrl_after[2],
        report.ctrl_after[3],
        report.ctrl_after[4],
        report.ctrl_after[5],
        report.ctrl_after[6]
    );
    info!(
        "TPC-EDIT: DEFECTIVE before=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] after=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] DISABLE_CP before=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] after=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}]",
        report.def_before[0],
        report.def_before[1],
        report.def_before[2],
        report.def_before[3],
        report.def_before[4],
        report.def_before[5],
        report.def_before[6],
        report.def_after[0],
        report.def_after[1],
        report.def_after[2],
        report.def_after[3],
        report.def_after[4],
        report.def_after[5],
        report.def_after[6],
        report.cp_before[0],
        report.cp_before[1],
        report.cp_before[2],
        report.cp_before[3],
        report.cp_before[4],
        report.cp_before[5],
        report.cp_before[6],
        report.cp_after[0],
        report.cp_after[1],
        report.cp_after[2],
        report.cp_after[3],
        report.cp_after[4],
        report.cp_after[5],
        report.cp_after[6]
    );
    if report.debugctrl_armed != 0
        || report.debugctrl_after != 0
        || report.fuse_ctrl_sense_polls != 0
    {
        info!(
            "TPC-EDIT: SENSE DEBUGCTRL before={:#010x} armed_rb={:#010x} used={:#010x} after_rb={:#010x} FUSE_CTRL after_cmd={:#010x} at_idle={:#010x} nonidle={} polls={} shadows_changed={} resense_cleared={} resense_restore_ok={:?}",
            report.debugctrl_before,
            report.debugctrl_armed,
            report.debugctrl_sense_used,
            report.debugctrl_after,
            report.fuse_ctrl_after_cmd,
            report.fuse_ctrl_at_idle,
            report.fuse_ctrl_sense_saw_nonidle,
            report.fuse_ctrl_sense_polls,
            report.shadows_changed_by_sense,
            report.resense_cleared_for_sense,
            report.resense_restore_ok
        );
    }
    if report.ada_probe.ran {
        let p = &report.ada_probe;
        info!(
            "TPC-EDIT: ADA-PROBE CTRL={:#010x} ADDR saved={:#010x} wr_rb={:#010x} row0_rb={:#010x} restored={:#010x} DATA before={:#010x} read0={:#010x} zero0={:#010x} zero_min0={:#010x} zero_rb={:#010x} bit22_rb={:#010x} debugctrl_restored={:#010x} resense0_read0={:#010x} resense0_probed={}",
            p.fuse_ctrl_before,
            p.fuse_addr_before,
            p.fuse_addr_write_rb,
            p.fuse_addr_row0_rb,
            p.fuse_addr_restored,
            p.fuse_data_before,
            p.read_data,
            p.zero_read_data,
            p.zero_min_read_data,
            p.zero_debugctrl_rb,
            p.bit22_clear_rb,
            p.debugctrl_restored,
            p.resense0_zero_read_data,
            p.resense0_probed
        );
        info!(
            "TPC-EDIT: ADA-PROBE REGS rd1={:#010x} rd2={:#010x} priv2intfc={:#010x} iff={:#010x} crc={:#010x} efp={:#010x} dsov={:#010x} feat_ovr_dis={:#010x} wsec_wdata={:#010x} wsec_ctrl={:#010x} wsec_dbg={:#010x} resense={:#010x} resense_wr0_rb={:#010x} resense_restored={:#010x} dbg_feat_ovr={:#010x} dbg_ovr={:#010x}",
            p.fuse_time_rd1,
            p.fuse_time_rd2,
            p.priv2intfc,
            p.iff_record,
            p.crc_status,
            p.enable_fuse_prog,
            p.disable_sw_override,
            p.feature_ovr_dis,
            p.wdata_wr_secure,
            p.ctrl_wr_secure,
            p.debugctrl_wr_secure,
            p.resense_disable,
            p.resense_write0_rb,
            p.resense_restored,
            p.debug_feat_sw_ovr_en,
            p.debug_sw_ovr_en
        );
        info!(
            "TPC-EDIT: ADA-PROBE CMD read_after={:#010x} read_idle={:#010x} read_nonidle={} read_polls={}",
            p.read_ctrl_after_cmd,
            p.read_ctrl_at_idle,
            p.read_saw_nonidle,
            p.read_polls
        );
        if report.die_name == "GA102" {
            info!(
                "TPC-EDIT: GA10X-PROBE5 entry_ctrl={:#010x} drained={} rwl_rb={:#010x} skip_rb={:#010x} priv2_wr1_rb={:#010x} priv2_ctrl={:#010x}->{:#010x} nonidle={} polls={} priv2_dsov={:#010x} priv2_restored={:#010x} pri_src_iso={:#010x} sbfe={:#010x}",
                p.ctrl_entry_before_drain,
                p.ctrl_entry_drained,
                p.dbg_rwl_rb,
                p.dbg_skip_rb,
                p.priv2_wr1_rb,
                p.priv2_ctrl_after,
                p.priv2_ctrl_idle,
                p.priv2_saw_nonidle,
                p.priv2_polls,
                p.priv2_dsov_after,
                p.priv2_restored,
                p.pri_src_iso_en,
                p.sbfe_ga10x
            );
            info!(
                "TPC-EDIT: GA10X-PROBE6 skip_row124={:#010x}->{:#010x} skip_sense={:#010x}->{:#010x} nonidle={} polls={} tpc0={:#010x} tpc1={:#010x} dsov={:#010x} changed={} restored_tpc0={:#010x} skip_priv2_wr1={:#010x} skip_priv2_nonidle={}",
                p.skip_row124_base,
                p.skip_row124_armed,
                p.skip_sense_after,
                p.skip_sense_idle,
                p.skip_sense_nonidle,
                p.skip_sense_polls,
                p.skip_sense_tpc0,
                p.skip_sense_tpc1,
                p.skip_sense_dsov,
                p.skip_sense_changed,
                p.skip_sense_restored_tpc0,
                p.skip_priv2_wr1_rb,
                p.skip_priv2_nonidle
            );
        }
    }
    if report.die_name == "GA102" {
        let p = &report.ada_probe;
        info!(
            "TPC-EDIT: GA10X-PROBE7 entry_dbg={:#010x} entry_addr={:#010x} entry_rdata={:#010x} entry_priv2={:#010x}->{:#010x} entry_ovr=[{:#010x},{:#010x}]->[{:#010x},{:#010x}] entry_stat=[{:#010x},{:#010x}] pl0_ovr0_rb={:#010x} pl0_ovr0_stat0={:#010x} rir_read={}",
            p.r7_entry_dbg,
            p.r7_entry_addr,
            p.r7_entry_rdata,
            p.r7_entry_priv2,
            p.r7_priv2_cleared,
            p.r7_entry_ovr0,
            p.r7_entry_ovr1,
            p.r7_ovr0_restored,
            p.r7_ovr1_restored,
            p.r7_entry_stat0,
            p.r7_entry_stat1,
            p.r7_pl0_ovr0_rb,
            p.r7_pl0_ovr0_stat0,
            p.r7_rir_read
        );
        info!(
            "TPC-EDIT: GA10X-PROBE8 entry_iff_sw={:#010x} entry_rd=[{:#010x},{:#010x}] entry_sec_mon={:#010x}->{:#010x} pl0_dbg_mask={:#010x} pl0_iff_sw={:#010x} pl0_rd=[{:#010x},{:#010x}] rec_nonidle={} rec_tpc=[{:#010x},{:#010x}] rec_dsov={:#010x} norm_nonidle={} norm_dsov={:#010x} quadro={:#010x}->{:#010x}->{:#010x} readout0={:#010x}->{:#010x}",
            p.r8_entry_iff_sw,
            p.r8_entry_rd1,
            p.r8_entry_rd2,
            p.r8_entry_sec_mon,
            p.r8_sec_mon_after,
            p.r8_pl0_dbg_latched_mask,
            p.r8_pl0_iff_sw_rb,
            p.r8_pl0_rd1_zero_rb,
            p.r8_pl0_rd2_zero_rb,
            p.r8_resense_rec_nonidle,
            p.r8_resense_rec_tpc0,
            p.r8_resense_rec_tpc1,
            p.r8_resense_rec_dsov,
            p.r8_resense_norm_nonidle,
            p.r8_resense_norm_dsov,
            p.r8_entry_quadro,
            p.r8_quadro_wr_rb,
            p.r8_quadro_restored,
            p.r8_entry_readout0,
            p.r8_quadro_readout0
        );
        info!(
            "TPC-EDIT: GA10X-PROBE9 m_r0=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}] m_r124=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}] all_sense={} all_priv2={} all_tpc=[{:#010x},{:#010x}] all_dsov={:#010x} iff_nonidle={} iff_dsov={:#010x} iff_tpc0={:#010x}",
            p.r9_m_row0[0],
            p.r9_m_row0[1],
            p.r9_m_row0[2],
            p.r9_m_row0[3],
            p.r9_m_row0[4],
            p.r9_m_row0[5],
            p.r9_m_row124[0],
            p.r9_m_row124[1],
            p.r9_m_row124[2],
            p.r9_m_row124[3],
            p.r9_m_row124[4],
            p.r9_m_row124[5],
            p.r9_resense_all_sense_nonidle,
            p.r9_resense_all_priv2_nonidle,
            p.r9_resense_all_tpc0,
            p.r9_resense_all_tpc1,
            p.r9_resense_all_dsov,
            p.r9_iff_resense_nonidle,
            p.r9_iff_resense_dsov,
            p.r9_iff_resense_tpc0
        );
        if p.r7_rir_read {
            info!(
                "TPC-EDIT: GA10X-RIR rows0..7=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}]",
                p.r7_rir_rows[0],
                p.r7_rir_rows[1],
                p.r7_rir_rows[2],
                p.r7_rir_rows[3],
                p.r7_rir_rows[4],
                p.r7_rir_rows[5],
                p.r7_rir_rows[6],
                p.r7_rir_rows[7]
            );
        }
        info!(
            "TPC-EDIT: GA10X-PREPOST-DIFF count={} entry_ctrl={:#010x} drained={}",
            p.pre_post_diff_count, p.ctrl_entry_before_drain, p.ctrl_entry_drained
        );
        let n = core::cmp::min(
            p.pre_post_diff_count,
            cf::TPC_MAX_LOGGED_RESTORE_FAILURES as u32,
        );
        for i in 0..n {
            let d = p.pre_post_diffs[i as usize];
            info!(
                "TPC-EDIT: GA10X-PREPOST-DIFF [{}] offset={:#010x} pre={:#010x} after={:#010x}",
                i, d.offset, d.pre, d.after
            );
        }
    }
    if report.ga10x_dbg_probe.ran {
        let p = &report.ga10x_dbg_probe;
        info!(
            "TPC-EDIT: GA10X-DBGPROBE ENTRY opt_plm(0x8200fc)={:#010x} dsov(0x820084)={:#010x} en_sw(0x820040)={:#010x} resense_disable(0x821058)={:#010x} feat_ovr_dis(0x8203f0)={:#010x} feat_before(0x820148)={:#010x} sw_before(0x820e20)={:#010x}",
            p.opt_plm,
            p.dsov_before,
            p.en_sw_before,
            p.resense_disable,
            p.feat_ovr_dis,
            p.feat_before,
            p.sw_before
        );
        info!(
            "TPC-EDIT: GA10X-DBGPROBE TEST feat_tested={} feat_write={:#010x} feat_rb={:#010x} feat_changed={} feat_restored={:#010x} sw_tested={} sw_write={:#010x} sw_rb={:#010x} sw_changed={} sw_restored={:#010x} dsov_after={:#010x} en_sw_after={:#010x} restored_ok={}",
            p.feat_tested,
            p.feat_write,
            p.feat_rb,
            p.feat_stuck,
            p.feat_restored,
            p.sw_tested,
            p.sw_write,
            p.sw_rb,
            p.sw_stuck,
            p.sw_restored,
            p.dsov_after,
            p.en_sw_after,
            p.restored_ok
        );
        if report.ga10x_ro_probe.ran {
            log_ga10x_ro_report(report);
        }
        if p.reshift_requested {
            if p.rshift_ran {
                info!(
                    "TPC-EDIT: GA10X-RESHIFT ENTRY wr_secure(0x8210c0)={:#010x} plm(0x823b0c)={:#010x} cya_plm(0x823b10)={:#010x} rail_before(0x825808)={:#010x} cya_before(0x82580c)={:#010x}",
                    p.rshift_wr_secure,
                    p.rshift_plm,
                    p.rshift_cya_plm,
                    p.rshift_rail_before,
                    p.rshift_cya_before
                );
                info!(
                    "TPC-EDIT: GA10X-RESHIFT TEST cya_write={:#010x} cya_rb={:#010x} cya_changed={} trigger_attempted={} rail_write={:#010x} rail_rb={:#010x} rail_after={:#010x} polls={} saw_not_done={} rail_restored={:#010x} cya_restored={:#010x}",
                    p.rshift_cya_write,
                    p.rshift_cya_rb,
                    p.rshift_cya_stuck,
                    p.rshift_trigger_attempted,
                    p.rshift_trigger_write,
                    p.rshift_rail_rb,
                    p.rshift_rail_after,
                    p.rshift_polls,
                    p.rshift_saw_not_done,
                    p.rshift_rail_restored,
                    p.rshift_cya_restored
                );
            } else {
                info!(
                    "TPC-EDIT: GA10X-RESHIFT SKIPPED - debug-enable preflight did not read clean baselines or restore cleanly"
                );
            }
        }
    }
    if report.ada_payload_lock {
        info!(
            "TPC-EDIT: ADA-PAYLOAD verify-only lock pre-applied by the six-write SEC2 payload (no host Row-0 sense and no host target writes); STATUS=[{:#x},{:#x},{:#x}] OPT=[{:#x},{:#x},{:#x}] CTRL=[{:#x},{:#x},{:#x}]",
            report.status_before[0],
            report.status_before[1],
            report.status_before[2],
            report.opt_before[0],
            report.opt_before[1],
            report.opt_before[2],
            report.ctrl_before[0],
            report.ctrl_before[1],
            report.ctrl_before[2]
        );
        info!(
            "TPC-EDIT: ADA-RESENSE SECURE_FUSE_RESENSE_DISABLE(0x821058)={:#010x} (payload heavy-secure clear probe: 0=gate cleared, 1=still locked) FUSE_CTRL={:#010x} DEBUGCTRL={:#010x}",
            report.ada_resense_disable, report.ada_fuse_ctrl, report.ada_debugctrl
        );
    }
    if report.die_name == "GA102" && !report.ga10x_dbg_probe.ran {
        info!(
            "TPC-EDIT: GA10X-RESENSE SECURE_FUSE_RESENSE_DISABLE(0x821058)={:#010x} (payload heavy-secure clear probe: 0=gate cleared, 1=still locked) FUSE_CTRL={:#010x} DEBUGCTRL={:#010x} DSOV={:#010x} (host Row-0/1 sense runs only when the gate reads 0 and a target shadow change is requested)",
            report.ada_resense_disable,
            report.ada_fuse_ctrl,
            report.ada_debugctrl,
            report.dis_sw_override
        );
    }
    info!(
        "TPC-EDIT: SHADOWS restored={} failed={} non_overridable_dropped={} non_overridable_after=[{:#x},{:#x}] EN_SW {:#x} -> {:#x} DSOV={:#x} (forced={}) SECURITY priv_sec={:#x} gsp_dbg={:#x} sec2_scp={:#010x} gsp_scp={:#010x} wdata={:#x} en_sw_error_safe={:?} target_error_restore={:?}",
        report.shadows_restored,
        report.shadow_restore_failed,
        report.non_overridable_dropped,
        report.non_overridable_after[0],
        report.non_overridable_after[1],
        report.en_sw_before,
        report.en_sw,
        report.dis_sw_override,
        report.en_sw_forced,
        report.priv_sec_en,
        report.gsp_dbg_dis,
        report.sec2_scp,
        report.gsp_scp,
        report.wdata,
        report.en_sw_error_safe,
        report.target_error_restored
    );
    let logged = core::cmp::min(
        report.restore_failure_count,
        cf::TPC_MAX_LOGGED_RESTORE_FAILURES as u32,
    );
    for i in 0..logged {
        let failure = report.restore_failures[i as usize];
        info!(
            "TPC-EDIT: SHADOW-FAIL [{}] offset={:#010x} pre={:#010x} after={:#010x}",
            i, failure.offset, failure.pre, failure.after
        );
    }
    if report.restore_failure_count > logged {
        info!(
            "TPC-EDIT: SHADOW-FAIL ... +{} more",
            report.restore_failure_count - logged
        );
    }
    match report.result {
        Ok(()) if report.ga10x_ro_probe.ran => info!(
            "TPC-EDIT: RESULT OK - GA10X-RO-PROBE completed; restored_ok=true; read-only residual scan + debug-override checks + bounded RESHIFT; no TPC target, FUSE_WDATA, non-READ FUSE_CTRL, or OTP write was performed"
        ),
        Ok(()) if report.ga10x_dbg_probe.ran => info!(
            "TPC-EDIT: RESULT OK - GA10X-DBGPROBE completed; restored_ok=true; no TPC target or shadow writes were attempted"
        ),
        Ok(()) => info!(
            "TPC-EDIT: RESULT OK - active TPC {} -> {}, SM {} -> {}; EN_SW_OVERRIDE=1 and required PLM gates stay open for OS handoff",
            report.active_tpcs_before,
            report.active_tpcs_after,
            report.active_sms_before,
            report.active_sms_after
        ),
        Err(error) => info!(
            "TPC-EDIT: CHECK FAILED {} ({error:?})",
            error.checkpoint()
        ),
    }
}

/// Run the opt-in TPC unlock / lock-back host stage after the
/// payload/selector verification, before signature restore and handoff.
/// No PCI ID gate: the pure logic selects the die layout from PMC_BOOT_0
/// and reads every GPC register up to that die's physical width. Turing
/// uses the 0x0002_xxxx fuse bank (unlock and lock-back, 8 gates); Ada
/// AD107 uses the 0x0082_xxxx bank (explicit lock-back only). Round 4
/// proved Ada host L0 writes are dropped under DSOV=1 and `CMD_SENSE_CTRL`
/// is a no-op with `SECURE_FUSE_RESENSE_DISABLE=1`; round 5 proved the
/// six-write SEC2 payload can write `CTRL_OPT_TPC_GPC0/1` at heavy-secure
/// privilege while the OPT plane write was dropped. Round 6 keeps the lock
/// writes and swaps the inert OPT write for a heavy-secure
/// `SECURE_FUSE_RESENSE_DISABLE` (0x821058) clear probe; this host stage
/// verifies the readback only (no sense, no target writes on Ada) and logs
/// the probe value. It still requires FEAT_OVR_PLM open, EN_SW_OVERRIDE=1
/// and FUSE_WDATA=0.
/// Success leaves the requested state in the volatile fuse shadow with
/// EN_SW_OVERRIDE=1 and the required PLM gates open; never writes
/// FUSE_WDATA and never issues CMD_WRITE. Failure restores the target
/// OPT/CTRL/DEFECTIVE/DISABLE_CP shadows; after Row-0/1 sense it keeps
/// EN_SW_OVERRIDE=1.
pub fn run_tpc_edit(
    gpu: &TxGpu,
    options: cf::TpcEditOptions,
) -> Result<(), crate::tx::TxError> {
    run_tpc_edit_with_pre_shadows(gpu, options, None)
}

pub fn run_tpc_edit_with_pre_shadows(
    gpu: &TxGpu,
    options: cf::TpcEditOptions,
    pre_booter_shadows: Option<&[u32; cf::FUSE_SHADOW_COUNT]>,
) -> Result<(), crate::tx::TxError> {
    info!(
        "TPC-EDIT: BEGIN TPC unlock/lock-back (no PCI ID gate; die from PMC_BOOT_0; FUSE_WDATA=0, no OTP write; required PLM gates stay open; gpc_unlock experimental arm clears GPC-level availability latches only and never touches TPC shadows, requires STATUS_OPT_GPC to clear and topology latches to match; ring_enum is a bounded opt-in PRI RING_COMMAND probe)"
    );
    let mut io = DirectMmio(gpu);
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report =
        cf::run_tpc_edit_with_pre_shadows(&mut io, &mut shadows, pre_booter_shadows, options);
    log_tpc_edit_report(&report);
    if options.ga10x_r22_recon && report.result.is_ok() {
        log_amd_fch_egpio_ro();
    }
    let mut r21_clamp_failed = false;
    if options.ga10x_r21_probe && report.result.is_ok() && report.ga10x_r21_probe.gate_ready {
        // Durably commit Steps A..E to USB before the moderate-risk Step F write.
        info!(
            "TPC-EDIT: GA10X-R21 STEP-F BEGIN CLAMP_EN_RESET_CONTROL(0x825810) 1->0->1 (Steps A..E committed to \\loader.log)"
        );
        crate::logging::commit_now();
        let clamp = cf::run_ga10x_r21_clamp_step(&mut io);
        log_ga10x_r21_clamp_report(&clamp);
        crate::logging::commit_now();
        if !clamp.restored_ok {
            r21_clamp_failed = true;
        }
    }
    if report.die_name == "AD107" || report.die_name == "GA102" {
        log_ada_gates(gpu, "TPC-EDIT");
        log_resense_plm_scan(gpu, "TPC-EDIT");
    } else {
        log_all_gates(gpu, "TPC-EDIT");
    }
    if r21_clamp_failed {
        return Err(crate::tx::TxError::ETpcEdit);
    }
    match report.result {
        Ok(()) => Ok(()),
        Err(_) => Err(crate::tx::TxError::ETpcEdit),
    }
}

/// Run the host fuse-shadow phase after Booter/selector verification. The
/// pure `cmp_fuse_core::run` leaves FEAT_PLM and the three Gen3 gates open
/// at handoff (no gate-close writes on success or error paths); the falcgen
/// `--gate cmp40hx` (aliases `40hx`/`cmp-gen3`) payload opened them.
pub fn run(gpu: &TxGpu, options: cf::RunOptions) -> Result<(), crate::tx::TxError> {
    info!(
        "CMP-FUSE: BEGIN minimal volatile Gen3 fuse-shadow stage (six-write full-unlock payload; FUSE_WDATA=0, no OTP write; all PLM gates stay open)"
    );
    let mut backend = PciCmpBackend::new(gpu);
    let mut shadows = [0u32; cf::FUSE_SHADOW_COUNT];
    let report = cf::run(&mut backend, &mut shadows, options);
    log_report(&report);
    log_gates_open(gpu);
    match report.result {
        Ok(()) => Ok(()),
        Err(_) => Err(crate::tx::TxError::ECmpFuse),
    }
}

fn log_round10_swiff_report(r: &cf::Round10SwiffReport) {
    info!(
        "ROUND10-SWIFF: PRE boot0={:#010x} plms=[e0={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] en_sw={:#x} iff_rec={:#010x} dsov={:#x} iff_sw={:#x} ctrl={:#010x} addr={:#x} resense={:#x} opt=[{:#x},{:#x}] stat=[{:#x},{:#x}] canary1480={:#010x}",
        r.boot0,
        r.plm_e0,
        r.plm_f4,
        r.plm_f8,
        r.plm_fc,
        r.en_sw_pre,
        r.iff_rec_pre,
        r.dsov_pre,
        r.iff_sw_pre,
        r.fuse_ctrl_pre,
        r.fuse_addr_pre,
        r.resense_pre,
        r.opt0_pre,
        r.opt1_pre,
        r.stat0_pre,
        r.stat1_pre,
        r.canary_1480_pre
    );
    info!(
        "ROUND10-SWIFF: PREREQ sbfe={:#010x} priv_sec={:#010x} wdata_sec={:#010x} ctrl_sec={:#010x} dbg_sec={:#010x} swiff_prereq_ok={}",
        r.sbfe_pre,
        r.priv_sec_pre,
        r.wdata_sec_pre,
        r.ctrl_sec_pre,
        r.dbg_sec_pre,
        r.swiff_prereq_ok
    );
    info!(
        "ROUND10-SWIFF: STOCK ok={} row0x21e={:#010x} row0x23f={:#010x} fnv1a={:#010x} pre_540={:#010x} pre_541={:#010x}",
        r.stock_read_ok,
        r.stock_first,
        r.stock_last,
        r.stock_fnv1a,
        r.pre_row540,
        r.pre_row541
    );
    if r.stock_read_ok && r.stock_first != 0 && r.pre_row540 == 0 && r.pre_row541 == 0 {
        info!(
            "ROUND10-SWIFF: STAGE-A ARMED en_sw_rb={:#x} iff_rec_rb={:#010x} (want {:#010x}) canary_op={:#010x}",
            r.en_sw_stagea_rb,
            r.iff_rec_stagea_rb,
            cf::SWIFF_STAGEA_IFF_RECORD,
            cf::SWIFF_STAGEA_CANARY_OP
        );
        info!(
            "ROUND10-SWIFF: STAGE-A ORD1 iff_imm={:#x} iff_end={:#x} autoclr={} ctrl_nonidle={} polls={} r1_on={:#010x?} r1_off={:#010x?}",
            r.ord1_iff_imm,
            r.ord1_iff_end,
            r.ord1_iff_autocleared,
            r.ord1_ctrl_nonidle,
            r.ord1_polls,
            r.r1_on,
            r.r1_off
        );
        if r.ord2_ran {
            info!(
                "ROUND10-SWIFF: STAGE-A ORD2 iff_end={:#x} ctrl_nonidle={} r2_on={:#010x?} r2_off={:#010x?}",
                r.ord2_iff_end,
                r.ord2_ctrl_nonidle,
                r.r2_on,
                r.r2_off
            );
        }
        if r.ord3_ran {
            info!(
                "ROUND10-SWIFF: STAGE-A ORD3 r3_ensw0={:#010x?}",
                r.r3_ensw0
            );
        }
    }
    if r.winning_order != cf::SwiffOrder::None {
        info!(
            "ROUND10-SWIFF: STAGE-A HIT! SRAM OVERLAY LIVE AT DSOV=1 (winning_order={} iff_rec_rb={:#010x} verified={}/{})",
            r.winning_order.label(),
            r.iff_rec_stagea_rb,
            r.stagea_verified,
            cf::SWIFF_STAGEA_COUNT
        );
        if r.stagea_verified != cf::SWIFF_STAGEA_COUNT as u32 && r.stagea_first_mismatch_row != 0 {
            info!(
                "ROUND10-SWIFF: STAGE-A VERIFY MISMATCH row={} want={:#010x} got={:#010x} (aborted BEFORE FLR)",
                r.stagea_first_mismatch_row,
                r.stagea_first_mismatch_want,
                r.stagea_first_mismatch_got
            );
        }
        if r.stagea_flr_ran {
            info!(
                "ROUND10-SWIFF: STAGE-A-FLR pre={:#010x} post={:#010x} (want {:#010x}) plms=[e0={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] iff_rec={:#010x}",
                r.stagea_flr_pre_1480,
                r.stagea_flr_post_1480,
                cf::SWIFF_STAGEA_CANARY_VAL,
                r.stagea_post_e0,
                r.stagea_post_f4,
                r.stagea_post_f8,
                r.stagea_post_fc,
                r.stagea_post_iff_rec
            );
        }
        if r.stageb_ran {
            info!(
                "ROUND10-SWIFF: STAGE-B iff_rec_rb={:#010x} verified={}/{} (first_mm row={} want={:#010x} got={:#010x})",
                r.stageb_iff_rec_rb,
                r.stageb_verified,
                cf::SWIFF_STAGEB_COUNT,
                r.stageb_first_mismatch_row,
                r.stageb_first_mismatch_want,
                r.stageb_first_mismatch_got
            );
        }
        if r.stageb_flr_ran {
            info!(
                "ROUND10-SWIFF: STAGE-B-FLR resense(0x821058)={:#010x} dsov(0x820084)={:#010x} opt0(0x820760)={:#010x} opt1(0x820764)={:#010x} stat0(0x820c38)={:#010x} stat1(0x820c3c)={:#010x}",
                r.stageb_post_resense,
                r.stageb_post_dsov,
                r.stageb_post_opt0,
                r.stageb_post_opt1,
                r.stageb_post_stat0,
                r.stageb_post_stat1
            );
        }
    }
    if r.restored_iff_rec != 0 || r.restored_stock0_rb.is_some() {
        info!(
            "ROUND10-SWIFF: RESTORE iff_sw={:#x} iff_rec={:#010x} fuse_addr={:#x} en_sw={:#x} stock0_rb={:#010x?} stock0_ok={}",
            r.restored_iff_sw,
            r.restored_iff_rec,
            r.restored_fuse_addr,
            r.restored_en_sw,
            r.restored_stock0_rb,
            r.restored_stock0_ok
        );
    }
    info!(
        "ROUND10-SWIFF: STAGE-A RESULT={} flr_done={} flr_err={} | POST-CHECK feat_plm={:#010x} ss0={:#010x} ss1={:#x} quadro={:#010x} readout0={:#010x} (masked={:#x}) handoff_ok={}",
        r.outcome.label(),
        r.flr_done,
        r.flr_error,
        r.post_feat_plm,
        r.post_ss0,
        r.post_ss1,
        r.post_quadro,
        r.post_readout0,
        r.post_readout0 & 0x33f,
        r.post_handoff_ok
    );
}

fn log_round24_swiff_report(r: &cf::Round10SwiffReport) {
    info!(
        "ROUND24-SWIFF: PRE boot0={:#010x} plms=[e0={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] en_sw={:#x} iff_rec={:#010x} dsov={:#x} iff_sw={:#x} ctrl={:#010x} addr={:#x} resense={:#x} opt=[{:#x},{:#x}] stat=[{:#x},{:#x}] canary1480={:#010x}",
        r.boot0,
        r.plm_e0,
        r.plm_f4,
        r.plm_f8,
        r.plm_fc,
        r.en_sw_pre,
        r.iff_rec_pre,
        r.dsov_pre,
        r.iff_sw_pre,
        r.fuse_ctrl_pre,
        r.fuse_addr_pre,
        r.resense_pre,
        r.opt0_pre,
        r.opt1_pre,
        r.stat0_pre,
        r.stat1_pre,
        r.canary_1480_pre
    );
    info!(
        "ROUND24-SWIFF: PREREQ sbfe={:#010x} priv_sec={:#010x} wdata_sec={:#010x} ctrl_sec={:#010x} dbg_sec={:#010x} swiff_prereq_ok={}",
        r.sbfe_pre,
        r.priv_sec_pre,
        r.wdata_sec_pre,
        r.ctrl_sec_pre,
        r.dbg_sec_pre,
        r.swiff_prereq_ok
    );
    info!(
        "ROUND24-SWIFF: STOCK ok={} row0x21e={:#010x} row0x23f={:#010x} fnv1a={:#010x} pre_rows_0x21a..21d=[{:#010x},{:#010x},{:#010x},{:#010x}]",
        r.stock_read_ok,
        r.stock_first,
        r.stock_last,
        r.stock_fnv1a,
        r.r24_pre_rows[0],
        r.r24_pre_rows[1],
        r.r24_pre_rows[2],
        r.r24_pre_rows[3]
    );
    info!(
        "ROUND24-SWIFF: STAGE-A ARM en_sw_rb={:#x} iff_rec_rb={:#010x} (want {:#010x}) canary_op={:#010x} window={}/{} rows",
        r.en_sw_stagea_rb,
        r.iff_rec_stagea_rb,
        cf::SWIFF_R24_STAGEA_IFF_RECORD,
        cf::SWIFF_STAGEA_CANARY_OP,
        cf::SWIFF_R24_STAGEA_COUNT,
        cf::SWIFF_R24_STAGEA_COUNT
    );
    info!(
        "ROUND24-SWIFF: STAGE-A HOLD attempted={} verified={}/{} first_mm row={} want={:#010x} got={:#010x}",
        r.r24_hold_attempted,
        r.r24_hold_verified,
        cf::SWIFF_R24_STAGEA_COUNT,
        r.r24_hold_mm_row,
        r.r24_hold_mm_want,
        r.r24_hold_mm_got
    );
    if r.r24_strobe_attempted {
        info!(
            "ROUND24-SWIFF: STAGE-A STROBE attempted={} verified={}/{} first_mm row={} want={:#010x} got={:#010x}",
            r.r24_strobe_attempted,
            r.r24_strobe_verified,
            cf::SWIFF_R24_STAGEA_COUNT,
            r.r24_strobe_mm_row,
            r.r24_strobe_mm_want,
            r.r24_strobe_mm_got
        );
    }
    if r.winning_order != cf::SwiffOrder::None {
        info!(
            "ROUND24-SWIFF: STAGE-A HIT! FULL WINDOW VERIFIED AT DSOV=1 (winning_mode={} verified={}/{})",
            r.winning_order.label(),
            r.stagea_verified,
            cf::SWIFF_R24_STAGEA_COUNT
        );
        if r.stagea_flr_ran {
            info!(
                "ROUND24-SWIFF: STAGE-A-FLR pre={:#010x} post={:#010x} (want {:#010x}) plms=[e0={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] iff_rec={:#010x}",
                r.stagea_flr_pre_1480,
                r.stagea_flr_post_1480,
                cf::SWIFF_STAGEA_CANARY_VAL,
                r.stagea_post_e0,
                r.stagea_post_f4,
                r.stagea_post_f8,
                r.stagea_post_fc,
                r.stagea_post_iff_rec
            );
        }
        if r.stageb_ran {
            info!(
                "ROUND24-SWIFF: STAGE-B iff_rec_rb={:#010x} verified={}/{} (first_mm row={} want={:#010x} got={:#010x}) records=[EN_SW=1,canary=0xdeadbeef,RESENSE=0,TPC0=0,TPC1=0]+stock",
                r.stageb_iff_rec_rb,
                r.stageb_verified,
                cf::SWIFF_R24_STAGEB_COUNT,
                r.stageb_first_mismatch_row,
                r.stageb_first_mismatch_want,
                r.stageb_first_mismatch_got
            );
        }
        if r.stageb_flr_ran {
            info!(
                "ROUND24-SWIFF: STAGE-B-FLR canary={:#010x} (want {:#010x}) resense(0x821058)={:#010x} dsov(0x820084)={:#010x} opt0(0x820760)={:#010x} opt1(0x820764)={:#010x} stat0(0x820c38)={:#010x} stat1(0x820c3c)={:#010x} iff_rec={:#010x} en_sw={:#x}",
                r.r24_stageb_canary_post,
                cf::SWIFF_R24_STAGEB_CANARY_VAL,
                r.stageb_post_resense,
                r.stageb_post_dsov,
                r.stageb_post_opt0,
                r.stageb_post_opt1,
                r.stageb_post_stat0,
                r.stageb_post_stat1,
                r.stageb_post_iff_rec,
                r.stageb_post_en_sw
            );
        }
    }
    if r.restored_iff_rec != 0 || r.restored_stock0_rb.is_some() {
        info!(
            "ROUND24-SWIFF: RESTORE iff_sw={:#x} iff_rec={:#010x} fuse_addr={:#x} en_sw={:#x} stock0_rb={:#010x?} stock0_ok={}",
            r.restored_iff_sw,
            r.restored_iff_rec,
            r.restored_fuse_addr,
            r.restored_en_sw,
            r.restored_stock0_rb,
            r.restored_stock0_ok
        );
    }
    info!(
        "ROUND24-SWIFF: RESULT={} flr_done={} flr_err={} | POST-CHECK feat_plm={:#010x} ss0={:#010x} ss1={:#x} quadro={:#010x} readout0={:#010x} (masked={:#x}) handoff_ok={}",
        r.outcome.label(),
        r.flr_done,
        r.flr_error,
        r.post_feat_plm,
        r.post_ss0,
        r.post_ss1,
        r.post_quadro,
        r.post_readout0,
        r.post_readout0 & 0x33f,
        r.post_handoff_ok
    );
}

/// Run Round 10 GA102 `TEST-SWIFF-CANARY` (volatile SW-IFF SRAM overlay check).
/// Returns `Ok(flr_done)`: `false` when no internal FLR ran (normal `tx.rs` FLR
/// proceeds), `true` when Stage A/B already completed a verified `flr_phase`,
/// `Err(EIO)` only if an internal FLR failed (triggers canonical emergency FLR).
pub fn run_round10_swiff(gpu: &TxGpu, family: &str) -> Result<bool, crate::tx::TxError> {
    info!(
        "ROUND24-SWIFF: BEGIN GA102 full-window SW-IFF install (ZERO CMD_WRITE, ZERO OTP, ZERO FUSEPS18_CTRL; CMD_READ 0x1 only; 38/44-row windows + complete 34-row stock copy; FLR only after full readback)"
    );
    let mut io = DirectMmio(gpu);
    let report = cf::run_round24_swiff(&mut io, |io_ref| {
        crate::tx_booter::flr_phase(io_ref.0, family, true).is_ok()
    });
    log_round24_swiff_report(&report);
    if report.flr_error {
        Err(crate::tx::TxError::EIO)
    } else {
        Ok(report.flr_done)
    }
}

fn log_round11_toctou_report(r: &cf::Round11ToctouReport) {
    info!(
        "ROUND11-TOCTOU: 11-0 PRE boot0={:#010x} plms=[d0={:#010x} dc={:#010x} e0={:#010x} e4={:#010x} f4={:#010x} f8={:#010x} fc={:#010x}] canary1480={:#010x}",
        r.boot0,
        r.plm_d0,
        r.plm_dc,
        r.plm_e0,
        r.plm_e4,
        r.plm_f4,
        r.plm_f8,
        r.plm_fc,
        r.canary_1480_pre
    );
    info!(
        "ROUND11-TOCTOU: 11-0 FUSE ctrl={:#010x} addr={:#x} rdata={:#010x} wdata={:#x} rd1={:#010x} rd2={:#010x} priv2={:#x} en_sw={:#x} iff={:#010x} dbg={:#010x} crc={:#010x} dsov={:#x} iff_sw={:#x}",
        r.ctrl_pre,
        r.addr_pre,
        r.rdata_pre,
        r.wdata_pre,
        r.rd1_pre,
        r.rd2_pre,
        r.priv2_pre,
        r.en_sw_pre,
        r.iff_rec_pre,
        r.dbg_pre,
        r.crc_pre,
        r.dsov_pre,
        r.iff_sw_pre
    );
    info!(
        "ROUND11-TOCTOU: 11-0 STATE resense(0x821058)={:#x} opt_tpc=[{:#x},{:#x}] stat_tpc=[{:#x},{:#x}] opt_nvdec={:#x} stat_nvdec={:#x} kfuse(0x825c14)={:#010x} scpm(0x825894)={:#010x}",
        r.resense_pre,
        r.opt_tpc0_pre,
        r.opt_tpc1_pre,
        r.stat_tpc0_pre,
        r.stat_tpc1_pre,
        r.opt_nvdec_pre,
        r.stat_nvdec_pre,
        r.kfuse_keyset_pre,
        r.scpm_ctrl_pre
    );
    info!(
        "ROUND11-TOCTOU: 11-0 PMGR-I2C-PLM 0xd7a0..cc=[{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x},{:#010x}] (I2C2@0xd7a8={:#010x})",
        r.pmgr_i2c_plms[0],
        r.pmgr_i2c_plms[1],
        r.pmgr_i2c_plms[2],
        r.pmgr_i2c_plms[3],
        r.pmgr_i2c_plms[4],
        r.pmgr_i2c_plms[5],
        r.pmgr_i2c_plms[6],
        r.pmgr_i2c_plms[7],
        r.pmgr_i2c_plms[8],
        r.pmgr_i2c_plms[9],
        r.pmgr_i2c_plms[10],
        r.pmgr_i2c_plms[11],
        r.pmgr_i2c_plms[2]
    );
    if r.stage_a_ran {
        info!(
            "ROUND11-TOCTOU: 11-A CALIB rd2_rb={:#010x} polls={} nonidle={} timeout={} state_mask={:#010x} seq_len={} seq=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}] final_ctrl={:#010x} rdata={:#010x} (want {:#010x})",
            r.stage_a_rd2_rb,
            r.stage_a_polls,
            r.stage_a_saw_nonidle,
            r.stage_a_timed_out,
            r.stage_a_state_mask,
            r.stage_a_state_seq_len,
            r.stage_a_state_seq[0],
            r.stage_a_state_seq[1],
            r.stage_a_state_seq[2],
            r.stage_a_state_seq[3],
            r.stage_a_state_seq[4],
            r.stage_a_state_seq[5],
            r.stage_a_state_seq[6],
            r.stage_a_state_seq[7],
            r.stage_a_final_ctrl,
            r.stage_a_rdata,
            cf::R11_ROW0_WANT
        );
    }
    if r.stage_b_ran {
        info!(
            "ROUND11-TOCTOU: 11-B FPF-TRACE ctrl_after_dbg={:#010x} cmd_issued={} armed_rb={:#010x} polls={} nonidle={} timeout={} state_mask={:#010x} drops=[init29={} sense30={} rec31={} dsov={} resense={} tpc0={}] bit12_clr_poll={} addr_ni=[{:#x}..{:#x}] addr_all=[{:#x}..{:#x}] addr_chg={} samples={}",
            r.stage_b_ctrl_after_dbg,
            r.stage_b_cmd_issued,
            r.stage_b_dbg_armed_rb,
            r.stage_b_polls,
            r.stage_b_saw_nonidle,
            r.stage_b_timed_out,
            r.stage_b_state_mask,
            r.stage_b_init_sense_dropped,
            r.stage_b_sense_done_dropped,
            r.stage_b_record_shift_dropped,
            r.stage_b_dsov_dropped,
            r.stage_b_resense_dropped,
            r.stage_b_opt_tpc0_dropped,
            r.stage_b_bit12_cleared_poll,
            r.stage_b_min_addr_nonidle,
            r.stage_b_max_addr_nonidle,
            r.stage_b_min_addr_all,
            r.stage_b_max_addr_all,
            r.stage_b_addr_changes,
            r.stage_b_trace_len
        );
        for i in 0..r.stage_b_trace_len {
            let s = r.stage_b_trace[i];
            info!(
                "ROUND11-TOCTOU: 11-B SAMPLE[{i:02}] poll={} ctrl={:#010x} addr={:#05x} dsov={:#x} dbg={:#010x} resense={:#x} tpc0={:#x}",
                s.poll, s.ctrl, s.addr, s.dsov, s.dbg, s.resense, s.opt_tpc0
            );
        }
        if r.stage_b_last_nonidle.poll != 0 {
            let s = r.stage_b_last_nonidle;
            info!(
                "ROUND11-TOCTOU: 11-B LAST-NI poll={} ctrl={:#010x} addr={:#05x} dsov={:#x} dbg={:#010x} resense={:#x} tpc0={:#x}",
                s.poll, s.ctrl, s.addr, s.dsov, s.dbg, s.resense, s.opt_tpc0
            );
        }
        info!(
            "ROUND11-TOCTOU: 11-B POST crc={:#010x} kfuse={:#010x} dbg={:#010x} dsov={:#x} resense={:#x} opt_tpc0={:#x}",
            r.stage_b_crc_after,
            r.stage_b_kfuse_after,
            r.stage_b_dbg_after,
            r.stage_b_dsov_after,
            r.stage_b_resense_after,
            r.stage_b_opt_tpc0_after
        );
    }
    for (idx, c) in r.stage_c.iter().enumerate() {
        if c.ran {
            info!(
                "ROUND11-TOCTOU: 11-C CASE[C{}] drain={} ctrl_after_dbg={:#010x} cmd={} inject={:#06x} at_poll={} pre_ctrl={:#010x} pre_addr={:#x} dbg_rb={:#010x} post_inj=[ctrl={:#010x} addr={:#x}] polls={} nonidle={} to={} smask={:#010x} addr_ni=[{:#x}..{:#x}] x_ec={} wrap0={} bit12_clr={} drops=[dsov={} res={} tpc0={}] end=[dbg={:#010x} dsov={:#x} res={:#x} opt0={:#x} stat0={:#x}]",
                idx + 1,
                c.drain_polls,
                c.ctrl_after_dbg,
                c.cmd_issued,
                c.inject_mask,
                c.inject_poll,
                c.inject_pre_ctrl,
                c.inject_pre_addr,
                c.inject_dbg_rb,
                c.ctrl_after_inject,
                c.addr_after_inject,
                c.polls,
                c.saw_nonidle,
                c.timed_out,
                c.state_mask,
                c.min_addr_nonidle,
                c.max_addr_nonidle,
                c.crossed_0xec,
                c.wrapped_to_0,
                c.bit12_cleared,
                c.dsov_dropped,
                c.resense_dropped,
                c.opt_tpc0_dropped,
                c.final_dbg,
                c.final_dsov,
                c.final_resense,
                c.final_opt_tpc0,
                c.final_stat_tpc0
            );
        } else if c.drain_polls != 0 {
            info!(
                "ROUND11-TOCTOU: 11-C CASE[C{}] SKIPPED drain_timeout polls={}",
                idx + 1,
                c.drain_polls
            );
        }
    }
    if r.stage_d_ran {
        info!(
            "ROUND11-TOCTOU: 11-D HIJACK drain={} ctrl_after_dbg={:#010x} cmd={} at_poll={} pre_ctrl={:#010x} pre_addr={:#x} addr0=[rb={:#x} ctrl={:#010x}] addr126=[tried={} rb={:#x} ctrl={:#010x}] mid_rb=[en_sw={:#x} res={:#x} tpc0={:#x} nvdec={:#x} priv2={:#x} iff_sw={:#x}] polls={} nonidle={} to={} addr_ni=[{:#x}..{:#x}] dsov_drop={}",
            r.stage_d_drain_polls,
            r.stage_d_ctrl_after_dbg,
            r.stage_d_cmd_issued,
            r.stage_d_inject_poll,
            r.stage_d_pre_ctrl,
            r.stage_d_pre_addr,
            r.stage_d_addr_hijack_rb,
            r.stage_d_addr_hijack_ctrl,
            r.stage_d_addr126_tried,
            r.stage_d_addr126_rb,
            r.stage_d_addr126_ctrl,
            r.stage_d_en_sw_rb,
            r.stage_d_resense_rb,
            r.stage_d_opt_tpc0_rb,
            r.stage_d_opt_nvdec_rb,
            r.stage_d_priv2_rb,
            r.stage_d_iff_sw_rb,
            r.stage_d_polls,
            r.stage_d_saw_nonidle,
            r.stage_d_timed_out,
            r.stage_d_min_addr_nonidle,
            r.stage_d_max_addr_nonidle,
            r.stage_d_dsov_dropped
        );
        info!(
            "ROUND11-TOCTOU: 11-D POST dsov={:#x} resense={:#x} opt_tpc0={:#x} stat_tpc0={:#x} opt_nvdec={:#x} stat_nvdec={:#x} priv2={:#x} iff_sw={:#x}",
            r.stage_d_post_dsov,
            r.stage_d_post_resense,
            r.stage_d_post_opt_tpc0,
            r.stage_d_post_stat_tpc0,
            r.stage_d_post_opt_nvdec,
            r.stage_d_post_stat_nvdec,
            r.stage_d_post_priv2,
            r.stage_d_post_iff_sw
        );
    } else if r.stage_d_drain_polls != 0 {
        info!(
            "ROUND11-TOCTOU: 11-D SKIPPED drain_timeout polls={}",
            r.stage_d_drain_polls
        );
    }
    if r.stage_e_ran {
        info!(
            "ROUND11-TOCTOU: 11-E RD1-GLITCH drain={} rd2_rb={:#010x} wedged={}",
            r.stage_e_drain_polls, r.stage_e_rd2_restored_rb, r.stage_e_aborted_wedged
        );
        for c in &r.stage_e_corners {
            if c.row0.ran || c.row126.ran {
                info!(
                    "ROUND11-TOCTOU: 11-E CORNER rd1={:#010x} | r0[ran={} rb={:#010x} data={:#010x}(want {:#010x}) ctrl={:#010x} polls={} stall={} rec={}] | r126[ran={} rb={:#010x} data={:#010x}(want {:#010x}) ctrl={:#010x} polls={} stall={} rec={}]",
                    c.rd1_val,
                    c.row0.ran,
                    c.row0.rd1_rb,
                    c.row0.rdata,
                    cf::R11_ROW0_WANT,
                    c.row0.final_ctrl,
                    c.row0.polls,
                    c.row0.stalled,
                    c.row0.recovered_idle,
                    c.row126.ran,
                    c.row126.rd1_rb,
                    c.row126.rdata,
                    cf::R11_ROW126_WANT,
                    c.row126.final_ctrl,
                    c.row126.polls,
                    c.row126.stalled,
                    c.row126.recovered_idle
                );
            }
        }
    } else if r.stage_e_drain_polls != 0 {
        info!(
            "ROUND11-TOCTOU: 11-E SKIPPED drain_timeout polls={} rd2_rb={:#010x}",
            r.stage_e_drain_polls, r.stage_e_rd2_restored_rb
        );
    }
    info!(
        "ROUND11-TOCTOU: 11-F RESTORE ok={} drain={} ctrl={:#010x} rd1={:#010x} rd2={:#010x} dbg={:#010x} iff_sw={:#x} priv2={:#x} addr={:#x} wdata={:#x} crc={:#010x} kfuse={:#010x}",
        r.restore_ok,
        r.restore_drain_polls,
        r.restore_ctrl,
        r.restore_rd1,
        r.restore_rd2,
        r.restore_dbg,
        r.restore_iff_sw,
        r.restore_priv2,
        r.restore_addr,
        r.restore_wdata,
        r.restore_crc,
        r.restore_kfuse_keyset
    );
    info!(
        "ROUND11-TOCTOU: SUMMARY outcome={} dsov={:#x} resense={:#x} opt_tpc=[{:#x},{:#x}] stat_tpc=[{:#x},{:#x}] restore_ok={} | HANDOFF feat_plm={:#010x} ss0={:#010x} ss1={:#x} quadro={:#010x} readout0={:#010x} (masked={:#x}) handoff_ok={}",
        r.outcome.label(),
        r.restore_dsov,
        r.restore_resense,
        r.restore_opt_tpc0,
        r.restore_opt_tpc1,
        r.restore_stat_tpc0,
        r.restore_stat_tpc1,
        r.restore_ok,
        r.post_feat_plm,
        r.post_ss0,
        r.post_ss1,
        r.post_quadro,
        r.post_readout0,
        r.post_readout0 & 0x33f,
        r.post_handoff_ok
    );
}

/// Run Round 11 GA102 `TEST-FPF-TOCTOU` (stretched `RESENSE_FPF_DATA`
/// mid-flight trace & TOCTOU + `FUSETIME_RD1` glitch sweep). ZERO `CMD_WRITE`,
/// ZERO `FUSEPS18_CTRL`, ZERO non-zero `FUSEWDATA`, strictly bounded polls.
pub fn run_round11_toctou(gpu: &TxGpu) {
    info!(
        "ROUND11-TOCTOU: BEGIN GA102 Round 11b TEST-FPF-TOCTOU-v2 stretched RESENSE_FPF_DATA mid-flight trace & TOCTOU (ZERO CMD_WRITE, ZERO FUSEPS18_CTRL, ZERO FUSEWDATA, RD2 never 0)"
    );
    let mut io = DirectMmio(gpu);
    let report = cf::run_round11_fpf_toctou(&mut io);
    log_round11_toctou_report(&report);
}

fn log_round12_final_report(r: &cf::Round12FinalReport) {
    info!(
        "ROUND12-FINAL: 12-0 PRE boot0={:#010x} plms=[d0={:#010x} dc={:#010x} e0={:#010x} e4={:#010x} f8={:#010x} fc={:#010x} 3b08={:#010x} 3b1c={:#010x}] canary1480={:#010x} ctrl={:#010x} wdata={:#x} crc={:#010x}",
        r.boot0,
        r.plm_d0,
        r.plm_dc,
        r.plm_e0,
        r.plm_e4,
        r.plm_f8,
        r.plm_fc,
        r.plm_kfuse,
        r.plm_secmon,
        r.canary_1480_pre,
        r.ctrl_pre,
        r.wdata_pre,
        r.crc_pre
    );
    info!(
        "ROUND12-FINAL: 12-0 STATE dsov={:#x} resense={:#x} opt_tpc=[{:#x},{:#x}] stat_tpc=[{:#x},{:#x}] opt_nvdec={:#x} stat_nvdec={:#x} kfuse={:#010x} fpf_pre=[41b8={:#010x} 4138={:#010x} 41e0={:#010x}]",
        r.dsov_pre,
        r.resense_pre,
        r.opt_tpc0_pre,
        r.opt_tpc1_pre,
        r.stat_tpc0_pre,
        r.stat_tpc1_pre,
        r.opt_nvdec_pre,
        r.stat_nvdec_pre,
        r.kfuse_pre,
        r.fpf_41b8_pre,
        r.fpf_4138_pre,
        r.fpf_41e0_pre
    );
    info!(
        "ROUND12-FINAL: 12-0 PTRIM-ANCHORS 090={:#010x} 098={:#010x} 0b0={:#010x} 0bc={:#010x} 390={:#010x} 3a0={:#010x} 734={:#010x} 738={:#010x} 750={:#010x} a00={:#010x} b00={:#010x} b40={:#010x} b80={:#010x} c00={:#010x} | nz_valid={} plm_total={}",
        r.ptrim_anchors[0],
        r.ptrim_anchors[1],
        r.ptrim_anchors[2],
        r.ptrim_anchors[3],
        r.ptrim_anchors[4],
        r.ptrim_anchors[5],
        r.ptrim_anchors[6],
        r.ptrim_anchors[7],
        r.ptrim_anchors[8],
        r.ptrim_anchors[9],
        r.ptrim_anchors[10],
        r.ptrim_anchors[11],
        r.ptrim_anchors[12],
        r.ptrim_anchors[13],
        r.ptrim_nonzero_valid,
        r.ptrim_plm_total
    );
    // Pack up to 4 PTRIM PLM hits per log line (max 8 compact lines)
    let mut i = 0usize;
    while i < r.ptrim_plm_len {
        let h0 = r.ptrim_plm_hits[i];
        let h1 = if i + 1 < r.ptrim_plm_len { Some(r.ptrim_plm_hits[i + 1]) } else { None };
        let h2 = if i + 2 < r.ptrim_plm_len { Some(r.ptrim_plm_hits[i + 2]) } else { None };
        let h3 = if i + 3 < r.ptrim_plm_len { Some(r.ptrim_plm_hits[i + 3]) } else { None };
        match (h1, h2, h3) {
            (Some(a), Some(b), Some(c)) => info!(
                "ROUND12-FINAL: 12-0 PTRIM-PLM[{i:02}] {:#08x}={:#010x} {:#08x}={:#010x} {:#08x}={:#010x} {:#08x}={:#010x}",
                h0.offset, h0.value, a.offset, a.value, b.offset, b.value, c.offset, c.value
            ),
            (Some(a), Some(b), None) => info!(
                "ROUND12-FINAL: 12-0 PTRIM-PLM[{i:02}] {:#08x}={:#010x} {:#08x}={:#010x} {:#08x}={:#010x}",
                h0.offset, h0.value, a.offset, a.value, b.offset, b.value
            ),
            (Some(a), None, None) => info!(
                "ROUND12-FINAL: 12-0 PTRIM-PLM[{i:02}] {:#08x}={:#010x} {:#08x}={:#010x}",
                h0.offset, h0.value, a.offset, a.value
            ),
            _ => info!(
                "ROUND12-FINAL: 12-0 PTRIM-PLM[{i:02}] {:#08x}={:#010x}",
                h0.offset, h0.value
            ),
        }
        i += 4;
    }
    info!(
        "ROUND12-FINAL: 12-0 PPRIV master=[4c={:#010x} 50={:#010x} 60={:#010x} a0={:#010x} a4={:#010x}] sys=[120={:#010x} 124={:#010x} 128={:#010x} 12c={:#010x} 144={:#010x} 670={:#010x} 67c={:#010x}] traps=[badf={} zero={} active={}]",
        r.ppriv_master[0],
        r.ppriv_master[1],
        r.ppriv_master[2],
        r.ppriv_master[3],
        r.ppriv_master[4],
        r.ppriv_sys[0],
        r.ppriv_sys[1],
        r.ppriv_sys[2],
        r.ppriv_sys[3],
        r.ppriv_sys[4],
        r.ppriv_sys[5],
        r.ppriv_sys[6],
        r.ppriv_trap_badf,
        r.ppriv_trap_zero,
        r.ppriv_trap_active
    );
    let mut ti = 0usize;
    while ti < r.ppriv_trap_len {
        let h0 = r.ppriv_trap_hits[ti];
        let h1 = if ti + 1 < r.ppriv_trap_len { Some(r.ppriv_trap_hits[ti + 1]) } else { None };
        let h2 = if ti + 2 < r.ppriv_trap_len { Some(r.ppriv_trap_hits[ti + 2]) } else { None };
        let h3 = if ti + 3 < r.ppriv_trap_len { Some(r.ppriv_trap_hits[ti + 3]) } else { None };
        match (h1, h2, h3) {
            (Some(a), Some(b), Some(c)) => info!(
                "ROUND12-FINAL: 12-0 PPRIV-TRAP[{ti:02}] {:#08x}={:#010x} {:#08x}={:#010x} {:#08x}={:#010x} {:#08x}={:#010x}",
                h0.offset, h0.value, a.offset, a.value, b.offset, b.value, c.offset, c.value
            ),
            (Some(a), Some(b), None) => info!(
                "ROUND12-FINAL: 12-0 PPRIV-TRAP[{ti:02}] {:#08x}={:#010x} {:#08x}={:#010x} {:#08x}={:#010x}",
                h0.offset, h0.value, a.offset, a.value, b.offset, b.value
            ),
            (Some(a), None, None) => info!(
                "ROUND12-FINAL: 12-0 PPRIV-TRAP[{ti:02}] {:#08x}={:#010x} {:#08x}={:#010x}",
                h0.offset, h0.value, a.offset, a.value
            ),
            _ => info!(
                "ROUND12-FINAL: 12-0 PPRIV-TRAP[{ti:02}] {:#08x}={:#010x}",
                h0.offset, h0.value
            ),
        }
        ti += 4;
    }
    info!(
        "ROUND12-FINAL: 12-0 RESHIFT-SECMON secmon={:#010x} rail={:#010x} cya={:#010x} clamp={:#010x} scpm_ctrl={:#010x} scpm_mon={:#010x} pod_ctrl={:#010x} pod_mon={:#010x} | toggle=[ran={} clr={:#010x} sec={:#010x} rest={:#010x}]",
        r.secmon_status,
        r.reshift_gpc_rail,
        r.reshift_gpc_cya,
        r.clamp_en_rst,
        r.scpm_ctrl_pre,
        r.scpm_mon,
        r.pod_ctrl,
        r.pod_mon,
        r.scpm_toggle_ran,
        r.scpm_after_clr,
        r.secmon_after_clr,
        r.scpm_restored
    );
    if r.stage_a_ran {
        info!("ROUND12-FINAL: 12-A SELF-TRIG rd2_rb={:#010x}", r.stage_a_rd2_rb);
        for (idx, c) in r.stage_a_cases.iter().enumerate() {
            if c.ran {
                info!(
                    "ROUND12-FINAL: 12-A[{idx}] mask={:#06x} drain={} ctrl0={:#010x} dbg0={:#06x} nonidle={} to={} polls={} smask={:#06x} end=[dbg={:#06x} crc={:#06x} kfuse={:#010x} dsov={:#x} res={:#x} tpc0={:#x}]",
                    c.mask,
                    c.drain_polls,
                    c.ctrl_after_dbg,
                    c.dbg_after_write,
                    c.saw_nonidle,
                    c.timed_out,
                    c.polls,
                    c.state_mask,
                    c.dbg_end,
                    c.crc_end,
                    c.kfuse_end,
                    c.dsov_end,
                    c.resense_end,
                    c.opt_tpc0_end
                );
            }
        }
    }
    if r.stage_b_ran {
        info!(
            "ROUND12-FINAL: 12-B RD1xMARGIN drain={} rd2_rb={:#010x} unrec_stall={} any_bitflip={}",
            r.stage_b_drain_polls,
            r.stage_b_rd2_rb,
            r.stage_b_unrecovered_stall,
            r.stage_b_any_bitflip
        );
        for corner in &r.stage_b_corners {
            if corner.ran {
                let c0 = &corner.cells[0];
                let c1 = &corner.cells[1];
                let c2 = &corner.cells[2];
                let c3 = &corner.cells[3];
                let c4 = &corner.cells[4];
                info!(
                    "ROUND12-FINAL: 12-B RD1={:#010x}(rb={:#010x}) stall={} rec={}(p={}) | M0=[{:#010x}/{:#010x}] M1=[{:#010x}/{:#010x}] M2=[{:#010x}/{:#010x}] M3=[{:#010x}/{:#010x}] M4=[{:#010x}/{:#010x}]",
                    corner.rd1_val,
                    corner.rd1_rb,
                    corner.stalled,
                    corner.recovered,
                    corner.recover_polls,
                    c0.r0_rdata,
                    c0.r126_rdata,
                    c1.r0_rdata,
                    c1.r126_rdata,
                    c2.r0_rdata,
                    c2.r126_rdata,
                    c3.r0_rdata,
                    c3.r126_rdata,
                    c4.r0_rdata,
                    c4.r126_rdata
                );
                for cell in &corner.cells {
                    if cell.ran
                        && (cell.r0_stalled
                            || cell.r126_stalled
                            || cell.r0_rdata != cf::R11_ROW0_WANT
                            || cell.r126_rdata != cf::R11_ROW126_WANT)
                    {
                        info!(
                            "ROUND12-FINAL: 12-B DIFF rd1={:#010x} m={:#07x} r0=[{:#010x} stale={} stall={} ctrl={:#010x}] r126=[{:#010x} stale={} stall={} ctrl={:#010x}]",
                            corner.rd1_val,
                            cell.margin_mask,
                            cell.r0_rdata,
                            cell.r0_stale,
                            cell.r0_stalled,
                            cell.r0_ctrl,
                            cell.r126_rdata,
                            cell.r126_stale,
                            cell.r126_stalled,
                            cell.r126_ctrl
                        );
                    }
                }
            }
        }
    }
    if r.stage_c_ran {
        info!(
            "ROUND12-FINAL: 12-C FPF-MARGIN any_flicker={} stock_restored={} post_fpf=[41b8={:#010x} 4138={:#010x} 41e0={:#010x}]",
            r.stage_c_any_flicker,
            r.stage_c_stock_fpf_restored,
            r.stage_c_post_41b8,
            r.stage_c_post_4138,
            r.stage_c_post_41e0
        );
        for gc in &r.stage_c_cases {
            if gc.ran {
                info!(
                    "ROUND12-FINAL: 12-C rd1={:#010x} mask={:#07x} ctrl0={:#010x} ni={} to={} p={} fpf=[{:#06x},{:#06x},{:#04x}] flick={} dsov={:#x} res={:#x} opt0={:#x} stat0={:#x}",
                    gc.rd1_val,
                    gc.mask,
                    gc.ctrl_after_dbg,
                    gc.saw_nonidle,
                    gc.timed_out,
                    gc.polls,
                    gc.fpf_41b8,
                    gc.fpf_4138,
                    gc.fpf_41e0,
                    gc.flickered,
                    gc.dsov,
                    gc.resense,
                    gc.opt_tpc0,
                    gc.stat_tpc0
                );
            }
        }
    }
    info!(
        "ROUND12-FINAL: 12-F RESTORE ok={} drain={} ctrl={:#010x} rd1={:#010x} rd2={:#010x} dbg={:#010x} iff_sw={:#x} priv2={:#x} addr={:#x} wdata={:#x} crc={:#010x} kfuse={:#010x}",
        r.restore_ok,
        r.restore_drain_polls,
        r.restore_ctrl,
        r.restore_rd1,
        r.restore_rd2,
        r.restore_dbg,
        r.restore_iff_sw,
        r.restore_priv2,
        r.restore_addr,
        r.restore_wdata,
        r.restore_crc,
        r.restore_kfuse
    );
    info!(
        "ROUND12-FINAL: SUMMARY outcome={} dsov={:#x} resense={:#x} opt_tpc=[{:#x},{:#x}] stat_tpc=[{:#x},{:#x}] restore_ok={} | HANDOFF feat_plm={:#010x} ss0={:#010x} ss1={:#x} quadro={:#010x} readout0={:#010x} (masked={:#x}) handoff_ok={}",
        r.outcome.label(),
        r.restore_dsov,
        r.restore_resense,
        r.restore_opt_tpc0,
        r.restore_opt_tpc1,
        r.restore_stat_tpc0,
        r.restore_stat_tpc1,
        r.restore_ok,
        r.post_feat_plm,
        r.post_ss0,
        r.post_ss1,
        r.post_quadro,
        r.post_readout0,
        r.post_readout0 & 0x33f,
        r.post_handoff_ok
    );
}

/// Run Round 12 GA102 `TEST-R12-FINAL` (read-only NV_PTRIM/PPRIV/RESHIFT +
/// standalone DEBUGCTRL self-trigger matrix + non-stalling FUSETIME_RD1 x
/// margin + live FPF canary check). ZERO CMD_WRITE, ZERO FUSEPS18, ZERO
/// FUSEWDATA, ZERO PTRIM/PPRIV writes, RD2 never 0.
pub fn run_round12_final(gpu: &TxGpu) {
    info!(
        "ROUND12-FINAL: BEGIN GA102 TEST-R12-FINAL (ZERO CMD_WRITE, ZERO FUSEPS18, ZERO FUSEWDATA, ZERO PTRIM/PPRIV writes, RD2 never 0)"
    );
    let mut io = DirectMmio(gpu);
    let report = cf::run_round12_final(&mut io);
    log_round12_final_report(&report);
}
