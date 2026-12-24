# Hardware control live-validation verdict — Chuwi MiniBook X (Intel U300)

Date: 2026-12-24. Rounds: 4 elevated single-UAC consolidated sessions. Zero unvalidated writes ever performed; every round left the machine in verified stock/automatic state.

## VERDICT SUMMARY

| Capability | Verdict | Evidence |
|---|---|---|
| PawnIO signed-module enforcement | VALIDATED | garbage blob rejected 0xC000000D; bitflipped signed blob rejected 0xC000A000; pristine accepted — reproduced every round |
| MSR telemetry (pkg temp, power) | VALIDATED | live readings throughout, e.g. pkg 44-50 C, 3.8-7.1 W |
| RAPL write path | VALIDATED | write applied, readback verified in-register, stock baseline captured atomically, restore verified, ownership evidence cleared (rounds 3r, 4) |
| ThrottleStop conflict honesty | VALIDATED | typed Conflict refusal live with correct user-facing detail; per-operation, not latched |
| EC read path | VALIDATED | 18/18 matrix green after spin-poll fix; live duty/rpm/temp telemetry |
| Fan control mechanics | VALIDATED | ownership marker (present+ours), manual-bit write+verify, bounded ramp 46→37 duty, RPM physically followed 2976→2595, sustained 8 s, verified release to automatic |
| Fan control sustained operation | PARTIAL — platform-contended | intermittent foreign/firmware override observed once (~1-2 s after engage in pass2); fail-closed defense detected and released correctly, machine left verified automatic |
| SCM service lifecycle | VALIDATED | install → START_PENDING → pipe ready → RUNNING → controlled stop with hardware release lines → uninstall exit 0; ms-scale startup progression logged |
| hwstate hardened dir | VALIDATED | SDDL fixed (GRGX), DACL read-back verified on real object; unprivileged degradation shape validated earlier |
| Keyboard backlight | CLOSED NEGATIVE (pre-rounds) | no supported control path established; honest NotProbed |

## The EC theft-race mechanism (root cause of rounds 1-3 flakiness)

- Healthy EC responses arrive in 0.4-4 ms; timed-out transactions never produce a late byte (1000 ms watch); passive noise is zero.
- thread::sleep granularity measured: sleep(250 us) wakes at ~660 us median; sleep(550 us) at ~1079 us. Sleep-polling cannot go tighter.
- Inline reads at ~660 us cadence: 18/18 success. ecproto at ~1079 us: ~90-100% failure. Mutex irrelevant. Cold start irrelevant.
- Verdict: a concurrent EC consumer (Windows ACPI stack traffic) collects response bytes within ~1 ms of production. Poll windows near that cadence lose; tighter windows win.
- Fix: spin-poll young transactions (first 8 ms, ~15-30 us effective cadence through the ioctl), sleep-based tail beyond. Confirmed by outcome: round-4 matrices 18/18 green, E2 raw stats 15/15 on fan_duty (med 977 us).

## The fan foreign-override event (pass2, round 4)

Control chain re-engaged after ThrottleStop kill; ~1-2 s after takeover the duty readback showed the firmware/platform value 46 against the verified control target. The controller detected the mismatch, refused to fight a foreign writer, released manual control, verified automatic, cleaned the marker. This is the designed safety behavior firing on a real event — the protection chain is validated by live fire, not just by inspection. Pass1 shows control can hold steadily for 8+ s when the platform thermal management does not intervene; sustained-operation semantics are therefore honestly "engage, hold while uncontended, release and report when the platform reasserts".

## Machine-cleanliness invariant

Every round ended with: fan in verified firmware-automatic control, RAPL at verified stock semantic fields, ownership markers cleaned (only rapl-baseline.json persists, by design), ThrottleStop restarted to the user's autostart state, no orphan processes. Verified after round 4.
