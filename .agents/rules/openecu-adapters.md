---
trigger: glob
globs: "**/src/adapters/**, **/src/normalize.rs, **/spec/openecu/**, **/tests/spec_corpus.rs, **/ULTRALOG_INTEGRATION.md"
---

### Adapter System (src/adapters/)

The adapter system reads the **OpenECU spec corpus** that this repository owns (see "OpenECU spec corpus"). The specs are compiled in and immutable for the life of the process: there is no network call, no disk cache and no refresh. Until 2026-11-23 there were three tiers — a background fetch from `openecualliance.org`, a 24-hour disk cache, then the embedded corpus — and `api.rs`, `cache.rs`, `RefreshResult`, `refresh_specs_from_api`, `specs_refreshed`, `spec_generation` and `get_spec_source` are all gone with them.

**Why they went, beyond tidiness.** The Alliance was retired and its domain will lapse. Any response that deserialized into `Vec<AdapterSpec>` was written to the disk cache and then shadowed the embedded corpus for 24 hours on every start — so once the name was free, whoever registered it could have overridden the specs on users' machines. The fetch was also unconditional at startup, against a host that no longer answers.

**A leftover on disk.** Installs that ran an older build may still have `{app_data_dir}/UltraLog/oecua_specs/`. Nothing reads or writes it now; it is a few hundred KB of orphaned JSON and no code removes it.

- **`types.rs`** - OpenECU Alliance spec types:
  - `AdapterSpec` - Log file format adapter definitions with channel specifications
  - `ProtocolSpec` - CAN/network protocol definitions for real-time streaming
  - `ChannelSpec` - Channel metadata (name, category, unit, min/max, precision)
  - `MessageSpec`, `SignalSpec` - CAN message and signal definitions
  - `ChannelCategory` - Categorization enum (Engine, Fuel, Ignition, etc.)

- **`registry.rs`** - Spec registry over the embedded corpus:
  - **Embedded specs** - Compile-time YAML from `spec/openecu/` via `include_str!`, parsed once into `LazyLock<Vec<_>>`
  - **Normalization maps** - Builds source_name → display_name mappings for field normalization
  - **Metadata lookup** - Provides channel metadata (category, unit, min/max, precision)
  - No locks and no generation counter: nothing can replace the specs at runtime, so `EMBEDDED_ADAPTERS` order is the only order and `test_normalize_rpm` asserts what actually ships

## OpenECU spec corpus (`spec/openecu/`) — load-bearing

UltraLog owns this corpus. It moved here when the OpenECU Alliance site was retired
(2026-11-22); `oecua.org`, its REST API and the `ClassicMiniDIY/OpenECUAlliance` and
`ClassicMiniDIY/OECUASpecs` repositories are gone or archived. **There is no upstream.**
Nothing validates these files but this repo.

**Nothing fetches it any more either.** The API client and the disk cache were removed on
2026-11-23; see "Adapter System" for what went and why. The app makes no network call for
spec data.

It was previously downloaded by `build.rs` into a gitignored `spec/OECUASpecs/`, so a
clean clone could not build without network access to an archived repository. That is
why it is vendored and tracked now. `build.rs` downloads nothing.

10 log adapters, 12 CAN broadcast protocols, 466 canonical channels. `registry.rs`
embeds every adapter and protocol with `include_str!`; `tests/spec_corpus.rs` fails if one
of those is not embedded. `channels.yaml` is not embedded — see "Known gaps" below.

**`branding.banner` was dropped from all 8 specs that had it (2026-11-23), and must not come
back without the files.** The eight `<vendor>-banner.png` images it named never existed: not
in any commit on any ref of the retired repository, not on disk in any of its checkouts, and
not in any of the 8 S3 buckets (both large ones enumerated in full). The retired site served
them from an empty directory, so `/api/assets/banners/*` was already dangling in production.
`branding.logo` and `branding.icon` are real and stay — those files are in
`spec/openecu/assets/`. Nothing in `src/` ever read `banner`, and two adapters (BMW,
MegaSquirt) never declared one, so the key was always optional.

### Channel Registry Contract

`spec/openecu/channels.yaml` is the canonical channel vocabulary and the **source of
truth**. `spec/openecu/SPECIFICATION.md` is generated from it — never hand-edit the
Markdown. The generator (`generate-spec-doc.ts`) did not come across; regenerating the
document means porting it or editing both in step.

- **An adapter channel's `unit` describes the log file, not the ideal.** If the vendor
  writes psi, the adapter says `psi`. Rewriting it to look canonical makes the spec lie
  about the file it is describing.
- **The conversion mandate lives in the registry.** When a log unit differs from the
  canonical one, the declaring entry carries `to_canonical: {scale, offset}` and a
  consumer computes `canonical = raw * scale + offset`. Adapter **channels** carry it (30
  of them) and so do CAN **protocol signals** (5, all BMW) — do not assume channels only.
