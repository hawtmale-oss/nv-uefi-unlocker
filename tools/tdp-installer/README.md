# Zero-Flash TDP & Stage-2 OCP Companion Installer (`tools/tdp-installer`)

Companion 1-click installer, connector-aware **100%–150% TDP + Stage-2 OCP** engine, and unified 3-stage launcher paired with [`nv-uefi-unlocker`](../../README.md) (`v2.3.0-rc6`: `2x` Tensor + Default-ON Quadro) and the [Zero-Flash TDP & Stage-2 OCP Companion Guide](../../docs/tdp-vix-companion.md).

Standalone repository: [`https://github.com/hawtmale-oss/nv-tdp-unlocker`](https://github.com/hawtmale-oss/nv-tdp-unlocker)

> **Scope Boundary & Zero Binaries:** This folder adds **only** Python, PowerShell, Batch, JSON manifest, and test files under `tools/tdp-installer/`. It makes **zero** edits to upstream `src/`, `uefi/`, `romcore/`, `sim/`, or bootloader binaries, and commits **zero** `.rom`, `.bin`, `.exe`, `.reg`, `.sys`, or `.efi` files. Official upstream tools are downloaded and **strictly SHA-256 verified** against [`upstream_releases.json`](upstream_releases.json).

---

## Quickstart (Windows 10/11 + Python 3.9+)

```powershell
# 1. Install and SHA-256-verify official VIX tools (nvbios.exe v0.1.54 + vbios-loader.exe v0.5.1)
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1

# Or double-click INSTALL-NV-TDP-UNLOCKER.bat, then launch START-NV-UNLOCK-SUITE.bat.

# 2. Read-only 3-stage live dashboard & NVAPI power/OCP audit
python nv_unlock_suite.py --dashboard
python nv_tdp_unlocker.py --inspect --verify-sha256

# 3. Dump your card's own stock VBIOS (double-read SHA-256 verified)
python nv_tdp_unlocker.py --dump-rom stock.rom

# 4. Preview a connector-guarded preset or custom 100..150% scalar (--dry-run is DEFAULT)
python nv_tdp_unlocker.py --preset daily --rom stock.rom --dry-run
python nv_tdp_unlocker.py --preset verified-500w --rom stock.rom --dry-run
python nv_tdp_unlocker.py --tdp-pct 135 --rom stock.rom --dry-run

# 5. Apply in Administrator PowerShell (auto-exports .reg backup + writes UNLOAD-VIX-OVERRIDE.bat):
# python nv_tdp_unlocker.py --preset verified-500w --rom stock.rom --apply --yes
```

---

## Hard-Enforced Hardware Safety Guardrails

- **PCIe x16 Slot (`66/78 W`, `11.35/12.5 A`) & MSVDD Row 18 (`121.5/135 A`):** Hard-locked untouched via `assert_manifest_safe()` pre- and post-`nvbios` edit checks.
- **0-Connector / Laptop / Mobile / MXM / Unknown VBIOS:** Hard-refused for all write presets and custom `--tdp-pct`.
- **1x 8-Pin (`1` connector):** Hard-capped `<= 125%` TDP, `<= 270 W` TGP, `<= 195 W` / `19.5 A` connector.
- **2x 8-Pin / FE 12-Pin (`2` connectors):** Verified safe up to `143%` (`500 W` on 350 W FE, `<= 220 W` / `21.5 A` per 8-pin, `300/330 A` NVVDD OCP, `110/125 W` NVVDD power); `144%–150%` (`<= 525 W`) requires explicit `--allow-150pct` with loud cooling & dedicated dual-PSU-cable warnings (`<= 225 W` / `22.0 A` per 8-pin, `<= 450 W` conn sum).
- **3x 8-Pin / 12VHPWR (`3+` connectors):** Supports full `150%` within `<= 220 W` per 8-pin and **`<= 600 W` absolute TGP hard cap**.
- **Auto-Detected Normalization Format:** `ampere-relocated-v1` (GA10x), `ada-relocated-v1` (AD10x), `turing-e0-end-v1` (TU10x/TU11x).
- **100% Reversible Rollback:** Exports active `{4d36e968-e325-11ce-bfc1-08002be10318}\000x` registry backup via `reg export` and generates `UNLOAD-VIX-OVERRIDE.bat` before staging any VIX override.

---

## Automated Verification (100% Offline / Read-Only)

```powershell
python -m unittest discover -s tests -v
python nv_unlock_suite.py --self-test
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 -SelfTest -SkipDownload
```

---

## Credits & License

- Built on [`Panchovix/nvidia-vbios-vix-editor`](https://github.com/Panchovix/nvidia-vbios-vix-editor) (`v0.1.54`), [`Panchovix/nvidia-windows-vbios-vix-loader`](https://github.com/Panchovix/nvidia-windows-vbios-vix-loader) (`v0.5.1`), and [`physicsdolphin/nv-uefi-unlocker`](https://github.com/physicsdolphin/nv-uefi-unlocker) (`v2.3.0-rc6`).
- License: `GPL-2.0-only` (see [`../../LICENSE`](../../LICENSE)).
