#!/usr/bin/env python3
"""
nv_tdp_unlocker.py — Zero-Flash NVIDIA TDP Unlocker (Up to 150% TDP + Stage-2 OCP)

Zero-flash, connector-aware power & Stage-2 OCP unlock engine built on top of:
  - Panchovix/nvidia-vbios-vix-editor  (nvbios.exe, pinned SHA-256)
  - Panchovix/nvidia-windows-vbios-vix-loader (vbios-loader.exe, pinned SHA-256)
  - Windows nvapi64.dll read-only power-policy (0x67F31384) & VBIOS dump (0xFC13EE11)

HARD HARDWARE SAFETY INVARIANTS:
  1. --dry-run is the DEFAULT. Applying requires explicit `--apply --yes` and Admin.
  2. PCIe x16 slot power (66/78 W), slot current (11.35/12.5 A), and MSVDD Row 18
     OCP (121.5/135 A) are HARD-LOCKED UNTOUCHED — programmatic assertion refuses
     any edit manifest containing slot_* or *msvdd* fields.
  3. 0-connector, Laptop, Mobile, MXM, and unknown-connector VBIOSes are HARD REFUSED.
  4. Target TDP percentage is hard-clamped to [100, 150] — NEVER > 150%.
  5. Connector-aware safety ceilings:
       - 1x 8-pin (1 conn)          : hard-capped <= 125% TDP, <= 270 W TGP, <= 195 W conn
       - 2x 8-pin / FE 12-pin (2)   : <= 143% (500 W verified on 350 W FE; <= 220 W / 21.5 A/leg)
                                      144-150% (<= 525 W) requires explicit --allow-150pct
                                      (<= 225 W / 22.0 A per 8-pin, <= 450 W conn sum)
       - 3x 8-pin / 12VHPWR (3+)    : full 150% cleanly (<= 220 W/8-pin, <= 600 W absolute TGP cap)
  6. Always exports the active NVIDIA display-class registry subkey via `reg export`
     and generates 1-click `UNLOAD-VIX-OVERRIDE.bat` BEFORE calling `vbios-loader load`.

License: GPL-2.0-only
"""

from __future__ import annotations

import argparse
import ctypes
from dataclasses import dataclass, field
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

# =============================================================================
# PINNED RELEASE DEFAULTS (overridden/validated against upstream_releases.json)
# =============================================================================
DEFAULT_PINNED_RELEASES: Dict[str, Dict[str, Any]] = {
    "nvbios": {
        "repo": "Panchovix/nvidia-vbios-vix-editor",
        "tag": "v0.1.54",
        "filename": "nvbios.exe",
        "url": "https://github.com/Panchovix/nvidia-vbios-vix-editor/releases/download/v0.1.54/nvbios.exe",
        "sha256": "a8ade8d9173e87ddb171493cf35db1997e4d81ed09c83ad69918296bd146d948",
        "size_bytes": 9811968,
    },
    "vbios_loader": {
        "repo": "Panchovix/nvidia-windows-vbios-vix-loader",
        "tag": "v0.5.1",
        "filename": "vbios-loader.exe",
        "url": "https://github.com/Panchovix/nvidia-windows-vbios-vix-loader/releases/download/v0.5.1/vbios-loader.exe",
        "sha256": "716e374974963ab858ad2db32d2468ea85609da81df113aa26269aaef3e27a38",
        "size_bytes": 611328,
    },
}

# =============================================================================
# HARD SAFETY CONSTANTS & PRESETS
# =============================================================================
MIN_TDP_PCT = 100
MAX_TDP_PCT = 150

ONE_CONN_MAX_PCT = 125
ONE_CONN_MAX_TGP_W = 270
ONE_CONN_RATED_W_CAP = 185
ONE_CONN_MAX_W_CAP = 195
ONE_CONN_CUR_RATED_MA_CAP = 17500
ONE_CONN_CUR_MAX_MA_CAP = 19500

TWO_CONN_SAFE_MAX_PCT = 143
TWO_CONN_SAFE_TGP_CAP_W = 500
TWO_CONN_EXTREME_TGP_CAP_W = 525

THREE_CONN_ABSOLUTE_TGP_CAP_W = 600
THREE_CONN_PER_8PIN_RATED_W_CAP = 210
THREE_CONN_PER_8PIN_MAX_W_CAP = 220

PRESET_PCT: Dict[str, int] = {
    "mild": 115,
    "daily": 130,
    "verified-500w": 143,
    "extreme-150pct": 150,
}

# Fields that MUST NEVER appear in any VIX edit manifest or affected_fields list.
FORBIDDEN_EXACT_FIELDS: Set[str] = {
    "slot_power_rated_w",
    "slot_power_max_w",
    "slot_current_threshold_rated_ma",
    "slot_current_threshold_max_ma",
    "msvdd_output_ocp_rated_ma",
    "msvdd_output_ocp_max_ma",
    "msvdd_power_threshold_rated_w",
    "msvdd_power_threshold_max_w",
    "msvdd_vmin_mv",
    "msvdd_rel_fixed_mv",
    "msvdd_alt_fixed_mv",
}

FORBIDDEN_SUBSTRINGS: Tuple[str, ...] = (
    "slot_power",
    "slot_current",
    "msvdd",
)

MOBILE_KEYWORDS: Tuple[str, ...] = (
    "laptop",
    "mobile",
    "max-q",
    "mxm",
    "notebook",
)

FAMILY_NORMALIZATION_MAP: Dict[str, str] = {
    "ampere": "ampere-relocated-v1",
    "ada": "ada-relocated-v1",
    "turing": "turing-e0-end-v1",
}

# Read-only NVAPI interface IDs
NVAPI_INITIALIZE = 0x0150E828
NVAPI_UNLOAD = 0xD22BDD7E
NVAPI_ENUM_PHYSICAL_GPUS = 0xE5AC921F
NVAPI_POWER_POLICY_GET_INFO = 0x67F31384
NVAPI_GET_VBIOS_IMAGE = 0xFC13EE11
NVAPI_SAFE_BUF_SZ = 0x20000
NVAPI_DISPLAY_CLASS_REG_ROOT = (
    r"HKLM\SYSTEM\CurrentControlSet\Control\Class"
)


class SafetyViolationError(ValueError):
    """Raised whenever a hardware safety guardrail blocks an unsafe operation."""


class ToolVerificationError(RuntimeError):
    """Raised when an external VIX binary fails pinned SHA-256 verification."""


@dataclass
class RomProfile:
    family: str
    product: str
    pci_device: str
    versions: List[str]
    rom_sha256: str
    power_default_w: float
    power_max_w: float
    power_min_w: float
    connector_indices: List[int]
    connector_count: int
    is_12vhpwr_single: bool
    is_mobile_or_mxm: bool
    fields: Dict[str, float]
    editable_fields: Set[str]
    normalization_format: Optional[str] = None

    @property
    def effective_connector_class(self) -> int:
        if self.is_mobile_or_mxm or self.connector_count <= 0:
            return 0
        if self.is_12vhpwr_single or self.connector_count >= 3:
            return 3
        return self.connector_count


@dataclass
class TdpPlan:
    preset_name: str
    requested_pct: int
    effective_pct: float
    target_tgp_w: int
    stock_default_w: float
    stock_max_w: float
    connector_count: int
    effective_connector_class: int
    normalization_format: str
    changes: Dict[str, int]
    before_values: Dict[str, float]
    warnings: List[str] = field(default_factory=list)
    notes: List[str] = field(default_factory=list)


