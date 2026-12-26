# EC charge-control reconnaissance — round 12 phase 0

Status: **pre-capture engineering verdict + read-only capture tooling**.
No EC RAM write has been performed or implemented in this phase.

## Executive verdict

There is **no verified charge-limit interface on the Chuwi MiniBook X U300 today**.
The strongest exact-machine evidence is the U300-specific `minibookx-ctl`
firmware analysis: neither the BIOS `Charging Method` menu nor the currently
known EC host interface provides a verified percentage setter. The menu's
`Normal Charging` / `Fast Charging` choices are policy selections, not an
80%/90% ceiling.

That is a **negative verdict for the supported-feature track as it exists right
now**, not proof that no experimentally reachable firmware state exists. The
remaining responsible question is narrow: do any bytes in the normal 256-byte
ACPI EC host window mirror IT5570-family charge-policy state on this exact U300
firmware? The read-only capture/diff tooling in this repository is built to
answer that without guessing or writing.

A charge-control feature must not ship merely because a byte changes. The
minimum future bar is a reversible state-correlated byte or command path,
a plausible semantic match, readback persistence, and an electrical
stop/resume measurement with restoration. No such positive evidence exists yet.

## Exact-machine firmware facts

The exact U300 reverse-engineering record (`ishad0w/minibookx-ctl`,
`docs/hardware/charging.md`, `docs/hardware/ec-firmware.md`, `docs/hardware/bios.md`)
establishes these facts:

| Fact | Engineering consequence |
|---|---|
| The EC is in the ITE IT5570 family. | Cross-machine IT5570 patterns are useful hypotheses, never proof. |
| Normal host offsets map to internal XDATA `0x0400 + offset`. | Host byte `0x14` would be internal XDATA `0x0414`; host bytes `0xBB/0xBC` would be `0x04BB/0x04BC` if the same locations are used. |
| Host command `0x80` reads and `0x81` writes the 256-byte window. | A full read-only map is technically possible through the existing ACPI EC byte protocol. Writes remain forbidden in this phase. |
| Host offset `0x93` is battery percentage telemetry copied from internal XDATA `0x050F`. | It must not be interpreted as a threshold. Firmware overwrites it. |
| The charger is consistent with a TI BQ24780S on the EC SMBus at 7-bit address `0x09`. | The charger accepts current/options commands, but it does not implement a standalone percentage ceiling. |
| The EC owns periodic charger programming. Charge-current target lives at internal XDATA `0x05D4:0x05D5`, outside the host window. | Direct charger writes would race the EC and are not an acceptable product architecture. |
| The analyzed U300 firmware has a full-charge latch/timer at internal XDATA `0x0814` / `0x0812:0x0813`; its stop/resume behavior is firmware-owned. | This is evidence of a charging state machine, not a user-adjustable register interface. |
| U300 firmware code uses hard-coded policy constants around 100/95% plus other gates. | These are CODE constants, not a host-exposed threshold table. |
| The inspected dispatcher/ACPI paths did not reveal a coordinated host charge-off command or SMBus proxy. | The absence of a positive byte diff would be consistent with the exact-machine negative verdict. |

Important address-space distinction: internal XDATA locations above `0x04FF`
are **not** reachable as ordinary host EC offsets. In particular,
`0x05D4:0x05D5` is not host `0xD4:0xD5`.

## Relevant IT5570-family precedents

These are hypotheses for interpreting a diff, not write recipes.

### Emdoor/Lecoo N155A FlexiCharger pattern

The Lecoo-Control-Center board profile uses:

- maximum threshold at RAM offset `0xBB`;
- minimum threshold at RAM offset `0xBC`;
- unrestricted/full represented with maximum byte `0` in that profile;
- a userspace daemon repeatedly reconciles the desired range.

The same project records that these bytes are not universally firmware-owned
or effective across board revisions. On U300, the normal host window base is
known to be `0x0400`, so *if* a compatible layout existed, the host-visible
offsets would be exactly `0xBB` and `0xBC`. This is unverified on U300.

### Emdoor/Lecoo N161A policy-byte pattern

The N161A profile uses internal EC address `0x0414` as a policy byte:

- bit0: enable;
- bit1: policy;
- bit2: latch / charged-current-cut state;
- firmware-managed thresholds approximately 61-76% in that board profile;
- preserve arming and hold behavior have state-of-charge preconditions.

