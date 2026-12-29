#!/usr/bin/env python3
"""
Automated test suite for nv_tdp_unlocker.py, nv_unlock_suite.py, and install.ps1.

STRICT SAFETY RULES:
  - 100% read-only / offline / --dry-run / -SelfTest ONLY.
  - ZERO live registry writes, ZERO `vbios-loader load/unload`, ZERO GPU writes.
  - ZERO hardcoded local user paths or PII.
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile

REPO_ROOT = Path(__file__).resolve().parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

import nv_tdp_unlocker as tdp
import nv_unlock_suite as suite


def _make_synthetic_inspect(
    *,
    family: str = "ampere",
    product: str = "NVIDIA GeForce RTX 3080 Ti",
    pci_device: str = "10de:2208",
    version: str = "94.02.71.00.CA",
    power_default_w: float = 350.0,
    power_max_w: float = 400.0,
    connector_count: int = 2,
    per_conn_rated_w: float = 162.0,
    per_conn_max_w: float = 175.0,
    per_conn_cur_rated_ma: float = 16000.0,
    per_conn_cur_max_ma: float = 19200.0,
    ocp_rated_ma: float = 243000.0,
    ocp_max_ma: float = 270000.0,
    nvvdd_pwr_rated_w: float = 93.75,
    nvvdd_pwr_max_w: float = 107.0,
) -> dict:
    fields = [
        {"key": "power_default_w", "current": power_default_w, "editable": True},
        {"key": "power_max_w", "current": power_max_w, "editable": True},
        {"key": "power_min_w", "current": 100.0, "editable": True},
        {"key": "slot_power_rated_w", "current": 66.0, "editable": True},
        {"key": "slot_power_max_w", "current": 78.0, "editable": True},
        {"key": "slot_current_threshold_rated_ma", "current": 11350.0, "editable": True},
        {"key": "slot_current_threshold_max_ma", "current": 12500.0, "editable": True},
        {"key": "nvvdd_output_ocp_rated_ma", "current": ocp_rated_ma, "editable": True},
        {"key": "nvvdd_output_ocp_max_ma", "current": ocp_max_ma, "editable": True},
        {"key": "nvvdd_power_threshold_rated_w", "current": nvvdd_pwr_rated_w, "editable": True},
        {"key": "nvvdd_power_threshold_max_w", "current": nvvdd_pwr_max_w, "editable": True},
        {"key": "msvdd_vmin_mv", "current": 704.0, "editable": True},
        {"key": "msvdd_rel_fixed_mv", "current": 1081.25, "editable": True},
    ]
    for i in range(1, connector_count + 1):
        fields.append({"key": f"connector_{i}_power_rated_w", "current": per_conn_rated_w, "editable": True})
        fields.append({"key": f"connector_{i}_power_max_w", "current": per_conn_max_w, "editable": True})
        fields.append({"key": f"connector_{i}_current_threshold_rated_ma", "current": per_conn_cur_rated_ma, "editable": True})
        fields.append({"key": f"connector_{i}_current_threshold_max_ma", "current": per_conn_cur_max_ma, "editable": True})
    if connector_count >= 1:
        fields.append(
            {"key": "connector_sum_power_rated_w", "current": per_conn_rated_w * connector_count, "editable": True}
        )
        fields.append(
            {"key": "connector_sum_power_max_w", "current": per_conn_max_w * connector_count, "editable": True}
        )

    editable_keys = [f["key"] for f in fields if f["editable"]]
    return {
        "ok": True,
        "operation": "inspect",
        "result": {
            "architecture": {
                "family": family,
                "product": product,
                "bios_family_consistent": True,
            },
            "capabilities": {
                "vbios": {"editable_fields": editable_keys},
            },
            "pci_device": pci_device,
            "versions": [version],
            "sha256": "a" * 64,
            "fields": fields,
        },
    }


class TestSafetyMatrixAndClamps(unittest.TestCase):
    def test_tdp_pct_hard_clamped_100_to_150_refuses_out_of_range(self):
        prof = tdp.parse_rom_profile(_make_synthetic_inspect(connector_count=3))
        for bad_pct in (0, 50, 99, 151, 160, 200):
            with self.subTest(pct=bad_pct):
                with self.assertRaises(tdp.SafetyViolationError):
                    tdp.build_tdp_plan(prof, tdp_pct=bad_pct, allow_150pct=True)

        # Boundary values 100 and 150 succeed on 3-connector GPU
        p100 = tdp.build_tdp_plan(prof, tdp_pct=100)
        self.assertEqual(p100.requested_pct, 100)
        p150 = tdp.build_tdp_plan(prof, tdp_pct=150)
        self.assertEqual(p150.requested_pct, 150)
        self.assertLessEqual(p150.target_tgp_w, 600)

    def test_zero_connector_and_laptop_hard_refused(self):
        zero_conn = tdp.parse_rom_profile(
            _make_synthetic_inspect(product="NVIDIA GeForce RTX 3050", power_default_w=75.0, power_max_w=75.0, connector_count=0)
        )
        laptop = tdp.parse_rom_profile(
            _make_synthetic_inspect(product="NVIDIA GeForce RTX 3080 Ti Laptop GPU", power_default_w=150.0, power_max_w=175.0, connector_count=2)
        )
        mxm = tdp.parse_rom_profile(
            _make_synthetic_inspect(product="NVIDIA RTX A5000 MXM Mobile", power_default_w=150.0, power_max_w=165.0, connector_count=1)
        )
        for prof in (zero_conn, laptop, mxm):
            for preset in ("mild", "daily", "verified-500w", "extreme-150pct"):
                with self.assertRaises(tdp.SafetyViolationError):
                    tdp.build_tdp_plan(prof, preset=preset, allow_150pct=True)
            with self.assertRaises(tdp.SafetyViolationError):
                tdp.build_tdp_plan(prof, tdp_pct=105, allow_150pct=True)

    def test_one_connector_capped_125pct_and_270w_and_195w_conn(self):
        prof = tdp.parse_rom_profile(
            _make_synthetic_inspect(
                product="NVIDIA GeForce RTX 3060 Ti",
                power_default_w=220.0,
                power_max_w=240.0,
                connector_count=1,
                per_conn_rated_w=150.0,
                per_conn_max_w=165.0,
            )
        )
        # > 125% must be refused
        for bad_pct in (126, 130, 143, 150):
            with self.assertRaises(tdp.SafetyViolationError):
                tdp.build_tdp_plan(prof, tdp_pct=bad_pct, allow_150pct=True)
        for bad_preset in ("daily", "verified-500w", "extreme-150pct"):
            with self.assertRaises(tdp.SafetyViolationError):
                tdp.build_tdp_plan(prof, preset=bad_preset, allow_150pct=True)

        # 115% mild and 125% custom pass and obey <= 270 W TGP & <= 195 W conn
        p115 = tdp.build_tdp_plan(prof, preset="mild")
        self.assertLessEqual(p115.target_tgp_w, 270)
        self.assertLessEqual(p115.changes["connector_1_power_max_w"], 195)

        p125 = tdp.build_tdp_plan(prof, tdp_pct=125)
        self.assertEqual(p125.target_tgp_w, 270)  # 220 * 1.25 = 275 -> hard-clamped to 270 W
        self.assertLessEqual(p125.changes["connector_1_power_max_w"], 195)
        self.assertLessEqual(p125.changes["connector_1_current_threshold_max_ma"], 19500)

    def test_two_connector_143pct_verified_and_150pct_opt_in_gate(self):
        prof = tdp.parse_rom_profile(_make_synthetic_inspect(connector_count=2))

        # Verified 143% -> 500 W without needing --allow-150pct
        p500 = tdp.build_tdp_plan(prof, preset="verified-500w")
        self.assertEqual(p500.target_tgp_w, 500)
        self.assertEqual(p500.changes["power_max_w"], 500)
        self.assertLessEqual(p500.changes["connector_1_power_max_w"], 220)
        self.assertLessEqual(p500.changes["connector_2_power_max_w"], 220)
        self.assertLessEqual(p500.changes["connector_1_current_threshold_max_ma"], 21500)
        self.assertLessEqual(p500.changes["connector_2_current_threshold_max_ma"], 21500)
        self.assertEqual(p500.changes["nvvdd_output_ocp_rated_ma"], 300000)
        self.assertEqual(p500.changes["nvvdd_output_ocp_max_ma"], 330000)
        self.assertEqual(p500.changes["nvvdd_power_threshold_rated_w"], 110)
        self.assertEqual(p500.changes["nvvdd_power_threshold_max_w"], 125)

        # 144..150% MUST be refused without allow_150pct=True
        with self.assertRaises(tdp.SafetyViolationError):
            tdp.build_tdp_plan(prof, tdp_pct=144, allow_150pct=False)
        with self.assertRaises(tdp.SafetyViolationError):
            tdp.build_tdp_plan(prof, preset="extreme-150pct", allow_150pct=False)

        # With allow_150pct=True -> allowed with loud warning & strict caps
        p525 = tdp.build_tdp_plan(prof, preset="extreme-150pct", allow_150pct=True)
        self.assertEqual(p525.target_tgp_w, 525)
        self.assertTrue(any("LOUD WARNING" in w and "PSU" in w for w in p525.warnings))
        self.assertLessEqual(p525.changes["connector_1_power_max_w"], 225)
        self.assertLessEqual(p525.changes["connector_2_power_max_w"], 225)
        self.assertLessEqual(p525.changes["connector_sum_power_max_w"], 450)
        self.assertLessEqual(p525.changes["connector_1_current_threshold_max_ma"], 22000)
        self.assertLessEqual(p525.changes["connector_2_current_threshold_max_ma"], 22000)

    def test_three_connector_150pct_and_600w_absolute_cap(self):
        # 420 W 3x8-pin card requesting 150% = 630 W -> hard-clamped to 600 W!
        prof = tdp.parse_rom_profile(
            _make_synthetic_inspect(
                product="NVIDIA GeForce RTX 3090 Ti",
                power_default_w=420.0,
                power_max_w=450.0,
                connector_count=3,
                per_conn_rated_w=150.0,
                per_conn_max_w=165.0,
            )
        )
        p150 = tdp.build_tdp_plan(prof, preset="extreme-150pct", allow_150pct=False)
        self.assertEqual(p150.target_tgp_w, 600)
        for i in (1, 2, 3):
            self.assertLessEqual(p150.changes[f"connector_{i}_power_max_w"], 220)
            self.assertLessEqual(p150.changes[f"connector_{i}_current_threshold_max_ma"], 21500)

    def test_pcie_slot_and_msvdd_hard_locked_zero_diff(self):
        prof = tdp.parse_rom_profile(_make_synthetic_inspect(connector_count=2))
        for preset in ("mild", "daily", "verified-500w", "extreme-150pct"):
            plan = tdp.build_tdp_plan(prof, preset=preset, allow_150pct=True)
            for k in plan.changes.keys():
                self.assertFalse(tdp.is_forbidden_field(k), f"Forbidden field leaked: {k}")
                self.assertNotIn("slot_power", k)
                self.assertNotIn("slot_current", k)
                self.assertNotIn("msvdd", k)

        # Direct assertion check rejects forbidden fields
        for bad_key in (
            "slot_power_rated_w",
            "slot_power_max_w",
            "slot_current_threshold_rated_ma",
            "slot_current_threshold_max_ma",
            "msvdd_output_ocp_max_ma",
            "msvdd_rel_fixed_mv",
        ):
            with self.assertRaises(tdp.SafetyViolationError):
                tdp.assert_manifest_safe({"power_max_w": 500, bad_key: 999})

    def test_stage2_ocp_lockstep_monotonic_scaling(self):
        prof = tdp.parse_rom_profile(_make_synthetic_inspect(connector_count=2))
        p_mild = tdp.build_tdp_plan(prof, preset="mild")
        p_daily = tdp.build_tdp_plan(prof, preset="daily")
        p_500 = tdp.build_tdp_plan(prof, preset="verified-500w")
        p_525 = tdp.build_tdp_plan(prof, preset="extreme-150pct", allow_150pct=True)

        self.assertLess(p_mild.target_tgp_w, p_daily.target_tgp_w)
        self.assertLess(p_daily.target_tgp_w, p_500.target_tgp_w)
        self.assertLess(p_500.target_tgp_w, p_525.target_tgp_w)

        self.assertLessEqual(p_mild.changes["nvvdd_output_ocp_max_ma"], p_daily.changes["nvvdd_output_ocp_max_ma"])
        self.assertLessEqual(p_daily.changes["nvvdd_output_ocp_max_ma"], p_500.changes["nvvdd_output_ocp_max_ma"])
        self.assertLessEqual(p_500.changes["nvvdd_output_ocp_max_ma"], p_525.changes["nvvdd_output_ocp_max_ma"])

        self.assertLessEqual(p_mild.changes["nvvdd_power_threshold_max_w"], p_daily.changes["nvvdd_power_threshold_max_w"])
        self.assertLessEqual(p_daily.changes["nvvdd_power_threshold_max_w"], p_500.changes["nvvdd_power_threshold_max_w"])
        self.assertLessEqual(p_500.changes["nvvdd_power_threshold_max_w"], p_525.changes["nvvdd_power_threshold_max_w"])

    def test_normalization_format_auto_detection(self):
        self.assertEqual(
            tdp.detect_normalization_format(_make_synthetic_inspect(family="ampere", version="94.02.71.00.CA")),
            "ampere-relocated-v1",
        )
        self.assertEqual(
            tdp.detect_normalization_format(_make_synthetic_inspect(family="ada", version="95.02.3C.00.01")),
            "ada-relocated-v1",
        )
        self.assertEqual(
            tdp.detect_normalization_format(_make_synthetic_inspect(family="turing", version="90.02.30.00.50")),
            "turing-e0-end-v1",
        )
        with self.assertRaises(tdp.SafetyViolationError):
            tdp.detect_normalization_format(_make_synthetic_inspect(family="unknown", version="99.00.00.00.00"))


class TestSha256ManifestAndSuite(unittest.TestCase):
    def test_upstream_manifest_schema_valid(self):
        manifest = suite.load_release_manifest(REPO_ROOT / "upstream_releases.json")
        errors = suite.validate_manifest_schema(manifest)
        self.assertEqual(errors, [])

    def test_sha256_verifier_pass_and_tamper_rejection(self):
        with tempfile.TemporaryDirectory(prefix="nv-tdp-sha-") as td:
            f = Path(td) / "dummy.exe"
            data = b"official-release-bytes"
            f.write_bytes(data)
            good = hashlib.sha256(data).hexdigest()
            self.assertEqual(tdp.verify_file_sha256(f, good, label="dummy.exe"), good)
            # Tamper a single byte
            f.write_bytes(data + b"\x00")
            with self.assertRaises(tdp.ToolVerificationError):
                tdp.verify_file_sha256(f, good, label="dummy.exe")

    def test_suite_self_test_and_dashboard_offline(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(suite.run_self_test(), 0)
            rc = suite.main(["--dashboard", "--dry-run", "--json"])
        self.assertEqual(rc, 0)
        self.assertIn("[PASS]", buf.getvalue())

    def test_suite_menu_and_zip_slip_protection(self):
        self.assertEqual(suite.parse_scalar_choice("a"), ("mild", None, False))
        self.assertEqual(suite.parse_scalar_choice("b"), ("daily", None, False))
        self.assertEqual(suite.parse_scalar_choice("c"), ("verified-500w", None, False))
        self.assertEqual(suite.parse_scalar_choice("d"), ("extreme-150pct", None, True))
        self.assertEqual(suite.parse_scalar_choice("140%"), (None, 140, False))
        with self.assertRaises(tdp.SafetyViolationError):
            suite.parse_scalar_choice("160")

        with tempfile.TemporaryDirectory(prefix="nv-tdp-zip-") as td:
            td_p = Path(td)
            evil = td_p / "bad.zip"
            with zipfile.ZipFile(evil, "w") as zf:
                zf.writestr("../../outside.txt", "nope")
            with self.assertRaises(ValueError):
                suite.safe_extract_zip(evil, td_p / "extract")


class TestPowerShellInstaller(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "win32" and shutil.which("powershell.exe"), "Windows PowerShell required")
    def test_install_ps1_ast_and_selftest(self):
        install_ps1 = REPO_ROOT / "install.ps1"
        self.assertTrue(install_ps1.is_file())
        ast_cmd = (
            "$t=$null;$e=$null;"
            f"[System.Management.Automation.Language.Parser]::ParseFile('{install_ps1}',[ref]$t,[ref]$e)|Out-Null;"
            "if($e.Count -gt 0){$e|%{$_.Message};exit 1};exit 0"
        )
        res_ast = subprocess.run(
            ["powershell.exe", "-NoProfile", "-Command", ast_cmd],
            capture_output=True,
            text=True,
        )
        self.assertEqual(res_ast.returncode, 0, msg=res_ast.stdout + res_ast.stderr)

        res_self = subprocess.run(
            [
                "powershell.exe",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                str(install_ps1),
                "-SelfTest",
                "-SkipDownload",
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(res_self.returncode, 0, msg=res_self.stdout + res_self.stderr)
        self.assertIn("[PASS]", res_self.stdout)


class TestRealDryRunWithLocalStockRom(unittest.TestCase):
    @staticmethod
    def _find_local_vix_fixture() -> tuple[Path | None, Path | None]:
        candidates = []
        env_dir = os.environ.get("NV_TDP_TEST_VIX_DIR")
        if env_dir:
            candidates.append(Path(env_dir))
        # Relative sibling check (contains zero usernames or hardcoded drive paths)
        for parent in (REPO_ROOT.parent, REPO_ROOT.parent.parent, REPO_ROOT.parent.parent.parent):
            candidates.append(parent / "nv-uefi-unlocker" / "ampere-diag" / "vix-tools")
        for cand in candidates:
            nv = cand / "nvbios.exe"
            rom = cand / "stock-3080ti-fe.rom"
            if nv.is_file() and rom.is_file():
                return cand, rom
        return None, None

    def test_real_readonly_dry_run_against_stock_3080ti_fe_rom(self):
        vix_dir, rom_path = self._find_local_vix_fixture()
        if vix_dir is None or rom_path is None:
            self.skipTest("Local nvbios.exe + stock-3080ti-fe.rom fixture not present on this machine")

        # Verify SHA-256 of local nvbios.exe + vbios-loader.exe
        hashes = tdp.verify_vix_tools(vix_dir, manifest_path=REPO_ROOT / "upstream_releases.json")
        self.assertIn("nvbios", hashes)
        self.assertIn("vbios_loader", hashes)

        # Read-only CLI --dry-run across mild, daily, verified-500w, and extreme-150pct (--allow-150pct)
        for extra_args, expect_tgp in (
            (["--preset", "mild"], 402),
            (["--preset", "daily"], 455),
            (["--preset", "verified-500w"], 500),
            (["--preset", "extreme-150pct", "--allow-150pct"], 525),
        ):
            with self.subTest(args=extra_args):
                proc = subprocess.run(
                    [
                        sys.executable,
                        str(REPO_ROOT / "nv_tdp_unlocker.py"),
                        "--rom",
                        str(rom_path),
                        "--vix-dir",
                        str(vix_dir),
                        "--verify-sha256",
                        "--dry-run",
                        "--json",
                        *extra_args,
                    ],
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(proc.returncode, 0, msg=proc.stdout + proc.stderr)
                payload = json.loads(proc.stdout)
                self.assertTrue(payload["ok"])
                self.assertEqual(payload["mode"], "dry-run")
                self.assertEqual(payload["plan"]["target_tgp_w"], expect_tgp)
                self.assertEqual(payload["plan"]["normalization_format"], "ampere-relocated-v1")
                affected = payload["nvbios_dry_run"]["affected_fields"]
                self.assertGreaterEqual(len(affected), 10)
                for item in affected:
                    self.assertFalse(tdp.is_forbidden_field(item["field"]))

        # Verify --apply without --yes is REFUSED before touching registry or loader
        proc_no_yes = subprocess.run(
            [
                sys.executable,
                str(REPO_ROOT / "nv_tdp_unlocker.py"),
                "--rom",
                str(rom_path),
                "--vix-dir",
                str(vix_dir),
                "--preset",
                "daily",
                "--apply",
                "--json",
            ],
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(proc_no_yes.returncode, 0)
        no_yes_payload = json.loads(proc_no_yes.stdout)
        self.assertFalse(no_yes_payload["ok"])
        self.assertEqual(no_yes_payload["error_type"], "SafetyViolationError")

        # Verify 150% WITHOUT --allow-150pct is REFUSED on real 2-conn 3080 Ti FE ROM
        proc_refuse = subprocess.run(
            [
                sys.executable,
                str(REPO_ROOT / "nv_tdp_unlocker.py"),
                "--rom",
                str(rom_path),
                "--vix-dir",
                str(vix_dir),
                "--preset",
                "extreme-150pct",
                "--dry-run",
                "--json",
            ],
            capture_output=True,
            text=True,
        )
        self.assertNotEqual(proc_refuse.returncode, 0)
        err_payload = json.loads(proc_refuse.stdout)
        self.assertFalse(err_payload["ok"])
        self.assertEqual(err_payload["error_type"], "SafetyViolationError")


if __name__ == "__main__":
    unittest.main(verbosity=2)
