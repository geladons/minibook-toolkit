# MiniBook Toolkit 0.19.0

0.19.0 adds the missing half of battery forensics: normal active runtime from charger unplug to charger return. Sleep-drain measurement already explained what happened while the machine slept; the new active battery journal records what the machine was doing while it was awake on battery and keeps the uncertainty visible instead of inventing precision.

## Active battery runtime journal

- The application now keeps an append-only local `battery-journal.jsonl` beside the existing sleep journal.
- AC/battery observations are written at process startup and whenever the monitor sees a power-supply transition.
- While the machine is on battery, context is sampled every ten seconds and reduced in memory into one-minute records: whole-system discharge watts, CPU use, display brightness, dominant foreground executable name and product power mode.
- Sessions reconstruct wall time, active observed time, sleep time and unobserved awake time. Sleep intervals are subtracted using the durable sleep journal.
- Sessions report endpoint capacity/percent use, minute-granular average/maximum watts, observed energy and a weighted active-discharge rate when enough contiguous measured data exists.
- The control center shows the current or last session, a rolling measured-rate baseline, a minute power timeline with a brightness overlay, plus foreground-app and power-mode context rows.
- App and mode rows are explicitly correlations, not isolated per-app or per-mode watt measurements. Windows does not expose a physical per-application power meter.

## Honesty boundaries built into the measurement

- Time and capacity drop while the application was not running are counted as unobserved, never attributed to active use.
- Capacity-drop chains break at application-coverage gaps.
- Minute chains that overlap a durable sleep interval are conservatively broken as well, so sleep drain is not disguised as active-use drain.
- Minute records carry the real last-sample timestamp in an additive schema field; older journal lines remain readable.
- Short sessions remain visible as activity but are excluded from the weighted rate baseline until at least ten minutes of measured contiguous active drop exists.
- The power timeline uses fixed wall-clock minute slots. Missing minutes stay missing instead of being interpolated, and the visible window adapts to the actual session span up to ninety minutes.

## Transparent-window hardening and the rejected wgpu migration

- Transparent Windows windows now replace the shared Win32 window-class background brush with the stock black brush once at startup. On the blur-behind transparent windows used by the widget this makes the legacy GDI redirection surface harmless instead of letting it appear as a white backing sheet after compositor trouble. The change is presentation-local and does not alter global Windows or registry state.
- A complete wgpu/DX12 DirectComposition candidate was implemented and live-measured, but it is deliberately **not** shipped. In the live settings-window arrangement the candidate used about 261 MB private memory and 157 MB local GPU memory versus about 115 MB private and 31 MB GPU memory for the same glow UI. A ten-second CPU-delta sample also cost 1.781 CPU-seconds for the wgpu instance versus 0.078–0.344 CPU-seconds across the glow instances. These are machine-specific measurements, not universal constants, but the gap is structural enough to matter for a battery utility.
- The decisive reliability test was a controlled Intel display-adapter disable/enable cycle. The DX12 candidate logged `0x887A0005` (`device instance suspended`) and then panicked inside egui-wgpu while allocating an index staging buffer; the process exited. The glow instances remained alive, although external adapter restarts can still corrupt their presentation — exactly why controlled Toolkit display operations continue to use the phoenix exit/relaunch design instead of pretending any renderer survives driver teardown in-process.
- Vulkan was measured because it was much cheaper at the pure-device baseline (about 41–46 MB private and 10–15 MB GPU versus about 111–115 MB private and 76–80 MB GPU for DX12), but the eframe/Vulkan probe rendered black surfaces on this Intel driver. It is not a viable fallback here.
- Multiple short API-initiated sleep/resume cycles did **not** reproduce the original post-resume white-sheet wedge in either glow or DX12. Therefore the migration had no proven sleep benefit either. The production renderer remains glow/OpenGL; wgpu is not compiled into the shipped artifact.

## Tray registration resilience

- The first simple explanation — every force-kill leaves a dead GUID registration — was deliberately not kept as doctrine. A controlled harness showed Windows cleaning the registration in at least the ordinary force-kill case, and a successful GUID-only `NIM_DELETE` is not proof of a dead registration because it also deletes a live icon. Upstream Windows-shell practitioners still document crash/restart cases where deletion is required, so production startup retains a best-effort pre-delete guarded by the single-instance mutex.
- The confirmed structural hazards are broader: `tray-icon` silently swallows the initial `NIM_ADD` result and only retries on `TaskbarCreated`; the shell can transiently refuse calls around startup/resume; and validation safe mode intentionally bypasses the single-instance mutex, so a validation instance using the production GUID can steal the registration.
- Validation safe mode now uses a separate validation tray GUID automatically in every build flavor. The explicit hex override remains available for parallel validation instances; release production ignores it.
- Production startup now also runs a bounded recovery worker. It probes `Shell_NotifyIconGetRect` on a sparse backoff schedule for about ninety minutes and asks the UI thread to delete/rebuild the tray registration only while the shell still reports it missing. Validation safe mode is excluded because registration ownership there is intentionally multi-instance.

## Validation

