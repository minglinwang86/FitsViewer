# FitsViewer 0.1.8 — Full

FitsViewer 0.1.8 is a correctness and usability release. It fixes 32 backend
defects (`BE-01`–`BE-32`), 19 frontend defects (`FE-01`–`FE-19`) and delivers
19 interface improvements (`UI-01`–`UI-19`). All application downloads still
contain **Minimal and PRO**; scientific packages and Python remain external,
and Chromium is not bundled.

FitsViewer 0.1.8 是一次以**科学正确性与易用性**为核心的版本：修复 32 项后端缺陷
（`BE-01`–`BE-32`）、19 项前端缺陷（`FE-01`–`FE-19`），并完成 19 项界面改进
（`UI-01`–`UI-19`）。所有应用包仍同时包含**极简与 PRO**；科学计算依赖与 Python
保持外置，不捆绑 Chromium。

## Download choice / 下载选择

| System / 系统 | Choose / 下载 | Use / 用途 |
| --- | --- | --- |
| Windows x86_64 desktop / Windows 桌面 | `FitsViewer-0.1.8-windows-x86_64-setup.exe` | Recommended installer; optional Python/Jupyter binding / 推荐安装包，可选连接 Python/Jupyter |
| Windows x86_64 portable / Windows 便携 | `FitsViewer-0.1.8-windows-x86_64-portable.zip` | Extract and run `fitsviewer.exe` / 解压后运行，无需安装 |
| Windows Python/Jupyter | `fitsviewer-0.1.8-py3-none-win_amd64.whl` | Install in your chosen Python environment / 安装到所选 Python 环境 |
| Linux x86_64, Python/Jupyter/SSH | `fitsviewer-0.1.8-py3-none-manylinux_2_28_x86_64.whl` | GLIBC 2.28+; native desktop also needs a display / 需要 GLIBC 2.28+，原生窗口需要显示环境 |
| Apple Silicon Mac | `FitsViewer-0.1.8-macos-arm64-portable.zip` | Open the included `FitsViewer.app` / 打开包内应用 |
| Intel Mac | `FitsViewer-0.1.8-macos-x86_64-portable.zip` | Open the included `FitsViewer.app` / 打开包内应用 |

Wheels require Python 3.10+. For JupyterLab, add the `[jupyter]` extra in the
environment that runs the Jupyter server:

```sh
python -m pip install './fitsviewer-0.1.8-py3-none-manylinux_2_28_x86_64.whl[jupyter]'
```

Wheel 需要 Python 3.10+；用于 JupyterLab 时，在实际启动 Jupyter 服务的环境中加
`[jupyter]` 安装。`SHA256SUMS` 用于校验下载完整性；源码包供开发者编译使用。

---

## Highlights / 核心亮点

- **Scientific precision and axis safety.** 64-bit integer FITS keeps exact
  values through `BSCALE`/`BZERO`/`BLANK`; spectra whose first axis is frequency,
  velocity or another non-wavelength quantity are refused for wavelength
  measurements instead of producing plausible but wrong EW/FWHM results.
  **科学精度与轴安全**：64 位整数 FITS 在整数域完成缩放与偏移，不再丢失低位；
  频率、速度等非波长光谱轴会被明确拦截，不再静默输出错误的等值宽度/FWHM。
- **A cleaner, more consistent interface.** A shared vector icon set, semantic
  Dark / Light / Night palettes (Night strictly red), clear button levels, and a
  de-duplicated Spectrum PRO with automatic line finding placed first.
  **界面视觉与易用性全面升级**：全模式共享矢量图标、三主题语义色板（夜视模式严格
  全红）、清晰的按钮层级，光谱 PRO 去除重复导航并将自动找线前置。
- **Stability across platforms and sessions.** Hardened remote `fver` leases,
  science-bridge timeouts and terminal states, verified permanent downloads,
  double-open prevention for native windows, and corrected Windows/Linux
  environment and default-application handling.
  **稳定性与跨端体验加固**：远程 `fver` 租约、科学桥超时与终态、永久下载完整校验、
  原生窗口防双开，以及 Windows / Linux 环境与默认程序处理全部加固。

---

## Scientific & Backend Fixes / 科学与后端修复

### Data accuracy / 数据准确性

- **64-bit integer FITS (BE-01).** `BITPIX=64` data (for example unsigned 64-bit
  with `BZERO=2^63`) were previously converted to `f64` before the offset was
  applied, silently erasing low-order bits. Rust and Python now scale and offset
  in the integer domain, check `BLANK`, and only then convert to floating point.
  64 位整数 FITS 先在整数域完成 `BSCALE`/`BZERO` 与 `BLANK` 处理再转浮点，
  修复 `−2^63+1` 等值被抹成 `0` 的静默精度错误。