# =============================================================================
# MANIFEST & HASH HELPERS
# =============================================================================
def load_upstream_manifest(manifest_path: Optional[Path] = None) -> Dict[str, Dict[str, Any]]:
    """Load pinned release metadata from upstream_releases.json if present."""
    candidates: List[Path] = []
    if manifest_path is not None:
        candidates.append(Path(manifest_path))
    candidates.append(Path(__file__).resolve().parent / "upstream_releases.json")
    for candidate in candidates:
        if candidate.is_file():
            data = json.loads(candidate.read_text(encoding="utf-8"))
            releases = data.get("releases")
            if isinstance(releases, dict) and releases:
                return releases
    return {k: dict(v) for k, v in DEFAULT_PINNED_RELEASES.items()}


def compute_sha256(file_path: Path) -> str:
    h = hashlib.sha256()
    with open(file_path, "rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest().lower()


def verify_file_sha256(file_path: Path, expected_sha256: str, label: str = "") -> str:
    """Strictly verify SHA-256 of file_path; fail closed on missing or mismatch."""
    expected = expected_sha256.strip().lower()
    if not re.fullmatch(r"[0-9a-f]{64}", expected):
        raise ToolVerificationError(f"Invalid pinned SHA-256 format for {label or file_path.name}: {expected_sha256!r}")
    if not file_path.is_file():
        raise ToolVerificationError(f"Required binary missing: {file_path}")
    actual = compute_sha256(file_path)
    if actual != expected:
        raise ToolVerificationError(
            f"SHA-256 MISMATCH for {label or file_path.name} ({file_path}):\n"
            f"  expected: {expected}\n"
            f"  actual:   {actual}\n"
            f"Refusing to execute unverified binary."
        )
    return actual


def verify_vix_tools(vix_dir: Path, manifest_path: Optional[Path] = None) -> Dict[str, str]:
    """Verify both nvbios.exe and vbios-loader.exe against pinned SHA-256 hashes."""
    releases = load_upstream_manifest(manifest_path)
    results: Dict[str, str] = {}
    for key in ("nvbios", "vbios_loader"):
        meta = releases[key]
        bin_path = Path(vix_dir) / meta["filename"]
        results[key] = verify_file_sha256(bin_path, meta["sha256"], label=meta["filename"])
    return results


def resolve_vix_dir(explicit_dir: Optional[str] = None) -> Optional[Path]:
    """Locate a directory containing nvbios.exe without ever using hardcoded usernames."""
    candidates: List[Path] = []
    if explicit_dir:
        candidates.append(Path(explicit_dir))
    script_dir = Path(__file__).resolve().parent
    candidates.append(script_dir / "vendor")
    candidates.append(script_dir)
    local_app = os.environ.get("LOCALAPPDATA")
    if local_app:
        candidates.append(Path(local_app) / "nv-tdp-unlocker" / "vendor")
        candidates.append(Path(local_app) / "nv-tdp-unlocker")
    for cand in candidates:
        if (cand / "nvbios.exe").is_file():
            return cand
    return Path(explicit_dir) if explicit_dir else None


# =============================================================================
# SAFETY ASSERTIONS & ARCHITECTURE DETECTION
# =============================================================================
def is_forbidden_field(field_key: str) -> bool:
    low = field_key.strip().lower()
    if low in FORBIDDEN_EXACT_FIELDS:
        return True
    return any(sub in low for sub in FORBIDDEN_SUBSTRINGS)


def assert_manifest_safe(changes: Dict[str, Any]) -> None:
    """Hard programmatic assertion that PCIe slot & MSVDD fields are NEVER edited."""
    bad = sorted(k for k in changes.keys() if is_forbidden_field(k))
    if bad:
        raise SafetyViolationError(
            "HARD SAFETY VIOLATION: Refusing manifest containing locked PCIe slot / MSVDD fields: "
            + ", ".join(bad)
        )


def detect_normalization_format(inspect_payload: Dict[str, Any]) -> str:
    """Auto-detect nvbios normalize --representation from nvbios inspect/fields JSON."""
    res = inspect_payload.get("result", inspect_payload)
    arch = res.get("architecture") or {}
    family = str(arch.get("family") or "").strip().lower()
    if family in FAMILY_NORMALIZATION_MAP:
        return FAMILY_NORMALIZATION_MAP[family]

    # Fallback: check BIOS version prefixes if family was omitted in synthetic payloads
    versions = res.get("versions") or []
    for ev in arch.get("evidence") or []:
        if isinstance(ev, dict) and isinstance(ev.get("versions"), list):
            versions = list(versions) + list(ev["versions"])
    for ver in versions:
        v = str(ver).strip()
        if v.startswith("94."):
            return "ampere-relocated-v1"
        if v.startswith("95."):
            return "ada-relocated-v1"
        if v.startswith("90."):
            return "turing-e0-end-v1"

    raise SafetyViolationError(
        f"Unsupported or unrecognized GPU architecture family {family!r} for VIX normalization "
        f"(supported: ampere -> ampere-relocated-v1, ada -> ada-relocated-v1, turing -> turing-e0-end-v1)."
    )


def parse_rom_profile(inspect_payload: Dict[str, Any]) -> RomProfile:
    """Parse nvbios inspect/fields JSON into a structured RomProfile."""
    res = inspect_payload.get("result", inspect_payload)
    arch = res.get("architecture") or {}
    family = str(arch.get("family") or "unknown").strip().lower()
    product = str(arch.get("product") or "Unknown NVIDIA GPU").strip()
    pci_device = str(res.get("pci_device") or "").strip()
    versions = [str(v) for v in (res.get("versions") or [])]
    if not versions:
        for ev in arch.get("evidence") or []:
            if isinstance(ev, dict) and isinstance(ev.get("versions"), list):
                versions.extend(str(v) for v in ev["versions"])
    rom_sha256 = str(res.get("sha256") or res.get("source_sha256") or "").strip().lower()

    fields_map: Dict[str, float] = {}
    editable_fields: Set[str] = set()
    caps = res.get("capabilities") or {}
    vbios_caps = caps.get("vbios") or {}
    for k in vbios_caps.get("editable_fields") or []:
        editable_fields.add(str(k))

    for entry in res.get("fields") or []:
        if not isinstance(entry, dict):
            continue
        key = str(entry.get("key") or "")
        if not key:
            continue
        if entry.get("editable"):
            editable_fields.add(key)
        cur = entry.get("current")
        if isinstance(cur, (int, float)):
            fields_map[key] = float(cur)

    # Detect external power connector indices dynamically (connector_1, connector_2, ...)
    conn_indices_set: Set[int] = set()
    for key in fields_map.keys():
        m = re.fullmatch(r"connector_(\d+)_power_(?:rated|max)_w", key)
        if m:
            conn_indices_set.add(int(m.group(1)))
    conn_indices = sorted(conn_indices_set)
    conn_count = len(conn_indices)

    # Distinguish single 12VHPWR / 12V-2x6 (>= 400 W rated/max) from single 8-pin (<= 225 W)
    is_12vhpwr = False
    if conn_count == 1:
        idx = conn_indices[0]
        c_max = fields_map.get(f"connector_{idx}_power_max_w", 0.0)
        c_rated = fields_map.get(f"connector_{idx}_power_rated_w", 0.0)
        if max(c_max, c_rated) >= 400.0:
            is_12vhpwr = True

    prod_low = product.lower()
    is_mobile = any(kw in prod_low for kw in MOBILE_KEYWORDS) or (conn_count == 0)

    power_default_w = fields_map.get("power_default_w", 0.0)
    power_max_w = fields_map.get("power_max_w", power_default_w)
    power_min_w = fields_map.get("power_min_w", 0.0)

    norm_fmt: Optional[str] = None
    try:
        norm_fmt = detect_normalization_format(inspect_payload)
    except SafetyViolationError:
        norm_fmt = None

    return RomProfile(
        family=family,
        product=product,
        pci_device=pci_device,
        versions=versions,
        rom_sha256=rom_sha256,
        power_default_w=power_default_w,
        power_max_w=power_max_w,
        power_min_w=power_min_w,
        connector_indices=conn_indices,
        connector_count=conn_count,
        is_12vhpwr_single=is_12vhpwr,
        is_mobile_or_mxm=is_mobile,
        fields=fields_map,
        editable_fields=editable_fields,
        normalization_format=norm_fmt,
    )


def _round_step(value: float, step: int) -> int:
    return int(round(value / float(step))) * step


def _clamp_int(value: int, low: int, high: int) -> int:
    return max(low, min(high, value))


# =============================================================================
# CONNECTOR-AWARE UP-TO-150% TDP + STAGE-2 OCP PLANNER
# =============================================================================
def build_tdp_plan(
    profile: RomProfile,
    preset: Optional[str] = None,
    tdp_pct: Optional[int] = None,
    allow_150pct: bool = False,
) -> TdpPlan:
    """
    Build a hardware-safety-enforced TDP + Stage-2 OCP edit plan.

    Raises SafetyViolationError for:
      - 0-connector, Laptop, Mobile, MXM, or unknown-connector VBIOSes
      - TDP percentage outside [100, 150]
      - 1-connector GPU requested > 125%
      - 2-connector GPU requested 144..150% without explicit allow_150pct=True
      - Unsupported normalization family
      - Any violation of the PCIe slot / MSVDD zero-diff invariant
    """
    if preset is not None and tdp_pct is not None:
        raise ValueError("Specify either preset or tdp_pct, not both.")
    if preset is None and tdp_pct is None:
        raise ValueError("Must specify either --preset or --tdp-pct.")

    # 1. Hard-refuse 0-connector / Laptop / MXM / unknown-connector VBIOSes
    if profile.is_mobile_or_mxm or profile.connector_count <= 0:
        raise SafetyViolationError(
            f"REFUSED: '{profile.product}' detected as 0-connector / Laptop / MXM / unknown-connector "
            f"(connectors={profile.connector_count}). All power-limit write presets are hard-refused "
            f"to protect motherboard traces and laptop VRMs."
        )

    if profile.power_default_w <= 0.0:
        raise SafetyViolationError(
            "REFUSED: VBIOS does not expose a valid positive power_default_w field."
        )

    if not profile.normalization_format:
        raise SafetyViolationError(
            f"REFUSED: Architecture family '{profile.family}' does not have a supported VIX normalization format."
        )

    # 2. Resolve and hard-clamp target TDP percentage to [100, 150]
    if preset is not None:
        if preset not in PRESET_PCT:
            raise ValueError(f"Unknown preset {preset!r}. Valid presets: {', '.join(PRESET_PCT)}")
        req_pct = PRESET_PCT[preset]
        preset_label = preset
    else:
        assert tdp_pct is not None
        if isinstance(tdp_pct, bool) or not isinstance(tdp_pct, (int, float)):
            raise ValueError(f"Invalid --tdp-pct value: {tdp_pct!r}")
        req_pct = int(round(tdp_pct))
        preset_label = f"custom-{req_pct}pct"

    if req_pct < MIN_TDP_PCT or req_pct > MAX_TDP_PCT:
        raise SafetyViolationError(
            f"REFUSED: Target TDP {req_pct}% is outside the hard-clamped [{MIN_TDP_PCT}%, {MAX_TDP_PCT}%] "
            f"envelope (NEVER > 150%)."
        )

    warnings: List[str] = []
    notes: List[str] = []
    eff_conn = profile.effective_connector_class

    # 3. Connector-aware safety ceilings
    if eff_conn == 1:
        if req_pct > ONE_CONN_MAX_PCT:
            raise SafetyViolationError(
                f"REFUSED: 1x 8-pin GPU ({profile.product}) is hard-capped at <= {ONE_CONN_MAX_PCT}% TDP "
                f"(requested {req_pct}%)."
            )
        tgp_cap_w = ONE_CONN_MAX_TGP_W
        per_conn_rated_cap = ONE_CONN_RATED_W_CAP
        per_conn_max_cap = ONE_CONN_MAX_W_CAP
        conn_sum_rated_cap = ONE_CONN_RATED_W_CAP
        conn_sum_max_cap = ONE_CONN_MAX_W_CAP
        per_conn_cur_rated_cap = ONE_CONN_CUR_RATED_MA_CAP
        per_conn_cur_max_cap = ONE_CONN_CUR_MAX_MA_CAP
        ocp_rated_cap = 240000
        ocp_max_cap = 265000
        nvvdd_pwr_rated_cap = 95
        nvvdd_pwr_max_cap = 110
    elif eff_conn == 2:
        if req_pct > TWO_CONN_SAFE_MAX_PCT:
            if not allow_150pct:
                raise SafetyViolationError(
                    f"REFUSED: {req_pct}% TDP on a 2-connector GPU ({profile.product}) exceeds the "
                    f"verified {TWO_CONN_SAFE_MAX_PCT}% (500 W FE) safe ceiling. Re-run with explicit "
                    f"--allow-150pct ONLY if you have high-headroom cooling and two dedicated "
                    f"(non-daisy-chained) PSU 8-pin cables."
                )
            warnings.append(
                "LOUD WARNING (144-150% EXTREME ON 2x 8-PIN / FE 12-PIN): Requires TWO dedicated PSU "
                "8-pin cables (NEVER a single daisy-chained pigtail), a quality >= 850 W PSU, and active "
                "thermal monitoring. Per-8-pin caps held at <= 225 W / <= 22.0 A (<= 450 W connector sum); "
                "PCIe x16 slot (66/78 W) and MSVDD Row 18 remain hard-locked stock."
            )
            tgp_cap_w = TWO_CONN_EXTREME_TGP_CAP_W
            per_conn_rated_cap = 220
            per_conn_max_cap = 225
            conn_sum_rated_cap = 440
            conn_sum_max_cap = 450
            per_conn_cur_rated_cap = 19500
            per_conn_cur_max_cap = 22000
            ocp_rated_cap = 315000
            ocp_max_cap = 345000
            nvvdd_pwr_rated_cap = 115
            nvvdd_pwr_max_cap = 132
        else:
            tgp_cap_w = TWO_CONN_SAFE_TGP_CAP_W
            per_conn_rated_cap = 215
            per_conn_max_cap = 220
            conn_sum_rated_cap = 425
            conn_sum_max_cap = 440
            per_conn_cur_rated_cap = 19000
            per_conn_cur_max_cap = 21500
            ocp_rated_cap = 300000
            ocp_max_cap = 330000
            nvvdd_pwr_rated_cap = 110
            nvvdd_pwr_max_cap = 125
    else:
        # 3+ discrete 8-pin connectors OR single 12VHPWR (>= 400 W)
        tgp_cap_w = THREE_CONN_ABSOLUTE_TGP_CAP_W
        if profile.is_12vhpwr_single:
            per_conn_rated_cap = 525
            per_conn_max_cap = 550
            conn_sum_rated_cap = 525
            conn_sum_max_cap = 550
            per_conn_cur_rated_cap = 44000
            per_conn_cur_max_cap = 46000
            notes.append("Detected high-power 12VHPWR/12V-2x6 single connector (>= 400 W); absolute TGP capped <= 600 W.")
        else:
            per_conn_rated_cap = THREE_CONN_PER_8PIN_RATED_W_CAP
            per_conn_max_cap = THREE_CONN_PER_8PIN_MAX_W_CAP
            conn_sum_rated_cap = min(profile.connector_count * per_conn_rated_cap, 540)
            conn_sum_max_cap = min(profile.connector_count * per_conn_max_cap, 560)
            per_conn_cur_rated_cap = 19000
            per_conn_cur_max_cap = 21500
        ocp_rated_cap = 360000
        ocp_max_cap = 400000
        nvvdd_pwr_rated_cap = 135
        nvvdd_pwr_max_cap = 155

    # 4. Target TGP calculation (hard-clamped to connector ceiling)
    raw_target_tgp_w = int(round(profile.power_default_w * (req_pct / 100.0)))
    target_tgp_w = min(raw_target_tgp_w, tgp_cap_w)
    if target_tgp_w < raw_target_tgp_w:
        warnings.append(
            f"Connector hardware ceiling clamped target TGP from {raw_target_tgp_w} W ({req_pct}%) "
            f"to {target_tgp_w} W (max safe ceiling for {eff_conn}-class connector topology)."
        )
    # Never lower below stock factory power_default_w
    target_tgp_w = max(target_tgp_w, int(round(profile.power_default_w)))
    effective_pct = round((target_tgp_w / profile.power_default_w) * 100.0, 2)

    # Lockstep scaling ratio relative to stock max TGP (ensuring monotonic scaling >= 1.0)
    stock_max_base = max(profile.power_max_w, profile.power_default_w)
    scale_vs_max = max(1.0, target_tgp_w / stock_max_base)
    scale_vs_def = max(1.0, target_tgp_w / profile.power_default_w)

    changes: Dict[str, int] = {}
    before_values: Dict[str, float] = {}

    def stage_field(key: str, new_val: int) -> None:
        if is_forbidden_field(key):
            raise SafetyViolationError(f"Internal safety block on forbidden field {key}")
        # Only edit fields actually present & editable on this VBIOS
        if profile.editable_fields and key not in profile.editable_fields:
            return
        if key not in profile.fields and key != "power_max_w":
            return
        cur_val = profile.fields.get(key)
        if cur_val is not None:
            # Never lower a stock hardware threshold below stock when scaling upwards
            new_val = max(new_val, int(round(cur_val)))
            before_values[key] = cur_val
        changes[key] = int(new_val)

    # 4a. Board TGP ceiling (Row 2 power_max_w)
    stage_field("power_max_w", target_tgp_w)

    # 4b. External connector power limits (PCIe slot stays 100% untouched!)
    # Reserve stock PCIe slot continuous budget (capped at <= 66 W) so connectors carry the increase.
    stock_slot_rated = min(profile.fields.get("slot_power_rated_w", 66.0), 66.0)
    needed_conn_total = max(0.0, target_tgp_w - stock_slot_rated)
    needed_per_conn = needed_conn_total / max(1, profile.connector_count)

    # Exact calibrated lockstep values
    per_conn_rated = _clamp_int(int(round(needed_per_conn)), 0, per_conn_rated_cap)
    per_conn_max = _clamp_int(int(round(needed_per_conn * 1.04 + 4.0)), per_conn_rated, per_conn_max_cap)

    for idx in profile.connector_indices:
        k_rated = f"connector_{idx}_power_rated_w"
        k_max = f"connector_{idx}_power_max_w"
        stock_r = int(round(profile.fields.get(k_rated, 0.0)))
        stock_m = int(round(profile.fields.get(k_max, 0.0)))
        # Scale proportionally if higher than needed_per_conn, capped strictly at hardware ceiling
        cand_r = _clamp_int(max(per_conn_rated, int(round(stock_r * scale_vs_max))), stock_r, per_conn_rated_cap)
        cand_m = _clamp_int(max(per_conn_max, int(round(stock_m * scale_vs_max))), max(stock_m, cand_r), per_conn_max_cap)
        stage_field(k_rated, cand_r)
        stage_field(k_max, cand_m)

    if "connector_sum_power_rated_w" in profile.fields or "connector_sum_power_max_w" in profile.fields:
        stock_sr = int(round(profile.fields.get("connector_sum_power_rated_w", 0.0)))
        stock_sm = int(round(profile.fields.get("connector_sum_power_max_w", 0.0)))
        sum_r_from_legs = sum(changes.get(f"connector_{i}_power_rated_w", 0) for i in profile.connector_indices)
        sum_m_from_legs = sum(changes.get(f"connector_{i}_power_max_w", 0) for i in profile.connector_indices)
        cand_sr = _clamp_int(
            max(int(round(needed_conn_total)), int(round(stock_sr * scale_vs_max)), sum_r_from_legs - 5),
            stock_sr,
            conn_sum_rated_cap,
        )
        cand_sm = _clamp_int(
            max(int(round(needed_conn_total * 1.04)), int(round(stock_sm * scale_vs_max)), sum_m_from_legs),
            max(stock_sm, cand_sr),
            conn_sum_max_cap,
        )
        stage_field("connector_sum_power_rated_w", cand_sr)
        stage_field("connector_sum_power_max_w", cand_sm)

    # 4c. Per-connector current thresholds (mA) scaled in lockstep with TGP
    for idx in profile.connector_indices:
        k_cr = f"connector_{idx}_current_threshold_rated_ma"
        k_cm = f"connector_{idx}_current_threshold_max_ma"
        if k_cr in profile.fields or k_cm in profile.fields:
            stock_cr = int(round(profile.fields.get(k_cr, 16000.0)))
            stock_cm = int(round(profile.fields.get(k_cm, 19200.0)))
            leg_w = changes.get(f"connector_{idx}_power_rated_w", per_conn_rated)
            # Estimate current at 11.4 V droop-loaded rail, rounded to 500 mA steps
            by_power_r = _round_step((leg_w / 11.4) * 1000.0, 500)
            by_scale_r = _round_step(stock_cr * scale_vs_max, 500)
            cand_cr = _clamp_int(max(by_power_r, by_scale_r), stock_cr, per_conn_cur_rated_cap)
            by_scale_m = _round_step(stock_cm * scale_vs_max, 500)
            cand_cm = _clamp_int(max(by_scale_m, cand_cr + 2000), max(stock_cm, cand_cr), per_conn_cur_max_cap)
            stage_field(k_cr, cand_cr)
            stage_field(k_cm, cand_cm)

    # 4d. Stage-2 NVVDD BA OCP (Row 13, mA) — scales in lockstep to eliminate fake-pass clamping
    if "nvvdd_output_ocp_rated_ma" in profile.fields or "nvvdd_output_ocp_max_ma" in profile.fields:
        stock_or = int(round(profile.fields.get("nvvdd_output_ocp_rated_ma", 243000.0)))
        stock_om = int(round(profile.fields.get("nvvdd_output_ocp_max_ma", 270000.0)))
        # Scale proportionally above stock (using max of scale_vs_max and gentle default-based scaling)
        ocp_scale = max(scale_vs_max, 1.0 + (scale_vs_def - 1.0) * 0.55)
        # Ensure caps never dip below stock on high-power 3-connector AIB cards
        eff_ocp_rated_cap = max(ocp_rated_cap, stock_or)
        eff_ocp_max_cap = max(ocp_max_cap, stock_om)
        cand_or = _clamp_int(_round_step(stock_or * ocp_scale, 5000), stock_or, eff_ocp_rated_cap)
        cand_om = _clamp_int(_round_step(stock_om * ocp_scale, 5000), max(stock_om, cand_or), eff_ocp_max_cap)
        stage_field("nvvdd_output_ocp_rated_ma", cand_or)
        stage_field("nvvdd_output_ocp_max_ma", cand_om)

    # 4e. Stage-2 NVVDD power threshold (Row 16, W) — lockstep with NVVDD OCP
    if "nvvdd_power_threshold_rated_w" in profile.fields or "nvvdd_power_threshold_max_w" in profile.fields:
        stock_pr = profile.fields.get("nvvdd_power_threshold_rated_w", 93.75)
        stock_pm = profile.fields.get("nvvdd_power_threshold_max_w", 107.0)
        pwr_scale = max(scale_vs_max, 1.0 + (scale_vs_def - 1.0) * 0.45)
        eff_pr_cap = max(nvvdd_pwr_rated_cap, int(round(stock_pr)))
        eff_pm_cap = max(nvvdd_pwr_max_cap, int(round(stock_pm)))
        cand_pr = _clamp_int(int(round(stock_pr * pwr_scale)), int(round(stock_pr)), eff_pr_cap)
        cand_pm = _clamp_int(int(round(stock_pm * pwr_scale)), max(int(round(stock_pm)), cand_pr), eff_pm_cap)
        stage_field("nvvdd_power_threshold_rated_w", cand_pr)
        stage_field("nvvdd_power_threshold_max_w", cand_pm)

    # 5. Final hard invariant assertion: ZERO PCIe slot or MSVDD keys in manifest
    assert_manifest_safe(changes)

    notes.append(
        "PCIe x16 slot power (66/78 W), slot current (11.35/12.5 A), and MSVDD Row 18 OCP (121.5/135 A) "
        "are hard-locked untouched (verified zero-diff)."
    )
    notes.append(
        f"Auto-detected normalization format: {profile.normalization_format} (family={profile.family})."
    )

    return TdpPlan(
        preset_name=preset_label,
        requested_pct=req_pct,
        effective_pct=effective_pct,
        target_tgp_w=target_tgp_w,
        stock_default_w=profile.power_default_w,
        stock_max_w=profile.power_max_w,
        connector_count=profile.connector_count,
        effective_connector_class=eff_conn,
        normalization_format=profile.normalization_format,
        changes=changes,
        before_values=before_values,
        warnings=warnings,
        notes=notes,
    )


# =============================================================================
# READ-ONLY WINDOWS NVAPI HELPERS (0x67F31384 & 0xFC13EE11)
# =============================================================================
class _NvGpuVbiosImage(ctypes.Structure):
    _fields_ = [
        ("version", ctypes.c_uint32),
        ("size", ctypes.c_uint32),
        ("buffer", ctypes.c_void_p),
    ]


def _load_nvapi():
    if sys.platform != "win32":
        raise RuntimeError("NVAPI is only available on Windows.")
    sys_root = os.environ.get("SystemRoot", r"C:\Windows")
    dll_path = os.path.join(sys_root, "System32", "nvapi64.dll")
    nvapi = ctypes.WinDLL(dll_path)
    qi = nvapi.nvapi_QueryInterface
    qi.argtypes = [ctypes.c_uint32]
    qi.restype = ctypes.c_void_p

    def req_fn(fid: int, argtypes: Sequence[Any]):
        addr = qi(fid)
        if not addr:
            raise RuntimeError(f"NvAPI_QueryInterface failed for 0x{fid:08X}")
        return ctypes.CFUNCTYPE(ctypes.c_int32, *argtypes)(addr)

    return req_fn


def read_live_nvapi_power_policy(gpu_index: int = 0) -> Dict[str, Any]:
    """100% read-only NVAPI 0x67F31384 query for active TGP & Stage-2 OCP rows."""
    req_fn = _load_nvapi()
    init_fn = req_fn(NVAPI_INITIALIZE, [])
    unload_fn = req_fn(NVAPI_UNLOAD, [])
    enum_fn = req_fn(NVAPI_ENUM_PHYSICAL_GPUS, [ctypes.c_void_p, ctypes.c_void_p])
    pwr_fn = req_fn(NVAPI_POWER_POLICY_GET_INFO, [ctypes.c_void_p, ctypes.c_void_p])

    if init_fn() != 0:
        raise RuntimeError("NvAPI_Initialize failed.")
    try:
        handles = (ctypes.c_void_p * 64)()
        count = ctypes.c_uint32(0)
        rc = enum_fn(ctypes.byref(handles), ctypes.byref(count))
        if rc != 0 or gpu_index >= count.value:
            raise RuntimeError(f"EnumPhysicalGPUs failed (rc={rc}, count={count.value}, idx={gpu_index})")

        buf = ctypes.create_string_buffer(NVAPI_SAFE_BUF_SZ)
        import struct

        struct.pack_into("<I", buf, 0, 0x00082FEC)
        rc = pwr_fn(handles[gpu_index], buf)
        if rc != 0:
            raise RuntimeError(f"NVAPI PowerPolicyGetInfo (0x67F31384) failed rc={rc}")

        def row_vals(row_idx: int) -> Dict[str, float]:
            w = struct.unpack_from("<10I", buf, 0x70 + row_idx * 0xA8)
            return {
                "min": round(w[5] / 1000.0, 2),
                "rated": round(w[6] / 1000.0, 2),
                "max": round(w[7] / 1000.0, 2),
            }

        r2 = row_vals(2)
        r9 = row_vals(9)
        r13 = row_vals(13)
        r16 = row_vals(16)
        r18 = row_vals(18)
        stage2_ready = (r2["max"] >= 500.0 and r13["rated"] >= 300.0 and r13["max"] >= 300.0)
        bottlenecked = (r2["max"] <= 400.0 or r13["max"] <= 270.0)
        return {
            "gpu_index": gpu_index,
            "gpu_count": int(count.value),
            "row2_tgp_w": r2,
            "row9_conn1_cur_a": r9,
            "row13_nvvdd_ocp_a": r13,
            "row16_nvvdd_pwr_w": r16,
            "row18_msvdd_ocp_a": r18,
            "stage2_ocp_ready": stage2_ready,
            "stock_bottleneck_detected": bottlenecked,
        }
    finally:
        try:
            unload_fn()
        except Exception:
            pass


def dump_vbios_rom(out_path: Path, gpu_index: int = 0) -> Dict[str, Any]:
    """Read-only double-read SHA-256 verified stock VBIOS dump via NVAPI 0xFC13EE11."""
    req_fn = _load_nvapi()
    init_fn = req_fn(NVAPI_INITIALIZE, [])
    unload_fn = req_fn(NVAPI_UNLOAD, [])
    enum_fn = req_fn(NVAPI_ENUM_PHYSICAL_GPUS, [ctypes.c_void_p, ctypes.c_void_p])
    get_vbios = req_fn(NVAPI_GET_VBIOS_IMAGE, [ctypes.c_void_p, ctypes.c_void_p])

    if init_fn() != 0:
        raise RuntimeError("NvAPI_Initialize failed.")
    try:
        handles = (ctypes.c_void_p * 64)()
        count = ctypes.c_uint32(0)
        rc = enum_fn(ctypes.byref(handles), ctypes.byref(count))
        if rc != 0 or gpu_index >= count.value:
            raise RuntimeError(f"EnumPhysicalGPUs failed (rc={rc}, count={count.value}, idx={gpu_index})")
        gpu = handles[gpu_index]

        def read_once() -> bytes:
            buf = (ctypes.c_ubyte * 0xFA000)()
            req = _NvGpuVbiosImage(0x00020010, 0xFA000, ctypes.addressof(buf))
            r = get_vbios(gpu, ctypes.byref(req))
            if r != 0:
                raise RuntimeError(f"NvAPI GetVbiosImage (0xFC13EE11) failed rc={r}")
            return bytes(buf[: req.size])

        b1 = read_once()
        b2 = read_once()
        if b1 != b2 or len(b1) < 65536:
            raise RuntimeError(
                f"Double-read VBIOS verification failed (len1={len(b1)}, len2={len(b2)}, equal={b1 == b2})."
            )
        digest = hashlib.sha256(b1).hexdigest()
        out_path = Path(out_path)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_bytes(b1)
        return {
            "path": str(out_path),
            "size_bytes": len(b1),
            "sha256": digest,
            "double_read_verified": True,
        }
    finally:
        try:
            unload_fn()
        except Exception:
            pass


# =============================================================================
# NVBIOS / VBIOS-LOADER SUBPROCESS WRAPPERS
# =============================================================================
def _run_json_cmd(cmd: List[str]) -> Dict[str, Any]:
    proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    stdout = proc.stdout.strip()
    if proc.returncode != 0:
        raise RuntimeError(
            f"Command failed (rc={proc.returncode}): {' '.join(cmd)}\n"
            f"stdout: {stdout[:600]}\nstderr: {proc.stderr.strip()[:600]}"
        )
    try:
        return json.loads(stdout)
    except json.JSONDecodeError as exc:
        raise RuntimeError(f"Non-JSON output from {' '.join(cmd)}: {exc}\n{stdout[:400]}") from exc


def run_nvbios_inspect(nvbios_exe: Path, rom_path: Path) -> Dict[str, Any]:
    return _run_json_cmd([str(nvbios_exe), "inspect", "--json", str(rom_path)])


def run_nvbios_verify(nvbios_exe: Path, rom_path: Path) -> Dict[str, Any]:
    return _run_json_cmd([str(nvbios_exe), "verify", "--json", str(rom_path)])


def run_nvbios_edit(
    nvbios_exe: Path,
    rom_path: Path,
    changes: Dict[str, int],
    expect_sha256: Optional[str] = None,
    output_path: Optional[Path] = None,
    dry_run: bool = True,
) -> Dict[str, Any]:
    assert_manifest_safe(changes)
    cmd = [str(nvbios_exe), "edit", "--json"]
    if dry_run:
        cmd.append("--dry-run")
    if expect_sha256:
        cmd.extend(["--expect-sha256", expect_sha256])
    for k, v in changes.items():
        cmd.extend(["--set", f"{k}={v}"])
    cmd.append(str(rom_path))
    if not dry_run:
        if output_path is None:
            raise ValueError("output_path is required when dry_run=False")
        cmd.append(str(output_path))
    data = _run_json_cmd(cmd)
    if not data.get("ok"):
        raise RuntimeError(f"nvbios edit reported ok=false: {json.dumps(data)[:600]}")

    # Post-edit hard assertion: verify nvbios did NOT touch any forbidden slot/MSVDD field!
    affected = data.get("result", {}).get("affected_fields") or []
    affected_keys = {str(item.get("field") or "") for item in affected if isinstance(item, dict)}
    assert_manifest_safe({k: True for k in affected_keys})
    return data


def run_nvbios_normalize(
    nvbios_exe: Path,
    edited_rom: Path,
    out_bin: Path,
    representation: str,
) -> Dict[str, Any]:
    return _run_json_cmd(
        [
            str(nvbios_exe),
            "normalize",
            "--representation",
            representation,
            "--json",
            str(edited_rom),
            str(out_bin),
        ]
    )


def run_vbios_loader_status(loader_exe: Path) -> List[Dict[str, Any]]:
    data = _run_json_cmd([str(loader_exe), "status", "--json"])
    if isinstance(data, list):
        return data
    if isinstance(data, dict) and isinstance(data.get("gpus"), list):
        return data["gpus"]
    raise RuntimeError(f"Unexpected vbios-loader status JSON shape: {type(data).__name__}")


def is_windows_admin() -> bool:
    if sys.platform != "win32":
        return False
    try:
        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    except Exception:
        return False


def export_gpu_registry_backup(driver_key: str, backup_path: Path) -> Path:
    """Export active HKLM NVIDIA display class registry key via `reg export` BEFORE any write."""
    if not re.fullmatch(r"\{4d36e968-e325-11ce-bfc1-08002be10318\}\\\d{4}", driver_key.lower()):
        raise SafetyViolationError(f"Unexpected NVIDIA display driver_key format: {driver_key!r}")
    full_key = f"{NVAPI_DISPLAY_CLASS_REG_ROOT}\\{driver_key}"
    backup_path = Path(backup_path)
    backup_path.parent.mkdir(parents=True, exist_ok=True)
    proc = subprocess.run(
        ["reg", "export", full_key, str(backup_path), "/y"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0 or not backup_path.is_file() or backup_path.stat().st_size < 128:
        raise RuntimeError(
            f"Mandatory registry backup failed for {full_key} (rc={proc.returncode}): "
            f"{proc.stdout.strip()} {proc.stderr.strip()}"
        )
    return backup_path


def write_unload_batch(target_dir: Path, loader_exe: Path, gpu_index: int = 0) -> Path:
    """Generate 1-click UNLOAD-VIX-OVERRIDE.bat for instant rollback to stock VBIOS."""
    bat_path = Path(target_dir) / "UNLOAD-VIX-OVERRIDE.bat"
    # Keep relative path if loader_exe is inside target_dir; otherwise quote absolute path
    try:
        rel = loader_exe.resolve().relative_to(Path(target_dir).resolve())
        loader_ref = f'"%~dp0{rel}"'
    except Exception:
        loader_ref = f'"{loader_exe.resolve()}"'
    content = (
        "@echo off\n"
        "echo ============================================================\n"
        "echo  Zero-Flash VIX Override Rollback (Restores Stock VBIOS)\n"
        "echo ============================================================\n"
        f"{loader_ref} unload --gpu {int(gpu_index)}\n"
        "echo.\n"
        "echo Reboot Windows to return to your card's unmodified stock VBIOS.\n"
        "pause\n"
    )
    bat_path.write_text(content, encoding="utf-8", newline="\n")
    return bat_path


# =============================================================================
# SAFE APPLY ORCHESTRATOR
# =============================================================================
def execute_apply_flow(
    rom_path: Path,
    plan: TdpPlan,
    vix_dir: Path,
    out_dir: Path,
    gpu_index: int = 0,
    manifest_path: Optional[Path] = None,
) -> Dict[str, Any]:
    """
    Execute the complete fail-closed zero-flash apply pipeline:
      1. Admin check
      2. Pinned SHA-256 verification of nvbios.exe & vbios-loader.exe
      3. Read vbios-loader status -> find exact driver_key
      4. Mandatory `reg export` backup of active display class subkey
      5. `nvbios edit --expect-sha256` + post-edit zero-diff forbidden check
      6. `nvbios verify`
      7. `nvbios normalize --representation <auto>`
      8. Generate `UNLOAD-VIX-OVERRIDE.bat`
      9. `vbios-loader load --gpu <idx>`
    """
    if not is_windows_admin():
        raise PermissionError(
            "Administrator privileges are required for --apply. Re-launch in an elevated PowerShell/Command Prompt."
        )

    hashes = verify_vix_tools(vix_dir, manifest_path=manifest_path)
    nvbios_exe = vix_dir / "nvbios.exe"
    loader_exe = vix_dir / "vbios-loader.exe"

    gpus = run_vbios_loader_status(loader_exe)
    target_gpu = next((g for g in gpus if int(g.get("index", -1)) == gpu_index), None)
    if target_gpu is None:
        raise RuntimeError(f"GPU index {gpu_index} not found in vbios-loader status ({len(gpus)} GPU(s) detected).")

    driver_key = str(target_gpu.get("driver_key") or "")
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    ts = time.strftime("%Y%m%d-%H%M%S")

    # Mandatory registry backup BEFORE any write!
    reg_backup = export_gpu_registry_backup(
        driver_key,
        out_dir / f"backup-nv-class-gpu{gpu_index}-{ts}.reg",
    )

    rom_sha256 = compute_sha256(rom_path)
    safe_tag = re.sub(r"[^a-zA-Z0-9_-]+", "-", plan.preset_name)
    edited_rom = out_dir / f"edited-{safe_tag}-{plan.target_tgp_w}w.rom"
    norm_bin = out_dir / f"normalized-{safe_tag}-{plan.target_tgp_w}w.bin"

    edit_res = run_nvbios_edit(
        nvbios_exe=nvbios_exe,
        rom_path=rom_path,
        changes=plan.changes,
        expect_sha256=rom_sha256,
        output_path=edited_rom,
        dry_run=False,
    )

    verify_res = run_nvbios_verify(nvbios_exe, edited_rom)
    if not verify_res.get("ok"):
        raise RuntimeError(f"nvbios verify failed on {edited_rom}: {json.dumps(verify_res)[:500]}")

    norm_res = run_nvbios_normalize(
        nvbios_exe=nvbios_exe,
        edited_rom=edited_rom,
        out_bin=norm_bin,
        representation=plan.normalization_format,
    )
    if not norm_res.get("ok"):
        raise RuntimeError(f"nvbios normalize failed: {json.dumps(norm_res)[:500]}")

    unload_bat = write_unload_batch(out_dir, loader_exe, gpu_index=gpu_index)
    load_res = _run_json_cmd(
        [str(loader_exe), "load", "--gpu", str(gpu_index), "--json", str(norm_bin)]
    )

    return {
        "applied": True,
        "gpu_index": gpu_index,
        "driver_key": driver_key,
        "tool_sha256": hashes,
        "registry_backup": str(reg_backup),
        "edited_rom": str(edited_rom),
        "normalized_payload": str(norm_bin),
        "normalization_format": plan.normalization_format,
        "unload_script": str(unload_bat),
        "changed_bytes": edit_res.get("result", {}).get("changed_bytes"),
        "loader_result": load_res,
    }


# =============================================================================
# HUMAN-READABLE PRESENTATION & CLI
# =============================================================================
def format_plan_report(profile: RomProfile, plan: TdpPlan, edit_dry_run: Optional[Dict[str, Any]] = None) -> str:
    lines: List[str] = []
    lines.append("=" * 72)
    lines.append(f" Zero-Flash TDP Plan: {plan.preset_name} ({plan.target_tgp_w} W / {plan.effective_pct:.1f}% of {plan.stock_default_w:.0f} W)")
    lines.append("=" * 72)
    lines.append(f"  GPU / ROM       : {profile.product} ({profile.pci_device or 'unknown PCI'}, family={profile.family})")
    lines.append(f"  Connectors      : {profile.connector_count} detected (safety class={plan.effective_connector_class})")
    lines.append(f"  Normalization   : {plan.normalization_format}")
    lines.append(f"  Stock TGP       : {profile.power_default_w:.0f} W default / {profile.power_max_w:.0f} W max")
    lines.append("  Locked Untouched: PCIe x16 Slot (66/78 W, 11.35/12.5 A) & MSVDD Row 18 (121.5/135 A)")
    lines.append("")
    lines.append(f"  {'Field':<42} {'Before':>10} -> {'After':>10}")
    lines.append("  " + "-" * 66)
    for k, after_v in plan.changes.items():
        before_v = plan.before_values.get(k)
        b_str = f"{before_v:g}" if before_v is not None else "n/a"
        lines.append(f"  {k:<42} {b_str:>10} -> {after_v:>10}")
    if edit_dry_run is not None:
        res = edit_dry_run.get("result", {})
        lines.append("")
        lines.append(
            f"  nvbios --dry-run : OK ({res.get('changed_bytes', 0)} bytes changed, "
            f"{len(res.get('affected_fields') or [])} fields verified, 0 forbidden fields)"
        )
    if plan.warnings:
        lines.append("")
        for w in plan.warnings:
            lines.append(f"  [!] {w}")
    if plan.notes:
        lines.append("")
        for n in plan.notes:
            lines.append(f"  [*] {n}")
    return "\n".join(lines)


def build_arg_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        description="Zero-Flash NVIDIA TDP Unlocker (Up to 150% TDP + Lockstep Stage-2 OCP)"
    )
    ap.add_argument("--inspect", action="store_true", help="Read-only NVAPI power/OCP policy and optional --rom inspection")
    ap.add_argument("--dump-rom", metavar="OUT_ROM", help="Read-only double-read SHA-256 verified stock VBIOS dump")
    ap.add_argument("--rom", metavar="ROM_PATH", help="Input stock VBIOS ROM path")
    ap.add_argument("--preset", choices=tuple(PRESET_PCT.keys()), help="Built-in connector-guarded TDP + Stage-2 OCP preset")
    ap.add_argument("--tdp-pct", type=int, default=None, help="Custom target TDP percentage (hard-clamped 100..150, NEVER > 150)")
    ap.add_argument(
        "--allow-150pct",
        action="store_true",
        help="Explicit opt-in required for 144-150%% TDP on 2-connector GPUs (requires cooling + dedicated dual PSU cables)",
    )
    ap.add_argument("--vix-dir", metavar="DIR", help="Directory containing official nvbios.exe and vbios-loader.exe")
    ap.add_argument("--out-dir", metavar="DIR", help="Output directory for --apply artifacts and registry backup")
    ap.add_argument("--gpu", type=int, default=0, help="Physical GPU index (default 0)")
    ap.add_argument("--verify-sha256", action="store_true", help="Verify pinned SHA-256 checksums of VIX tools")
    ap.add_argument("--dry-run", action="store_true", help="Preview edits without writing files or touching registry (DEFAULT)")
    ap.add_argument("--apply", action="store_true", help="Apply VIX override (requires --yes and Administrator privileges)")
    ap.add_argument("--yes", action="store_true", help="Confirm --apply execution")
    ap.add_argument("--json", action="store_true", help="Output machine-readable JSON")
    return ap


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = build_arg_parser()
    args = ap.parse_args(argv)

    if not any([args.inspect, args.dump_rom, args.preset, args.tdp_pct is not None]):
        ap.print_help()
        return 0

    try:
        # 1. Read-only VBIOS dump
        if args.dump_rom:
            dump_res = dump_vbios_rom(Path(args.dump_rom), gpu_index=args.gpu)
            if args.json:
                print(json.dumps({"ok": True, "operation": "dump-rom", "result": dump_res}, indent=2))
            else:
                print(
                    f"[OK] Stock VBIOS dumped (double-read SHA-256 verified): {dump_res['path']} "
                    f"({dump_res['size_bytes']} bytes, sha256={dump_res['sha256']})"
                )
            if not (args.inspect or args.preset or args.tdp_pct is not None):
                return 0

        vix_dir = resolve_vix_dir(args.vix_dir)
        verified_hashes: Optional[Dict[str, str]] = None
        if args.verify_sha256 or args.apply:
            if vix_dir is None:
                raise ToolVerificationError("Could not locate VIX tools directory; pass --vix-dir <dir>.")
            verified_hashes = verify_vix_tools(vix_dir)

        # 2. Read-only inspection
        if args.inspect:
            report: Dict[str, Any] = {"ok": True, "operation": "inspect"}
            if verified_hashes is not None:
                report["vix_sha256_verified"] = verified_hashes
            try:
                report["nvapi_live"] = read_live_nvapi_power_policy(gpu_index=args.gpu)
            except Exception as exc:
                report["nvapi_live"] = {"available": False, "reason": str(exc)}

            if args.rom:
                if vix_dir is None or not (vix_dir / "nvbios.exe").is_file():
                    raise RuntimeError("nvbios.exe required to inspect --rom; pass --vix-dir <dir>.")
                ins = run_nvbios_inspect(vix_dir / "nvbios.exe", Path(args.rom))
                prof = parse_rom_profile(ins)
                report["rom_profile"] = {
                    "product": prof.product,
                    "family": prof.family,
                    "pci_device": prof.pci_device,
                    "versions": prof.versions,
                    "rom_sha256": prof.rom_sha256,
                    "power_default_w": prof.power_default_w,
                    "power_max_w": prof.power_max_w,
                    "connector_count": prof.connector_count,
                    "effective_connector_class": prof.effective_connector_class,
                    "is_mobile_or_mxm": prof.is_mobile_or_mxm,
                    "normalization_format": prof.normalization_format,
                    "slot_power_w": [
                        prof.fields.get("slot_power_rated_w"),
                        prof.fields.get("slot_power_max_w"),
                    ],
                    "nvvdd_ocp_ma": [
                        prof.fields.get("nvvdd_output_ocp_rated_ma"),
                        prof.fields.get("nvvdd_output_ocp_max_ma"),
                    ],
                }
            if args.json:
                print(json.dumps(report, indent=2))
            else:
                print("=== Zero-Flash NVIDIA TDP Unlocker — Read-Only Inspection ===")
                live = report["nvapi_live"]
                if "row2_tgp_w" in live:
                    r2 = live["row2_tgp_w"]
                    r13 = live["row13_nvvdd_ocp_a"]
                    r16 = live["row16_nvvdd_pwr_w"]
                    r9 = live["row9_conn1_cur_a"]
                    r18 = live.get("row18_msvdd_ocp_a")
                    state = "STAGE-2 READY" if live["stage2_ocp_ready"] else "STOCK / BOTTLENECKED"
                    print(f"  NVAPI Live ({state}):")
                    print(f"    Row  2 TGP Power     : min={r2['min']:.0f} W | rated={r2['rated']:.0f} W | max={r2['max']:.0f} W")
                    print(f"    Row 13 NVVDD BA OCP  : rated={r13['rated']:.0f} A | max={r13['max']:.0f} A")
                    print(f"    Row 16 NVVDD Power   : rated={r16['rated']:.2f} W | max={r16['max']:.0f} W")
                    print(f"    Row  9 Conn1 Current : rated={r9['rated']:.1f} A | max={r9['max']:.1f} A")
                    if r18:
                        print(f"    Row 18 MSVDD OCP     : rated={r18['rated']:.1f} A | max={r18['max']:.1f} A (hard-locked stock)")
                else:
                    print(f"  NVAPI Live: unavailable ({live.get('reason')})")
                if "rom_profile" in report:
                    rp = report["rom_profile"]
                    print(
                        f"  ROM Profile: {rp['product']} ({rp['family']}, {rp['pci_device']}, "
                        f"{rp['power_default_w']:.0f}/{rp['power_max_w']:.0f} W, "
                        f"connectors={rp['connector_count']}, norm={rp['normalization_format']})"
                    )
                if verified_hashes:
                    print("  VIX SHA-256: VERIFIED (nvbios.exe + vbios-loader.exe match pinned releases)")
            if not (args.preset or args.tdp_pct is not None):
                return 0

        # 3. Build TDP + Stage-2 OCP plan (dry-run by default)
        if not args.rom:
            raise ValueError("--rom <stock.rom> is required for --preset or --tdp-pct.")
        rom_path = Path(args.rom)
        if not rom_path.is_file():
            raise FileNotFoundError(f"Stock ROM not found: {rom_path}")
        if vix_dir is None or not (vix_dir / "nvbios.exe").is_file():
            raise RuntimeError("nvbios.exe not found; run install.ps1 or pass --vix-dir <dir>.")

        nvbios_exe = vix_dir / "nvbios.exe"
        if args.verify_sha256:
            releases = load_upstream_manifest()
            verify_file_sha256(nvbios_exe, releases["nvbios"]["sha256"], label="nvbios.exe")

        inspect_data = run_nvbios_inspect(nvbios_exe, rom_path)
        profile = parse_rom_profile(inspect_data)
        plan = build_tdp_plan(
            profile=profile,
            preset=args.preset,
            tdp_pct=args.tdp_pct,
            allow_150pct=args.allow_150pct,
        )

        # Always run read-only nvbios edit --dry-run validation first!
        dry_res = run_nvbios_edit(
            nvbios_exe=nvbios_exe,
            rom_path=rom_path,
            changes=plan.changes,
            expect_sha256=profile.rom_sha256 or None,
            dry_run=True,
        )

        if args.apply:
            if args.dry_run:
                raise ValueError("Cannot combine --apply with --dry-run.")
            if not args.yes:
                raise SafetyViolationError(
                    "REFUSED: --apply requires explicit --yes confirmation (after reviewing --dry-run output)."
                )
            out_dir = Path(args.out_dir) if args.out_dir else (rom_path.parent / "tdp-apply-output")
            apply_res = execute_apply_flow(
                rom_path=rom_path,
                plan=plan,
                vix_dir=vix_dir,
                out_dir=out_dir,
                gpu_index=args.gpu,
            )
            if args.json:
                print(json.dumps({"ok": True, "mode": "apply", "plan": plan.__dict__, "apply": apply_res}, indent=2))
            else:
                print(format_plan_report(profile, plan, dry_res))
                print("\n[APPLIED] Zero-flash VIX override staged successfully!")
                print(f"  Registry Backup : {apply_res['registry_backup']}")
                print(f"  Payload Written : {apply_res['normalized_payload']}")
                print(f"  1-Click Rollback: {apply_res['unload_script']}")
                print("  Next Step       : Reboot Windows to activate the new TDP + Stage-2 OCP limits.")
            return 0

        # Default safe mode: --dry-run preview only
        if args.json:
            print(
                json.dumps(
                    {
                        "ok": True,
                        "mode": "dry-run",
                        "plan": plan.__dict__,
                        "nvbios_dry_run": {
                            "changed_bytes": dry_res.get("result", {}).get("changed_bytes"),
                            "affected_fields": dry_res.get("result", {}).get("affected_fields"),
                        },
                    },
                    indent=2,
                )
            )
        else:
            print(format_plan_report(profile, plan, dry_res))
            print("\n[DRY-RUN ONLY] Zero files written, zero registry writes, zero GPU changes.")
            print("To apply in an Administrator shell, add: --apply --yes")
        return 0

    except (SafetyViolationError, ToolVerificationError, PermissionError, ValueError, FileNotFoundError, RuntimeError) as exc:
        if args.json:
            print(json.dumps({"ok": False, "error": str(exc), "error_type": type(exc).__name__}, indent=2))
        else:
            print(f"[ERROR] {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