- **Two ID pairs were split, not converted**: `fuel_flow` (l/h) vs `fuel_flow_mass`
  (g/s), and `knock_level` (volts) vs `knock_level_db` (decibels). Mass and volume flow
  are not inter-convertible without fuel density, and a dB scale is not linear in volts.
  Do not "unify" these.
- **31 aliases across 23 channels resolve but are deprecated** (`baro` →
  `barometric_pressure`, `dbw_position` → `etb_position`, ...). New adapter channels use
  the canonical ID.
- **A signal may carry `disputed: '<reason>'`** when the vendor's own documentation is
  self-contradictory. The validator downgrades that signal's overlap error to a warning.
  Use it to record a conflict, never to silence one you could resolve. Currently used
  **19 signals carry one**: 13 in `bmw-ms42-dme-broadcast`, 5 in `bmw-e8x-e9x-powertrain`
  and 1 in `haltech-elite-broadcast`. Only the Haltech one currently suppresses anything
  (an overlap), but a bit-layout edit inside any of the other 18 would be downgraded to a
  warning without comment — the newest and least verified part of the corpus is also the
  part most able to fail quietly.
- **BMW is the only OEM vendor in the corpus** (MS42, MS43, MS4x, E8x/E9x). Its specs
  come from community reverse engineering — the MS4X wiki and the E8x/E9x DBC merge
  project — not from a manufacturer document. Several signals carry `disputed` notes
  recording what the source itself flags as unverified. **Do not quietly resolve those.**

### Validation

`cargo test --test spec_corpus` checks every adapter and protocol against the registry
and against the serde types that consume it. It is a port of the OpenECU Alliance's
`validate-specs.ts`, which gated that repo's deploy. It catches unknown channel IDs,
category mismatches, missing conversions, unit misspellings, implausible CAN baud rates,
duplicate or out-of-range CAN IDs, overlapping signals, and signals that overflow their
frame.

Upstream ran two layers: zod schemas plus hand-written registry checks. Deserializing
into `AdapterSpec` / `ProtocolSpec` stands in for most of the schema layer, but the serde
types are deliberately permissive — `#[serde(other)]`, `#[serde(default)]`, plain `Vec`
and `String` where zod had bounds — so `tests/spec_corpus.rs` re-states those bounds
explicitly. Read its module comment for what is enforced and the two things that are not.

It is not decoration — on its first run upstream it found two real bugs nothing else
had: a signal overflowing the rusEFI status frame and an overlap in Haltech `0x477`.
Current state: **0 errors, 27 warnings** (deprecated aliases, two redundant
`to_canonical` declarations, and the one disputed Haltech overlap).

The upstream version also required a version bump plus a matching changelog entry for
any spec changed against `origin/main`, because external consumers pinned versions over
the API. That check was not ported: there is no API and no external consumer, and the
corpus now changes in the same commit as the code that reads it.

### Known gaps, all pre-existing

**Nothing applies unit conversions.** 30 channels across nine of the ten adapters
(`link-llg` has none) and 5 BMW protocol signals declare `to_canonical`.
`ChannelSpec::to_canonical` and `SignalSpec::to_canonical` now deserialize it — but no
parser reads it, and `conversion` and `source_unit` have never been read either. UltraLog
displays raw log units throughout. `tests/spec_corpus.rs` guards the data against being
dropped again; wiring it into the parsers changes displayed values and needs its own
change, verified against real logs.

**Protocol signal metadata is still dropped.** `SignalSpec` models neither `id`,
`reserved` nor `vendor_specific`, so the signal-to-canonical-channel mapping for ~1100
signals is validated by the test and then discarded by serde — the same data-loss class
`to_canonical` was in, and the `to_canonical` fix did not close it.

**`channels.yaml` is not embedded.** `registry.rs` embeds the adapters and protocols;
the canonical registry itself is read only by the test, so the shipped binary has no
access to it. That matters as soon as `to_canonical` is wired in, since the target unit
lives there. `tests/spec_corpus.rs` checks that every file under `adapters/` and
`protocols/` is embedded — not `channels.yaml`.

**Source-name collisions resolve by array order.** `build_normalization_map` and
`build_metadata_map` key one flat map on the lowercased `source_names` entry, so a name
two adapters both claim resolves to whichever appears LAST in `EMBEDDED_ADAPTERS`. In
this corpus **54 source names get conflicting display names and 43 resolve to different
canonical ids**: `"boost"` is `boost` or `mgp`; `"knock"` is `knock_level`,
`knock_level_db` or `knock_retard`; `"fuel flow"` is `fuel_flow` or `fuel_flow_mass` —
the two pairs the registry contract says must never be unified. The same column name
genuinely means different things in different vendors' logs, so the flat namespace is
wrong: normalization needs a per-adapter namespace keyed on the adapter actually matched
to the file. Until then `EMBEDDED_ADAPTERS` order is load-bearing and documented at its
definition; BMW sits first so that adding it changed no existing mapping. Only one of
the 54 collisions had a test (`test_normalize_rpm`), which is how this surfaced.