- **Non-wavelength spectral axes (BE-02).** The core reader records the axis kind
  (`SpectrumMeta.axis_kind`). `FREQ`, `VRAD` and similar axes are refused for
  equivalent-width, FWHM and line finding in both backend and viewer.
  新增光谱轴类型识别；`FREQ`、`VRAD` 等非波长轴在前后端统一拦截，不再被误当波长测量。
- **1D compressed FITS (BE-03).** One-dimensional tile-compressed FITS keeps its
  spectral axis and is no longer opened as an `N×1` image accepted by 2D photometry.
  一维瓦片压缩 FITS 正确恢复光谱轴，并拒绝用于二维测光。
- **Header and pair limits (BE-13, BE-14).** The 1 MiB header limit is enforced
  while reading cards, and local cross-match pairs are bounded before allocation,
  preventing memory spikes from malformed headers or dense fields.
  FITS 头 1 MiB 上限在读卡过程中生效；本地交叉匹配在分配前限界，避免畸形头或密集星场导致内存尖峰。

### Calibration, archives and WCS / 定标、档案与 WCS

- **Gaia calibration (BE-04, BE-23).** After the final outlier rejection the fit
  is recomputed and re-checked (at least 6 stars), so the output WCS, RMS and
  `used_in_fit` refer to the same sample. Block-wise solving skips and counts empty
  sub-blocks, and `mask_path` is loaded independently of the science-image cache.
  Gaia 末轮剔除后重新拟合并复检星数，WCS、RMS 与入选标记一致；分块求解跳过并统计
  空子块，掩膜独立加载。
- **MAST and archive searches (BE-05, BE-22).** "List observation products" no
  longer filters valid sub-products by sky footprint. Manual archive sky regions
  are independent of the current image's WCS and area, and TAP queries honour the
  selected `collection`.
  MAST 观测产品列表不再被足迹误滤；手动天区检索不受当前图 WCS/面积约束，TAP 按 `collection` 过滤。
- **WCS distortion lookup tables (BE-24).** Astropy WCS is built while the
  `HDUList` is open (`fobj`), retaining external distortion lookup-table HDUs.
  Astropy WCS 以 `fobj` 构造，保留外部畸变查找表。

### Remote viewing and the science bridge / 远程查看与科学桥

- **`fver` leases and isolation (BE-06, BE-07, BE-08).** File grants cannot be
  replaced under an existing fixed window; leases are bound to request identity,
  so cancelling a queued request cannot close another document's lease; completed
  jobs release their `ReadLease`, avoiding exhaustion of the snapshot budget.
  `fver` 授权不可替换、租约按请求身份绑定、完成任务即释放读租约，杜绝跨文档误关与预算耗尽。
- **Science bridge timeouts and terminal states (BE-09, BE-10, BE-11).** Outer and
  inner lease labels agree; completed or delivered jobs keep their terminal state,
  and lost workers are reported as `worker_lost` rather than user cancellation; the
  total protocol timeout also covers worker stdin/stdout.
  科学桥内外标签一致、终态冻结并区分 `worker_lost`；总超时覆盖 stdin/stdout，不再锁死串行桥。
- **Headless sessions (BE-29).** Sessions validate the actual HDU, and views
  retain `rotation_deg`, `viewport_polygon` and spectral column mappings.
  Headless 会话按实际 HDU 校验，并保留旋转、视口多边形与谱列映射。
- **SAMP disconnect and transfer TTL (BE-26).** Remote Disconnect deregisters the
  bridge and tells the CLI to exit; temporary transfer files have a TTL and budget.
  SAMP 远程断开会撤销桥注册并通知 CLI 退出，临时传输文件按 TTL/预算回收。
- **Manual star selection (BE-27).** Polling passes the remaining time budget, and a
  failed cancellation no longer overwrites `SelectionTimeout` or `KeyboardInterrupt`.
  人工选星等待超时或中断时，结果不再被取消失败覆盖。

### Files, downloads and native windows / 文件、下载与原生窗口

- **Permanent downloads (BE-12).** All HDUs are verified before `persistent:true`
  is reported; block-aligned truncated files are rejected.
  永久下载对全部 HDU 完整校验，块对齐截断的坏文件不再标为成功保存。
- **HDU and compression handling (BE-16–BE-19, BE-21).** Compressed text spectra keep
  their format; large native gzip images use the prepared store; unsupported
  compressed HDUs are marked not viewable and skipped by auto-selection; `hdu`/`ehdu`
  must be strict integers with consistent hard-link checks; browser aborts cancel
  blocking decode work in 64 KiB steps.
  压缩文本光谱保留格式；不支持的压缩 HDU 标为不可查看并跳过自动选择；HDU 参数严格校验；
  浏览器中止请求可传递到后端解码任务。
