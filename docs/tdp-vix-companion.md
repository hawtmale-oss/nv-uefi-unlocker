# Zero-Flash TDP & Stage-2 OCP Companion Guide (Ampere + `nv-uefi-unlocker`)

[README](../README.md) · [FAQ](faq.md#gain) · [Compatibility](compatibility.md) · Research Archive & Tools: [`hawtmale-oss/ga102-3080ti-research`](https://github.com/hawtmale-oss/ga102-3080ti-research)

> **Scope & Design Philosophy:** `nv-uefi-unlocker`'s UEFI binary intentionally does **not** modify VBIOS power or current limits — board VRM phases, power connectors, and cooling envelopes vary per SKU and belong strictly outside a generic pre-driver EFI unlocker. This companion guide documents the **100% volatile, zero-VBIOS-flash Windows stack** for desktop Ampere cards (`RTX 30` series) that removes factory TGP and Stage-2 OCP bottlenecks **without touching SPI flash**.

---

## 1. Why `nv-uefi-unlocker` Alone Hits a Factory Power & OCP Wall

`nv-uefi-unlocker` unlocks Tensor Core **issue rate** (`~2×` FP16/BF16/TF32 FP32-accumulate throughput), not your GPU's power limit. Once Tensor Cores fire at full rate, dense GEMM and AI workloads immediately slam into two factory ceilings:

1. **Board TGP cap** (e.g., `350 W` default / `400 W` max on RTX 3080 Ti FE).
2. **Stage-2 NVVDD BA OCP & per-connector caps** (`Row 13 nvvdd_output_ocp = 243/270 A`, `Row 16 nvvdd_power_threshold = 93.75/107 W`, `Rows 9–10 connector_1/2_current = 16.0/19.2 A`) — which can silently throttle clocks (`-300 MHz` V/F troughs) even below `400–500 W`, and cause unstable V/F curves to "fake-pass" under OCP clamping.

**Same-boot `cuBLAS 13` (`8192³` random high-power) impact on RTX 3080 Ti FE (`GA102`, `10de:2208`, `2×` Tensor + Default-ON Quadro active on both tiers, `0 ms` HW slowdown):**

| Workload | `T0` Factory `350 W / 270 A` | `T1` Zero-Flash `500 W / 330 A` + `1.125 V` + `XBAR +210` + `MCLK +1,050` | Additional Gain Above `350 W` Unlock | Total vs Locked `#373` |
| --- | ---: | ---: | ---: | ---: |
| **`8192³ BF16_FP32acc` (`2×`)** | `115.36 TF` | **`136.80 TF`** | **`+18.6%`** | **`2.00×`** (`68.47 TF`) |
| **`8192³ FP16_FP32acc` (`2×`)** | `112.42 TF` | **`134.01 TF`** | **`+19.2%`** | **`1.96×`** (`68.43 TF`) |
| **`8192³ FP16_FP16acc`** | `119.11 TF` | **`138.77 TF`** *(const peak `147.11 TF`)* | **`+16.5%`** | **`1.31×`** (`106.09 TF`) |
| **`8192³ TF32_FP32acc` (`2×`)** | `62.29 TF` | **`72.56 TF`** | **`+16.5%`** | **`1.85×`** (`39.31 TF`) |
| **`8192³ FP32_CUDA`** | `25.19 TF` | **`29.26 TF`** *(const peak `30.37 TF`)* | **`+16.2%`** | **`1.27×`** (`23.12 TF`) |
| **VRAM STREAM Copy / Triad (`512 MiB`)** | `816.01 / 824.93 GB/s` | `910.44 / 921.96 GB/s` *(T3 `+1,200`: **`923.30 / 924.13`**)* | **`+11.6%` to `+13.1%`** | `0` PAM4 errors |
| **6 MiB L2 Read** | `1,982.85 GB/s` (`155.86 ns`) | `2,158.22 GB/s` (`142.83 ns`, `-8.4%`) *(1.05× isolated: **`2,644.32`**)* | **`+8.8%` to `+11.0%`** | `0` bit errors |

Full sanitized JSON: [`bench-stock-vs-ultra-7way-20261229.json`](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/results/bench-stock-vs-ultra-7way-20261229.json).

---

## 2. Companion Stack Architecture (Zero SPI Flash)

| Layer | Tool | Mechanism & Persistence |
| --- | --- | --- |
| **1. Pre-driver Silicon Unlock** | `nv-uefi-unlocker` (`v2.3.0-rc6+`) | Unlocks `2×` Tensor (`SS0/SS1`) + **Default-ON Quadro** (`0x823808` / `0x409654`); cleared on cold power-off. |
| **2. Zero-Flash VBIOS Overlay** | [`Panchovix/nvidia-vbios-vix-editor`](https://github.com/Panchovix/nvidia-vbios-vix-editor) (`nvbios` + `vbios-loader`) | Edits a copy of your dumped ROM into an `ampere-relocated-v1` driver registry override — **zero SPI/EEPROM flashing**. |
| **3. Guided Safety Wrapper** | [`vix_tdp_wizard.py`](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/tools/vix_tdp_wizard.py) | Read-only `--inspect` & `--dump-rom`, connector-count guard, hard-locked PCIe slot & MSVDD Row 18, dry-run default presets (`mild`/`daily`/`stage2-max`), automatic `reg export` backup, and 1-click `UNLOAD-VIX-OVERRIDE.bat`. |
| **4. Optional Volatile Runtime Tuner** | [`ga102_silicon_tuner.py`](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/tools/ga102_silicon_tuner.py) | Pure-NVAPI `XBARCLK` (`0xD14B69CF`), opt-in `ClkPropTopRels` `--xbar-ratio` (`0xEF3D20EA`), EDCC-safe GDDR6X `MCLK`, `thermPol[2] 83 → 90 °C`, and `NVVDD <= 1.125 V` under a `0.5 s` Win32 `SetConsoleCtrlHandler` auto-revert watchdog. |

---

## 3. Step-by-Step Guided Workflow (Windows, Desktop Ampere)

1. **Boot unlocked first:** Boot with `nv-uefi-unlocker` (`v2.3.0-rc6+`) and confirm `ssdiag` reports `UNLOCKED`.
2. **Download official VIX tools:** Grab `nvbios.exe`, `vbios-loader.exe`, and their official `SHA256SUMS.txt` files from [`Panchovix/nvidia-vbios-vix-editor` Releases](https://github.com/Panchovix/nvidia-vbios-vix-editor/releases) (never download pre-patched VBIOS binaries).
3. **Inspect active power/OCP ceilings (100% read-only):**
   ```powershell
   python vix_tdp_wizard.py --inspect --vix-dir .\vix-tools --verify-sha256
   ```
4. **Dump your card's own stock ROM (double-read SHA-256 verified, read-only NVAPI `0xFC13EE11`):**
   ```powershell
   python vix_tdp_wizard.py --dump-rom stock.rom
   python vix_tdp_wizard.py --inspect --rom stock.rom --vix-dir .\vix-tools
   ```
5. **Preview a safe lockstep preset (`--dry-run` is the default — zero registry or GPU writes):**
   ```powershell
   # Built-in presets & custom --tdp-pct <100..150> (hard-clamped [100, 150], connector-guarded):
   #   mild           : ~430 W TGP / 265-290 A OCP /  98-112 W NVVDD / 17.0-19.8 A per 8-pin
   #   daily          : ~450 W TGP / 280-305 A OCP / 102-115 W NVVDD / 17.5-20.2 A per 8-pin
   #   stage2-max     :  500 W TGP (143% on 350 W FE) / 300-330 A OCP / 110-125 W NVVDD / 19.0-21.5 A per 8-pin
   #   extreme-150pct : up to 150% TDP (requires --allow-150pct on 2x8-pin; capped <=125% on 1x8-pin, <=600 W on 3+ conn)
   python vix_tdp_wizard.py --preset daily --rom stock.rom --vix-dir .\vix-tools --dry-run
   ```
6. **Apply with automatic registry backup + rollback script (Administrator PowerShell, then reboot once):**
   ```powershell
   python vix_tdp_wizard.py --preset daily --rom stock.rom --vix-dir .\vix-tools --apply --yes
   ```
   The wizard exports a full `reg export` backup of your active `{4d36e968-e325-11ce-bfc1-08002be10318}\000x` display subkey first, runs `nvbios edit → verify → normalize (ampere-relocated-v1) → vbios-loader load`, and generates **`UNLOAD-VIX-OVERRIDE.bat`** (`vbios-loader.exe unload --gpu 0`) for instant 1-click rollback.
7. **Optional volatile runtime tuning (after reboot, confirm `--inspect` shows new TGP/OCP active):**
   ```powershell
   python ga102_silicon_tuner.py --status
   python ga102_silicon_tuner.py --profile daily                    # XBAR +210, MCLK +1050, 90 C, stock 1.081 V
   python ga102_silicon_tuner.py --profile max                      # adds 1.125 V NVVDD (requires Stage-2 OCP >=500 W / >=300 A)
   python ga102_silicon_tuner.py --profile max --xbar-ratio 1.00    # optional 1:1 GPC:XBAR for sub-500 W / L2-bound workloads
   ```

---

## 4. Mandatory Safety Rules & Verified Failure Modes

> [!CAUTION]
> **1. Keep PCIe Slot & MSVDD Row 18 Hard-Locked Stock:** Never raise PCIe slot power (`66/78 W`) or slot current (`11.35/12.5 A`) — motherboard PCIe slots are rated for `75 W` continuous. Keep `Row 18 MSVDD BA OCP` (`121.5/135 A`) stock as well (`ch[20]` stayed `<= 102.7 A` even with maxed `XBAR` OC). `vix_tdp_wizard.py` programmatically asserts none of these keys appear in any patch manifest.

> [!CAUTION]
> **2. Connector-Count & Laptop Guard + PSU Hygiene:** Never apply `daily` (`450 W`) or `stage2-max` (`500 W`) to 1×8-pin cards, laptops, or daisy-chained single PCIe PSU cables — always feed each 8-pin / 12-pin adapter leg from a **separate dedicated PSU cable** and verify connector temperatures stay safe (`<= 21.5 A / 220 W` per 8-pin).

> [!CAUTION]
> **3. Stage-2 OCP Lockstep & V/F Re-Validation:** Raising TGP without raising `Row 13 NVVDD BA OCP` leaves dense workloads clamped at `270 A`, and lifting OCP afterwards can expose previously hidden V/F curve instability ("OCP fake-pass"). Always re-validate your GPU V/F curve after enabling Stage-2 OCP.

> [!CAUTION]
> **4. Do NOT Set `RMForceStaticBar1 = 2` on Windows 11 `26H2` + `621.47` + 16 GiB ReBAR:** Applying the 3-key `621.47` Kernel-RM registry batch (`RML2MaxWaysSysmem = 0`, `RmSetPCIERelaxedOrdering = 1`, `RMForceStaticBar1 = 2`) caused a **Windows boot crash** requiring Safe Mode / Linux `hivexsh` BCD recovery; removing those 3 registry keys immediately restored clean normal boot. Leave `RMForceStaticBar1` unset (stock).

> [!CAUTION]
> **5. GDDR6X PAM4/EDCC Silent Cliff (`+1,500 MHz` Loses `-70%` BW with `0` CRC Errors):** Warm-`T_j` (`76–78 °C`) sweeps on Micron `MT61K256M32JE-19G` proved peak clean bandwidth at **`+1,200 MHz`** (`10,702 MHz`, `923.3 GB/s`), EDCC retry onset at `+1,300 MHz`, `-36%` collapse at `+1,400 MHz`, and **`-70%` to `-73%` real bandwidth loss at `+1,500 MHz`** (`-88%` stall at `+1,600 MHz`) — all while reporting **`0` CRC errors**. Keep daily GDDR6X at **`+1,050 MHz`** (`10,551 MHz`, `250 MHz` safety margin).

> [!CAUTION]
> **6. `ClkPropTopRels` Hard Silicon Wall (`<= 1.05×` Only; `1.08×` Triggers TDR Reboot):** Keep Rail 1 **`MSVDD` strictly at stock `1,081.25 mV`** and cap `--xbar-ratio <= 1.05` (`2,100.0 MHz` XBAR, `2,644.32 GB/s` L2 Read `+11.00%`, `0` err). Pushing `1.08×` (`0x1147A`) + `XBAR +270 MHz` + `MSVDD 1,100 mV` (`~2,175 MHz`) immediately tripped `CUDA Driver error 999` → Windows TDR → OS reboot (`Kernel-Power 41`). On `500 W`-capped dense GEMM, stock `0.95×` (`T1`) slightly edges out `1.00×`/`1.05×` because higher `XBAR` ratios spend `~20–30 W` more on `MSVDD`; reserve `1.00×` for sub-`500 W` / L2-sensitive workloads and `1.05×` for isolated L2 benchmarking.

---

## 5. Clean Rollback

- **Undo volatile runtime tuner:** Press `Ctrl-C` or close the console window (`SetConsoleCtrlHandler` auto-reverts), or run `python ga102_silicon_tuner.py --reset`.
- **Undo VIX power/OCP overlay:** Run the generated **`UNLOAD-VIX-OVERRIDE.bat`** (or `vbios-loader.exe unload --gpu 0`) as Administrator and reboot — your physical SPI ROM was never modified, so stock `350 W / 270 A` limits return immediately.
- **Undo `nv-uefi-unlocker`:** Fully power off the machine and boot Windows directly without the USB stick.