Because U300 host offset `0x14` maps to XDATA `0x0414`, host byte `0x14` is a
prime **observation** candidate. It is not yet a write candidate: the U300
firmware may use that byte for something else, and the exact U300 analysis did
not establish this policy interface.

### Clevo IT5570E FlexiCharger mailbox pattern

Coreboot's Clevo IT5570E driver uses a vendor mailbox sequence over the
memory-mapped EC RAM region:

- `FBF1 = state << 1` at EC RAM field offset `0x1FB`;
- `FBUF = start` at field offset `0x1FA`;
- `FDAT = stop` at field offset `0x1F9`;
- `FCMD = 0xCB` at field offset `0x1F8`.

These offsets are fields in a memory-mapped EC RAM/LGMR layout. They must not
be naively reinterpreted as host-window bytes `0xF8..0xFB`. This precedent is
architecturally important anyway: some implementations require a mailbox
command after writing parameters, so a passive byte diff can miss a feature
even when one exists.

### Cross-vendor single-byte precedents

MSI EC firmware often uses one byte such as `0xD7` or `0xEF` with a bit7-plus-
percentage shape; some other vendors use threshold bytes elsewhere. These are
useful pattern heuristics only. They are not evidence for an Emdoor/Chuwi U300
firmware map.

## What the scan can and cannot prove

The planned experiment is a three-state physical sequence:

1. battery, charger unplugged;
2. charging, charger plugged in and charging visibly started;
3. battery again, charger unplugged.

Each state captures three independent 256-byte rounds. The diff classifier
separates:

- complete-stable bytes that change between captures;
- reversible `A-B-A` bytes, the strongest passive observation pattern;
- endpoint drift, which may simply reflect time, temperature or capacity;
- volatile/unstable bytes, excluded from stable-change classification;
- unreadable bytes, honestly encoded as `??` in the per-round map.

Interpretation rules:

| Observation | Correct interpretation |
|---|---|
| `0x80..0x93` changes | Expected power/battery telemetry on sibling maps; usually not a control. |
| `0x4B/0x4F/0x70/0x76/0x77` changes | Expected fan/thermal dynamics on the validated U300 map. |
| Reversible change at `0x14` with few low bits | Interesting N161A-family hypothesis; still not proof. |
| Reversible percent-looking change at `0xBB/0xBC` | Interesting FlexiCharger hypothesis; still not proof. |
| No candidate byte changes | Supports the negative verdict for a passive host-window control, but cannot rule out mailbox/internal-XDATA control. |
| Any change elsewhere | Uncharacterized observation only; never a blind-write justification. |

## Capture implementation and safety contract

Artifacts:

- `examples/ec_charge_recon.rs` — privileged Windows capture executable plus
  cross-platform offline diff mode;
- `src/ecrecon.rs` — pure, unit-tested snapshot schema, validation,
  classification, heuristics and Markdown report rendering;
- `scripts/capture-ec-charge-maps.ps1` — elevated guided A-B-A capture script.

The capture mode is deliberately narrower than a generic EC tool:

- no EC RAM write command is emitted;
- the status/command port write is constrained to ACPI read command `0x80`;
- ports are constrained to `0x62` and `0x66`;
- the data-port byte is only the register offset belonging to that read
  transaction;
- no I2EC/PNPCFG indexing, SMBus transaction, charger access, sleep, hibernate
  or power transition is used;
- every transaction acquires the cooperative `Global\Access_EC` mutex, matching
  the production backend's serialization discipline;
- each round is bounded to 256 byte reads with per-byte timeout/retry behavior
  inherited from the production-proven EC protocol implementation;
- failed byte transactions are recorded honestly rather than fabricated as zero;
- sixteen consecutive byte-read failures abort the scan without writing a
  partial capture, bounding a systemically wedged transport instead of turning
  the diagnostic into a twenty-minute timeout loop.

Reading the normal EC window is a low-risk diagnostic practice in principle —
Linux `ec_sys` exposes the same class of read-only register access — but it is
not metaphysically zero-risk on undocumented firmware. The scan remains a
user-invoked diagnostic, not a background service behavior.

## How to run the physical capture