- 527/527 Windows tests passed.
- Linux-target compile check passed.
- Live validation used an isolated validation-safe-mode instance and configuration directory beside the untouched production installation.
- A real unplug-to-plug session lasted approximately 16.5 minutes and unexpectedly contained a real 35-second sleep — a useful edge case rather than a failed test. The journal recorded the AC → battery → AC transitions and minute records in order, the sleep interval was subtracted, measured capacity-drop chains broke around sleep instead of attributing sleep drain to active use, and the partial charger-return minute used its real last-sample timestamp.
- At the inspection point the control center showed the honest measured rate 12.53%/h, average power 6.2 W, observed energy 1.2 Wh and foreground/mode context rows. The final first-session journal contained 17 minute records, average sampled power approximately 6.17 W, maximum sampled power 13.64 W, average CPU approximately 13.0%, endpoint capacity drop 1.156 Wh, and foreground context dominated by the validation app/terminal/browser-class processes actually used during the run.
- A second unplanned four-minute battery episode occurred while release work was compiling and tests were running. Its minute facts showed average CPU around 80%, average sampled power approximately 13.45 W and maximum sampled power 30.99 W — direct live evidence that the power-impact context is sensitive to real load rather than a static label.
- Populated journal snapshot loads were normally in the low single-digit milliseconds (about 0.3–6.4 ms in steady state; cold post-restart loads reached 12.2/29.8 ms in the validation log).
- The exact installer artifact below was tested over a running copy of the same build: exit 0, the running process terminated, both installed executable payloads matched the release hashes byte-for-byte, the configuration file hash was unchanged by installation, and the updated application restarted successfully. Silent installation intentionally skips post-install launch, so the updated copy was started explicitly after validation.
- Live tray recovery validation then used the production shell GUID externally. The initial registration probe succeeded 4.33 seconds after launch at rectangle `711,1830,766,1920`; a GUID-only `NIM_DELETE` removed it, after which `Shell_NotifyIconGetRect` immediately returned `0x80004005`; the rebuilt registration was probeable again 1.21 seconds later at the same rectangle while the application remained running. The production log contained both expected lines: `tray shell registration missing; requesting registration rebuild` and `tray shell registration still missing; rebuilding`.
- Transparent-window validation used a bright magenta/green backing. The final glow build logged `transparent-window setup: black class brush applied`, and the widget rendered its normal rounded translucent surface over that backing. During repeated validation launches the root sometimes first appeared as only its shadow/transparent shell until another UI surface or compositor activity forced a repaint; this remains an honest startup/compositor artifact to watch rather than proof that the black brush fixes the original wedge. Final release validation memory was approximately 109–112 MB private and 31 MB local GPU memory for the visible widget instance.
- Update-over-running validation was repeated on the final artifact below after the transparency hardening: installer exit 0, the running GUI process terminated, no GUI process remained immediately after installation, both installed payload hashes matched byte-for-byte, the production configuration SHA-256 remained `72CDF61AA22B22C51DD6478CE80AD9BE888488ABC85A550FAC39F070D7071136`, and the updated application was restarted successfully.
- Validation-GUID isolation was also checked live with a debug validation-safe-mode instance beside production: the production GUID and validation GUID were simultaneously probeable at distinct rectangles (`711,1830,766,1920` and `503,1707,553,1757`). After the validation process stopped, its registration disappeared while the production registration remained probeable.
- Post-update read-only hardware IPC still reached the already deployed 0.18.0 hardware service after the final artifact installation: protocol 1, all prerequisite capabilities available, live telemetry present (CPU package 53.0 °C, EC CPU 55 °C, fan 3667 rpm at raw duty 46), firmware automatic fan control unchanged, and RAPL writes still correctly refused while ThrottleStop is running. No fan, RAPL, machine-power or hardware-service behavior changed in this release.

## Agent-mode sleep investigation

The 35-second sleep inside validation was investigated because Agent mode was enabled in production. The Windows event log records Kernel-Power event 42 with `Sleep Reason: Button or Lid`. At the same time the active power scheme had lid-close action `Do nothing` on both AC and battery (`LIDACTION=0/0`), while the battery power-button action remained the system/default `Sleep` (`PBUTTONACTION DC=1`). Agent mode disables idle sleep and lid-close sleep; it does not override an explicit power-button press. A power-button-initiated sleep is therefore the consistent explanation unless the platform firmware bypassed the already-forced lid setting. If the desired behavior is to ignore the button as well, set the battery power-button action explicitly to **Do nothing** in the control center.

## Windows installer

`minibook-toolkit-0.19.0-setup.exe` (4,333,822 bytes)

SHA-256: `5E1623195ACCA7D8547652EC105A5F3CE4C7C1A7FBB00860A918B4F79FA4A7C6`

Payload SHA-256:

- `minibook-toolkit.exe` (6,701,056 bytes): `73FE8131D528ABD7304CC299EDA9D889195359498BF6CFC41D0616E4D70EBC12`
- `minibook-toolkit-hw.exe` (720,896 bytes): `8A4146C698AFD099CC015A2911297F57ADE1F7B8FB9A05427528E3ADA976C55E`

The installer is unsigned, so SmartScreen may warn. On machines where Smart App Control is in enforcement mode the unsigned installer may instead be blocked outright; that is a known distribution limitation, not something the installer attempts to bypass. It installs only for the current user and does not itself install or update the already deployed privileged hardware service runtime image. Settings can offer the explicit repair/update service path when appropriate.
