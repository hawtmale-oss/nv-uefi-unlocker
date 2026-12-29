#!/usr/bin/env python3
"""
nv_unlock_suite.py — Unified 3-Stage Zero-Flash NVIDIA Unlock Suite Launcher

Brings all three verified, 100% volatile / zero-flash unlock stages under one
dead-simple dashboard and interactive menu:
  Stage 1: physicsdolphin/nv-uefi-unlocker (v2.3.0-rc6 — 2x Tensor + Default-ON Quadro)
  Stage 2: nv_tdp_unlocker.py (100%-150% TDP Power Scalars + Lockstep Stage-2 OCP)
  Stage 3: ga102_silicon_tuner.py (XBARCLK / ClkPropTopRels / MCLK / 1.125 V 0.5 s Watchdog)

Zero proprietary binaries committed. Every official upstream release download is
strictly SHA-256 verified against upstream_releases.json before extraction or execution.

License: GPL-2.0-only
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
from typing import Any, Dict, List, Optional, Sequence, Tuple

import nv_tdp_unlocker as tdp

SCRIPT_DIR = Path(__file__).resolve().parent


def default_suite_root() -> Path:
    local_app = os.environ.get("LOCALAPPDATA")
    if local_app:
        return Path(local_app) / "nv-tdp-unlocker"
    return SCRIPT_DIR


def load_release_manifest(manifest_path: Optional[Path] = None) -> Dict[str, Any]:
    path = Path(manifest_path) if manifest_path else (SCRIPT_DIR / "upstream_releases.json")
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data.get("releases"), dict):
        raise ValueError("Invalid upstream_releases.json: missing 'releases' map.")
    return data


def validate_manifest_schema(manifest: Dict[str, Any]) -> List[str]:
    """Validate upstream_releases.json structure and SHA-256 syntax; returns list of errors."""
    errors: List[str] = []
    if manifest.get("schema_version") != 1:
        errors.append(f"Expected schema_version=1, got {manifest.get('schema_version')!r}")
    releases = manifest.get("releases")
    if not isinstance(releases, dict):
        return ["'releases' must be a JSON object"]
    required_keys = ("nvbios", "vbios_loader", "nv_uefi_unlocker", "ssdiag")
    for key in required_keys:
        if key not in releases:
            errors.append(f"Missing required release entry: {key}")
            continue
        item = releases[key]
        for field in ("repo", "tag", "filename", "url", "sha256", "size_bytes"):
            if field not in item:
                errors.append(f"Release '{key}' missing field '{field}'")
        sha = str(item.get("sha256", "")).strip().lower()
        if not re.fullmatch(r"[0-9a-f]{64}", sha):
            errors.append(f"Release '{key}' has invalid SHA-256: {sha!r}")
        url = str(item.get("url", ""))
        if not url.startswith("https://github.com/"):
            errors.append(f"Release '{key}' URL must point to https://github.com/: {url!r}")
    return errors


def safe_extract_zip(zip_path: Path, dest_dir: Path) -> List[Path]:
    """Extract a ZIP archive while strictly blocking zip-slip path traversal."""
    dest_root = Path(dest_dir).resolve()
    dest_root.mkdir(parents=True, exist_ok=True)
    extracted: List[Path] = []
    with zipfile.ZipFile(zip_path, "r") as zf:
        for member in zf.infolist():
            member_path = Path(member.filename)
            if member_path.is_absolute() or ".." in member_path.parts:
                raise ValueError(f"Blocked unsafe ZIP member path: {member.filename!r}")
            target = (dest_root / member_path).resolve()
            try:
                target.relative_to(dest_root)
            except ValueError as exc:
                raise ValueError(f"Blocked zip-slip escape: {member.filename!r}") from exc
            if member.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with zf.open(member, "r") as src, open(target, "wb") as dst:
                    dst.write(src.read())
                extracted.append(target)
    return extracted


def download_verified_asset(
    release_meta: Dict[str, Any],
    dest_dir: Path,
    dry_run: bool = False,
) -> Path:
    """Download an official release asset and strictly verify its pinned SHA-256."""
    dest_dir = Path(dest_dir)
    dest_path = dest_dir / release_meta["filename"]
    expected_sha = str(release_meta["sha256"]).lower()
    url = str(release_meta["url"])

    if dest_path.is_file():
        actual = tdp.compute_sha256(dest_path)
        if actual == expected_sha:
            return dest_path
        if dry_run:
            raise tdp.ToolVerificationError(f"Cached file {dest_path} failed SHA-256 verification.")

    if dry_run:
        return dest_path

    dest_dir.mkdir(parents=True, exist_ok=True)
    tmp_path = dest_path.with_suffix(dest_path.suffix + ".download")
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "nv-tdp-unlocker/1.0"})
        with urllib.request.urlopen(req, timeout=60) as resp, open(tmp_path, "wb") as fh:
            while True:
                chunk = resp.read(65536)
                if not chunk:
                    break
                fh.write(chunk)
        tdp.verify_file_sha256(tmp_path, expected_sha, label=release_meta["filename"])
        os.replace(tmp_path, dest_path)
        return dest_path
    except Exception:
        if tmp_path.exists():
            try:
                tmp_path.unlink()
            except OSError:
                pass
        raise


# =============================================================================
# MENU PARSING & STAGE 2 SCALAR SELECTION
# =============================================================================
SCALAR_MENU_MAP: Dict[str, Dict[str, Any]] = {
    "a": {"label": "115% Mild", "preset": "mild", "tdp_pct": None, "needs_150_confirm": False},
    "b": {"label": "130% Daily", "preset": "daily", "tdp_pct": None, "needs_150_confirm": False},
    "c": {"label": "143% Verified 500 W", "preset": "verified-500w", "tdp_pct": None, "needs_150_confirm": False},
    "d": {"label": "150% Extreme (Requires Cooling/PSU Confirm)", "preset": "extreme-150pct", "tdp_pct": None, "needs_150_confirm": True},
}


def parse_main_menu_choice(raw: str) -> Optional[str]:
    cleaned = raw.strip().lower()
    if cleaned in ("1", "2", "3", "4", "5", "q", "quit", "exit"):
        return "q" if cleaned in ("q", "quit", "exit") else cleaned
    return None


def parse_scalar_choice(raw: str) -> Tuple[Optional[str], Optional[int], bool]:
    """
    Parse Stage 2 scalar selection into (preset, tdp_pct, needs_150_confirm).
    Accepts 'a'|'b'|'c'|'d' or a numeric percentage string '100'..'150'.
    """
    cleaned = raw.strip().lower()
    if cleaned in SCALAR_MENU_MAP:
        entry = SCALAR_MENU_MAP[cleaned]
        return entry["preset"], entry["tdp_pct"], bool(entry["needs_150_confirm"])
    cleaned_num = cleaned.rstrip("%").strip()
    if re.fullmatch(r"\d{2,3}", cleaned_num):
        pct = int(cleaned_num)
        if tdp.MIN_TDP_PCT <= pct <= tdp.MAX_TDP_PCT:
            return None, pct, pct > tdp.TWO_CONN_SAFE_MAX_PCT
        raise tdp.SafetyViolationError(
            f"Custom TDP percentage {pct}% is outside the hard-clamped [100%, 150%] range."
        )
    raise ValueError(f"Unrecognized scalar choice {raw!r}. Enter a/b/c/d or a percentage 100..150.")


# =============================================================================
# READ-ONLY 3-STAGE LIVE STATUS DASHBOARD
# =============================================================================
def collect_suite_status(
    vendor_dir: Optional[Path] = None,
    gpu_index: int = 0,
    offline: bool = False,
) -> Dict[str, Any]:
    """Collect 100% read-only status across all 3 unlock stages."""
    vdir = Path(vendor_dir) if vendor_dir else (default_suite_root() / "vendor")
    manifest = load_release_manifest()
    releases = manifest["releases"]

    # Stage 1: UEFI unlocker files & optional ssdiag presence
    uefi_dir = vdir / "nv-uefi-unlocker"
    make_usb = uefi_dir / "make-usbroot.ps1"
    if not make_usb.is_file():
        # Check nested release/ subdirectory inside extracted archive
        alt_usb = uefi_dir / "release" / "make-usbroot.ps1"
        if alt_usb.is_file():
            make_usb = alt_usb
    ssdiag_exe = vdir / releases["ssdiag"]["filename"]
    stage1: Dict[str, Any] = {
        "uefi_bundle_prepared": make_usb.is_file(),
        "make_usbroot_path": str(make_usb) if make_usb.is_file() else None,
        "ssdiag_present": ssdiag_exe.is_file(),
        "pinned_release": f"{releases['nv_uefi_unlocker']['repo']} {releases['nv_uefi_unlocker']['tag']}",
    }

    # Stage 2: VIX tools & live NVAPI 0x67F31384 power/OCP policy
    nvbios_path = vdir / releases["nvbios"]["filename"]
    loader_path = vdir / releases["vbios_loader"]["filename"]
    stage2: Dict[str, Any] = {
        "nvbios_present": nvbios_path.is_file(),
        "vbios_loader_present": loader_path.is_file(),
        "nvapi_power_policy": None,
        "loader_override": None,
    }
    if not offline and sys.platform == "win32":
        try:
            stage2["nvapi_power_policy"] = tdp.read_live_nvapi_power_policy(gpu_index=gpu_index)
        except Exception as exc:
            stage2["nvapi_power_policy"] = {"available": False, "reason": str(exc)}
        if loader_path.is_file():
            try:
                gpus = tdp.run_vbios_loader_status(loader_path)
                g0 = next((g for g in gpus if int(g.get("index", -1)) == gpu_index), None)
                if g0:
                    stage2["loader_override"] = {
                        "name": g0.get("name"),
                        "pci_id": g0.get("pci_id"),
                        "family": g0.get("family"),
                        "driver": g0.get("nvidia_driver_version"),
                        "override_active": bool((g0.get("override") or {}).get("vbios")),
                    }
            except Exception as exc:
                stage2["loader_override"] = {"available": False, "reason": str(exc)}

    # Stage 3: Runtime silicon tuner (read-only telemetry via ga102_silicon_tuner if present)
    tuner_py = SCRIPT_DIR / "ga102_silicon_tuner.py"
    stage3: Dict[str, Any] = {
        "tuner_script_present": tuner_py.is_file(),
        "live_status": None,
    }
    if not offline and sys.platform == "win32" and tuner_py.is_file():
        try:
            import ga102_silicon_tuner as tuner_mod  # type: ignore

            t = tuner_mod.GA102SiliconTuner(gpu_index=gpu_index)
            st = t.get_full_status()
            stage3["live_status"] = {
                "xbar_offset_mhz": st["clkdom_xbar"]["freq_khz"] // 1000,
                "xbar_ratio": (st.get("clk_prop_xbar_ratio") or {}).get("ratio"),
                "mclk_offset_mhz": st["client_vf"]["mem_deltas_khz"][-1] // 1000,
                "nvvdd_max_mv": st["volt_status"]["NVVDD"]["max_mv"],
                "msvdd_max_mv": st["volt_status"]["MSVDD"]["max_mv"],
                "therm_target_c": st["therm_target_c"],
                "core_c": st["telemetry"]["core_c"],
                "hotspot_c": st["telemetry"]["hotspot_c"],
                "gddr6x_c": st["telemetry"]["gddr6x_c"],
            }
        except Exception as exc:
            stage3["live_status"] = {"available": False, "reason": str(exc)}

    return {
        "vendor_dir": str(vdir),
        "stage1_uefi": stage1,
        "stage2_tdp_ocp": stage2,
        "stage3_runtime": stage3,
    }


def render_dashboard(status: Dict[str, Any]) -> str:
    s1 = status["stage1_uefi"]
    s2 = status["stage2_tdp_ocp"]
    s3 = status["stage3_runtime"]

    lines: List[str] = []
    lines.append("+--------------------------------------------------------------------------+")
    lines.append("|          NV-UNLOCK-SUITE — 3-Stage Zero-Flash NVIDIA Control Center      |")
    lines.append("+--------------------------------------------------------------------------+")

    # Stage 1 line
    s1_usb = "PREPARED" if s1["uefi_bundle_prepared"] else "Not extracted yet"
    s1_diag = "ssdiag present" if s1["ssdiag_present"] else "ssdiag not downloaded"
    lines.append(f"  [Stage 1 | UEFI 2x Tensor + Quadro] {s1_usb} ({s1_diag})")
    lines.append(f"             Pinned release : {s1['pinned_release']}")

    # Stage 2 line
    nv = s2.get("nvapi_power_policy") or {}
    if "row2_tgp_w" in nv:
        r2 = nv["row2_tgp_w"]
        r13 = nv["row13_nvvdd_ocp_a"]
        r16 = nv["row16_nvvdd_pwr_w"]
        badge = "STAGE-2 READY" if nv.get("stage2_ocp_ready") else "STOCK / BOTTLENECKED"
        lines.append(
            f"  [Stage 2 | TDP + Stage-2 OCP]       {badge} | "
            f"TGP {r2['rated']:.0f}/{r2['max']:.0f} W | OCP {r13['rated']:.0f}/{r13['max']:.0f} A | "
            f"NVVDD {r16['rated']:.0f}/{r16['max']:.0f} W"
        )
    else:
        reason = nv.get("reason") or "offline / no Windows NVAPI GPU"
        lines.append(f"  [Stage 2 | TDP + Stage-2 OCP]       Offline ({reason})")
    lo = s2.get("loader_override") or {}
    if "name" in lo:
        ov = "ACTIVE" if lo.get("override_active") else "Stock"
        lines.append(f"             Detected GPU   : {lo['name']} ({lo['pci_id']}, driver {lo['driver']}, VIX={ov})")

    # Stage 3 line
    rt = s3.get("live_status") or {}
    if "nvvdd_max_mv" in rt:
        ratio = f"{rt['xbar_ratio']:.2f}x" if rt.get("xbar_ratio") is not None else "n/a"
        lines.append(
            f"  [Stage 3 | Runtime Silicon Tuner]   "
            f"XBAR {rt['xbar_offset_mhz']:+d} MHz ({ratio}) | MCLK {rt['mclk_offset_mhz']:+d} MHz | "
            f"NVVDD {rt['nvvdd_max_mv']:.1f} mV | MSVDD {rt['msvdd_max_mv']:.1f} mV | "
            f"Therm {rt['therm_target_c']:.0f} C"
        )
        lines.append(
            f"             Live Sensors   : Core {rt['core_c']:.1f} C | "
            f"Hotspot {rt['hotspot_c']:.1f} C | GDDR6X {rt['gddr6x_c']:.1f} C"
        )
    else:
        avail = "script bundled" if s3["tuner_script_present"] else "companion script not bundled"
        lines.append(f"  [Stage 3 | Runtime Silicon Tuner]   Idle / Offline ({avail})")

    lines.append("+--------------------------------------------------------------------------+")
    return "\n".join(lines)


# =============================================================================
# STAGE HANDLERS
# =============================================================================
def run_stage1_prepare_usb(vendor_dir: Path, dry_run: bool = False) -> None:
    manifest = load_release_manifest()
    uefi_meta = manifest["releases"]["nv_uefi_unlocker"]
    ssdiag_meta = manifest["releases"]["ssdiag"]
    print("\n--- Stage 1: Prepare UEFI Unlock USB (2x Tensor + Default-ON Quadro v2.3.0-rc6) ---")
    if dry_run:
        print(f"  [DRY-RUN] Would download & SHA-256 verify: {uefi_meta['filename']} ({uefi_meta['sha256']})")
        print(f"  [DRY-RUN] Would download & SHA-256 verify: {ssdiag_meta['filename']} ({ssdiag_meta['sha256']})")
        print(f"  [DRY-RUN] Would extract to: {vendor_dir / 'nv-uefi-unlocker'}")
        print("  [DRY-RUN] Would launch make-usbroot.ps1")
        return

    zip_path = download_verified_asset(uefi_meta, vendor_dir, dry_run=False)
    download_verified_asset(ssdiag_meta, vendor_dir, dry_run=False)
    extract_dir = vendor_dir / "nv-uefi-unlocker"
    safe_extract_zip(zip_path, extract_dir)
    print(f"[OK] Verified & extracted {uefi_meta['filename']} into {extract_dir}")

    # Locate make-usbroot.ps1 inside extracted bundle
    usb_scripts = list(extract_dir.rglob("make-usbroot.ps1"))
    if not usb_scripts:
        print(f"[INFO] Extracted bundle ready at {extract_dir}. Follow its README to build your UEFI USB.")
        return
    usb_script = usb_scripts[0]
    ans = input(f"Launch official USB builder ({usb_script.name}) now? [y/N]: ").strip().lower()
    if ans == "y":
        subprocess.run(
            ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(usb_script)],
            check=False,
        )


def run_stage2_tdp_wizard(vendor_dir: Path, gpu_index: int = 0, dry_run: bool = False) -> None:
    print("\n--- Stage 2: Zero-Flash TDP Power Scalars (100%-150% + Lockstep Stage-2 OCP) ---")
    print("  [a] 115% Mild           (safe even on 1x 8-pin cards <= 125% / <= 270 W)")
    print("  [b] 130% Daily          (2x 8-pin / 3x 8-pin balanced daily uplift)")
    print("  [c] 143% Verified 500 W (verified Stage-2 500 W / 330 A OCP on 350 W FE)")
    print("  [d] 150% Extreme        (requires explicit cooling + dedicated dual-PSU-cable confirm on 2-conn)")
    print("  Or type a custom integer percentage between 100 and 150 (e.g. 135):")
    raw = input("Select scalar [a/b/c/d/100..150] (Enter to cancel): ").strip()
    if not raw:
        return

    preset, tdp_pct, needs_confirm = parse_scalar_choice(raw)
    allow_150 = False
    if needs_confirm:
        print("\n[!] EXTREME 144-150% COOLING & PSU WARNING:")
        print("    - Requires TWO dedicated PSU 8-pin cables (NEVER a daisy-chain pigtail).")
        print("    - Requires >= 850 W quality PSU and active thermal/hotspot monitoring.")
        print("    - PCIe x16 slot (66/78 W) and MSVDD Row 18 remain hard-locked untouched.")
        confirm = input("Type 'I ACCEPT 150%' to proceed (anything else cancels): ").strip()
        if confirm != "I ACCEPT 150%":
            print("Cancelled.")
            return
        allow_150 = True

    work_dir = vendor_dir.parent / "work"
    rom_path = work_dir / f"stock-gpu{gpu_index}.rom"
    if not rom_path.is_file():
        if dry_run:
            print(f"[DRY-RUN] Would dump verified stock VBIOS via NVAPI 0xFC13EE11 to {rom_path}")
            return
        print(f"Dumping stock VBIOS (double-read SHA-256 verified) to {rom_path} ...")
        tdp.dump_vbios_rom(rom_path, gpu_index=gpu_index)

    cmd = [sys.executable, str(SCRIPT_DIR / "nv_tdp_unlocker.py"), "--rom", str(rom_path), "--vix-dir", str(vendor_dir), "--verify-sha256", "--gpu", str(gpu_index)]
    if preset:
        cmd.extend(["--preset", preset])
    elif tdp_pct is not None:
        cmd.extend(["--tdp-pct", str(tdp_pct)])
    if allow_150:
        cmd.append("--allow-150pct")

    print("\nRunning mandatory --dry-run preview first...")
    rc = subprocess.run(cmd + ["--dry-run"], check=False).returncode
    if rc != 0 or dry_run:
        return

    go = input("\nApply this zero-flash VIX override now (creates reg backup + UNLOAD-VIX-OVERRIDE.bat)? [y/N]: ").strip().lower()
    if go == "y":
        subprocess.run(cmd + ["--apply", "--yes", "--out-dir", str(work_dir / "applied")], check=False)


def run_stage3_tuner(gpu_index: int = 0, dry_run: bool = False) -> None:
    tuner_py = SCRIPT_DIR / "ga102_silicon_tuner.py"
    if not tuner_py.is_file():
        print("[ERROR] ga102_silicon_tuner.py is not present in this directory.")
        return
    print("\n--- Stage 3: Runtime Silicon Tuner (100% Volatile, 0.5 s Auto-Revert Watchdog) ---")
    print("  [1] Daily Profile (XBAR +210 MHz, MCLK +1050 MHz, 90 C target, stock 1.081 V)")
    print("  [2] Max Profile   (adds 1.125 V NVVDD — requires Stage-2 >= 500 W / >= 300 A OCP)")
    print("  [3] Max + 1.00x   (opt-in 1:1 GPC:XBAR ratio for sub-500 W / L2-bound workloads)")
    print("  [4] Reset All to Exact Stock")
    sel = input("Choose option [1-4] (Enter to cancel): ").strip()
    mapping = {
        "1": ["--profile", "daily"],
        "2": ["--profile", "max"],
        "3": ["--profile", "max", "--xbar-ratio", "1.00"],
        "4": ["--reset"],
    }
    if sel not in mapping:
        return
    cmd = [sys.executable, str(tuner_py), "--gpu", str(gpu_index)] + mapping[sel]
    if dry_run:
        print(f"[DRY-RUN] Would run: {' '.join(cmd)}")
        return
    subprocess.run(cmd, check=False)


def run_stage5_revert_all(vendor_dir: Path, gpu_index: int = 0, dry_run: bool = False) -> None:
    print("\n--- Revert All / Restore 100% Stock ---")
    tuner_py = SCRIPT_DIR / "ga102_silicon_tuner.py"
    loader_exe = vendor_dir / "vbios-loader.exe"
    if dry_run:
        print(f"  [DRY-RUN] Would run: {tuner_py.name} --reset")
        print(f"  [DRY-RUN] Would run: {loader_exe} unload --gpu {gpu_index}")
        return
    if tuner_py.is_file():
        subprocess.run([sys.executable, str(tuner_py), "--gpu", str(gpu_index), "--reset"], check=False)
    if loader_exe.is_file():
        confirm = input("Remove zero-flash VIX VBIOS registry override now (Admin required)? [y/N]: ").strip().lower()
        if confirm == "y":
            subprocess.run([str(loader_exe), "unload", "--gpu", str(gpu_index)], check=False)
            print("Reboot Windows to return completely to factory stock.")
    else:
        print("vbios-loader.exe not installed; nothing to unload.")


# =============================================================================
# SELF-TEST (100% OFFLINE, ZERO SYSTEM MODIFICATIONS)
# =============================================================================
def run_self_test() -> int:
    manifest = load_release_manifest()
    errors = validate_manifest_schema(manifest)
    if errors:
        print("[FAIL] Manifest validation errors:", errors, file=sys.stderr)
        return 1

    # Verify menu & scalar parsers
    assert parse_main_menu_choice("1") == "1"
    assert parse_main_menu_choice("5") == "5"
    assert parse_main_menu_choice("q") == "q"
    assert parse_main_menu_choice("99") is None
    assert parse_scalar_choice("a") == ("mild", None, False)
    assert parse_scalar_choice("c") == ("verified-500w", None, False)
    assert parse_scalar_choice("d") == ("extreme-150pct", None, True)
    assert parse_scalar_choice("135") == (None, 135, False)
    assert parse_scalar_choice("148%") == (None, 148, True)

    # Verify SHA-256 verification pass & tamper rejection in temp dir
    with tempfile.TemporaryDirectory(prefix="nv-suite-selftest-") as td:
        td_path = Path(td)
        sample = td_path / "sample.bin"
        payload = b"nv-unlock-suite-selftest"
        sample.write_bytes(payload)
        good_hash = hashlib.sha256(payload).hexdigest()
        assert tdp.verify_file_sha256(sample, good_hash, label="sample") == good_hash
        try:
            tdp.verify_file_sha256(sample, "0" * 64, label="sample")
            raise AssertionError("Tampered SHA-256 was not rejected!")
        except tdp.ToolVerificationError:
            pass

        # Verify zip-slip protection
        evil_zip = td_path / "evil.zip"
        with zipfile.ZipFile(evil_zip, "w") as zf:
            zf.writestr("../escape.txt", "blocked")
        try:
            safe_extract_zip(evil_zip, td_path / "out")
            raise AssertionError("Zip-slip traversal was not blocked!")
        except ValueError:
            pass

    # Verify offline dashboard rendering
    st = collect_suite_status(vendor_dir=Path(tempfile.gettempdir()) / "nonexistent-vendor", offline=True)
    rendered = render_dashboard(st)
    assert "NV-UNLOCK-SUITE" in rendered and "Stage 1" in rendered and "Stage 2" in rendered and "Stage 3" in rendered
    print("[PASS] nv_unlock_suite self-test passed (manifest, SHA-256, zip-slip, menu, offline dashboard).")
    return 0


def interactive_loop(vendor_dir: Path, gpu_index: int = 0, dry_run: bool = False) -> int:
    while True:
        status = collect_suite_status(vendor_dir=vendor_dir, gpu_index=gpu_index, offline=False)
        print("\n" + render_dashboard(status))
        print("  [1] Stage 1: Prepare UEFI Unlock USB (2x Tensor + Default-ON Quadro v2.3.0-rc6)")
        print("  [2] Stage 2: Unlock TDP Power Scalars (100%-150% TDP + Stage-2 OCP, Zero Flash)")
        print("  [3] Stage 3: Launch Runtime Silicon Tuner (Daily 1.081 V / Max 1.125 V Watchdog)")
        print("  [4] Full Read-Only Health, Bottleneck & Unlock Audit")
        print("  [5] Revert All / Uninstall & Restore 100% Stock")
        print("  [Q] Quit")
        choice = parse_main_menu_choice(input("\nSelect option [1-5, Q]: "))
        if choice is None:
            print("Invalid selection.")
            continue
        if choice == "q":
            return 0
        try:
            if choice == "1":
                run_stage1_prepare_usb(vendor_dir, dry_run=dry_run)
            elif choice == "2":
                run_stage2_tdp_wizard(vendor_dir, gpu_index=gpu_index, dry_run=dry_run)
            elif choice == "3":
                run_stage3_tuner(gpu_index=gpu_index, dry_run=dry_run)
            elif choice == "4":
                cmd = [sys.executable, str(SCRIPT_DIR / "nv_tdp_unlocker.py"), "--inspect", "--gpu", str(gpu_index)]
                if (vendor_dir / "nvbios.exe").is_file() and (vendor_dir / "vbios-loader.exe").is_file():
                    cmd.extend(["--vix-dir", str(vendor_dir), "--verify-sha256"])
                subprocess.run(cmd, check=False)
            elif choice == "5":
                run_stage5_revert_all(vendor_dir, gpu_index=gpu_index, dry_run=dry_run)
        except Exception as exc:
            print(f"[ERROR] {exc}", file=sys.stderr)


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Unified 3-Stage Zero-Flash NVIDIA Unlock Suite")
    ap.add_argument("--dashboard", action="store_true", help="Print 100%% read-only 3-stage status dashboard and exit")
    ap.add_argument("--self-test", action="store_true", help="Run offline self-test with zero system writes")
    ap.add_argument("--dry-run", action="store_true", help="Preview all actions without modifying system or downloading files")
    ap.add_argument("--vendor-dir", metavar="DIR", help="Directory containing downloaded official VIX/UEFI binaries")
    ap.add_argument("--gpu", type=int, default=0, help="Physical GPU index (default 0)")
    ap.add_argument("--json", action="store_true", help="JSON output for --dashboard")
    args = ap.parse_args(argv)

    if args.self_test:
        return run_self_test()

    vendor_dir = Path(args.vendor_dir) if args.vendor_dir else (default_suite_root() / "vendor")

    if args.dashboard:
        status = collect_suite_status(vendor_dir=vendor_dir, gpu_index=args.gpu, offline=args.dry_run)
        if args.json:
            print(json.dumps(status, indent=2))
        else:
            print(render_dashboard(status))
        return 0

    return interactive_loop(vendor_dir=vendor_dir, gpu_index=args.gpu, dry_run=args.dry_run)


if __name__ == "__main__":
    raise SystemExit(main())
