# Frequency view

Status: questions answered by Cole (2026-12-16), all as recommended: Q1 a window from the range
bar, Q2 one channel, Q3 one window, Q4 hertz only, Q5 own FFT, Q6 greyed band. For 4.0.0 (roadmap item 13). A short
design: a window that reads a channel over a time range and changes no data.

## What it is for

A tuner looks for an oscillation and wants its rate: boost control hunting at 1.5 Hz, idle speed
hunting, closed-loop lambda cycling, a misfire at a fixed fraction of RPM, a wheel-speed signal
that rings. In the plot an oscillation is visible, but its frequency has to be counted by hand.
MegaLogViewer HD and MoTeC i2 show a spectrum of a channel over a range. Logs are sampled at
10-1000 Hz, so the view covers oscillations below a few hundred hertz, never knock (5-15 kHz).

## Design

Revised after a skeptical review (2026-12-16): amplitude, detrending, joins, ties, the order of
work for the update rate, cache keys and the entry point.

**F1. A window, opened from the range bar.** With a range selected (Shift+drag), the range bar
above the cards gets a *Frequency* button; it opens a window (`components::window`, like the lap
overlay) for that range. A range is required: the visible range changes on every pan and during
tracked playback, which would mean a transform per frame. The window follows a new range
selection while open and says "Select a range" when there is none. It has a channel picker: the
tab's selected log channels and computed channels that are one value per record of their file.
Log B and C channels are read in their own time at `t - offset_s`.

**F2. The samples.** From the raw column of the range, in this order:
1. **Refuse** a range that crosses a recording join (`ColumnStore::recordings()`), a time gap
   (`health::cut_at_gaps`, the rule Health and Knock Map use) or a filled stretch
   (`ColumnStore::filled()`, held Haltech sentinels): a join can step a value with no time gap,
   and that step puts false energy across the whole spectrum. The reason names the place, so the
   user can select one side.
2. **Ties**: samples with the same timestamp (Emerald) are averaged into one.
3. **Update interval** (F3) on these raw samples, before anything is resampled.
4. **Convert** each sample to the display unit (`unit_preferences`). For a reciprocal unit
   (L/100km to mpg) the amplitude depends on the level, so that channel stays in its own unit and
   the window says so.
5. **Resample** by linear interpolation to a grid at the median interval between distinct
   timestamps. NaN and infinite samples (raw data, lap channels) are left out and bridged. Note:
   formula channels write NaN as 0, so a missing reading there is a real spike to 0.
6. **Detrend** linearly (not only the mean): ECU signals drift, and the drift would fill the low
   bins.
7. Refuse fewer than 64 grid points, or more than 2^18 (about 4 min at 1 kHz; select less).

**F3. Held readings limit what is real.** Many channels update slower than the log rate (a CAN
wideband at 10 Hz inside a 100 Hz log); the staircase gives false peaks at the update rate and its
harmonics. `stats::effective_update_interval` on the raw samples estimates the update rate. It
measures value *changes*, so a coarse channel (coolant in whole °C) reads slower than it updates:
the spectrum above half the estimated update rate is therefore drawn greyed, with a line ("Changes
about every 0.1 s: above 5 Hz may be steps of held values"), not hidden (see Q6). A second line
always says that a peak can be an alias: the logger samples with no anti-alias filter, so a 30 Hz
oscillation in a 50 Hz log shows at 20 Hz.

**F4. The transform.** A Hann window, zero padding to at least 4 × the points (next power of
two), a real FFT, amplitude `2·|X| / Σw` over the real samples, in the display unit. A peak's
frequency and amplitude come from parabolic interpolation on the log magnitude of the three bins
round it, so a sine between bins still reads within about 2 %. Resolution is about 2/T (T the
range length), not the padded bin width; the window shows it ("resolution 0.2 Hz"). The x axis is
hertz (orders: see Q4).

**F5. Peaks are named, not judged.** Bins below 2/T are left out (what is left of the drift). The
three largest local maxima above 4 × the median amplitude of the shown band, at least 2/T apart,
are marked with frequency and period ("1.52 Hz · 0.66 s"). A click on the spectrum shows the value
there. No text says what a peak means.

**F6. FFT code.** A radix-2 FFT in `src/analysis/spectrum.rs` (about 80 lines, tested against
known sines), or the `rustfft` crate (see Q5).

**F7. Cost and cache.** One transform per change, kept in the window's state and drawn every
frame. Its key holds the file's `load_id`, the channel index, the range and the log's offset
(bits), and the display unit. Channel indices shift, so the cached spectrum is dropped wherever
`downsample_cache` is cleared (computed channel removed or edited, file removed, lap channels made
again, time-unit switch). At most 2^20 padded points, a few milliseconds.

**F8. Out of scope.** No spectrogram (frequency over time), no PDF/PNG export of the spectrum
(*Copy* as TSV only), no MCP tool, no filter built from the spectrum.

## Tests

- A synthetic 2.5 Hz sine at 100 Hz, and a 2.37 Hz one (between bins): peak frequency within
  resolution / 10, amplitude within 2 %.
- Uneven times (jittered ±20 %) and tied times (Emerald-like): the same peak.
- A sine on a linear ramp: no peak near 0 Hz.
- A 10 Hz staircase inside a 100 Hz log: the band above 5 Hz is greyed.
- Refusals: too few points, too many, a range across a `Log :` join, across a gap, across a filled
  stretch, a constant channel.
- The cache is dropped when a computed channel before the chosen one is removed.

## Questions

- **Q1. Where.** A window opened from the range bar (recommended: works beside the chart), or a
  tenth tool in the switcher?
- **Q2. Which channels at once.** One channel at a time (recommended: one amplitude axis), or all
  selected channels overlaid, each on its own scale?
- **Q3. Averaging.** One window over the whole range (recommended: the most frequency detail; the
  detrend and the low-bin cut deal with drift), or Welch averaging of overlapping segments (less
  noise, coarser frequency, one more setting)?
- **Q4. Orders.** Hertz only (recommended: at 3000 RPM order 1 is 50 Hz, above what most logged
  channels resolve), or also a per-revolution axis from the RPM channel's mean over the range?
- **Q5. FFT code.** Own radix-2 FFT (recommended: no new dependency, small and tested), or the
  `rustfft` crate?
- **Q6. Above the update rate.** Draw it greyed with the note (recommended: the estimate can be
  wrong for coarse channels), or hide it?