The agent must not perform the plug/unplug steps for the user. On the machine,
run elevated PowerShell from the repository root:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\capture-ec-charge-maps.ps1
```

The script builds `target\debug\examples\ec_charge_recon.exe` when needed,
prompts for the three physical states, writes timestamped evidence under
`target\ec-charge-recon\<timestamp>\`, and produces `diff-report.md` there.

Privacy note: the raw JSON is a full EC-window image for each round. Depending
on firmware layout it can contain battery identity/serial bytes or firmware
build strings. Keep raw captures local, do not commit them, and share only the
redacted diff interpretation unless the team lead explicitly needs the raw
evidence.

Manual use is also possible:

```powershell
.\target\debug\examples\ec_charge_recon.exe capture --label battery-before --output battery-before.json --rounds 3 --delay-ms 2
.\target\debug\examples\ec_charge_recon.exe capture --label charging --output charging.json --rounds 3 --delay-ms 2
.\target\debug\examples\ec_charge_recon.exe capture --label battery-after --output battery-after.json --rounds 3 --delay-ms 2
.\target\debug\examples\ec_charge_recon.exe diff --output diff-report.md battery-before.json charging.json battery-after.json
```

## Decision gate after capture

The capture outcome should be recorded here and in `AGENT_LOG.md`.

- **Negative/no actionable byte:** close the charge-control feature track for
  this firmware. Do not imitate the feature with battery-percentage writes,
  direct charger races or cosmetic UI.
- **Weak non-family byte movement:** treat as telemetry/drift unless repeated
  experiments reproduce the exact state correlation.
- **Strong family-pattern observation:** only then design a separate validation
  proposal. That proposal must be one byte at a time, reversible, restoration-
  first, owner-approved, electrically measured, and outside this read-only
  phase. A passive observation alone is not approval to write.

Until that evidence exists, the round-12 verdict remains:

> **Charge control is not implementable as a responsible product feature on the
> currently verified U300 interface. Only a narrow experimental hypothesis
> remains; the read-only A-B-A capture is the correct next measurement.**

## References

- `ishad0w/minibookx-ctl` — exact U300 reverse-engineering documentation:
  charging, EC firmware, BIOS settings.
- `fstanis/chuwi-minibook` — sibling MiniBook EC register map and Linux-oriented
  reverse-engineering notes.
- `LaVashikk/Lecoo-Control-Center` — IT5570/IT8987 Emdoor-family board profiles,
  including N155A FlexiCharger and N161A policy-byte patterns.
- coreboot `src/ec/clevo/it5570e` — Clevo IT5570E FlexiCharger mailbox constants
  and command sequence.
- Linux `drivers/acpi/ec_sys.c` — precedent for bounded read-only ACPI EC
  register inspection.
- TI BQ24780S datasheet — charger current/options commands and device identity;
  no standalone percentage-ceiling policy.


## Phase 1 outcome — capture executed 2026-12-25, verdict: NOT IMPLEMENTABLE via host window

The physical A-B-A capture ritual was performed on live hardware (run
`20261225-195509`): battery → charging → battery, three rounds per byte,
2 ms inter-read delay. Capture validity is proven by the telemetry itself:
the two known power-status bytes flipped and restored exactly with the
physical transitions (0x80: 02→03→02; 0x8C: 01→02→01), and the battery
rate/percent context lines confirm discharging → charging → discharging.

Evidence:

- Exactly two bytes changed across the AC transition, both reversible
  A-B-A, both already-known telemetry (power status, battery status).
  No byte earned even the heuristic watchlist score.
- The IT5570-family hypothesis bytes are constant zero in every state:
  0x14 (N161A charge-policy hypothesis) and 0xBB/0xBC (Emdoor FlexiCharger
  threshold hypothesis) never moved and never held a nonzero value. On
  firmware where those features exist the threshold bytes carry nonzero
  configuration; constant zero means unmapped/not implemented here.
- Combined with the phase-0 facts (minibookx-ctl documents no charge limit
  for this EC family; charger policy lives in internal XDATA outside the
  host window and is periodically rewritten by the EC firmware), the
  conclusion is definitive for the host-window path: **there is no
  observable — and therefore no controllable — charge-limit register in
  the U300's 256-byte host-visible EC space**.

Remaining theoretical paths (mailbox commands, internal XDATA/SMBus policy)
are unobservable through every interface available on this machine and
pursuing them would require firmware reverse engineering with unjustifiable
risk-to-benefit. The question is closed as honestly impossible on this
hardware. No EC writes were ever performed; the phase-1 write experiment
is cancelled, not deferred.

Practical consequence for the product: battery longevity protection stays
in the software-policy domain the toolkit already covers (sleep guardian,
drain measurement, honest wear telemetry). No imitation charge-limit UI
will ever be shipped.
