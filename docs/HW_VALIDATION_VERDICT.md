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

## Round 13 — fan duty-envelope expansion qualification (2026-12-25)

Method: the bounded autonomous ceremony `examples/fan_envelope_qual.rs` —
direct PawnIO EC access behind the cooperative mutex, production service in
automatic mode, write whitelist exactly {0x4B, 0x4F}, manual-bit
self-release on every exit path including panic, thermal abort at 80 C
(corroborated, see below), hard runtime cap. Evidence:
target/fan-qual/fan-qual-1798269352.jsonl (completed ceremony) plus three
aborted-attempt files and firmware-auto-duty-observe.csv in the same
directory.

### Measured answers

Up-sweep: duties 74, 76, 80, 84, 88 all accepted, rpm response monotonic
(4120 -> 4559 rpm), zero drift events across the entire completed ceremony.
**Duty 92 is accepted by the EC but the fan decelerates to a full halt** —
reproduced in two independent ceremonies with the write verified sticking
(no clamp, no override). 89..=91 remain unmeasured.

Down-sweep through the previously untested band: rotation sustained at 28
(1981 rpm), 24 (1657), 20 (1323), 16 (1006), 12 (650), 8 (392 rpm);
marginal stall zone at 4 (86 rpm with dropouts); stopped at 1 and 0.

Restart hysteresis, the decisive measurement: from a verified-stopped fan,
duty 8 does NOT restart rotation (0 rpm through the hold), duty 20 DOES
restart (1313 rpm), duty 32 restarts (2199 rpm). The validated write set
therefore becomes **{0} ∪ 20..=88**: every nonzero member can start
rotation by itself. Sustained rotation below 20 is physically possible
once spinning, but it is honestly excluded from the write set because no
state-independent contract can guarantee continuity there.

### Corrupted-read reality documented by the campaign itself

The first three attempts died to single-sample corrupted EC reads (a
stolen/desynchronized response byte surfacing as a wrong value — the byte
0x90 recurring in wrong slots), each time flanked by correct neighbors.
The completed ceremony used corroborated detectors: thermal abort and
drift abort both require two consecutive agreeing samples. Across 131
samples in the evidence base, every corruption was isolated; none ever
repeated. Production's existing tolerance posture (best-effort telemetry,
independent MSR thermal input) is validated as the correct architecture by
this campaign.

### Consequences baked into the implementation

MIN/MAX_VALIDATED_FAN_DUTY are now 20/88 with the evidence citations in
the constant documentation. The Quiet preset's floor moved 32 -> 20
(exploiting the now-proven restart-safe quiet band — roughly 2200 rpm to
roughly 1300 rpm at the low end). The settings curve editor envelope band
and the manual slider derive from the constants instead of restating them.
Contract tests updated; 403/403 pass on the windows target, linux-target
check clean.