- **Native window lifecycle (BE-20, BE-28, BE-32).** Forwarding uses one 2.5 s
  deadline with atomic `.claimed` handover to prevent double opening; mailboxes left
  by crashed processes are reclaimed by dead PID; on Windows, volume and file ID
  distinguish same-size, same-mtime replacements.
  原生窗口转发统一 2.5 秒截止并原子领取防双开；崩溃残留目录按死亡进程回收；Windows
  以卷 + 文件 ID 区分同大小同时间的替换文件。

### Windows / Linux environment / 环境与默认程序

- **Python selection (BE-25).** An explicit `FITSVIEWER_PYTHON` override is
  distinguished from the launcher default `FITSVIEWER_DEFAULT_PYTHON`, so a saved
  environment choice is not overwritten; Windows `-I` probes emit ASCII JSON.
  区分显式覆盖与启动器默认 Python，不再覆盖已保存的环境选择；Windows 探测输出 ASCII JSON。
- **Jupyter binding (BE-15, BE-30).** Windows installation and binding checks verify
  `jupyter-server-proxy>=4.4,<5` and the real extension import; builds without the
  `desktop` module skip `--desktop-default`.
  Windows 绑定检查校验 `jupyter-server-proxy` 版本与真实导入；无桌面模块时跳过桌面默认设置。
- **Linux default applications (BE-31).** Restoring defaults edits only
  `[Default Applications]` in `mimeapps.list`; `install --no-default` leaves existing
  defaults untouched.
  Linux 恢复默认程序只修改 `[Default Applications]`，`--no-default` 安装不再触碰原设置。

---

## Frontend & UI/Usability Upgrades / 前端与界面易用性升级

### Visual system / 视觉体系

- **Vector icons without fallback boxes (UI-14, FE-17).** Play, rotate, zoom, close,
  fold, help, eye, scale bar, compass, gear, arrows and more are drawn from one shared
  icon module in both Minimal and PRO, so no glyph falls back to a `□` box.
  极简与 PRO 共享同一套矢量图标，消除字体缺字方块。
- **Semantic themes and button levels (UI-11, UI-12, FE-08, FE-09).** Dark, Light and
  Night use layered semantic colours; Night mode is strictly red for dark-adapted
  observing. Warnings, branding, canvas and histogram no longer use hard-coded colours.
  Buttons follow primary / secondary / danger / ghost / icon levels.
  三主题采用分层语义色，夜视模式严格全红；告警、画布与直方图不再写死颜色；按钮层级统一。
- **Calmer panels (UI-13, UI-15, UI-18).** Nested heavy frames are removed; cards use
  light borders with a selection accent; photometry, fitting and Gaia results use
  monospace value cards with status badges; toolbar groups are visually separated.
  去除嵌套厚框，结果以等宽数值卡片和状态徽章呈现，工具栏分组更清晰。

### Spectrum PRO / 光谱 PRO

- **One navigation, one action bar (UI-01, UI-02).** The top task bar is the single
  task entry; each page has one action bar (primary action, preview, cancel, copy).
  顶部任务栏为唯一入口，每页只保留一条操作条，不再出现首尾重复按钮。
- **Automatic line finding first (UI-03).** The Lines page puts specutils candidate
  features first, followed by reference lines and line groups.
  “谱线”页默认先显示自动候选特征，参考线与线组在后。
- **4-column fit-parameter grid (UI-05).** Fit components use `Parameter | Initial |
  Lower | Upper`, with out-of-range values highlighted immediately; previously
  unlabeled numeric fields now have labels.
  拟合分量采用 4 列参数网格，越界即时标红；补齐裸数值框标签。
- **Shared context and tabs (UI-04, UI-07, UI-16).** A compact unit · z · air/vacuum
  context bar, dynamic legends, and the same document tab row used by image PRO.
  光谱顶部共享单位/红移/空气-真空上下文条与动态图例，并复用统一文档标签行。

### Everyday usability / 日常易用性

- **Path input and cancellable loading (FE-01, FE-02, FE-03).** Path edits are buffered
  until applied, so switching HDU or reloading never uses a half-typed path; a
  **Cancel** button stops a stuck load and restores the previous state; typing into an
  empty window no longer fires requests on the first character.
  路径输入缓冲、防半成品误加载；加载中可取消并回滚；空窗输入不再首字触发请求。
