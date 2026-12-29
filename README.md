# nv-uefi-unlocker — 500 W RTX 3080 Ti Confirmed + Default-ON Quadro (`0x823808` / `0x409654`) · [FAQ](docs/faq.md)

[English](README.md) | [中文](README.zh.md) · [Zero-Flash TDP / VIX Companion Guide](docs/tdp-vix-companion.md) · Upstream: [`physicsdolphin/nv-uefi-unlocker`](https://github.com/physicsdolphin/nv-uefi-unlocker) (synced through `v2.3.0-rc6` / `3a2144d2`) · Research, Wizard & Full JSONs: [`hawtmale-oss/ga102-3080ti-research`](https://github.com/hawtmale-oss/ga102-3080ti-research)

[![500W RTX 3080 Ti FE Confirmed](https://img.shields.io/badge/500W%20RTX%203080%20Ti%20FE-CONFIRMED%20%7C%20136.8%20TF%20BF16%20%7C%2072.6%20TF%20TF32-d97706)](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/results/bench-stock-vs-ultra-7way-20261229.json)
[![version](https://img.shields.io/badge/version-2.3.0--rc6-brightgreen)](https://github.com/physicsdolphin/nv-uefi-unlocker/releases/tag/v2.3.0-rc6)
[![PR #372 Default-ON](https://img.shields.io/badge/PR%20%23372%20Quadro-Default--ON%20in%20v2.3.0--rc6-7c3aed)](https://github.com/physicsdolphin/nv-uefi-unlocker/commit/b64d51986bbc7cf438fce16dc3ddcf3668b5848f)
[![Issue #373](https://img.shields.io/badge/Hardware%20Report-%23373%20RTX%203080%20Ti%20FE-0e7490)](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/373)
[![VIX #51](https://img.shields.io/badge/VIX%20500W%20%2B%20330A%20OCP-%2351%20%2B%201.125V-b45309)](https://github.com/Panchovix/nvidia-vbios-vix-editor/issues/51#issuecomment-8176088929)
[![GeForce](https://img.shields.io/badge/GeForce-GTX%2016%20%7C%20RTX%2020%2F30%2F40-green)](docs/compatibility.md)
[![license](https://img.shields.io/badge/license-GPL--2.0-blue)](LICENSE)

## 500 W RTX 3080 Ti FE Confirmed — Beating Existing Unlocked 3080 Ti, RTX 3090 & 480 W RTX 3090 Ti (Zero VBIOS Flash)

> [!IMPORTANT]
> **CONFIRMED ON RETAIL RTX 3080 Ti FE (`GA102` · `10de:2208` · `0 ms` HW Slowdown · `0` Crashes):** Stacking **`nv-uefi-unlocker` (`2×` Tensor + Default-ON Quadro `0x823808`)** with **zero-flash VIX `500 W` TGP + Stage-2 `330 A` OCP (`VIX #51`)**, **pure-NVAPI `1.125 V`**, **hidden `XBARCLK` / `ClkPropTopRels` (`0xD14B69CF` + `0xEF3D20EA`)**, and **EDCC-safe `+1,050/+1,200 MHz` GDDR6X** turns a stock `350 W` RTX 3080 Ti FE into a **`136.80 TF` BF16 / `134.01 TF` FP16 / `72.56 TF` TF32 / `29.26 TF` FP32** (`8192³` random) compute & **`2,115–2,235 MHz` (`456.5 W`)** gaming powerhouse — **outperforming existing stock-power unlocked RTX 3080 Ti cards (`#312`, `T0`), beating upstream unlocked RTX 3090 (`S46`) by `+16.3%` FP16 / `+17.2%` BF16 (matching its `72.78 TF` TF32 within `0.3%`), AND beating upstream's `480 W` desktop unlocked MSI RTX 3090 Ti (`#195`) across every tested precision**, while exceeding the official `tflops-ceiling.html` boost-spec ceilings of both the RTX 3080 Ti (`136.4 TF` BF16 / `68.2 TF` TF32) and the RTX 3090 (`71.2 TF` TF32; plus `147.11 TF` `const` Stage-2 FP16 peak vs `142.4 TF` RTX 3090 spec)!

> **Want to reproduce the zero-flash `500 W` / Stage-2 OCP pairing safely on desktop Ampere?** Follow the **[Zero-Flash TDP & Stage-2 OCP Companion Guide](docs/tdp-vix-companion.md)** using [`vix_tdp_wizard.py`](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/tools/vix_tdp_wizard.py) (dry-run default, connector-count guard, PCIe slot hard-locked stock `66/78 W`, automatic registry backup & 1-click `UNLOAD-VIX-OVERRIDE.bat`).

> **Now Default-ON in Upstream `v2.3.0-rc6` (`b64d5198`):** Our upstream PR `#372` Quadro hardware-graphics override (**Ampere/Ada `0x823808` + Turing `0x409654`, `25.7×–36×` OpenGL CAD**) is now **enabled by default** on RTX 20/30/40 series (opt-out via `quadro = false` in `\tx.ini` or `\tx-no-quadro.txt`; GTX 16 / TU11x still skips Quadro).

![500 W Confirmed RTX 3080 Ti FE vs Unlocked 3080 Ti, RTX 3090 & RTX 3090 Ti](docs/tools/ga102-3080ti-fe-results.svg)

### Head-to-Head: Stock & Existing Unlocked RTX 3080 Ti / RTX 3090 / RTX 3090 Ti vs **500 W Confirmed RTX 3080 Ti FE**

| GPU & Verified Source | Power / OCP Envelope | `FP16` *(FP32 acc)* | `BF16` *(FP32 acc)* | `TF32` *(FP32 acc)* | `FP32` CUDA | `FP16` *(FP16 acc)* | Notes / Methodology |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **Locked RTX 3080 Ti FE** *([`#373`](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/373), `tensor_locked_500w`)* | `500 W` cap · locked (`READOUT_1=0x400080`) | `68.43 TF` | `68.47 TF` | `39.31 TF` | `23.12 TF` | `106.09 TF` | Half-rate locked `cuBLAS 12` random `8192³` same-boot A/B control ([`ab-gap-proofs`](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/results/ab-gap-proofs-20261228.json)) |
| **Same-Boot Unlocked RTX 3080 Ti FE** *(`T0`, [`bench-7way`](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/results/bench-stock-vs-ultra-7way-20261229.json))* | `350 W` · `0`-delta VF | `112.42 TF` | `115.36 TF` | `62.29 TF` | `25.19 TF` | `119.11 TF` | Exact same boot & `cuBLAS 13` random `8192³` harness at factory `350 W` PL (`816.0 GB/s` VRAM) |
| **Existing Unlocked RTX 3080 Ti** *(4× `2208`, upstream [`#312`](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/312))* | Stock `~350 W` | `107.5–117.6 TF` | `108.3–127.4 TF` | — | — | — | Upstream PyTorch `2.11+cu128` `8192³` FP32-acc across 4 stock-power `2208` cards |
| **Upstream Unlocked RTX 3090 20GB OEM** *([`S46`](docs/community-success.md#s46))* | Stock PL | `115.20 TF` | `116.75 TF` | `72.78 TF` | — | — | Upstream community report (`FP16 77.36→115.20`, `BF16 116.75`, `TF32 72.78 TF`) |
| **Upstream Unlocked MSI RTX 3090 Ti (`2203`)** *([`#195`](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/195))* | **`480 W`** stock | `99.5 TF` | `120.4 TF` | `64.1 TF` | `25.4 TF` | — | Upstream output-hash-verified A/B on `480 W` desktop `84`-SM GA102 flagship |
| *Official `tflops-ceiling.html` Theoretical Boost Spec* | *RTX 3080 Ti / RTX 3090* | *`136.4` / `142.4 TF`* | *`136.4` / `142.4 TF`* | *`68.2` / `71.2 TF`* | *`34.1` / `35.6 TF`* | *`136.4` / `142.4 TF`* | Upstream theoretical boost-clock ceiling chart ([`tflops-ceiling.html`](https://physicsdolphin.github.io/nv-uefi-unlocker/tools/tflops-ceiling.html)) |
| **500 W CONFIRMED RTX 3080 Ti FE (Ultra Stack)** *([`#373`](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/373) + [`VIX #51`](https://github.com/Panchovix/nvidia-vbios-vix-editor/issues/51) + [`29dcad5`](https://github.com/hawtmale-oss/ga102-3080ti-research/commit/29dcad516cbce8ba5937b7a73d65c813a45579bb))* | **`500 W` · `330 A` OCP · `1.125 V` · `XBAR +210` · `MCLK +1,050`** | **`134.01 TF`** *(+19.2% vs `350 W` · **+34.7% vs `#195` 3090 Ti** · **+16.3% vs `S46` 3090**)* | **`136.80 TF` rand / `138.13 TF` const** *(**2.00× vs locked** · **+17.2% vs `S46` 3090** · **+13.6% vs `#195` 3090 Ti** · exceeds 3080 Ti spec!)* | **`72.56 TF`** *(**1.85× vs locked** · **+13.2% vs `#195` 3090 Ti** · matches `S46` · exceeds 3090 spec!)* | **`29.26 TF` rand / `30.37 TF` const** *(+16.2% vs `350 W` · **+15.2% vs `#195` 3090 Ti**)* | **`138.77 TF` rand** *(exceeds 3080 Ti spec)* / **`147.11 TF` const peak** *(exceeds 3090 spec)* | Zero VBIOS flash · `0 ms` HW slowdown · `0` crashes · `0` PAM4/L2 errors · VRAM **`911.3–923.3 GB/s`** (`+13.1%`) · L2 **`2,644.3 GB/s`** (`+11.0%`) · Quadro **`30.5×`** |

*Cross-report transparency note: `T0` (`350 W`) and `500 W Confirmed Ultra` are strict same-boot, same-binary `cuBLAS 13` random `8192³` A/B runs on this exact RTX 3080 Ti FE (`GA102`, `94.02.71.00.ca`, Gigabyte X570 AORUS ELITE WIFI `F41a`, Ryzen 7 5800X3D, Win11 `26H2`, consumer driver `621.47` LEGACY, Secure Boot ON via MOK, ReBAR `16 GiB`); `147.11 TF` FP16 / `138.13 TF` BF16 / `30.37 TF` FP32 are constant-matrix (`const`) Stage-2 / 4-Way peaks (`cuBLAS 13`), while Row 1 is the locked `cuBLAS 12` `500 W`-cap control (`#373`). Upstream `#312` (PyTorch `2.11+cu128` `8192³`), `S46` (`RTX 3090 20GB OEM`), and `#195` (`480 W` desktop MSI RTX 3090 Ti A/B) are cited verbatim under their respective test harnesses (upstream [`docs/compatibility.md`](docs/compatibility.md) also notes a separate TB4 eGPU RTX 3090 Ti report [`D#260`](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/260) at `141.39` FP16 / `74.80` TF32).*

### Full 7-Layer Zero-Flash Unlock Stack Summary (RTX 3080 Ti FE)

| Unlock | Mechanism | Stock State | Verified Live Result (Zero Flash · `0 ms` HW Slowdown) | Upstream Link |
| --- | --- | --- | --- | --- |
| **Zero-Flash `500 W` Power Limit + Stage-2 `330 A` OCP + `1.125 V` NVAPI** | VIX `ampere-relocated-v1` (`power_max_w=500`, `Row 13 300/330 A`, `Row 16 110/125 W`, `Rows 9–10 19/21.5 A`, PCIe slot stock `66/78 W`) + pure-NVAPI `0x87C55C8A` (`1.125 V`, `0.5 s` watchdog) | `350 W` def / `400 W` max (`~1,950 MHz` gaming) · `243/270 A` OCP · `1.081 V` VRel | **GTA 6:** sustained **`2,115–2,160 MHz`** (`2,235 MHz` peak), `456.5 W` (`8-pin #2 = 208.0 W`, `HV0 = 393.3 W`), **85-min continuous @ ≤`1.125 V`** (`10,185` polls, `3,439 >1.081 V`, `3,186 >1.100 V`, peaks `85.5/91.8/89.5 °C`, `0` crashes/`0` trips) · **`500 W` Compute (`8192³` rand):** **`136.80 TF`** BF16 `2×`, **`134.01 TF`** FP16 `2×`, **`138.77 TF`** FP16-acc (`147.11 TF` Stage-2 peak), **`72.56 TF`** TF32 `2×`, **`29.26 TF`** FP32 (`30.37 TF` const, `ch19 = 352.03 A`, `498.8–506.4 W`) | [VIX #51](https://github.com/Panchovix/nvidia-vbios-vix-editor/issues/51) · [Stage-2](https://github.com/Panchovix/nvidia-vbios-vix-editor/issues/51#issuecomment-8176088929) |
| **Quadro Hardware Graphics (`25.7×–30.5×`, Default-ON in `v2.3.0-rc6`)** | **Default-ON since `v2.3.0-rc6`** (`b64d5198`; opt-out via `quadro = false` or `\tx-no-quadro.txt`) — `0x823808 = 0x03900888` (Ampere/Ada) / `0x409654` (Turing 20-series), consumer GeForce driver | `READOUT_0 = 0x233` (`SMOOTHLINE=C3`, `TWOSIDED=C3`, `TFQ=off`) | **`READOUT_0 = 0x300` (all `QUADRO`, `TFQ=ON`)**: `GL_LINE_SMOOTH` **`48.0 → 1,341.6 fps` (`27.95×`)**, `GL_LIGHT_MODEL_TWO_SIDE` **`169.5 → 4,353.1 fps` (`25.68×`)**, combined CAD wireframe **`29.8 → 908.8 fps` (`30.50×`)** | [PR #372](https://github.com/physicsdolphin/nv-uefi-unlocker/pull/372) · [`b64d5198`](https://github.com/physicsdolphin/nv-uefi-unlocker/commit/b64d51986bbc7cf438fce16dc3ddcf3668b5848f) · [#169](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/169#issuecomment-8168575759) |
| **`2×` Tensor Core Compute (`1.88×–2.05×/clk`)** | `SS0 = 0x88888888`, `SS1 = 0x8` (`FEAT_OVR_PLM = 0xffffffff`) | `READOUT_1 = 0x00400080` (half-rate FP32-acc) | **`READOUT_1 = 0x0`**: same-boot `BF16` **`68.5 → 113.2 TF`** (`2.05×/clk`), `FP16` **`68.4 → 105.5 TF`** (`1.88×/clk`), `TF32` **`39.3 → 60.8 TF`** (`2.01×/clk`) → scales to **`136.80 TF` BF16 / `134.01 TF` FP16 / `72.56 TF` TF32** with `500 W` Ultra stack | [Report #373](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/373) |
| **Pure-NVAPI `XBARCLK` + `ClkPropTopRels` (`0.95×→1.05×`) + EDCC-Safe GDDR6X + `thermPol[2]` `90 °C`** | `0xD14B69CF` (`XBAR +210/+240 MHz`) + `ClkPropTopRelsSetControl 0xEF3D20EA` (`rel[0]` `+0x68` `0.95×→1.00×→1.05×`, stock `1.08125 V` `MSVDD`) + PAM4/EDCC sweep + `0x34C0B13D` (`83→90 °C`) in [`ga102_silicon_tuner.py`](https://github.com/hawtmale-oss/ga102-3080ti-research/blob/main/tools/ga102_silicon_tuner.py) | `XBAR` stranded at `1,860 MHz` (`0.95×` ratio, `SYS 1,650`) · stock `9,502 MHz` VRAM · `83 °C` cap | **`ClkPropTopRels 1.05×` (`2,100.0 MHz` XBAR / `1,860 MHz` SYS / `1,950 MHz` VID at stock `1.081 V` `MSVDD`)**: 6 MiB L2 Read **`2,382.2 → 2,644.3 GB/s` (`+11.0%`)**, Copy **`3,713.0 GB/s`**, `1.00×` Lat **`-7.2%`** (`128.6 ns`), `0` errors *(hard-clamped `≤1.05×`; `≥1.08×` + `+270 MHz` TDRs)*; **GDDR6X `+1,050/+1,200 MHz`:** **`911.3–923.3 GB/s` Copy / `924.1 GB/s` Triad (`+13.1%`, `0` PAM4 errors)** vs **silent `-73%` EDCC cliff at `+1,500 MHz`** | [#373 Update](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/373#issuecomment-8187223672) · [VIX #51](https://github.com/Panchovix/nvidia-vbios-vix-editor/issues/51#issuecomment-8187224170) · [`29dcad5`](https://github.com/hawtmale-oss/ga102-3080ti-research/commit/29dcad516cbce8ba5937b7a73d65c813a45579bb) |
| **Rounds 10–12 GA102 Silicon Closure + Kernel-RM Safety Warning** | Zero-OTP Rounds 10 (`SW-IFF 0x820088`), 11b (`DEBUGCTRL` TOCTOU & `PMGR I2C2 PLM 0xD7A8=0x8014ffcf`), 12 (`NV_PTRIM` / `PPRIV` / `FUSETIME_RD1` margin) + `621.47` `nvlddmkm.sys` audit | Unverified GA102 `SW-IFF` / `DEBUGCTRL` / `RD1` paths | Bit-exact OTP Row `0/1` (`0x09AABD17`) & 6,144-dword `NV_FUSE` audit definitively closed software `80→84 SM` on retail `DSOV=1` GA102 (`Booter Load 0x824148=0x1` permanently open on `621.47+`). **Warning:** Do **not** set `RMForceStaticBar1 = 2` on Win11 `26H2` + `621.47` + 16 GiB ReBAR (causes boot crash; reverted to stock) | [Round 10 #169](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/169#issuecomment-8177155243) · [Full Archive](https://github.com/hawtmale-oss/ga102-3080ti-research) |

```ini
# In v2.3.0-rc6+, BOTH 2x Tensor + Quadro hardware graphics (0x823808 / 0x409654) are ON by default
# on RTX 20/30/40 series (no \tx.ini entry required). To opt out of Quadro, use either:
quadro = false          # in \tx.ini (or place an empty \tx-no-quadro.txt marker at stick root)
```

---

## Global TFLOPS Ceiling Chart (with RTX 3080 Ti FE Measured Overlay)

**Your GeForce runs AI at half speed — this fixes it before the driver even loads.**

[![Theoretical post-unlock ceiling chart with RTX 3080 Ti FE measured overlay](docs/tools/tflops-ceiling.en.svg)](https://physicsdolphin.github.io/nv-uefi-unlocker/tools/tflops-ceiling.html)

*Theoretical post-unlock ceiling chart (FP16 · desktop, with our RTX 3080 Ti FE measured `68.4 → 113.6 TFLOPS` BF16 overlay highlighted at ★10) — [open the interactive version](https://physicsdolphin.github.io/nv-uefi-unlocker/tools/tflops-ceiling.html). See [the theoretical uplift analysis](docs/theoretical-uplift.md) and [reproducible benchmark scripts](https://github.com/hawtmale-oss/ga102-3080ti-research).*

## A UEFI pre-driver NVIDIA GPU unlocker for the GTX 16 + RTX 20 + RTX 30 + RTX 40 series

Unlock your NVIDIA GPU’s Tensor compute performance (and **default-ON since `v2.3.0-rc6`** Ampere/Ada `0x823808` + Turing `0x409654` Quadro OpenGL hardware graphics). Boot from a USB stick, unlock, and continue into Windows, Linux, or any other operating system. No VBIOS flashing is needed; powering off clears the unlock.

**Read first → [the FAQ](docs/faq.md)** (USB file layout / relock and sleep / Thunderbolt and eGPU / Secure Boot / safety - most operational questions already have answers there; for the background concepts see [what are UEFI / DXE / chain loading](docs/faq.md#uefi-primer))

[Official videos: tool overview ↗](https://www.youtube.com/watch?v=y11Pluqoqhg) · [full unedited walkthrough ↗](https://www.youtube.com/watch?v=hrw1KBTM1EQ) · [Project trailer ↗](https://www.bilibili.com/video/BV1d6xN66ECM/) (Simplified Chinese)

**Measured up to ~2.6× FP16 / BF16 / TF32 tensor throughput · up to 30.5× (Ampere `0x823808`) / 36× (Turing `0x409654`, [TU106 evidence](docs/evidence/tu106-1f07/quadro-409654-20261229/README.md)) Quadro OpenGL CAD graphics · FP8 up to ~1.9× · +14–75% image / video generation · up to +94% DirectML inference kernels · LLM inference prefill up to +19% (decode +5%) · no VBIOS flashing, cleared by power-off** (per-board data in the [compatibility matrix](docs/compatibility.md))

## Compatibility at a glance

| Series | Support |
| --- | --- |
| GTX 16 · Turing | All models supported for unlock (CMP 30HX included): four-gate 64 KB golden + volatile fuse-shadow Row-0/1 re-sense + clean post-Gen3 FLR; ReBAR and 20-series-standard `tpc_unlock` available; downstream cmp30hx-unlocker field-proven route, mainline per-card records accumulating |
| RTX 20 · Turing | Fully compatible, laptops and desktops |
| RTX 30 · Ampere GA10x | Fully compatible, laptops and desktops |
| RTX 40 · Ada | Fully compatible, laptops and desktops |
| Pascal and older / GA100 / RTX 50 | Unsupported |

## Community success reports and reproductions

The **hardware/model groups** below let you scan straight for your own card name and see whether a success precedent exists (you may not know the PCI ID or chip codename up front!). Sources are partly the [video comment section](https://www.bilibili.com/video/BV1d6xN66ECM/), partly the [community validation archive](docs/community-reports.md); the comment-section portion consists of viewer reports — some viewers may be unable to access GitHub due to related restrictions, so we helped collect and share their results. Where a model has several reports, the most informative one is kept. Current support and known limitations remain in the full [compatibility matrix](docs/compatibility.md).

The table distinguishes before/after measurements, post-unlock-only screenshots and text-only reports. Benchmark gains are not application gains; reports involving overclocking or different power settings are marked accordingly.

| Reported hardware | Community report / conditions | Sources |
| --- | --- | --- |
| RTX 2050 Laptop 4GB | Full EFI chain passes and Windows-side ssdiag reports UNLOCKED (PLM open, SS overrides live); preliminary PyTorch peaks FP16 25.13 / BF16 25.33 TFLOPS, no strict locked-state A/B yet | [#142](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/142) |
| RTX 3050 Laptop 6GB (MUXless) | Second in-OS model of the GA107 family: v2.1.10 full chain and Windows ssdiag `UNLOCKED`; same-machine A/B FP16 16.03 → 29.14 (**+82%**), BF16 +75%, TF32 +72%, both FP32 controls flat; **survives driver init but S3/S5 clear it** - hybrid laptops should expect a per-boot replay | [#188](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/188) |
| RTX 3050 Laptop 4GB (dGPU-direct) | First complete closure of `25a2` (75 W cap): full chain plus same-boot ssdiag `UNLOCKED`/canary intact/both D0; same-machine A/B TF32 1.76x (2.03x per GHz), BF16 1.77x, FP16 1.44–1.51x, FP32 control 1.00x; the new console-rebind NOT_FOUND deviation does not affect the unlock | [#236](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/236) |
| GTX 1650 / 1660 SUPER / CMP 30HX (TU117/TU116) | GTX 16 and CMP 30HX now use the standard TU11x route: four-gate 64 KB golden + volatile fuse-shadow Row-0/1 re-sense + clean post-Gen3 FLR (all four gates stay OPEN; ReBAR and 20-series-standard `tpc_unlock` available). Windows acceptance is field-proven by downstream [cmp30hx-unlocker](https://github.com/rommel193911-sudo/cmp30hx-unlocker); mainline's `1f82` placement proof and `21c4` EFI/in-OS records are in [#151](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/151)/[#280](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/280), with per-card field records accumulating | [#151](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/151) · [#280](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/280) |
| RTX 2060 12GB | Passes after the fix; six single-variable rounds and offline PROM analysis placed staging exactly on the 4 GiB boundary (no performance numbers) | [#89](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/89) |
| RTX 2060 Super 8GB | Full chain passes ([#12](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/12)); same-die `1f06` second machine (Z390, 617.42/GSP 615.78.05) stays `UNLOCKED` through 12 min in-OS + a heavy ComfyUI diffusion run (1024²/30 steps) with 0 TDRs: 55 s → 33 s/image ≈ **1.67x** ([#99](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/99)) | [#12](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/12) · [#99](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/99) |
| RTX 2070 Laptop 8GB | Passes on v2.1.3; first Turing laptop success, and its cross-chip signature drove the >4G allocation fix (no performance numbers) | [#16](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/16) |
| RTX 2070 8GB (developer's own test) | Full chain passes (FWSEC → BOOT_DIRECT booter → PLM open → SS0/SS1 readback); FP32-accumulate GEMM 36 → 60–63 TFLOPS (+67–75%), GSP mode required at the time (no longer mandatory under small-WPR) | [final result](docs/evidence/m3-tu106/host-and-final-result.md) |
| RTX 2070 Super Max-Q (laptop) | First `1ed1` in-OS: same-stick two-round A/B - the default HIGH staging always ends 0x89, `\tx-low-staging.txt` turns it green; PyTorch FP16 26.63 → 35.15 TFLOPS (**+32%**), FP32 control flat; `UNLOCKED` under the Linux proprietary driver | [#191](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/191) |
| RTX 2070 SUPER 8GB (desktop) | `1e84`: ssdiag `UNLOCKED (override values live)` + a Forge Neo Qwen-Image 1024² end-to-end run (215 W 169.4 s / 219 W 134.8 s, informal); follow-up record FP16 56.06 TFLOPS at PCIe x16 (an earlier x8 attempt was bandwidth-limited); no locked-state A/B | [D#174](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/174) · [D#197](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/197) |
| RTX 2080 8GB | Passes after the v2.1.8 fix; reporter pinned 0x91 with eight single-variable rounds and a bitwise diff against a working machine (no performance numbers) | [#62](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/62) |
| RTX 2080 Super 8GB | Retest passes after the 0x91 fix: 46 → 68 TFLOPS (+47.8%); first success in that fix chain | [#14](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/14) |
| RTX 2080 Ti | Exact A/B on one card: FP16 (FP32 accumulate) sustained 58.70 → 94.97 TFLOPS (+62%), FLOP/clk ×1.80, 60 s soak with 30,287 GEMMs and zero stalls, no TDR/WHEA; FP32/INT8/bandwidth unchanged (300 W cap, GSP on) | [#125](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/125) |
| RTX 2080 Ti 22GB factory mod (PEX88000 switch) | v2.1.12-rc3, GSP mode, zero markers; downstream of a switch (Gen3 x8) the EFI chain is fully green with STAGING-FALLBACK untriggered, same-boot ssdiag `UNLOCKED` (PLM open, canary intact, both D0); cross-boot A/B FP16 56.11 → 86.27 (**1.54x**, 2.07x per clock), all controls flat, 0.344 TF/W; first rc3 Turing field proof. 260 W cap, S3/S4 untested | [#240](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/240) |
| RTX 3060 12GB | v2.1.11 on an iGPU-less H610M; after a 30 s zero-write negative control the chain is fully green (PLM ~14.6 ms, survives POST-FLR, canary intact, POST-GOP gate held); range-style A/B against two independent stock baselines: FP16 1.63–1.76x, BF16 1.80–1.94x, TF32 2.05–2.10x, both FP32 controls flat. **Readback unverified** (pending elevated ssdiag); 113 descriptors, far below the winload 1024 pool | [#238](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/238) |
| RTX 3060 Ti (Lenovo OEM desktop) | First per-precision locked-state A/B: FP16 30.25 → 56.41 (1.86x, 1.96x per clock), BF16 1.84x, TF32 1.85x, FP32 SIMT control flat at 0.95–1.01x; the locked state sits at 46.7% of theoretical peak - a direct confirmation that the clamp is exactly one half. Also: v2.1.0 full chain (PLM flip readback, Inno3D Ice Dragon VBIOS cross-flashed) | [#199](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/199) · [#11](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/11) |
| RTX 3070 8GB (desktop) | First `2488` field unit, official v2.1.11, no overclock; EFI chain fully green (claim guard resolves the race, survives POST-FLR, canary intact, shadow-ROM rebuild verified) with the full loader.log archived; CLPeak FP16 43.3 → 88.1 / BF16 43.3 → 90.5 TFLOPS; no in-OS readback | [D#234](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/234) |
| RTX 3070 16GB (Dell OEM modded card) | EFI chain fully green with every readback on the log (PLM flip, SS0/SS1, selectors surviving FLR, native-GOP rebuild); same-machine four-precision A/B: FP16 +79.9%, BF16 +78.8%, TF32 +81.2%, FP32 control +3.9% flat; unlocked SM clocks are *lower* = the emission-rate fingerprint. Card-side prerequisite: **the power mode must be "performance-preferred", otherwise a black screen**; no in-OS readback | [#232](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/232) |
| RTX 3070 Ti (desktop) | v2.1.10 full chain and **retained in Windows** (ssdiag readback: gate open, SS live); same-script A/B: FP16 33.69 → 71.99 (**2.14x**), BF16 2.09x, TF32 2.20x, FP32/bandwidth controls flat - a desktop data point for the factory-clamped GA10x TF32 | [#194](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/194) |
| RTX 3070 Laptop 8GB | FP16 42.05 → 82.06 TFLOPS; 150W VBIOS and overclocked setup | [S12](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318487921761&comment_secondary_id=318487921761) · [screenshots](docs/community-success.md#s12) |
| RTX 3070 Ti Laptop | WMMA FP16 45.51 → 88.84 TFLOPS; cuBLAS FP16 largely unchanged | [S36](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322484248128&comment_secondary_id=322484248128) |
| RTX 3080 10GB | First `2206` bare-metal Linux: full chain plus in-OS diag `UNLOCKED` held for ≥1.5 h; same-session zero-write negative control and same-boot A/B 60.42 → 106.89 TFLOPS (**1.77x**, 2.05x per SM clock, 99.67 at 280 W), 340 W; no ssdiag readback, sleep untested | [#230](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/230) |
| RTX 3080 12G LHR | Cleanest same-shape A/B of the FP32-accumulate limiter removal (8192³ at a fixed SM 1740 MHz): FP16-accum 114.37 / FP32-accum 111.06 TFLOPS, ratio 0.971 (~57 if the limiter were live); 936 FLOP/clk/SM = 91% of the architecture's 1024, stock 350 W wall, no OC | [D#227](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/227) |
| RTX 3080 20G | **First complete closure with Secure Boot on** (shim + self-signed MOK, hand-patched `.sbat`): TF32 1.84–1.87x, FP16/BF16 1.65–1.74x, FP32 flat, video pipeline end-to-end -30.0% with **byte-identical output**; BF16 GEMM 65 → 110–113 (275 W cap) | [#210](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/210) |
| RTX 3080 Laptop | Reports success and ~33% higher BF16; no absolute before/after values | [S18](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318503929089&comment_secondary_id=318523189905) |
| RTX 3080 Ti Laptop | v2.1.0 success report; another reports BF16 45 → 72 TFLOPS with overclocking also mentioned | [S04](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322101380288&comment_secondary_id=322138152256) · [S09](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322187811968&comment_secondary_id=322187811968) |
| RTX 3080 Ti 20G (native Tongde) | Unlock succeeds; device ID/VBIOS pending (native Tongde is not necessarily ES — could be a repaired card or ES bare die; no performance numbers) | [community archive](docs/community-reports.md) |
| **RTX 3080 Ti FE (desktop, X570 + Secure Boot ON + ReBAR 16G)** | **Full EFI + in-OS `ssdiag` `UNLOCKED` (canary intact, survives warm restart with RTD3 off)**; same-boot A/B (500 W VIX cap, driver `621.47` LEGACY): **BF16 68.47 → 113.15 TFLOPS** (`113.59` peak, **2.05×/clk**), **FP16 68.43 → 105.50** (**1.88×/clk**), **TF32 39.31 → 60.82** (`62.18` peak, **2.01×/clk**), FP32 flat; **plus live Quadro `0x823808 = 0x03900888` (`READOUT_0: 0x233 → 0x300`) OpenGL 4.6 A/B: `GL_LINE_SMOOTH` 27.95×, `GL_LIGHT_MODEL_TWO_SIDE` 25.68×, combined CAD wireframe 30.50×** on consumer GeForce driver | [#373](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/373) · [PR #372](https://github.com/physicsdolphin/nv-uefi-unlocker/pull/372) · [#169](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/169#issuecomment-8168575759) |
| RTX 3080 Ti (desktop, B850) | Three same-seed PNG pairs byte-identical: ComfyUI Krea 2 Turbo INT8 warm run 43.31 → 38.87 s (**-10.3%**), KSampler -15.0%; first B850 platform. Application tier only - no EFI log/readback, tool version unrecorded | [#231](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/231) |
| RTX 3090 | Headless four-GPU server (ASUS C621E + truncated BMC): transaction 4/4 green (PLM ~72 ms, SS write/read, survives POST-FLR, canary intact); the post-handoff bootmgr/grub black screen was concluded as GOP handle order, fixed by `673b8b9` and default-ON in rc3, with `\tx-gop-no-reorder.txt` as the exit | [#228](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/228) |
| RTX 3090 20GB OEM (reporter label) | FP16 77.36 → 115.20 TFLOPS; reporter also notes unlock loss after sleep/resume | [S46](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322654906480&comment_secondary_id=322654906480) · [screenshots](docs/community-success.md#s46) |
| RTX 3090 Ti | v2.1.10 marker-free full chain plus an **output-hash-level A/B** (SM 1440 → 1015 MHz doing more work at the same power): BF16 **1.66x**, TF32 +58% / FP16 +44% at 273 W undervolt, 300 s steady-state +38%; HWiNFO shows nothing running hotter after the unlock. Also: H3 INT8 workflow at the same 418.5W, total 123.47 → 108.08 s/item | [#195](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/195) · [S25](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322309028240&comment_secondary_id=322309028240) · [screenshots](docs/community-success.md#s25) |
| RTX 4050 Laptop 6GB | Success report; post-unlock FP16 39.15 TFLOPS only, with overclock settings | [S34](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322434523792&comment_secondary_id=322434523792) · [screenshots](docs/community-success.md#s34) |
| RTX 4060 Laptop | v2.1.11, hybrid output, built-in ESP-typed partition (no USB stick): full chain plus ssdiag `UNLOCKED`/canary intact; A/B TF32 +81%, FP16 +77–84%, BF16 +78–87%, FP8 58.63 → 103.24 (**1.76x**), FP32 control -0.3% flat; runtime relock held for 12 min 6/6 samples via CUDA context keep-alive + ASPM off | [D#229](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/229) |
| RTX 4060 Ti 8GB | First 8GB `2803` data point: readback passes (PLM open, SS0/SS1, READOUT_1=0); cuBLAS 4096³ medians FP16 45.59 → 77.36 (+69.7%), BF16 45.64 → 77.74 (+70.3%), TF32 20.06 → 41.91 (+108.9%), FP32 control at noise level | [PR #87](https://github.com/physicsdolphin/nv-uefi-unlocker/pull/87) |
| RTX 4060 Ti 16GB | Two reporters describe successful unlocks and faster generation, including ASUS B550M | [S05](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318384860033&comment_secondary_id=318425336033) · [S50](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318780355665&comment_secondary_id=318780355665) |
| RTX 4060 8GB (form factor unspecified) | MOSS Image, 1024×1536, 30 steps: ~240 → ~200 s | [S31](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318678373665&comment_secondary_id=318678373665) |
| RTX 4070 Laptop (`2860` · ASUS TUF F16) | FP16 N=4096: 33.296 → 64.005 TFLOPS; another success report; a `2860` same-boot EFI chain + ssdiag UNLOCKED (no A/B) | [S21](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322273213728&comment_secondary_id=322273213728) · [S39](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322525434896&comment_secondary_id=322525434896) · [#202](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/202) · [screenshots](docs/community-success.md#s21) |
| RTX 4070 desktop | FP16 61.99 → 76.32–87.82 TFLOPS (150W/200W conditions); generation 35 → 27 s | [S13](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322202417520&comment_secondary_id=322202417520) · [screenshots](docs/community-success.md#s13) |
| RTX 4070 (form factor unspecified) | Pony 1024²: 11.1 → 9.0 s; Wan2.2 5B / 49 frames: 96 → 78.2 s | [S44](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318864603793&comment_secondary_id=318864603793) |
| RTX 4070M mod | AD106 / 10de:2820; success after an update, FP16 40 → 70 (unit unspecified) | [S02](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322092618224&comment_secondary_id=322120397328) |
| RTX 4070 SUPER | After the bridge BME fix, replay/unlock passes and marker, SS0/SS1 and post-FLR exit readbacks are correct; cuBLAS 8192 medians over seven runs: FP16→FP32 accumulate 70.5 → 100.1, BF16 71.0 → 107.0, TF32 35.5 → 48.4, while FP16 accumulate and FP32 SIMT controls stay flat (220 W) | [#3](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/3#issuecomment-6434240012) |
| RTX 4070 Ti (ASUS TUF OC) | Local modified v2.1.9: full readback passes (POST-FLR verified, HANDOFF-OUT all correct); cuBLAS 8192³: FP16 80.35 → 137.97 (1.72×), BF16 80.44 → 144.13 (1.79×), FP32 control 1.01× | [Discussion #140](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/140) |
| RTX 4070 Ti SUPER | Includes an OS-side UNLOCKED screenshot; the 57.00 → 150.93 TFLOPS report also changed overclocking | [S07](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318434036593&comment_secondary_id=318434036593) · [S10](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322192703296&comment_secondary_id=322192703296) · [S23](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318588984337&comment_secondary_id=318588984337) · [S51](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318800216993&comment_secondary_id=318800216993) · [screenshots](docs/community-success.md#s23) |
| RTX 4080 Laptop | Reports FP16 ~57 → ~80 TFLOPS | [S08](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318467714081&comment_secondary_id=318467714081) |
| RTX 4080 16GB | Cold boot passes first try: WPR2 → marker → PLM flip → four writes → selector readback → selectors survive AON after FLR → bootmgfw handoff; two independent A/Bs FP16 4096³ 100.53 → 185.50/185.24 (1.85×), BF16 4096³ 100.37 → 192.18/189.44 (1.91×), FP32 control unchanged (340 W cap) | [#53](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/53) · [Discussion #72](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/72) |
| RTX 4080 SUPER | Reports success and ~1.85×; no application timing | [S24](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318597571313&comment_secondary_id=318597571313) |
| RTX 4080 SUPER 32GB mod | Includes dual GPUs on TRX40; BF16 107.1 → 191.1, prefill +16.4%/+19.1%, decode +5.5%. Also: the SUBSYS `8986` form gives FP16 1.81x / BF16 1.83x / TF32 1.58x (cross-boot comparison) and **keeps the unlock through driver init with HVCI on** | [S11](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318394280177&comment_secondary_id=318482856705) · [S32](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318683830785&comment_secondary_id=318683830785) · [S43](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322585313104&comment_secondary_id=322585313104) · [#204](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/204) · [context with incomplete test conditions](docs/community-success.md#s32) |
| RTX 4090 | Screenshot: TF32 79.4 → 148.5 (unit unspecified); reporter also describes ~15–20% faster MOSS BF16 | [S40](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322535665616&comment_secondary_id=322535665616) · [S45](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=322634742704&comment_secondary_id=322634742704) · [screenshots](docs/community-success.md#s45) |
| RTX 4090 Laptop (`2757`, BIOS dGPU-direct) | v2.1.5: two independent successes (reboot and cold power-off), HANDOFF booleans all correct plus ssdiag `UNLOCKED`, with a locked baseline from the same OS archived; same-script A/B BF16 1.53x, TF32 1.47x, FP32 1.000x control. v2.1.10/11 hang at the logo on this machine (preload now default-off); issue stays open | [#198](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/198) |
| RTX 5060 Ti 16GB (as display primary) | Blackwell `2d04` has no asset-family mapping and is safely skipped in a dual-GPU machine while the system stays normal (the secondary 4060 Ti passes the full chain); **not an unlock of the 5060 Ti itself**. Since [#168](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/168) ssdiag / diag-unlock / the EFI SAMPLE record its FEAT block and fuses (read-only; the gate is PL3-only and all 3 writes are dropped) — mechanism and exploration status in [docs/blackwell-gb20x-status.md](docs/blackwell-gb20x-status.md) | [#56](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/56) · [#168](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/168) |
| GTX 1080 Ti (negative control) | All three units in the same machine are correctly skipped; Pascal is outside the unlock target | [#69](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/69) |
| Tesla V100-SXM2-16GB (negative control) | Excluded via `tx-select-bdf.txt` on a dual-GPU machine; the target card unlocks normally | [Discussion #140](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/140) |
| Quadro P600 (display secondary) | Used as display secondary in an X99 machine without iGPU and correctly skipped with zero writes (negative control); the target 3060 12GB unlocks normally | [Discussion #131](https://github.com/physicsdolphin/nv-uefi-unlocker/discussions/131) |
| Quadro RTX 5000 | Listed by the reporter as a follow-up plan, no measurement yet | [S01](https://www.bilibili.com/video/BV1d6xN66ECM/?comment_on=1&comment_root_id=318379087793&comment_secondary_id=318379087793) |

### Screenshot examples

Click an example for its source and conditions. [All 22 images from 15 reporters, with attribution and notes (Chinese)](docs/community-success.md) · [Source and SHA-256 index](docs/evidence/bilibili-2026-11-02/sources.json).

<table>
<tr>
<td align="center" valign="top" width="50%">
<b>RTX 3060 12GB</b><br>
<a href="docs/community-success.md#s30"><img src="docs/evidence/bilibili-2026-11-02/318661261937-1.png" width="420" alt="RTX 3060 12GB community report"></a><br>
<a href="docs/community-success.md#s30">original, source and conditions</a>
</td>
<td align="center" valign="top" width="50%">
<b>RTX 3080 10GB / UNLOCKED</b><br>
<a href="docs/community-success.md#s28"><img src="docs/evidence/bilibili-2026-11-02/322392362704-2.png" width="420" alt="RTX 3080 10GB / UNLOCKED community report"></a><br>
<a href="docs/community-success.md#s28">original, source and conditions</a>
</td>
</tr>
<tr>
<td align="center" valign="top" width="50%">
<b>RTX 4060 Laptop</b><br>
<a href="docs/community-success.md#s16"><img src="docs/evidence/bilibili-2026-11-02/318513166865-1.png" width="420" alt="RTX 4060 Laptop community report"></a><br>
<a href="docs/community-success.md#s16">original, source and conditions</a>
</td>
<td align="center" valign="top" width="50%">
<b>RTX 4070 Laptop</b><br>
<a href="docs/community-success.md#s21"><img src="docs/evidence/bilibili-2026-11-02/322273213728-1.png" width="420" alt="RTX 4070 Laptop community report"></a><br>
<a href="docs/community-success.md#s21">original, source and conditions</a>
</td>
</tr>
</table>

## Field cases

Beyond the matrix, these closed cases show the engineering depth behind the tool — each with full logs and an evidence chain:

- **Compute-class P8 lock from a modded VBIOS ([#90](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/90))**: a 2080 Ti's EFI transaction was proven **successful at source level** by disassembling the booter to plain text — the real culprit behind the Windows-side black screen and low clocks was a kingpin-class extreme-testing BIOS flashed onto the card (special BIOS NVIDIA ships to OEM OC labs, with a separate P-state policy for compute workloads). The fingerprint: a `nvidia-smi` power reading far above the retail wall. Four misleading layers (a false-negative verdict line, a WHEA hardware red herring, clean stress tests, a shunt-resistance suspicion) were peeled one by one; the final blow came from years of hands-on card-modding experience recognizing that one number. → [full five-layer chain](docs/community-reports.md) · [mechanism open question](docs/open-questions.md)
- **The X99 + CSM handoff law ([#35](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/35)/[#61](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/61))**: "transaction green but Windows lands Code 12" survived four conclusion reversals before becoming the handoff console-ownership law — independent of the unlock, chip family and topology; CSM off fixes it. Later independently reproduced by an upstream (Zagitta) user on X99. → [the law](docs/faq.md#recovery)
- **Thunderbolt unlocks = low staging ([#74](https://github.com/physicsdolphin/nv-uefi-unlocker/issues/74))**: pinned down the ≥4 GiB DMA unreachability three-death shape on TB platforms with single-variable proof on two machines and two implementations, which made sub-4 GB staging the v2.1.8 default (zero counterexamples since). → [forensics matrix](docs/tu10x-booter-0x91-matrix.md)

Per-precision theoretical uplift (simple classification; for the mechanism derivation, per-generation SM diagrams, and the stressor tool reconciliation see [theoretical uplift](docs/theoretical-uplift.md)):

| Precision | Execution unit | Shipped clamp (RTX 20–40) | Ceiling |
| --- | --- | --- | --- |
| FP16 · BF16 · TF32 (FP32-accumulate tensor paths) | gen-2–4 Tensor Cores | shipped at half rate | **2×** |
| FP8 (E4M3/E5M2) | gen-4 Tensor Cores (SM89+) | shipped at half rate | **2×** |
| FP16 (FP16acc) / INT8 / INT16 / INT32 / FP32 / FP64 | Tensor Cores / CUDA cores / FP64 units | none (factory full-rate) | 1× |

Real-world multiples are bounded by power limits, memory bandwidth, and per-die binning (typically 1.5–2×, approaching 2× when clock-normalized); CMP mining cards are the exception (÷32 clamps across all paths, 32× ceiling).

[Full compatibility matrix and field results](docs/compatibility.md) (incl. 4090M 2757 / Alienware m18 R1 ~2x) · [FAQ](docs/faq.md)

## Get started

### 1. Get the tools and check prerequisites

Download and extract a package from [Releases](https://github.com/physicsdolphin/nv-uefi-unlocker/releases). NVIDIA firmware is not bundled; the setup script downloads the specified versions, verifies them and generates the required files.

Prepare a FAT32 USB stick and back up its files. The target must boot in UEFI mode, with Secure Boot disabled or a self-signed EFI certificate trusted (for Secure Boot on, see the [FAQ Secure Boot section](docs/faq.md#secureboot), including the `make-secureboot-cert` A/B/AB automation). On laptops, prefer dGPU-only display mode and choose **Restart** in the OS before entering the one-time boot menu.

**Turing users (RTX 20 / GTX 16):** since v2.2.0 the default small-WPR (960 KiB heap) **removes the old hard requirement for GSP mode** — on the TU106 bench (the 2070 is a display-output card), both the legacy stack (`EnableGpuFirmware=0`, `GSP Firmware: N/A`) and GSP-ON accepted the unlock end-state in-system (under legacy, all three terminals — stock / six-write pivot tail / pure pivot — work; on GSP use the pivot terminals, not the six-write stocktail); the earlier "legacy init TDR/Code 43" matrix was all produced under the big-WPR geometry (`wpr = big` in `tx.ini` is the regression control).

GSP remains the most field-validated recommended path. If you choose it, run this once in an administrator PowerShell on the target Windows machine and reboot; confirm GSP firmware is running before making the stick:

```powershell
.\enable-turing-unlock.ps1
```

Legacy users can skip this step. Linux Turing targets likewise no longer have a hard GSP-RM prerequisite under small-WPR (Cyridd's 40HX ran CPU-RM on Linux 610/615/620; this project's in-system legacy validation is on the TU106 Windows bench); still check [RTD3](docs/faq.md#linux) to prevent power loss from clearing the unlock after handoff.

### 2. Prepare the bootable USB stick

Run from the extracted package directory. With no `-Family` the script detects this machine's cards and builds exactly the families it finds. Building on another host: `40` for the 40 series, `30` for the 30 series, `20` for the 20 series, and `16` (`tu11x`, including CMP 30HX) for the 16 series. **When one machine holds cards from several generations, comma-list them** (`-Family 30,40` builds exactly those two without dragging unrelated assets; for a mix that includes GTX 16 use e.g. `-Family 16,30,40`). `-Family all` puts all four families (`tu10x,tu11x,ga102,ad102`) on one stick. A generation left off the stick is skipped at boot and named in `loader.log`. The maker probes for `BOOTX64.EFI` both next to itself and under its `EFI/BOOT/` subdirectory (release zips ship the latter layout, a repo checkout the former; if neither exists the error names both candidates).

For the 20-series TU10x family the maker can select either pinned golden: default `-Tu10xPayload all-gates` / `--tu10x-payload all-gates` (12 writes: SS0/SS1, Gen3/TPC/PMGR PLM gates and WPR2; required by `tpc_unlock`/`tpc_lock`), or `ss` for the conservative historical 2-write golden (`FEAT_PLM`+`WPR2_HI`, host writes SS0/SS1; no extra gates, and if armed with a TPC stage the loader refuses before any GPU transaction). The selection is recorded as `tu10x_payload` in `nvuu-stick.json`; the 40-series maker path has no such option and uses the default `FEAT_PLM + XVE_PLM + RECONFIG_PLM` three-gate golden.

Windows PowerShell:

```powershell
.\make-usbroot.ps1
```

Linux / WSL / Git Bash:

```bash
bash make-usbroot.sh
```

Windows requires PowerShell 5+; the Linux binary requires glibc ≥ 2.34 (for example, Ubuntu 22.04+ / Debian 12+). Initial generation needs internet access. Resolve download or verification failures without substituting another firmware version.

Files are generated in the local `usbroot/` directory, which already contains `EFI/BOOT/BOOTX64.EFI` and only the runtime-needed files. Copy the **contents** of `usbroot/` to the stick root (do not copy the directory itself as `U:\usbroot\`).

```text
USB stick (FAT32)
├── EFI/BOOT/BOOTX64.EFI
└── Firmware files (.bin files listed by the script)
```

Keep the generated `v67-*.bin` unlock file. [Full file list and purposes](docs/faq.md#usb).

**No-manual-copy install (optional)**: after generating, the script probes for EXISTING FAT32 partitions and asks whether to install in one click - an internal disk's **non-boot** data FAT32 partition is offered as a persistent install (boot that volume only from the firmware's one-time boot menu afterwards, no stick needed; not every firmware lists internal FAT partitions - the stick remains the universal path), and a USB stick's FAT32 partition for the same copy. On a foreign target the install only appends files: identical files are skipped and a differing same-name file refuses the whole target with the list; an in-place upgrade (overwriting old files and pruning obsolete config/intermediates) is allowed only when a root `nvuu-stick.json` marks a previous nv-uefi-unlocker layout. No partition is ever created/resized/reformatted, the system ESP is never touched, and no NVRAM boot entry is written.

**Internal persistent-install caveats**: the files stay on the internal disk, so unplugging the USB stick does not restore stock - remove this tool's layout from that data partition (at least `EFI/BOOT/BOOTX64.EFI` and the root assets) when you are done; the FAT32 partition is normally readable/writable from the OS and has no integrity protection, so keep untrusted users/programs from changing it; firmware itself may auto-enumerate or remember the internal FAT volume as a boot entry (the tool never writes NVRAM, but cannot stop the firmware from doing so) - check the firmware boot menu/boot order after first boot and remove unwanted entries, and keep entering only through the one-time boot menu; back up data and confirm your BitLocker recovery key before shrinking a system volume or creating a partition yourself (the tool never touches partition tables). With no eligible target at all, the script prints how to prepare either route. For scripted runs use `-NoInstallPrompt` / `--no-install-prompt`, or `-InstallTo D:\` / `--install-to <mountpoint>` for an existing target.

Back up an existing `EFI/BOOT/BOOTX64.EFI` before replacing it. Do not copy into the system ESP or change the permanent boot order. See [USB files and options](docs/faq.md#usb) for file details, building on another host, GPU selection and advanced options.

Unsure about the machine or driver state? Run the read-only pre-flight first: `ssdiag-x86_64-windows.exe --inventory` on Windows (the separate release asset, no admin) or `python3 tools/diag-unlock.py --inventory` on Linux (no root). It prints the family admission verdict (IN-SCOPE/OUT-OF-SCOPE) plus known cautions (Secure Boot, Turing GSP mode, the relocking driver families) - and it is the no-lookups source of the hardware block an issue report asks for.

### 3. Boot and verify

1. Select the USB stick in the firmware’s one-time boot menu.
2. Press **Space or Enter** at the version screen. Any other key or 30 seconds without input aborts the transaction and returns to the OS bootloader. A temporary black screen or frozen frame on the target GPU is expected.
3. Wait for the automatic OS handoff. The log is `loader.log` at the stick root.
4. On Windows, run the `ssdiag-x86_64-windows.exe` that ships as its **own release asset** to check the in-OS state (it is no longer inside the zip - an unsigned host wrapping a kernel driver makes some engines flag the whole package, see [antivirus false positives](docs/faq.md#av-fp)), then compare performance using the same workload. On Linux, run `sudo python3 tools/diag-unlock.py` from a source checkout. See [verification and repair](docs/faq.md#ssdiag). Replay after each cold boot.

If picking the stick flashes and bounces back to the boot menu (or straight into the OS) with no `loader.log`, the EFI never executed - and nothing was written; usually `EFI/BOOT/BOOTX64.EFI` is missing or Secure Boot is still on. Work through [the no-boot checks](docs/faq.md#no-boot).

On STOP, a fault or a stuck black screen, **do not retry in the same session**. Fully power off, remove the stick and skip that one-time entry (for an internal persistent install boot the stock OS entry directly, or remove this tool's layout from that data partition first); follow the [recovery instructions](docs/faq.md#recovery).

Unlock log green but Windows will not start (`0xc000009a` Recovery screen)? The mechanism and the now-default fix are in [low memory at handoff](docs/handoff-lowmem.md).

Want to validate or deploy in stages ("read-only → agitate-only → real TX")? See the [staged transaction workflow](docs/staged-tx-workflow.md) (community practice; the resident internal-partition shape is not an official recommendation).

EFI transaction green but no unlock once the OS is up? **Read [why an unlocked card gets locked again once it reaches the OS](docs/faq.md#relock) before opening an issue** - most cases are a platform-side reset or power-removal event, not the driver countering us; that section has the triage, which log lines to copy, and what still helps.

For agent-assisted setup, use the [deployment guide](AGENTS.deploy.md). Copy this request:

> Follow https://github.com/physicsdolphin/nv-uefi-unlocker/blob/main/AGENTS.deploy.md to install nv-uefi-unlocker and set it up to unlock my GPU.

## Build from source (optional)

Skip this section if you use a release package. Install Rust; choose the MSVC toolchain on Windows. From the repository root:

```text
rustup target add x86_64-unknown-uefi
cargo build --release
cargo efi-tx
```

The EFI program is generated at `target/x86_64-unknown-uefi/release/loader.efi`. Prepare the boot files with the following commands (40-series example; use `-Family 30` for the 30 series, `-Family 20` for the 20 series, or `-Family 16` for the GTX 16 series):

```powershell
.\release\make-usbroot.ps1 -Family 40 -AssetsExe .\target\release\assets.exe -BootEfi .\target\x86_64-unknown-uefi\release\loader.efi
```

```bash
bash release/make-usbroot.sh --family 40 \
  --assets ./target/release/assets \
  --boot-efi ./target/x86_64-unknown-uefi/release/loader.efi
```
**Why `-AssetsExe`/`-BootEfi` (or `--assets`/`--boot-efi`) are mandatory here**: without them the maker falls back to the **bundled copies in `release/`**, which only change when the release packaging refreshes them. On a self-built checkout, omitting the flags can run an OLDER assets tool and EFI - the maker now detects this staleness (a yellow `[stale]` warning naming the right flags); follow the warning.

Then copy to the USB stick using the layout above. [Read-only diagnosis, tests and development notes](docs/faq.md#layout).

## falcgen: the first-principles payload generator (development tool)

> **This is a fully-automatic attack-surface generator: write chain in, payload out.** Feed it one line of arbitrary `addr=value` pairs; it emits a bootable 64000-byte payload — frame grammar, gadget addresses, canary discipline and per-die frame budgets are all resolved by the generator; the human only writes policy.
> **Any target writable at ANY privilege level PL0–3 is theoretically generatable** — no matter which layer the PLM gate blocks host writes at: the write path is the signed firmware itself writing from inside heavy-secure through the fuse window — PLM-immune with arbitrary-address landing (eight address classes proven landed on the GA106 bench: 0x1480/0x1fa824/28/0x8203f0/0x820040/0x8200fc).
> **One boot attacks many targets**: up to **328 writes** per payload on the 20-series, **59** on the 30-series, **6** on the 40-series, plus unlimited host-side follow-up writes once the door is open — one shot = the whole chain, no loop-the-boot cycles.
> The four-family × three-mode matrix is executed cell by cell with per-cell FIELD labels: see [falcgen-manual §4.5](docs/falcgen-manual.md) — every cell behind the proclamation carries silicon evidence or an honest label.

[tools/falcgen](tools/falcgen/README.md) is this repo's research/generation
toolchain for unlock payloads: a position-independent fuc5 decoder + narrow
interpreter + gadget scanner + payload synthesizer — it consumes only a
decrypted booter plaintext, derives the stack geometry automatically, and
synthesizes a byte-verifiable V67 payload (the write chain is the payload's
only policy input). The three golden tables (TU102/GA102/AD102) are
reproduced byte-for-byte; the GTX 16 series (TU116) is the first die produced
entirely first-principles with no upstream table. The per-family SS unlock
chains and the AD102 BAR1 (2^n size table) ship as gate presets (outputs
pinned byte-for-byte to the pinned SHAs); the per-die write budget
(TU102/TU11x=2, GA102=1, AD102=4) is a mechanical boundary — over-budget
chains are refused.

**Fully offline, zero GPU contact**: synth needs no NVIDIA assets; payloads
and goldens never enter git; regular unlock users do not need this tool —
hardware execution is always a separately gated decision. Read more:
[falcgen README](tools/falcgen/README.md) ·
[manual](docs/falcgen-manual.md) ·
[gate inventory and smashing-boundary ledger](docs/gate-inventory.md).

## pe-sbat: native `.sbat` patcher for Secure Boot Route B (development tool)

[tools/pe-sbat](tools/pe-sbat/README.md) is a zero-dependency host tool
that appends the `.sbat` section required by shim ≥ 15.3, verifies the result
semantically or byte-for-byte, and prints the shim/MokManager PE image hash
used by hash enrollment. `make-secureboot-cert.ps1` prefers an auto-detected
`pe-sbat.exe` (WSL `objcopy` is only the fallback); the bash script takes
`--pe-sbat PATH`. It does not sign, touch keys/MOK/shim/USB/NVRAM, or access
the GPU/firmware; signing stays with `signtool`/`sbsign`. Build:
`cargo build --release --manifest-path tools/pe-sbat/Cargo.toml`. See the
[charter and implementation record](docs/native-pe-sbat-tool.md).

## Combine with nvoc

This tool unlocks Tensor compute performance. [nvoc](https://github.com/Skyworks-Neo/nvoc) provides in-OS power, voltage and overclocking controls; the two can be combined.

1. Unlock with this tool, verify the in-OS state and record a baseline.
2. Follow the [nvoc documentation](https://github.com/Skyworks-Neo/nvoc#readme) for controls supported by your GPU. The kmd power-wall unlock works on mobile GPUs; its performance effects on 10/20-series desktop cards remain unverified. `set-volt-rail-limit` voltage-wall control applies to 10-series and newer GPUs.
3. Compare the same workload with [cli-stressor-cuda-rs](https://github.com/Skyworks-Neo/nvoc/tree/main/cli-stressor-cuda-rs), monitoring power, Hot Spot and throttle reasons.

Combined operation can substantially exceed stock power and thermal envelopes; check cooling and power-delivery headroom. [Combined test results and risks](docs/faq.md#nvoc-results).

## About the author and team

The author is a long-time hardware-overclocking and GPU-modding enthusiast
who has overclocked, modded, serviced and operated several hundred NVIDIA
cards (mining and modded cards included), with years of experience across
laptop, desktop and server operations, hardware repair, UEFI BIOS modding
and hardware debugging.

This project is a student-run hobby research effort with the author's
classmates. Accordingly, every write path in the
tool is built on a "read-back verification + archived evidence" discipline;
recovery procedures for failure scenarios are documented under
[safety constraints](docs/faq.md#safety).

AI coding assistants were used during development. As with all code in
this repository, nothing they produced is trusted by default: the
transaction core is a behavior-level port of the upstream GPL-2.0
implementation, must pass the behavioral simulator before touching
hardware, and every release claim is backed by real-machine read-back —
the same rule for human- and AI-written code alike.

## References and repositories

This project is a direct beneficiary and derivative of community work;
full credits in [docs/credits.md](docs/credits.md) (verified against
each item's actual role in the repo history).

**Special thanks — GTX 16 / CMP 30HX Windows-acceptance path**:

- **[cmp30hx-unlocker](https://github.com/rommel193911-sudo/cmp30hx-unlocker) (rommel193911)**:
  the first public project to turn the TU116 / CMP 30HX Windows-acceptance path into a reproducible proof — the 64,000-byte four-gate V67 golden (`56e5addb…`: `DEBUGCTRL_PLM` / `FLOORSWEEP_PLM` / `XVE_B_PLM` / `XP3G_PLM0`, `$r3` entry + write-only D27 terminal), the host volatile fuse-shadow Row-0/1 re-sense (clears three Gen3 disables and seven `SM_SPEED_SELECT` shadows), the XVE/XP Gen3 policy and GPU/upstream-port TLS seeding, stock-signature restore, and the clean post-Gen3 FLR sequence. This project folded that route into the mainline on the 20-series standard (behavior-level independent Rust implementation, GPL-2.0-only; all four PLM gates remain OPEN per this project's default and the clean FLR is the acceptance criterion), without copying its code or assets. Its upstream methodology comes from **[Cyridd/cmpunlocker](https://github.com/Cyridd/cmpunlocker)**; the driver patcher it recommends is **[dartraiden/NVIDIA-patcher](https://github.com/dartraiden/NVIDIA-patcher)** (this project's flow does not require that patcher — credited as ecosystem context). See the 16-series section in [credits.md](docs/credits.md).

**Three contributions get their own line** (the full list is [credits.md §6](docs/credits.md)):

- **[8bit2qubit](https://github.com/8bit2qubit) (PR #5)**: diagnosed the true root cause of booter `0x89` — the GPU's upstream PCI bridge had Bus Master disabled, so device DMA got Master Aborts — and supplied the fix (`BridgeMaster`: enable before the transaction, restore on exit) plus a fourth verification card. The desktop-wide failure pattern closed there, and the guard is a mandatory precondition of every transaction to this day. The issue #98 record erratum is also theirs: they checked the source at every release tag and re-ran two builds on the same machine to pin the defect to `4b7e955` rather than the original implementation. See the [bridge-BME root-cause record](docs/bridge-bme-root-cause.md).
- **[seti9585](https://github.com/seti9585) (#107)**: the native-GOP console rebuild that is the default display-recovery path since v2.1.10 (extract the card's own unmodified stock GOP from its shadowed Option ROM and start it explicitly) was their proposal — their own [RTX4080SUPER-Tensor-Core-Unlocker](https://github.com/seti9585/RTX4080SUPER-Tensor-Core-Unlocker) proved the mechanism first, and their source review of our initial implementation caught the misplaced field in the `EFI_DECOMPRESS` protocol struct (the root cause of the #128 freeze, `edecba5`). Credited in the release notes too; the implementation is behavior-borrowed and independently written (their repository carries no license header).
- **[cmpunlocker](https://github.com/Cyridd/cmpunlocker) (Cyridd)**: the first dual-OS, reproducible proof of the Turing no-GSP (CPU-RM) path — on 40HX a 960 KiB (Windows) / 1 MiB (Linux) heap moves the WPR start outside the native ACR landing zone. This repo's 2026-11-30 small-WPR default takes that geometry as its prior (TU106 attempt8 accepted legacy in-system), and `wpr = big` is the explicit fallback. Gap analysis and geometry comparison: [docs/turing-cpu-rm-gsp-off-2026-11-30.md](docs/turing-cpu-rm-gsp-off-2026-11-30.md). The repo also references their alternative CYA/CFG ReBAR activation route as a backup (`rebar_route = cya_cfg`); for ReBAR Stage B, it draws on their DXE GCD free-MMIO allocation probing as another way to probe placement space beside ACPI `_CRS`; and for TPC unlock, it follows their fuse-row re-sense methodology and combines it with this repo's `falcgen`-generated 12-write pivot/all-gates payload to optimize the attack budget, stabilize the unlock flow, pin down the TPC/GPC `[DEF]`/`[OFF]` masking mechanism, and validate and extend it across the entire TU10X GPU family.

The repositories actually studied and cited during development are cloned
into a local, untracked `reference/` directory, grouped by role:

**Transaction-chain sources and first-hand authority**

- [gpu-unlock](https://github.com/Zagitta/gpu-unlock) (GPL-2.0) — the
  transaction-chain porting source; `unlock_610.c` read section by
  section, and the blueprint for this repo's mock tests
- [gpu-unlock-ada](https://github.com/JustAResearcher/gpu-unlock-ada)
  (GPL-2.0) — the AD10x four-write chain origin; the 28e1 report
  (Windroid234) is this project's direct basis and drove three verdict
  corrections here (FBPA `0xffffff0f` acceptance, non-fatal scrubber,
  EALREADY without FLR)
- [gpu-unlock-bar1](https://github.com/84634E1A607A/gpu-unlock-4090-48g-64g-bar1) —
  AD10x large-BAR1 reference line (not merged into the mainline)
- [cmp90hx-unlock](https://github.com/WildFlash1st/cmp90hx-unlock) — the
  V67 payload-chain origin
- [open-gpu-kernel-modules](https://github.com/NVIDIA/open-gpu-kernel-modules)
  (MIT) — first-hand authority on the boot path: all four Turing
  generational differences (BOOT_DIRECT, register-portal loading,
  RM_RISCV_UCODE_DESC v4, FWSEC generic-BL) were verified here and
  landed in the code
- [AD103_win_unlocker](https://huggingface.co/TOTORONG/AD103_win_unlocker)
  (TOTORONG) — the Windows EFI carrier-craft precedent (GOP
  disconnect/chain-load handoff/transaction-log conventions)

**Turing lineage and addressing (the 0x4096xx FEAT block)**

- [cmp170hx](https://github.com/Consensus-Protocol/cmp170hx) — PLM
  semantics, the booter 0x89/0x91 status-code dictionary and
  verification methodology
- [cmp50hx-unlock](https://github.com/xrip/cmp50hx-unlock) — the
  hardware-proven origin of the Turing lineage: 31.7× measured on 50HX
  (TU102); 40HX/50HX share the TU102 booter archive, which is the
  field evidence behind TU106 full-chain feasibility; also the source
  of the FEAT block `0x409650/64/6c` addressing
- [turing-unlock](https://github.com/nlzy/turing-unlock) (nlzy) — the
  official Turing adaptation of the Zagitta kmod (Dell 2080 Ti 22GB,
  ~1.6× FP16); source of the TU102 gadget/stack geometry tables and
  the GSP IDA database; the `TU_FEAT_READOUT 0x409668` citation source
  (ssdiag and the loader share this constant)
- [travis-mcdevitt/nv-uefi-unlocker](https://github.com/travis-mcdevitt/nv-uefi-unlocker) —
  a downstream fork of this project; its successful Turing chain logs
  feed the 0x91 forensics cross-check
- [tu102-22g-uefi-unlock](https://github.com/chenxluo/tu102-22g-uefi-unlock) —
  UEFI approach for TU102 22G modded cards (peer reference for the 22G
  support line)

**Prior Windows/UEFI work of the same kind**

- [cmp30hx-unlocker](https://github.com/rommel193911-sudo/cmp30hx-unlocker)
  (rommel193911) — field-proven TU116 / CMP 30HX Windows-acceptance path:
  four-gate 64 KB golden, host volatile fuse-shadow Row-0/1 re-sense, and
  clean post-Gen3 FLR; the behavior reference and special-thanks recipient
  for this repo's standard 16-series flow
- [rtx30-unlock](https://github.com/craftingmod/rtx30-unlock) — the
  Windows/UEFI port of the Zagitta kmod (GA10x predecessor)
- [rtx30-unlock-windows-toolkit](https://github.com/Siselea/rtx30-unlock-windows-toolkit) —
  companion toolkit for the above (single-GPU, single-display)
- [rtx3080-unlock-public](https://github.com/rough2515-hub/rtx3080-unlock-public) —
  earlier RTX 3080 10GB UEFI experiment (Korean)
- [KohakUnlock](https://github.com/KohakuBlueleaf/KohakUnlock) —
  source-first research covering the Turing lineage (boot-hook form)
  and a 4090 Windows/UEFI unlock
- [Turing-unlock](https://github.com/haohervchb/Turing-unlock) (haohervchb) —
  volatile unlock on a 2080 Ti (TU102), one successful physical run
  2026-10-22
- [nv_unlock_win](https://github.com/mirabarukaso/nv_unlock_win) —
  Titan RTX in-kernel Windows attempt (a different route to the same
  goal)
- [gpuunlock](https://github.com/miounet11/gpuunlock) — merged
  distribution for 4090 / 4070 Ti SUPER

**Register/fuse side lines**

- [ReBarUEFI](https://github.com/xCuri0/ReBarUEFI) (xCuri0, MIT) — the
  platform-side authority for ReBAR on RTX 30+ (enumeration-time hook +
  PCIe ReBAR extended capability) and the catalog of platform large-BAR
  limitation patches; [NvStrapsReBar](https://github.com/terminatorul/NvStrapsReBar)
  is its Turing fork — overturned this project's earlier "Turing BAR1 is
  not expandable" assumption; direct basis of the M1 sample PSTRAPS
  decoding
- [ga100-fuse-re](https://github.com/ahnguyen17/ga100-fuse-re) ·
  [gpcprobe](https://github.com/matstatman/gpcprobe) ·
  [170hx-rir-tool](https://github.com/lixiangwuxian/170hx-rir-tool) —
  GA100 fuse/RIR architecture (fuse-semantics reference line)
- [p104-gen2-unlock](https://github.com/skbskhud/p104-gen2-unlock) —
  P104 PCIe Gen2 link tool (PCI config-space operation reference,
  orthogonal to the compute unlock)
- **CMP clamp prehistory** — [FluidX3D #8](https://github.com/ProjectPhysX/FluidX3D/issues/8)
  (2023-10-27, `FP_CONTRACT OFF`: the earliest public behavioral evidence
  of per-instruction-type issue-rate throttling) → [NVIDIA-patcher #73](https://github.com/dartraiden/NVIDIA-patcher/issues/73)
  (2023-12-06, jetcat8848: 170HX FP32 0.395→6.285 TFLOPS 15.9× + the efuse
  1/2^n hypothesis — the embryo of the nine-selector model, and the thread
  that led to the 2026 register-level crack); see [docs/credits.md](docs/credits.md)
  and the prehistory footnote in [theoretical-uplift](docs/theoretical-uplift.md) §2

**Reverse-engineering toolchain**

- [envytools](https://github.com/envytools/envytools) — envydis (fuc5
  Falcon disassembler; the production booter secure segment is
  ciphertext and only decodes with the key in hand) + nvbios
- [faucon](https://github.com/vbe0201/faucon) — alternative fuc5
  disassembler (could not decode the production booter in practice)

**Post-unlock software-stack adaptation research**

- [unlocked-ada-gemm](https://github.com/Harry-Chen/unlocked-ada-gemm) (Harry Chen)
  with the [companion blog post](https://harrychen.xyz/2026/11/17/unlocked-rtx-4090-gemm-perf/) —
  the first systematic GEMM performance analysis of the unlocked state, on 8×RTX
  4090: with the instruction-level doubling confirmed, end-to-end cuBLAS gains
  only +12–34%, because CUDA libraries pick kernels through a fully static
  heuristic calibrated for the stock half-speed hardware (it cannot sense the
  unlock; spoofing device properties does nothing) — the best kernels exist
  in-library but rank low. Walking the heuristic candidates per shape and timing
  them (autotune) recovers FP8 1.17–1.93× and asymmetric large-N FP16/BF16
  1.3–1.64×; very large K needs a CUTLASS swizzle. Tuning methods and
  per-precision recommended configurations live in the repo and the blog; our
  own reading is in the [performance FAQ](docs/faq.md#gain) and
  [theoretical-uplift §7, wall 4](docs/theoretical-uplift.md)

**Platform-side companion tool (unrelated to this project)**

- [gsetupmod](https://github.com/MikeWuPing/gsetupmod) (MikeWuPing; free for
  personal use, commercial use needs the author) — UEFI setup browser: parses
  the firmware HII/IFR data, shows `SUPPRESS_IF`-hidden options as editable
  and writes back via UEFI variables; referenced by this project's relock
  remedy (locating the firmware ACPI D3 switch, hidden options included) —
  measured on a G614JV as equivalent to unlocking the hidden BIOS menu
  (requires Secure Boot off). See the [field record in the FAQ relock
  section](docs/faq.md#relock-acpid3)

License: **GPL-2.0-only** (`LICENSE`). NVIDIA firmware and VBIOS remain
NVIDIA property; regenerate them locally from pinned public packages
under their own license terms — they are not distributed in this
repository.

- How it works (Simplified Chinese): [power-user edition](https://www.bilibili.com/opus/1264436370549506065) · [beginner edition](https://www.bilibili.com/opus/1264493051219279872)
- Community discussions and coverage (language tagged per item):
  [Reddit](https://www.reddit.com/r/overclocking/comments/1xj5jp3/new_uefi_gpu_unlocking_tool_revealed_for_windows/) (EN) ·
  [TechPowerUp](https://www.techpowerup.com/354316/new-uefi-tool-lifts-nvidias-tensor-cap-on-rtx-20-to-40-series-cards-in-windows?type=Tools) (EN) ·
  [Wccftech](https://wccftech.com/new-nvidia-uefi-gpu-unlocker-brings-up-to-75-higher-ai-compute-performance-to-rtx-20-30-40-series-gpus-on-windows/) (EN) ·
  [NotebookCheck](https://www.notebookcheck.net/UEFI-level-pre-driver-Nvidia-GPU-unlocker-now-available-for-RTX-2xxx-3xxx-and-4xxx-GPUs-on-Windows-and-Linux.1438153.0.html) (EN) ·
  [HKEPC](https://www.hkepc.com/27140/) (ZH-HK) ·
  [ProfesionalReview](https://www.profesionalreview.com/2026/11/01/nv-uefi-unlocker-75-mas-rendimiento-ia-rtx-20-30-40/) (ES) ·
  [Tom's Hardware](https://www.tomshardware.com/pc-components/gpus/open-source-usb-tool-unlocks-nvidias-half-speed-gpu-ai-limiter-on-windows-lifts-gpus-fp16-math-performance-up-to-65-percent-uefi-unlocker-covers-rtx-20-30-and-40-series-desktops-and-laptops) (EN) ·
  [VideoCardz](https://videocardz.com/newz/modders-create-automated-tool-to-unlock-ai-performance-on-nvidia-geforce-rtx-20-30-and-40-series-gpus) (EN) ·
  [TechNews](https://technews.tw/2026/11/02/open-source-usb-tool-unlocks-nvidias-half-speed-gpu-ai-limiter-on-windows/) (ZH-HK) ·
  [KOCPC](https://www.kocpc.com.tw/archives/701745) (ZH-HK) ·
  [Guru3D](https://www.guru3d.com/story/modders-report-up-to-higher-ai-compute-on-geforce-rtx-20-30-and-40-cards/)（EN） ·
  [Frandroid](https://www.frandroid.com/marques/3306125_ce-logiciel-debride-les-nvidia-geforce-rtx-20-30-et-40)(FR) ·
  [Mezha Media](https://mezha.net/eng/news/mezha-2ffa1478104cdc175bc0e096_uefi_pre-driver_nvidia/) (EN; [Chinese](https://mezha.net/ch/news/mezha-2ffa1478104cdc175bc0e096_uefi-pre-driver-nvidia-gpu-unlocker/)) ·
  [Digg](https://digg.com/tech/vfyuouiy) (EN) ·
  [XenoSpectrum](https://xenospectrum.com/en/nvidia-uefi-windows-tensor-unlock/) (EN) ·
  [HotRepo](https://hotrepo.ai/physicsdolphin/nv-uefi-unlocker) (EN) ·
  [HardwareCooking](https://www.hardwarecooking.fr/nv-uefi-unlocker-tensor-cores-rtx-20-30-40-windows/) (FR) ·
  [Playground.ru](https://www.playground.ru/misc/news/novaya_utilita_pozvolyaet_uvelichit_proizvoditelnost_videokart_nvidia_rtx_do_75_v_zadachah_ii-1886614) (RU) ·
  [FanaticosDelHardware](https://fanaticosdelhardware.com/nv-uefi-unlocker-multiplica-hasta-265-veces-el-rendimiento-tensor-de-las-geforce-rtx-en-windows/) (ES) ·
  [OMGPU](https://www.omgpu.com/nvidia-luefi-gpu-unlocker-dope-de-75-lia-des-rtx-20-a-40-sur-windows/) (FR) ·
  [PauseHardware](https://pausehardware.com/nvidia-tensor-rtx-debridees-sous-windows/) (FR) ·
  [HardwarePremium](https://www.hardwarepremium.com/noticias/78275/uefi-nvidia-desbloqueador-rtx-2000-3000-4000/) (ES) ·
  [Gaming-ST](https://gaming-st.com/gpu/nv-uefi-unlocker-windows-rtx20-30-40-tensor-unlock/) (JA) ·
  [GECID](https://ua.gecid.com/news/novij_nstrument_podvoyu_produktivn_st_tenzornih_yader_dlya_v_deokart_rtx_20_40_u_windows/) (UK) ·
  [DicasPC](https://dicaspc.com.br/noticias/nv-uefi-unlocker-libere-ate-75-mais-ia-na-sua-rtx/) (PT-BR) ·
  [Diario da Midia](https://diariodamidia.com.br/autor/thiago-nogueira) (PT-BR) ·
  [GPU-Unlock.net](https://gpu-unlock.net/windows) (EN) ·
  [IT-SVR](https://it-svr.com/svrforum-news-3234984/) (KO) ·
  [ShiftDelete](https://shiftdelete.net/en/nv-uefi-unlocker) (EN) ·
  [GizNewsDaily](https://giznewsdaily.com/nvidia-gpu-unlocker-at-uefi-pre-driver-level-released-for-rtx-2xxx-4xxx/) (EN) ·
  [PixLib](https://pixlib.ru/article/nv-uefi-unlocker-kak-uskorit-tenzornye-yadra-rtx-do-75-v-zadachakh-ii) (RU) ·
  [ShiftDelete forum](https://shiftdelete.net/forum/konular/eski-rtx-kartlara-yapay-zeka-takviyesi-nv-uefi-unlocker.5000006) (TR) ·
  [WindowsForum](https://windowsforum.com/news/nv-uefi-unlocker-lifts-rtx-20-30-and-40-tensor-core-limits-ai-gains-and-secure-boot-risks.450453/) (EN) ·
  [eTeknix](https://www.eteknix.com/nv-uefi-unlocker-boosts-ai-performance-by-up-to-75-on-rtx-20-30-and-40-gpus/) (EN) ·
  [Coolaler](https://www.coolaler.com/nv-uefi-unlocker-%E8%AE%93-rtx-20-30-40-%E9%A1%AF%E5%8D%A1-ai-%E6%95%88%E8%83%BD75%EF%BC%8C%E5%85%8D%E5%88%B7-vbios/) (ZH-HK) ·
  [GameApps.hk](https://www.gameapps.hk/news/71358/nvidia-rtx-gpu-uefi-unlocker-ai-performance-boost/) (ZH-HK) ·
  [HyperAI](https://hyper.ai/cn/stories/e969128a0f35dc33e44aeee493d8a16a) (ZH) ·
  [VGover](https://www.vgover.com/news/243692) (ZH) ·
  [DreamDigi](https://dreamdigi.tw/35957-2/) (ZH-HK) ·
  [AHAN](https://news.ahan.net/article/55430) (ZH) ·
  [WORLDTECH](https://worldtech.news/story/cluster:99a2191612e071705d677715e85a108e87a0c329b66b40e4d2b79d07284014b8?lang=zh) (ZH) ·
  [Xiaoluobo blog "Unlocking FP16 compute on NVIDIA GPUs"](https://www.milobo.moe/2026/1966/) (ZH, personal practice write-up) ·
  [bailu974 "Secure Boot laptop practice record"](https://github.com/bailu974/nv-uefi-unlocker-on-SecureBoot) (ZH, stuck-key patch + Insyde per-file trust + ESP-resident deployment) ·
  [shisa84 "RTX 3060 unlocked vs RTX 5050: ComfyUI benchmark"](https://shisa84.github.io/rtx3060-unlocked-vs-rtx5050-comfyui/) (EN, v2.1.11 how-to + time/energy A/B across three workflows) ·
  [Telset.id](https://telset.id/laptop-pc/tool-usb-unlock-tensor-nvidia-rtx-20-30-40-tanpa-flash-vbios/) (ID) ·
  [Silicon Report](https://www.siliconreport.com/open-source-uefi-tool-unlocks-nvidia-gpu-tensor-performance)(EN) ·
  [Kantan.News](https://kantan.news/news/new-uefi-tool-removes-ai-speed-limitation-on-nvidia-graphics-cards)(EN) ·
  [digitalcitizen.life](https://www.digitalcitizen.life/new-nvidia-gpu-unlocker-boosts-rtx-20-30-and-40-series-ai-performance-by-up-to-75-on-windows/)(EN) ·
  [PC Test Bench](https://www.pctestbench.com/nv-uefi-unlocker-rtx-tensor-windows/)(EN) ·
  [FreeLLM](https://freellm.vip/sites/nv-uefi-unlocker)(EN) ·
  [Hooshware](https://hooshware.net/news/7b49fb54-b7ab-4779-b799-01958b7601c9)(EN) ·
  [SECNews](https://www.secnews.gr/en/745864/geforce-rtx-tensor-unlock/) (EN) ·
  [X/RoundtableSpace](https://x.com/RoundtableSpace/status/2115749232980140458) (EN) ·
  [X/Pirat_Nation](https://x.com/Pirat_Nation/status/2116303886604739008) (EN) ·
  [DNS Club](https://club.dns-shop.ru/amp/digest/187732-instrument-nv-uefi-unlocker-povyishaet-ii-proizvoditelnost-kart/) (RU) ·
  [Shahrsakhtafzar](https://www.shahrsakhtafzar.com/fa/news/graphic-card/62809-nvidia-geforce-rtx-tensor-unlock-windows-tool) (FA) ·
  [Quasar Zone](https://quasarzone.com/bbs/qn_hardware/views/2085634) (KO) ·
  [GiggleHD](https://gigglehd.com/gg/hard/19358883) (KO) ·
  [Facebook/PCMR HUB](https://www.facebook.com/PCMRHUB/posts/nv-uefi-unlocker-is-an-open-source-uefi-level-pre-driver-tool-that-removes-nvidi/1546978424130406/) (EN) ·
  [YouTube/Max Herrera](https://www.youtube.com/shorts/AMhmWjjpgFk) (EN) ·
  [Facebook/ComfyUI community](https://www.facebook.com/groups/comfyui/posts/1122947967144569/) (EN) ·
  [Sohu](https://m.sohu.com/a/1095783758_163726) (ZH) ·
  [NetEase](https://www.163.com/dy/article/LAM8N7DS05527PMU.html) (ZH) ·
  [X/NFT_Chen](https://x.com/NFT_Chen/status/2116389085682241717) (ZH) ·
  [Instagram](https://www.instagram.com/p/DfKvpmvgUoO/) (ZH-HK) ·
  [NetEase](https://www.163.com/dy/article/LALVCN6L0556OH4N.html) (ZH) ·
  [X/xiax0603](https://x.com/xiax0603/status/2116550883018494257) (ZH) ·
  [YouTube/究極完全体ガジェモン](https://www.youtube.com/watch?v=Lc9cadT9Qk0) (JA) ·
  [Facebook/老N顯示卡](https://www.facebook.com/61579313407097/posts/122190692660977113/) (ZH-HK) ·
  [GamerSky](https://www.gamersky.com/news/202611/2238729.shtml) (ZH) ·
  [XFastest](https://news.xfastest.com/169478/nvidia-rtx-20%ef%bc%8f30%ef%bc%8f40-%e9%a1%af%e5%8d%a1%e9%96%8b%e6%ba%90-uefi-%e5%b7%a5%e5%85%b7%e8%a7%a3%e9%8e%96-ai-%e7%ae%97%e5%8a%9b%ef%bc%9artx-4060-%e7%ad%86%e9%9b%bb-fp16-%e6%b8%ac%e8%a9%a6/) (ZH-HK) ·
  [Tencent News](https://view.inews.qq.com/a/20261101A0AMKJ00) (ZH) ·
  [Facebook/Coolaler fans](https://www.facebook.com/coolalerfans/posts/1706720778130729/) (ZH-HK) ·
  [the9.pro](https://news.the9.pro/pt/models/nv-uefi-unlocker/)(PT-BR) ·
  [TrashExpert](https://trashexpert.ru/news/hardware-news/rtx-uefi-usb-tensor-unlocker-windows)(RU) ·
  [Facebook/Fier De Mon PC](https://www.facebook.com/FierDeMonPC/posts/1457447876541008/)(FR) ·
  [PBX Science](https://pbxscience.com/open-source-nv-uefi-unlocker-lifts-tensor-core-limits-on-rtx-20-30-and-40-gpus-with-gains-of-up-to-75-in-tests/)（EN） ·
  [Fosswire](https://fosswire.org/news/open-source-nv-uefi-unlocker-tool-removes-nvidia-tensor-limi)（EN） ·
  [YouTube/Kempinator Gaming](https://www.youtube.com/watch?v=TulzjBvbdjo)（EN） ·
  [YouTube/duffytechnology – overview](https://www.youtube.com/watch?v=y11Pluqoqhg)(EN) ·
  [YouTube/duffytechnology – full walkthrough](https://www.youtube.com/watch?v=hrw1KBTM1EQ)(EN)
  [PCGH Extreme forum](https://extreme.pcgameshardware.de/threads/nv-uefi-unlocker-modder-schalten-zusaetzliche-ki-leistung-bei-aelteren-geforce-gpus-frei.679185/) (DE) ·
  [Hacker News](https://news.ycombinator.com/item?id=50272846) (EN) ·
  [Global Computer Community](https://globalcomputercommunity.com/index.php?/forums/topic/75-nv-uefi-unlocker-tensor-caps-lifted-in-windows-but-watch-the-board-power/)(EN) ·
  [zod.kr](https://zod.kr/news/8983775)(KO) ·
  [Inven](https://www.inven.co.kr/board/party/6292/2046)(KO) ·
  [Zhihu column "Open-source RTX unlock tool lifts AI performance up to 2.6×"](https://zhuanlan.zhihu.com/p/2100883316778053689) (ZH) ·
  [Zhihu column "NVIDIA's compute shackle, broken by a USB stick"](https://zhuanlan.zhihu.com/p/2100646007063236973) (ZH) ·
  [Zhihu Q&A "Tool claims 75% compute unlock without touching the driver"](https://www.zhihu.com/question/2100561991928760186/answer/2100657469844370279) (ZH) ·
  [Sohu "No VBIOS flash: open-source NV UEFI Unlocker released"](https://www.sohu.com/a/1095795487_100111861) (ZH) ·
  [Sohu "Developer releases NV UEFI Unlocker"](https://www.sohu.com/a/1095793774_122066678) (ZH) ·
  [ifeng "One stick lifts RTX 20/30/40 compute by 75%"](https://feng.ifeng.com/c/8xhitqODZUN) (ZH) ·
  [Sina Finance](https://finance.sina.cn/stock/jdts/2026-11-01/detail-inixfvpr2855473.d.html) (ZH) ·
  [360game](https://360game.360.cn/article/content?id=6ae7488ae1b470df104a7375) (ZH) ·
  [Wmzhe "nv-uefi-unlocker removes the RTX tensor throttle"](https://tech.wmzhe.com/article/nv-uefi-unlocker-tensor-unlock.html) (ZH) ·
  [cbge.top](https://cbge.top/archives/196307) (ZH) ·
  [GitCode blog "Black screen or BSOD after unlock: full recovery & troubleshooting guide"](https://blog.gitcode.com/bf3d0aaaa2d69cfd458f5cdbf0942826.html) (ZH, troubleshooting-focused) ·
  [Bilibili "RTX 3080 Ti unlock — full walkthrough"](https://www.bilibili.com/opus/1266090375307591685) (ZH, viewer practice write-up) ·
  [Cool3c](https://www.cool3c.com/article/253681) (ZH-TW) ·
  [Bahamut forum "RTX 20/30/40 AI unlock compilation"](https://forum.gamer.com.tw/C.php?bsn=85831&snA=66) (ZH-TW, continuously updated thread) ·
  [Threads/so_budget_pc](https://www.threads.com/@so_budget_pc/post/DfRoUFpk_iA/) (ZH-TW) ·
  [Threads/PCDIY!](https://www.threads.com/@pc_market/post/DfPj-cQk4Kg/) (ZH-TW) ·
  [Threads/5min_ai](https://www.threads.com/@5min_ai/post/DfQgHJwmM9Q/) (ZH-TW, RTX 4060 laptop hands-on) ·
  [Instagram/PCDIY!](https://www.instagram.com/p/DfPj-eCE-HJ/) (ZH-TW) ·
  [Facebook/HKEPC](https://www.facebook.com/hkepc/posts/1573603334784893) (ZH-HK, 2080+ reactions) ·
  [Facebook/TangComputer](https://www.facebook.com/TangComputer/posts/1749128727213602) (ZH-TW) ·
  [Facebook/Vibe Coding Taiwan (3080 Ti hands-on)](https://www.facebook.com/groups/vibecodingtaiwan/posts/1102733862615084/) (ZH-TW) ·
  [X/hkepcmedia](https://x.com/hkepcmedia/status/2116590211350335552) (ZH-HK) ·
  [SoftAntenna](https://softantenna.com/blog/nvidia-geforce-ai-performance-unlocker/) (JA) ·
  [Modders Inc](https://www.modders-inc.com/uefi-gpu-unlocker-rtx-windows/) (EN) ·
  [Pureinfotech](https://pureinfotech.com/nvidia-gpu-ai-performance-unlocker-rtx-20-30-40/) (EN) ·
  [remio](https://www.remio.ai/post/nvidia-tensor-unlock-reaches-windows-through-a-bootable-usb-tool) (EN) ·
  [Sesame Disk](https://sesamedisk.com/nvidia-rtx-20-30-40-firmware-linux-ai/) (EN) ·
  [Technwz](https://technwz.com/nvidia-gpu-unlocker-fp16-windows/) (EN) ·
  [IndieRaiders](https://indieraiders.com/en/products/nv-uefi-unlocker-5949) (EN) ·
  [PCGH](https://www.pcgameshardware.de/Grafikkarten-Grafikkarte-97980/News/Nv-Uefi-Unlocker-Modder-schalten-zusaetzliche-KI-Leistung-bei-aelteren-Geforce-GPUs-frei-1558504/) (DE) ·
  [overclocking.com](https://overclocking.com/nv-uefi-unlocker-libere-puissance-ia-rtx-20-30-40/) (FR) ·
  [geekus.fr](https://geekus.fr/projets/nv-uefi-unlocker/) (FR) ·
  [LaRevueGeek](https://www.larevuegeek.com/articles/actualites-geforce-rtx-cet-outil-sur-cle-usb-debloque-certains-calculs-ia-sous-windows-article151918) (FR) ·
  [PCNews.ru](https://pcnews.ru/news/nv_uefi_unlocker_dla_windows_povysaet_ii_proizvoditelnost_rtx_20_rtx_30_i_rtx_40_do_75-1852242.html) (RU) ·
  [insidepc.tech](https://insidepc.tech/news/hardware-news/nv-uefi-unlocker-rtx-windows-tensor-unlock) (RU) ·
  [newgadget.club](https://newgadget.club/vidkrytyi-uefi-instrument-znimaie-polovynnyi-ai-limiter-na-gpu-nvidia-u-windows/) (UA) ·
  [streberi.rs](https://www.streberi.rs/nv-uefi-unlocker-do-75-vise-ai-performansi-na-rtx-20-30-40/) (SR) ·
  [Vmodtech](https://www.vmodtech.com/th/news/modder-nv-uefi-unlocker) (TH) ·
  [ChatNews.id](https://chatnews.id/nv-uefi-unlocker-gpu-nvidia) (ID) ·
  [Reddit/r/DIY_Geeks](https://www.reddit.com/r/DIY_Geeks/comments/1xlbyh8/opensource_nv_uefi_unlocker_lifts_tensor_core/) (EN) ·
  [Reddit/r/NewMaxx](https://www.reddit.com/r/NewMaxx/comments/1xjratw/new_uefi_tool_lifts_nvidias_tensor_cap_on_rtx_20/) (EN) ·
  [Reddit/r/fosswire](https://www.reddit.com/r/fosswire/comments/1xl79do/opensource_nvuefiunlocker_tool_removes_nvidia/) (EN) ·
  [Reddit/r/Amd_Intel_Nvidia](https://www.reddit.com/r/Amd_Intel_Nvidia/comments/1xf014g/modders_unlock_hidden_ai_performance_on_nvidia/) (EN) ·
  [Reddit/r/LocalLLaMA "GPU unlocks (FP32 accumulation)"](https://www.reddit.com/r/LocalLLaMA/comments/1xgaapw/gpu_unlocks_fp32_accumulation_why_can_it_be/) (EN) ·
  [YouTube/TechSpark](https://www.youtube.com/watch?v=XowbBF98DW0) (EN) ·
  [X/Pureinfotech](https://x.com/Pureinfotech/status/2117291128051700105) (EN) ·
  [X/qwerty__cs](https://x.com/qwerty__cs/status/2116136655719371131) (EN) ·
  [Instagram/ufd_tech](https://www.instagram.com/reel/De-ToVCgoRJ/) (EN, 120K+ likes) ·
  [Instagram/moddersinc](https://www.instagram.com/p/DfPiPqrG1CO/) (EN) ·
  [Instagram/code_signals](https://www.instagram.com/p/DfNV9ywFWPG/) (EN) ·
  [Instagram/classified.ai](https://www.instagram.com/reel/DfhO_Axgs2-/) (EN) ·
  [KOCPC English](https://en.kocpc.com.tw/archives/26737) (EN) ·
  [Guru3D forum thread](https://forums.guru3d.com/threads/modders-report-up-to-75-higher-ai-compute-on-geforce-rtx-20-30-and-40-cards.462390/) (EN) ·
  [Reddit/r/tomshardware](https://www.reddit.com/r/tomshardware/comments/1xl6s42/opensource_usb_tool_unlocks_nvidias_halfspeed_gpu/) (EN) ·
  [Reddit/r/HighVRAMHardwareWatch](https://www.reddit.com/r/HighVRAMHardwareWatch/comments/1xltzjg/opensource_usb_tool_unlocks_nvidias_halfspeed_gpu/) (EN) ·
  [Facebook/Tom's Hardware](https://www.facebook.com/tomshardware/posts/an-open-source-uefi-tool-nv-uefi-unlocker-lifts-nvidias-tensor-rate-cap-on-rtx-2/1542242557940157/) (EN) ·
  [SMZDM "your RTX has always been running at half speed"](https://post.smzdm.com/p/aqrzlpev/) (ZH) ·
  [GitCode blog "nv-uefi-unlocker community lineage and acknowledgements"](https://blog.gitcode.com/378fd52307292b3b145d70b50deba70b.html) (ZH) ·
  [CSDN blog "how to verify the unlock actually took effect"](https://blog.csdn.net/gitblog_00215/article/details/161440400) (ZH) ·
  [Sohu/Jianming Kexue "RTX performance +75%"](https://m.sohu.com/a/1096476767_120573081) (ZH) ·
  [UNIKO's Hardware](https://unikoshardware.com/2026/11/nv-uefi-unlocker-ai-compute.html) (ZH-TW) ·
  [Threads/@pzman3d](https://www.threads.com/@pzman3d/post/Df8zQyikyuj/) (ZH-TW) ·
  [YouTube/true visuals](https://www.youtube.com/watch?v=I77YCGEurxk) (EN, RTX 3060 vs 5050 ComfyUI benchmark) ·
  [YouTube/Jake Bonbrake](https://www.youtube.com/watch?v=gzw_DaTXSQ4) (EN, 14K+ views) ·
  [YouTube/Dofu AI](https://www.youtube.com/watch?v=O8pV33e3_AY) (EN) ·
  [YouTube/Swarowsky Tech](https://www.youtube.com/watch?v=4IJes3iL2Os) (EN, 10K+ views) ·
  [YouTube/Star_Owal](https://www.youtube.com/watch?v=uOJfnTNOm1U) (ZH-TW) ·
  [YouTube/terminal-max (Shorts)](https://www.youtube.com/shorts/Uu8vnPtKroM) (EN)

## Star History

<a href="https://www.star-history.com/?repos=physicsdolphin%2Fnv-uefi-unlocker&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=physicsdolphin/nv-uefi-unlocker&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=physicsdolphin/nv-uefi-unlocker&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=physicsdolphin/nv-uefi-unlocker&type=date&legend=top-left" />
 </picture>
</a>