- **Safer shortcuts and controls (FE-04–FE-07, FE-12, FE-13, UI-08, UI-09).**
  Single-key shortcuts ignore modified keys (`Ctrl+Z` no longer triggers ZScale);
  the rotation overlay is fully avoided; renaming an aperture keeps photometry and
  history; undo keeps the selection and invalidates only changed results;
  Reset/Import keeps the current mode after confirmation; **Exit all** sits in the
  power menu and asks for confirmation; disabled buttons explain why.
  单键快捷键隔离修饰键；孔径重命名与撤销不再清空测光；恢复默认/导入保留当前模式；
  “全部退出”需确认；禁用按钮显示原因。
- **Six-group Settings (UI-06).** Settings are arranged in six two-column groups, and
  custom shortcuts can be deleted.
  设置窗口分为 6 组两列布局，快捷键可删除。
- **Header filtering and inline histogram (UI-17).** FITS header keywords can be
  filtered; display parameters embed a mini histogram.
  FITS 头支持关键字过滤；显示参数内嵌迷你直方图。
- **Measure and Coordinates (UI-19).** Previous/next aperture buttons in Measure;
  a WCS badge and click-to-copy J2000 in Coordinates; a two-column shortcut table in Help.
  测量页上/下一个孔径直达按钮，坐标页 WCS 徽章与点击复制 J2000；帮助页两列快捷键表。
- **Fixed 40 px bottom bar (UI-10, FE-10).** Errors show as icon + summary with
  `…` details, copy and dismiss, within the fixed two-row 40 px bar; star-selection
  errors no longer push the main toolbar.
  固定 40px 底栏显示错误摘要、详情、复制与关闭；选星错误不再挤动主工具栏。
- **Browser, remote and Jupyter (FE-11, FE-14, FE-15, FE-16).** Browser exports no
  longer accumulate notices and release Blob URLs; remote viewing offers **Retry
  connection** after six failures; the Jupyter extension tolerates errors and avoids
  duplicate HDU reloads.
  浏览器导出不再累积提示并及时释放 Blob；远程断连后可一键重试；Jupyter 扩展容错并避免重复重载。

### Languages / 多语言

- English, Simplified Chinese, German, French, Spanish and Italian are aligned at
  **1005 keys each** with no missing keys or placeholder differences; remaining
  hard-coded English labels now use translations (FE-18). Narrow 650 px windows keep
  task names and tools reachable in all six languages.
  中、英、德、法、西、意六种语言均对齐至 **1005 键**，无缺失与占位符差异；残留硬编码英文已本地化；
  650px 窄窗下各语言任务名与工具均可触达、不溢出。

---

## Validation Summary / 验证摘要

Results on the 0.1.8 source tree (Windows host, Rust 1.99.1):
0.1.8 源码树实测结果（Windows 主机，Rust 1.99.1）：

| Check / 检查 | Result / 结果 |
| --- | --- |
| Rust workspace unit tests (`cargo test --workspace --locked --offline -- --test-threads=1`) | **252 / 252 passed** — server 66, core 52, viewer/UI 134 |
| Rust feature/target matrix (`cargo check --locked --offline`) | **5 / 5 compiled** — Mini server, Remote-PRO server, Mini viewer, WASM Mini, WASM PRO |
| Python QA suite (`qa/test_*.py`) | **159 / 159 passed** |
| Node browser contract and lifecycle scripts | **4 / 4 passed** — `locale_shell`, `remote_contract`, `selection_bridge`, `window_lifecycle` |
| Build-profile plan and whitespace (`build_profiles.py --plan`, `git diff --check`) | Passed |

In total **415 automated tests passed** (252 + 159 + 4), with no failures; the
five compile profiles are counted separately. The Rust, Python and Node suites
were re-run after the version change to 0.1.8.

合计 **415 项自动化测试全部通过**（252 + 159 + 4），无失败；5 档编译检查单独计列。
版本号升至 0.1.8 后已复跑 Rust、Python 与 Node 套件。

### Limits / 验证边界

- These are automated tests. Dark / Light / Night screenshots and manual GUI
  acceptance of the new interface are not part of this summary.
- Platform packages, installers and macOS/Windows CI evidence are produced by the
  release workflow; the attached `SHA256SUMS` and validation records describe them.
- External catalogue and archive availability, and calibration quality, remain
  dependent on network services and data.
- 以上为自动化测试结果，不包含三主题实机截图与新界面的人工 GUI 验收；各平台安装包与 CI
  证据以发布工作流及随附记录为准；外部星表/档案可用性与定标质量仍取决于网络服务与数据。

**Coordinates, fluxes, magnitudes and other values produced by this tool are
recommended for reference only, not as scientific data in a paper without an
independently validated reduction and uncertainty assessment.**

**本工具识别或计算的坐标、流量、星等等数值建议仅作为参考；未经独立校验的
数据处理和误差评估，不应直接作为论文中的科学数据。**
