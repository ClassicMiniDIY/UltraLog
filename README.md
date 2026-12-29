# UltraLog

<img width="500" alt="UltraLog Banner" src="https://github.com/user-attachments/assets/9924e8ae-ace8-4b16-a8d6-cbf456a8bc62" />

A high-performance, cross-platform ECU log viewer written in Rust.

![CI](https://github.com/ClassicMiniDIY/UltraLog/actions/workflows/ci.yml/badge.svg)
![License](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)
![Version](https://img.shields.io/badge/version-4.2.0-green.svg)

---

## Overview

UltraLog is an **independent, open-source** desktop application designed for automotive tuners, engineers, and enthusiasts who need to analyze ECU (Engine Control Unit) log data. Built with Rust for maximum performance, it handles large log files (millions of data points) smoothly using advanced downsampling algorithms while maintaining visual accuracy.

**Purpose:** UltraLog exists to provide **data interoperability** for the automotive tuning community. It reads standard export formats (CSV, binary logs) from various ECU systems, enabling users to analyze their own vehicle telemetry data in a unified, cross-platform tool without vendor lock-in.

**Key Benefits:**
- **Fast** - Handles massive log files without lag using LTTB downsampling
- **Universal** - Supports multiple ECU formats in one unified interface for cross-platform data analysis
- **Cross-platform** - Runs natively on Windows, macOS, and Linux
- **Accessible** - Color blind mode, High contrast, keyboard focus and status icons on every message
- **Open** - AGPL-3.0 licensed with documented format specifications for community benefit

---

## Screenshots

![Log Viewer in Night Drive](docs/screenshots/chart-night.png)
*Log Viewer in Night Drive: a Haltech pull with RPM, MAP, TPS and ignition timing.*

| Ultra | Color blind mode |
| --- | --- |
| ![The same chart at Ultra intensity](docs/screenshots/chart-ultra.png) | ![The same chart in Color blind mode](docs/screenshots/chart-cvd.png) |

| Lambda Delay table | Export dialog |
| --- | --- |
| ![Lambda Delay table with confidence badges](docs/screenshots/lambda-delay.png) | ![Export dialog with Paper and Graphite sheets](docs/screenshots/export-dialog.png) |

---

## Features

### Data Visualization
- **Multi-channel overlay** - Plot up to 10 data channels simultaneously on a single chart
- **Normalized display** - All channels scaled 0-1 for easy comparison regardless of original units
- **Min/Max legend** - Peak values displayed for each channel at a glance
- **Find by condition** - Type a formula such as `RPM > 4000 && TPS > 80` (`Ctrl/Cmd + F`) and step through the places where it is true with Enter or `Ctrl/Cmd + G`; they are marked on the chart
- **Markers and notes** - Press `M` to mark the cursor position or the selected range with a note; markers come back when you open the log again, show in PDF and PNG exports, and can be exported for someone else
- **Range statistics** - `Shift`+drag on the chart (or **Range stats** beside the record counter) and the channel cards show Min, Mean, Max and Change for that range; zoom to it or copy the numbers as a table, `Shift`+click to clear
- **Real-time cursor values** - Legend shows live values at cursor position with proper units
- **Values at the pointer** - Move the mouse over the chart for a line and a box with every channel's value at that point, without clicking (turn it off in Settings → Chart)
- **One channel list** - The Channels panel starts with one searchable list: your favourites (the star) first, then computed channels (marked ƒ), channels with data, and empty channels last. Enter adds the first match
- **Compact channel cards** - One line per selected channel above the chart. Min, max and the jumps are in the hover card and the card menu, with **Colour**, **Move to plot** and **Remove from the chart**. Settings → Chart → **Compact channel cards** gives you the large cards back
- **Chart toolbar** - **Select range** (no Shift needed), **Zoom out**, **Zoom in**, **Fit log** and **Follow** above the plots. Right-click a plot to add a marker, start or end a range, or open the Frequency view
- **High-performance rendering** - LTTB (Largest Triangle Three Buckets) algorithm reduces millions of points to 2,000 while preserving visual fidelity
- **Stacked plot areas** - Split the chart into up to 10 independent vertically-stacked panels, each with its own Y-axis and channel set — ideal for comparing channels with wildly different scales
- **Plot layouts** - Save the plot mode, plot areas, their heights and channels under a name, then apply that layout to any log in one click. Channels match by name, so a layout made on one log works on the next

### Timeline and Playback
- **Interactive timeline** - Click anywhere on the chart or use the scrubber to navigate
- **Playback controls** - Play, pause, stop with adjustable speed (0.25x, 0.5x, 1x, 2x, 4x, 8x)
- **Follow** - The view goes with the cursor in playback, scrubbing, steps and jumps. A pan pauses it, and the **Follow** button above the chart brings the view back. You can pan and zoom while it is on
- **Linked time** - Stacked plots share one time range; **Independent time** gives each plot its own
- **Manual time input** - Type a specific time in seconds to jump directly to that position

### Multi-File Support
- **Tab-based interface** - Open multiple log files with Chrome-style tabs. The tabs are on screen in every tool
- **Drag and drop** - Drop files onto the window to load them. A file dropped while another loads is queued
- **Overview on open** - A log you open starts on the **Overview** view: engine speed, throttle, load and lambda, when the log has them. Settings → Logs → **Open a log with** gives you the empty chart back
- **Recent files** - **File → Open recent** and the start screen list the last ten logs you opened
- **Reopen closed tab** - **View → Reopen closed tab** (`Ctrl/Cmd + Shift + W`) brings back the last tab you closed, while its log is loaded
- **Per-tab state** - Each tab maintains its own channel selections and view settings
- **Duplicate detection** - Prevents loading the same file twice
- **Frequency view** - Select a range and click **Frequency** to see the spectrum of a channel: boost hunting, idle oscillation or closed-loop cycling show as peaks with their frequency and period
- **Log compare** - Overlay up to two more logs in the same tab: channels group by name, log B is dashed and log C dotted in the same colour on a shared scale, with a time offset and **Align at cursor** per log to line up the pulls

### Unit Conversion
Configurable units for 9 measurement categories:
- **Temperature** - Kelvin, Celsius, Fahrenheit
- **Pressure** - kPa, PSI, Bar
- **Speed** - km/h, mph
- **Distance** - km, miles
- **Fuel Economy** - L/100km, MPG
- **Volume** - Liters, Gallons
- **Flow Rate** - L/min, GPM
- **Acceleration** - m/s², g
- **AFR/Lambda** - Air-Fuel Ratio, Lambda

### Export Options
- **Export dialog** - PDF or PNG on a light **Paper** or dark **Graphite** sheet, remembered per format (`Ctrl/Cmd + E`)
- **One sheet for every tool** - lockup, title, time range and record counts, the chart or table, its legend or colour scale, and a footer with version and date
- **PDF with real text** - A4 landscape, fonts embedded, so `−`, `λ`, `°` and non-Latin channel names print and stay selectable; PNG is 1920×1080
- **Copy image** - the chart or table alone, ready to paste into a document
- **Always colour-blind safe** - exports use the colour-blind safe palette whatever your app settings are
- **CSV data export** - in the Log Viewer, pick **CSV** in the export dialog to write the selected channels (log and computed) as a spreadsheet: a `Time (s)` column, the channel names as shown in the legend, values in your display units, for the **full log** or the chart's **visible range**. While comparing two logs, log B's channels are sampled at log A's records (empty outside log B) and tagged `A ·` / `B ·`

### Computed Channels
- **Formula-based virtual channels** - Create custom channels from mathematical expressions
- **Time-shifting support** - Reference past/future values with index offsets (`RPM[-1]`) or time offsets (`Boost@-0.5s`)
- **Reusable library** - Save formulas as templates to use across different log files
- **Full expression support** - All standard math functions: `sin`, `cos`, `sqrt`, `abs`, `max`, `min`, etc.
- **Example formulas:**
  - `RPM * 0.5` - Simple arithmetic
  - `"Manifold Pressure" - "Barometric Pressure"` - Quoted channel names with spaces
  - `RPM[-1] - RPM` - RPM change from previous sample
  - `max(AFR1, AFR2)` - Maximum of two channels
  - `sqrt(TPS * MAP)` - Complex calculations

### Additional Tools
- **Scatter Plot** - XY scatter visualization for channel correlation analysis
- **Histogram** - 2D heatmap visualization with configurable grid sizes for analyzing channel distributions, coloured with the theme's colour-blind safe maps
- **Show in log** - Select a Histogram or Scatter Plot cell, then click **Show in log**: the Log Viewer steps through the places where the log was in that cell
- **MCP Server** - Built-in Model Context Protocol server lets Claude Desktop (or any MCP client) read your logs and drive UltraLog — load files, select channels, run every analysis (table generators, histogram, spectrum, pulls, health, laps), set up cars, tracks and markers, and compare logs — via `http://localhost:52453/mcp`. Setup and the tool list: wiki *Claude and MCP*
- **Table Generators** - Mine logged events into tuning tables. Each is a tool tab beside Histogram (⌘4 / ⌘5 / ⌘6), with setup in the **Setup** panel and CSV, clipboard, PNG and PDF export:
  - **Lambda Delay Table** - time from injector pulse-width steps to the wideband response, binned by RPM × load, for closed-loop O2 delay tables (ms, engine cycles or ignition events)
  - **Acceleration Enrichment Table** - tip-in lean/rich excursion depth, duration and a suggested starting correction, binned by RPM × throttle rate, with lambda-delay compensation from a table generated in the same session
  - **Fuel Correction Table** - the fuel change per cell that would have put measured lambda on target, from steady-state samples only, with the ECU's own fuel trims folded in. Paste your fuel table to bin on its own breakpoints and copy back a corrected table in the same layout; cells with a lean-out risk (large corrections, high injector duty, low fuel pressure) keep their value
  - Auto-suggested channel roles, per-cell sample counts and confidence, multi-log accumulation, event inspector with jump-to-time, CSV export and tab-separated clipboard copy
- **Pulls (virtual dyno)** - Finds the full-throttle pulls in every open log and draws up to 8 of them over RPM, with any channel (boost, AFR, timing) below. Enter the car's weight for estimated wheel power and torque. Gears are measured from the log, or typed or worked out from the gearbox when the log has no speed. Cars are saved. Exports to PDF, PNG and CSV
- **Health report** - Every log is checked when it opens: lean under load, injector duty, fuel pressure, knock, coolant, battery voltage, trigger errors, lost sensor readings and ECU warning lamps. The file card shows how many things to check, and the report steps through the places. It also lists the checks that could not run, and why
- **Review bar** - After **Show in the Log Viewer** from Health or Pulls, a bar above the chart names the finding, counts the places ("3 of 31"), steps to the next and previous place and goes back to the tool
- **Knock Map** - Knock events over RPM × load (⌘9): knocks counted and the worst timing taken out per cell. Reads a knock counter, a retard channel or both, and every cylinder of a per-cylinder set. Events while the engine starts or stops are left out
- **Starter views** - The empty chart offers ready-made stacked plots for the channels a log has (Overview, Fuel, Boost, Ignition and knock, Temperatures and pressures, Track). **Same scale** puts a value and its target, such as lambda and its target, on one range
- **Lap timing** - A start/finish line on the Track Map, lap and sector times, the best and theoretical best lap, the time gained or lost against a reference lap as a channel, and two laps overlaid over distance. Saved tracks keep the line and splits for the next session
- **Tune tables** - TunerStudio writes the tune the ECU ran into MLG logs (Speeduino, rusEFI, MegaSquirt). Histogram, Fuel Correction and Knock Map take their table from it with **From tune**, without a paste. **File → Open tune…** (or drop an `.msq`) attaches another tune
- **Analysis Tools** - Built-in signal processing and statistics:
  - **Filters** - Moving average, Kalman filter, and other signal processing tools
  - **Statistics** - Min/max, percentiles, standard deviation calculations
  - **AFR Analysis** - Air-Fuel Ratio analysis with target comparison
  - **Derived Channels** - Calculated channels from existing data
- **Channel names** - **Use standard channel names** maps ECU-specific channel names to standard names (e.g., "Act_AFR" → "AFR") for cross-ECU comparison. Add names of your own in the **Channel names** window, or with **Rename channel…** on a channel's right-click menu and card menu

### Getting Around
- **Tool row in three groups** - **View** (Log Viewer, Scatter Plots, Histogram), **Check** (Health, Pulls) and **Tune** (Fuel Correction, Knock Map, Lambda Delay, Accel Enrichment). `Ctrl/Cmd + 1` to `9` open the same tools as before
- **Side panels** - **Files**, **Channels** (in the Log Viewer) or **Setup** (in every other tool), **Analyze** and **Settings**. Panel sections close to a title and a one-line summary, and the app remembers which ones you keep open
- **Undo** - `Ctrl/Cmd + Z`, or the **Undo** button on the message, for: delete a plot, apply a plot layout, apply a starter view, delete a computed channel template, reset channel names, and Show in log
- **Keyboard shortcuts window** - **Help → Keyboard shortcuts** (or the `?` key) lists every key. Menus and tooltips show the keys of your platform
- **What moved** - **Help → What moved in 4.2** lists the controls that have a new place. It opens once on the first launch after an update from an older version
- **Messages** - Messages queue. An error stays until you close it or newer messages replace it. A disabled button says why

### Night Drive Look
- **Ultra intensity** - one slider from **Stealth** (quiet greys, the default) through **Night Drive** and **Neon** to **Ultra** (glow, gradients and a grid floor under the chart), in the menu bar and in Settings. It never changes data colours or text contrast
- **Built for data** - one cyan accent, a sunset redline, mono numbers, and heatmaps on perceptual colour maps (no rainbow)

### Accessibility
- **Color blind mode** - Okabe-Ito series colours, cividis and blue/orange heatmap maps, dashed and labelled lines, a white cursor and stronger text contrast
- **High contrast** - black grounds, white text and outlined controls, with the neon effects off
- **Keyboard focus** - a visible focus ring after Tab or arrow navigation; every status message shows an icon and words, never colour alone
- **Font scaling** - Four font sizes (S, M, L, XL) for improved readability
- **Fonts** - Outfit for the interface, Saira for titles, JetBrains Mono for numbers, Noto for Devanagari, Bengali and Arabic
- **Toast notifications** - Non-intrusive feedback for user actions
- **Multilingual support** - 15 languages including English, Spanish, German, French, Italian, Portuguese, Chinese, Japanese, Hindi, Arabic, Bengali, Russian, Urdu, and Indonesian

---

## Supported ECU Formats

### Haltech - Full Support
- **File type:** CSV exports from Haltech NSP software
- **Features:** 50+ channel types with automatic unit conversion
- **Supported data:** Pressure, temperature, RPM, throttle position, boost, ignition timing, fuel trim, and more

### ECUMaster EMU Pro - Full Support
- **File type:** CSV exports (semicolon or tab-delimited) from EMU Pro software
- **Features:** Hierarchical channel paths, automatic unit inference
- **Note:** Native `.emuprolog` binary format not supported; export to CSV from EMU Pro

### RomRaider - Full Support
- **File type:** CSV exports from RomRaider ECU logging software
- **Features:** Automatic unit extraction from column headers, Subaru ECU parameter support
- **Supported data:** Engine speed, load, AFR corrections, timing, knock, temperatures, and all standard Subaru ECU parameters

### Speeduino / rusEFI - Full Support
- **File type:** MegaLogViewer binary format (`.mlg`)
- **Features:** Binary format parsing with field type detection, no fixed channel limit (current rusEFI firmware logs over 1,000 channels)
- **Supported data:** All standard Speeduino/rusEFI channels with timestamps

### AiM - Full Support
- **File type:** XRK/DRK binary format (`.xrk`, `.drk`)
- **Features:** Pure Rust binary parser for AiM motorsport data loggers
- **Supported devices:** MXP, MXG, MXL2, EVO5, MyChron5, and other AiM data acquisition systems
- **Supported data:** All logged channels with lap times, GPS data, and metadata

### Link ECU - Full Support

- **File type:** Link log format (`.llg`)
- **Features:** Binary format parser for Link G4/G4+/G4X ECUs
- **Supported data:** All ECU parameters including RPM, MAP, AFR, ignition timing, temperatures, and custom channels

### Emerald ECU - Full Support

- **File type:** Binary format (`.lg1` data + `.lg2` channel definitions)
- **Features:** Native binary format parser for Emerald K6/M3D ECUs
- **Supported devices:** Emerald K6, M3D, and compatible ECU models
- **Supported data:** RPM, TPS, MAP, lambda sensor, ignition advance, injector duration, boost PWM, load site, air and coolant temperature, and more
- **Units:** MAP is shown in kPa. The EM Soft logger pressure setting must be kPa or bar; other settings are not yet supported
- **Note:** Both `.lg1` (data) and `.lg2` (channel definitions) files must be in the same directory

### MegaSquirt / Honda Tuning Studio - Full Support

- **File type:** CSV datalogs exported from TunerStudio
- **Features:** Automatic channel and unit extraction, boolean value parsing (MIL lamp ON/OFF), anomalous first-row timestamp handling
- **Supported devices:** MegaSquirt MS1, MS2, MS3, MS3Pro, Honda Tuning Studio, and any TunerStudio-compatible ECU
- **Supported data:** RPM, MAP, TPS, injector duration/duty, ignition timing, ECT, IAT, AFR, battery voltage, boost, VSS, gear, and all logged channels

### TunerStudio MSL - Full Support

- **File type:** Tab-delimited legacy ASCII datalogs (`.msl`) from TunerStudio's Data Logging menu, and from third-party dashes that write the same dialect
- **Features:** Units read from the row beneath the header, optional firmware/capture-date preamble, `MARK` lines skipped, blank and non-numeric fields carried forward from the last known value, clock columns (`GPS Time`) converted to seconds since midnight, monotonic time enforced across concatenated sessions
- **Supported devices:** Speeduino, MegaSquirt, and any ECU logged through TunerStudio or RealDash (for example a Speeduino logged over Bluetooth by RealDash)
- **Supported data:** RPM, MAP, TPS, MAT, CLT, AFR/AFR2, EGO corrections, pulse width, VE, duty cycle, boost, and GPS latitude/longitude/altitude — GPS logs drive the Track Map out of the box
- **Note:** This is the tab-delimited `.msl` format. TunerStudio's comma-delimited CSV export is handled by the MegaSquirt parser above

### BlueDriver OBD-II - Full Support

- **File type:** CSV exports from BlueDriver Bluetooth OBD-II scanner app
- **Features:** Automatic channel and unit detection from BlueDriver live data exports
- **Supported data:** All OBD-II PIDs logged by BlueDriver including RPM, speed, coolant temp, MAF, fuel trims, O2 sensors, and more

### Woolich Racing Tuned - Full Support

- **File type:** CSV exports from Woolich Racing Tuned (WRT) flash-tuning software
- **Features:** `HH:MM:SS.mmm` timestamp normalization, boolean channel parsing (`Clutch In` True/False), unit inference, trailing-comma handling
- **Supported devices:** Yamaha, Kawasaki, Suzuki, Honda, and BMW sportbike ECUs flashed/logged via the WRT datalogger
- **Supported data:** RPM, TPS, IAP (intake air pressure), AFR, Gear, Clutch In, Coolant Temp, IAT, and all logged channels

### MHD Tuning - Full Support

- **File type:** CSV datalogs exported from the MHD Tuning flashing/logging app
- **Features:** Skips the leading `#` metadata block (`#Ecu CALID`, `#Ecu PRGID`, `#VIN`), UTF-8 BOM handling, unit extraction from column headers, MHD degree notation normalized (`(*C)` -> °C, `(*CRK)` -> °CRK)
- **Supported devices:** BMW N54, N55, S55, B58 and other platforms flashed with MHD
- **Supported data:** Boost and boost target, wastegate duty, RPM, coolant and intake temps, per-cylinder timing correction, lambda/AFR per bank, fuel rail pressure, load, gear, torque, and all logged channels

### Motorsport Electronics - Full Support

- **File type:** CSV exports from the ME Tuner software (ME221/ME442 ECUs)
- **Features:** Unit inference from channel names (raw ADC and status channels stay unitless), seconds-based `Time` column detected ahead of RomRaider's millisecond convention so timestamps scale correctly, works with any channel list picked in ME Tuner
- **Supported devices:** ME221 and ME442 — common on turbo/supercharged MX-5s, Ford Focus ST150, Honda S2000, Toyota Starlet, and Mitsubishi Evo builds
- **Supported data:** RPM, MAP, TPS, sync status, and all channels logged by ME Tuner

### DynamicEFI EBL WhatsUp - Full Support

- **File type:** CSV exports from DynamicEFI's EBL WhatsUp software (modified GM TBI systems)
- **Features:** `HH:MM:SS` RUNTIME timestamp handling at 1-second resolution, Y/N flag and P/N gear-indicator mapping to numeric values, trailing-comma handling
- **Supported data:** BLM, BPC, INT, and the other GM TBI channel abbreviations, plus all logged channels

### Locomotive Datalogger - Full Support

- **File type:** CSV exports with a `TimeStamp:` / `Customer:` / `UnitNumber:` metadata header
- **Features:** Wall-clock timestamp parsing from day-of-week-prefixed data rows, metadata capture (customer, unit number, software part number and version)
- **Supported data:** All channels recorded by the datalogger

### RaceChrono - Full Support

- **File type:** CSV v3 session exports from the RaceChrono / RaceChrono Pro lap-timing app (Android/iOS)
- **Features:** GPS, phone-sensor, and OBD/CAN channels merged on a unix-time base; duplicate column names disambiguated by source (`speed (gps)` vs `speed (calc)`); paused-and-resumed multi-fragment sessions; `.C` temperature notation normalized to °C; GPS Track Map works out of the box (lap detection, channel-colored track polyline)
- **Supported data:** Latitude, longitude, altitude, speed, bearing, and fix quality from GPS; accelerometer, gyroscope, and magnetometer axes; lap and fragment numbers; and any OBD/CAN channels the session logged (RPM, oil temp, throttle, and more)
- **Note:** Export the session as **CSV v3** from RaceChrono — the other RaceChrono export formats (`.vbo`, `.rcz`, CSV v1/v2) are not supported

### Torque Pro - Full Support

- **File type:** `trackLog-*.csv` exports from the Torque Pro OBD-II app (Android)
- **Features:** Millisecond `Device Time` base (falls back to the clock part when Excel re-saved the column as `mm:ss.0` or the phone wrote a non-English month name, and to `GPS Time` last); a phone clock that steps back (time-zone crossing, DST) does not drop rows; `-` readings carry the last value forward; PID columns the car never answered are hidden, so a "log all PIDs" session shows only real data; a header row repeated after a logging restart starts a new section in the same log; GPS Track Map works out of the box
- **Supported data:** Phone GPS (latitude, longitude, speed, altitude, bearing) and accelerometer, plus every OBD-II and custom PID Torque logged (RPM, coolant and intake temperatures, fuel trims, O2 sensors, boost, and more)
- **Note:** A file that holds only the header row means Torque recorded no samples in that session. UltraLog reports this instead of opening an empty log

### Tactrix OpenPort 2.0 (standalone logging) - Full Support

- **File type:** `logNNNN.csv` files that the OpenPort 2.0 writes to its microSD card when a `logcfg.txt` is in the card's root
- **Features:** Reads the `time` column as seconds and starts the log at 0; leaves out the `sample` row counter; units for the standard Mazda MZR parameter names (`RPM`, `ECT`, `IAT`, `MAP`, `BARO`, `VSS`, `LAMBDA_ACT`, `SPARKADV`, ...)
- **Supported data:** Every parameter your `logcfg.txt` logs. A parameter name outside the standard MZR set loads with no unit, because the scaling in `logcfg.txt` decides it

### Other CSV logs - Generic Fallback

- **File type:** any comma, semicolon, tab or pipe separated log that no format above claims
- **Features:** finds the header row (after a short preamble), an optional units row and the time column (`Time`, `Timestamp`, `Elapsed`, ...); reads the time unit from the header (`Time (ms)`) and assumes seconds when none is given, says so when the file loads and lets you switch between seconds and milliseconds in the Files panel; text-only columns are skipped
- **Note:** Tune and project files (`.msq`, `.mjlj`, DTAfast maps, MaxxECU saves) are refused with a message that names them

### Coming Soon
- AEM
- MaxxECU
- MoTeC

---

## Installation

### Pre-built Binaries

Download the latest release for your platform from the [Releases](https://github.com/ClassicMiniDIY/UltraLog/releases) page:

| Platform            | Download                   | Notes              |
| ------------------- | -------------------------- | ------------------ |
| Windows x64         | `ultralog-windows.zip`     | Windows 10/11      |
| macOS Intel         | `ultralog-macos-intel.dmg` | macOS 10.15+       |
| macOS Apple Silicon | `ultralog-macos-arm64.dmg` | M1/M2/M3/M4 Macs   |
| Linux x64           | `ultralog-linux.tar.gz`    | Most distributions |

**Windows:**
1. Download and extract `ultralog-windows.zip`
2. Run `ultralog.exe` (releases up to 3.1.0 named it `ultralog-windows.exe`)
3. You may see a SmartScreen warning on first run - click "More info" → "Run anyway"

**macOS:**
1. Download the `.dmg` for your Mac
2. Open it and drag UltraLog to your Applications folder
3. Launch UltraLog from Applications. Releases are signed and notarized, so Gatekeeper does not block them

**Linux:**
1. Download and extract: `tar -xzf ultralog-linux.tar.gz`
2. Run: `./ultralog-linux`

On Windows and Linux, later updates install from inside the app (Help → Check for Updates) and keep the file name you use. On macOS the app opens the new DMG for you to drag to Applications.

### Building from Source

**Prerequisites:**
- [Rust](https://rustup.rs/) (latest stable version)
- Platform-specific build tools (see below)

**Linux Dependencies (Ubuntu/Debian):**

```bash
sudo apt-get update
sudo apt-get install -y \
    build-essential \
    libxcb-render0-dev \
    libxcb-shape0-dev \
    libxcb-xfixes0-dev \
    libxkbcommon-dev \
    libssl-dev \
    libgtk-3-dev \
    libglib2.0-dev \
    libatk1.0-dev \
    libcairo2-dev \
    libpango1.0-dev \
    libgdk-pixbuf-2.0-dev
```

**macOS Dependencies:**

```bash
xcode-select --install
```

**Windows Dependencies:**
- Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
- Select "Desktop development with C++" workload

**Build Steps:**

```bash
# Clone the repository
git clone https://github.com/ClassicMiniDIY/UltraLog.git
cd UltraLog

# Build release version (optimized)
cargo build --release

# The binary will be at:
# - Windows: target/release/ultralog.exe
# - macOS/Linux: target/release/ultralog
```

---

## Quick Start Guide

1. **Launch UltraLog** - Double-click the application or run from terminal

2. **Load a log file** - Either:
   - Use **File → Open Log File...** (`Ctrl/Cmd + O`), or click **Select a file** in the **Files** panel
   - Drag and drop a log file onto the window
   - Pick a log from **Recent files** on the start screen, or from **File → Open recent**

3. **Select channels** - The log opens on the **Overview** view. Click a channel in the list at the top of the **Channels** panel to add it to the chart (up to 10)

4. **Navigate the data** -
   - Click anywhere on the chart to move the cursor
   - Use the timeline scrubber at the bottom
   - Use playback controls to animate through the data

5. **Customize your view** -
   - Change units in **Settings → Units**
   - Use **Follow** above the chart: the view goes with the cursor, and a pan pauses it
   - Set the look in **Settings → Appearance** (**Ultra intensity**, **Font size**) and **Settings → Accessibility** (**Color blind mode**, **High contrast**)

---

## User Guide

### Interface Overview

UltraLog has an activity bar on the far left. It switches the side panel:

**Activity Bar Panels:**
- **Files** - The loaded files, **Select a file**, and a card for each log that did not load
- **Channels** / **Setup** - The second panel. In the Log Viewer it is **Channels**: the channel list, then the sections Plots, Starter views, Find, Markers, Plot layouts, Compare and Computed Channels. In every other tool it is **Setup**: the controls of that tool
- **Analyze** - Analysis Tools, the table tools, Laps, Computed Channels and Export
- **Settings** - Eight sections with a filter box: Units, Chart, Appearance, Accessibility, Channel names, Logs, Updates, Language

**Tool row:**
The tools are in three groups. `Ctrl/Cmd + 1` to `9` open the same tools as in older versions, whatever the order in the row.
- **View** - Log Viewer, Scatter Plots, Histogram
- **Check** - Health, Pulls
- **Tune** - Fuel Correction, Knock Map, Lambda Delay, Accel Enrichment

**Help:**
- **Help → Keyboard shortcuts** (or the `?` key) lists every key
- **Help → What moved in 4.2** lists the controls that have a new place since older versions

**Undo:**
`Ctrl/Cmd + Z` (or **Edit → Undo**, or the **Undo** button on the message) restores the state before these actions: delete a plot, apply a plot layout, apply a starter view, delete a computed channel template, reset channel names, and Show in log. The key does nothing while a text field has the focus.

### Loading Log Files

**Supported file extensions:** `.csv`, `.log`, `.txt`, `.mlg`, `.xrk`, `.drk`, `.llg`, `.lg1/.lg2`

UltraLog automatically detects the ECU format based on file contents:
- **Haltech:** Identified by `%DataLog%` header
- **ECUMaster:** Identified by semicolon/tab-delimited CSV with `TIME` column
- **RomRaider:** Identified by comma-delimited CSV starting with `Time` column
- **Speeduino/rusEFI:** Identified by `MLVLG` binary header
- **AiM:** Identified by `<hCNF` tag in XRK/DRK files
- **Link ECU:** Identified by `lf3` magic bytes in LLG files
- **Emerald:** Identified by `.lg1` and `.lg2` file pair
- **Woolich Racing Tuned:** Identified by comma-delimited CSV starting with a `Log Time` column of `HH:MM:SS.mmm` timestamps

**Loading multiple files:**
- Each file opens in its own tab
- Switch between tabs by clicking them
- Close tabs with the × button. The log stays loaded
- **View → Reopen closed tab** (`Ctrl/Cmd + Shift + W`) brings back the last tab you closed
- The same file cannot be loaded twice

**When a log opens:**
- It starts on the **Overview** view: engine speed, throttle, load and lambda, when the log has them. A message offers **Undo**
- To start on an empty chart, set Settings → Logs → **Open a log with** to **Empty chart**

**Recent files:**
- **File → Open recent** and the start screen list the last ten logs you opened
- A file that is no longer in its folder is greyed, with **Remove**

**When a log does not load:**
- The **Files** panel shows a card with the reason, and the buttons **Retry**, **Copy details**, **Report issue** and **Dismiss**

### Visualizing Data

**Selecting channels:**
1. The channel list is at the top of the **Channels** panel. Use the search box to filter channels by name; Enter adds the first match
2. Click a channel name to add it to the chart (turns blue when selected)
3. Click again to remove it from the chart
4. Up to 10 channels can be displayed simultaneously
5. Click the star on a channel to add it to your favourites. Favourites are listed first in every log
6. Computed channels applied to the log are in the same list, marked ƒ. Channels with no data are at the end
7. In stacked mode, a channel you click goes to the active plot: the plot you last clicked

**Channel cards:**
- Each selected channel has a one-line card above the chart
- Min, max and the jumps to them are in the hover card and in the card menu
- The card menu also has **Colour**, **Move to plot**, **Rename channel…** and **Remove from the chart**
- Settings → Chart → **Compact channel cards** switches between the one-line cards and the large cards

**Understanding the chart:**
- All channels are normalized to 0-1 range for easy comparison
- The legend shows:
  - Channel name with color indicator
  - Min/Max values for the entire log
  - Current value at cursor position with units

**Zooming and panning:**
- The toolbar above the plots has **Select range**, **Zoom out**, **Zoom in**, **Fit log** and **Follow**
- **Fit log** shows the whole log
- Click and drag to pan the view
- The scroll wheel pans the view. With Settings → Chart → **Scroll to zoom** on, it zooms the time axis
- **Select range**, then a drag on a plot, selects a range for the statistics. `Shift`+drag does the same
- Right-click a plot for **Add marker here**, **Start range here**, **End range here**, Zoom to range, Frequency and **Fit log**
- Stacked plots share one time range. **Independent time** in the Plots section gives each plot its own

### Comparing Logs

Overlay one or two more logs on the current tab, for example the same pull before and after two tune changes:

1. Load the logs and open the tab of the first one (log **A**)
2. In the Channels panel, use **Add log to compare…** in the **Compare** section (or **File → Compare with…**). **Open file…** loads a log that is not open yet. The first log added is **B**, the second **C**; a log keeps its letter until you remove it
3. Pick channels as usual. Each channel brings its match from every compared log along, grouped by name (with **Use standard channel names** on, `Engine Speed` groups with `RPM`). Log B is drawn dashed and log C dotted in the same colour, and a group shares one scale so the higher peak looks higher
4. Use the **Log A | B | C** switch to add a channel that only another log has. A card marked "not in B" or "not in B, C" has no match there
5. Line each log up with its own offset (drag, type, or −1 / −0.1 / +0.1 / +1 s), or with **Align at cursor**: put the cursor on an event in log A, click that log's **Align at cursor**, then click the same event in that log. Esc cancels

The legend, the direct labels and the channel cards tag every series **A**, **B** or **C**. Legend values come from each log at the cursor and stay blank where a log has no data. Exports draw each log in its own stroke, tag the legend and give one line per log with its file and offset.

### Timeline and Playback

**Timeline controls (bottom of window):**
- **Play/Pause** - Start or pause data playback
- **Stop** - Stop playback and return to beginning
- **Speed selector** - Choose playback speed (0.25x to 8x)
- **Timeline scrubber** - Drag to seek through the data
- **Time input** - Type a specific time in seconds

**Follow:**
Follow replaces cursor tracking. Turn it on with the **Follow** button above the chart, or with Settings → Chart → **Follow the cursor**.
- The view goes with the cursor in playback, scrubbing, steps and jumps
- You can pan and zoom while it is on. A zoom changes the width that Follow keeps
- A pan pauses it. The button then reads **Follow (paused)**; click it to go back to the cursor
- **Window** under the setting is the width of the view a log opens at while Follow is on

### Unit Preferences

Access via **Settings** panel → **Units**. Changes apply immediately to all displayed values.

| Category     | Options                     |
| ------------ | --------------------------- |
| Temperature  | Kelvin, Celsius, Fahrenheit |
| Pressure     | kPa, PSI, Bar               |
| Speed        | km/h, mph                   |
| Distance     | km, miles                   |
| Fuel Economy | L/100km, MPG                |
| Volume       | Liters, Gallons             |
| Flow Rate    | L/min, GPM                  |
| Acceleration | m/s², g                     |

**Note:** Unit conversion is applied at display time only - original data is never modified.

### Channel Names

Standard channel names map ECU-specific channel names to standardized names, making it easier to compare data across different ECU systems. Older versions called this field normalization.

**Enable/Disable:** Settings panel → Channel names → **Use standard channel names**

**Example mappings:**
- "Act_AFR", "AFR1", "Aft" → "AFR"
- "MAP", "Boost_Press" → "Manifold Pressure"
- "RPM", "Engine_Speed" → "Engine RPM"

**Names of your own:**
1. Open the **Channel names** window: Settings panel → Channel names → **Edit channel names…**. Or use **Rename channel…** on a channel's right-click menu in the channel list, or on its card menu; the window opens with that channel filled in
2. In **Name in the log**, type the channel's name or pick it with **From this log…**
3. In **Show as**, type the name to show or pick one with **Standard names…**
4. Click **Add**. The change applies immediately to channel names
5. **Remove all** removes all names of your own. **Undo** brings them back

While **Use standard channel names** is off, the window says so and offers **Turn on**. Your names are kept, and show when it is on.

### Computed Channels

Computed channels (also called virtual or math channels) allow you to create custom data channels from mathematical formulas. These formulas can reference existing log channels and use standard math functions.

**Accessing the Manager:**
- **Analyze** panel → Computed Channels → **Manage library**
- Or the **Computed Channels** section of the Channels panel in the Log Viewer

**Creating a Computed Channel:**
1. Click **+ New** in the Computed Channels window (or **New** in the Analyze panel)
2. Enter a **Name** for your channel (e.g., "Boost Delta")
3. Enter a **Formula** using channel names and math operators. The **Insert** buttons put their text at the caret; a function goes round a selection. **Channel…** inserts a channel of the open log
4. Read the result under the formula. UltraLog checks the formula as you type; there is no Validate button. The preview covers the whole log: the record count, Min, Avg, Max and the first values
5. Enter a **Unit** for display (e.g., "kPa", "psi", "%")
6. Optionally add a **Description** for reference
7. Click **Save and add to chart** to save the channel to the library, apply it to the open log and put it on the chart. Click **Save to library** to save it only

A formula that names a channel the open log does not have can still be saved with **Save to library**. A formula error blocks both saves, and the reason is shown above the buttons.

**Quick Create** in the Computed Channels window makes a formula from a pattern (Rate of Change, Moving Avg, % Deviation). It asks for the channel first.

**Formula Syntax:**

**Basic operators:** `+`, `-`, `*`, `/`, `^` (power)

**Conditions:** `<`, `<=`, `>`, `>=`, `==`, `!=` give 1 (true) or 0 (false); combine them with
`&&` (and), `||` (or) and `!` (not); `if(condition, a, b)` gives `a` when the condition is true,
else `b`. A missing reading (NaN) is not true, `!` of it is not true either, and it fails every
comparison, so `!=` and `!(...)` around a comparison are true for it (`RPM != 0` keeps a missing
RPM). `!` binds tighter than a comparison: write `!(RPM > 3000)`, not `!RPM > 3000`. Comparisons
do not chain: write `a < b && b < c`, not `a < b < c`. A result that is NaN or infinite is
written as 0. `if` is reserved: quote a channel named `If` (`"If"`).

**Math functions:** `sin`, `cos`, `tan`, `sqrt`, `abs`, `max`, `min`, `exp`, `ln`, `log10`, `floor`, `ceil`, `round`

**Time windows:** `smooth(x, 0.5)` is the mean of `x` over a centred window of 0.5 seconds;
`rate(x, 0.5)` is its change per second over the same window. The window is a number, in seconds.

**Wheel power (hp, estimated):** `accel_hp(speed, kg, seconds)` accelerates the car,
`aero_hp(speed, cd, m2)` works against air drag and `roll_hp(speed, kg, crr)` against rolling
resistance; `lb(x)` converts pounds to kg. A speed channel is read in the log's own unit (km/h, mph,
m/s, knots, ft/s), also inside `smooth`, `abs`, `min` and `max`. Math with `*`, `/` or `^` on a speed
is read as km/h: on a log in another unit, convert in the same formula (`(A + B) / 2 * 1.609344`) or
you get an error. A channel with no speed unit is an error too. Wind, road grade and the inertia of wheels and engine are ignored.

**Channel references:**
- Simple names: `RPM`, `TPS`, `MAP`
- Names with spaces (use quotes): `"Manifold Pressure"`, `"Coolant Temp"`

**Time-shifting:**
- Index offset: `RPM[-1]` (previous sample), `RPM[+1]` (next sample)
- Time offset: `Boost@-0.5s` (value 0.5 seconds ago), `AFR@-0.1s` (value 100ms ago)

**Example Formulas:**

```text
RPM * 0.5
Simple arithmetic - half the RPM value

"Manifold Pressure" - "Barometric Pressure"
Gauge pressure calculation (quoted names with spaces)

RPM - RPM[-1]
RPM change from previous sample

max(AFR1, AFR2)
Maximum of two AFR sensors

if(RPM > 3000 && TPS > 80, AFR, 0)
AFR at high rpm and wide throttle, 0 elsewhere

sqrt(TPS * MAP / 100)
Complex calculation

rate(Boost, 0.5)
Boost rate of change (kPa/second)

accel_hp(Speed, 720, 0.5) + aero_hp(Speed, 0.48, 1.4) + roll_hp(Speed, 720, 0.015)
Estimated wheel power; put in your own mass, drag and rolling resistance
```

**Using Computed Channels:**
1. Create a formula and click **Save and add to chart**. The channel is applied to the open log and drawn
2. For a template already in the library, click **Apply** in the Computed Channels window to add it to the current log
3. The computed channel appears in the channel list of the Channels panel, marked ƒ
4. Select it like any other channel to add to the chart, or click **+ Chart** in the Computed Channels window

**Library Management:**
- Templates are saved globally and persist between sessions
- Stored in: `~/.config/ultralog/computed_channels.json` (Linux), `~/Library/Application Support/UltraLog/computed_channels.json` (macOS), `%APPDATA%\UltraLog\computed_channels.json` (Windows)
- Edit or delete templates from the Computed Channels window
- Templates can be reused across different log files

### Exporting

1. Open the **Export** dialog: File → Export..., the Export section of the **Analyze** panel, or `Ctrl/Cmd + E`
2. Choose **PDF** or **PNG**
3. Choose the sheet: **Paper** (light, prints cleanly) or **Graphite** (dark grey). UltraLog remembers the theme for each format
4. Click **Export PDF** / **Export PNG** and choose where to save, or **Copy image** to put the chart or table on the clipboard

What each tool exports:
- **Log Viewer** - the visible time range of the chart, every selected channel with its unit in the legend
- **Scatter Plots** - both density plots side by side
- **Histogram** - the grid as the tool shows it (custom ranges, sample filters and minimum hits applied)
- **Lambda Delay / Accel Enrichment / Fuel Correction** - the table with values, count badges and edge labels

### Scatter Plot Tool

The scatter plot tool visualizes the relationship between two channels.

**To use:**
1. Click **Scatter Plots** in the tool row (group **View**), or press `Ctrl/Cmd + 2`
2. Open the **Setup** panel
3. Select the X-axis channel with the channel picker: type to search, suggested channels are first
4. Select the Y-axis channel
5. Data points are plotted showing correlation between the two channels

With no axes picked, the tool offers starter setups such as **Lambda against RPM** and **MAP against RPM** when the log has the channels.

Click a cell for its numbers, then **Show in log**: the Log Viewer's Find is set to that cell's X and Y ranges and steps to the first place. It replaces the Find condition; **Undo** brings the old one back. The button is disabled, with the reason, for a cell with a computed channel.

**Use cases:**
- Correlate AFR vs. manifold pressure
- Compare throttle position vs. engine load
- Identify tuning anomalies

### Histogram Tool

The histogram tool creates 2D heatmap visualizations for analyzing channel distributions.

**To use:**
1. Click **Histogram** in the tool row (group **View**), or press `Ctrl/Cmd + 3`
2. Open the **Setup** panel
3. Select X-axis channel
4. Select Y-axis channel
5. Optionally select Z-axis channel for color coding
6. Choose grid size (16x16, 32x32 or 64x64, or custom columns and rows)
7. Toggle between **Hit Count** and **Average Z** modes

With no axes picked, the tool offers starter setups such as **Lambda over RPM × MAP** when the log has the channels.

**Features:**
- Cells on the theme's sequential colour map (cividis in Color blind mode); empty cells are hatched
- Cell statistics on hover/click
- **Show in log** - select a cell, then click **Show in log**: the Log Viewer steps through the places where the log was in that cell's X and Y ranges. The filters that are on are part of the search
- Cursor position tracking during playback
- Analyze data distributions and correlations
- **Formula filter** - keep only samples where a formula is true, e.g. `abs(TPS - TPS@-0.2s) < 2` (steady throttle); combined with the range filters. Presets (steady throttle, not in fuel cut, engine warm, closed or open loop) appear when the log has the channels. An invalid formula filters nothing and shows its error. The Fuel Correction tool has the same filter, where an invalid formula stops the run.
- **Histogram templates** - save the axes, cell mode, grid, Data Range, minimum hits and filters under a name in the Setup panel, then apply them to the next log in one click. Channels match by name, like plot layouts. A pasted table is not saved in a template

### Analysis Tools

The Analysis Tools panel provides built-in signal processing and statistical analysis.

**To use:**
1. Click the **Analyze** icon in the activity bar
2. Click **Open analysis panel**. The **Analysis Tools** window opens
3. Choose a category: All, Filters, Statistics, AFR, or Derived
4. Each tool is a card with its name and one line on what it is for. Click a card to open it. One card is open at a time
5. Pick the channels on the open card. Its numbers are under **Advanced**, with their units
6. Click **Run**, or **Run & Chart** to run the analysis and add the result to the chart. **+ Chart** adds a result to the chart later

A card that cannot run says why: a channel is not picked, or the log does not have it.

**Categories:**
- **Filters** - Moving average, Kalman filter, signal smoothing
- **Statistics** - Min/max, percentiles, standard deviation, variance
- **AFR** - Air-Fuel Ratio analysis with target comparison
- **Derived** - Calculate new channels from existing data

### Accessibility Features

**Color blind mode:**
- Enable via Settings panel → Accessibility → **Color blind mode**
- Series use the 8 Okabe-Ito colours; heatmaps use cividis and a blue/orange diverging map
- Lines past the palette repeat dashed, then dotted, and the chart labels each line at its end
- The cursor turns white so it never matches a series

**High contrast:**
- Enable via Settings panel → Accessibility → **High contrast**
- Black grounds, white text, outlined controls; turns off glow, gradients and the grid floor

**Ultra intensity:**
- The theme menu at the end of the menu bar (it shows the current level), or Settings panel → Appearance → **Ultra intensity**
- 0-100 with stops at Stealth (default), Night Drive, Neon and Ultra
- Changes only the chrome; data colours and text contrast stay the same

**Font Scaling:**
- Access via Settings panel → Appearance → **Font size**
- Four sizes available: S (Small), M (Medium - default), L (Large), XL (Extra Large)
- Scales all UI text for improved readability
- Settings persist across sessions

**Language Selection:**
- Access via Settings panel → Language
- 15 languages supported: English, Spanish (Español), German (Deutsch), French (Français), Italian (Italiano), Portuguese Brazil (Português Brasil), Portuguese Portugal (Português Portugal), Chinese Simplified (简体中文), Japanese (日本語), Hindi (हिन्दी), Arabic (العربية), Bengali (বাংলা), Russian (Русский), Urdu (اردو), and Indonesian (Bahasa Indonesia)
- Language preference persists across sessions
- UI text and menus update immediately when language is changed

---

## Keyboard Shortcuts

**Help → Keyboard shortcuts** (or the `?` key) shows this list in the app, with the keys of your platform. The keys do nothing while a text field has the focus.

| Action     | Shortcut       |
| ---------- | -------------- |
| Open file  | `Ctrl/Cmd + O` |
| Close tab (the log stays loaded) | `Ctrl/Cmd + W` |
| Reopen the last closed tab | `Ctrl/Cmd + Shift + W` |
| Undo | `Ctrl/Cmd + Z` |
| Export     | `Ctrl/Cmd + E` |
| Find by condition | `Ctrl/Cmd + F` |
| Next / previous place | `Ctrl/Cmd + G` / `Ctrl/Cmd + Shift + G` |
| Add a marker at the cursor or on the selected range | `M` |
| Open the Settings panel | `Ctrl/Cmd + ,` |
| Switch tool: Log Viewer, Scatter Plots, Histogram, Lambda Delay, Accel Enrichment, Fuel Correction, Pulls, Health, Knock Map | `Ctrl/Cmd + 1` to `Ctrl/Cmd + 9` |
| Switch side panel: Files / Channels or Setup / Analyze | `Ctrl/Cmd + Shift + F` / `C` / `T` |
| Step the cursor one record (10 records with `Shift`) | `Left` / `Right` |
| Jump to the start / end of the log | `Home` / `End` |
| Play/Pause | `Space`        |
| Stop playback | `Escape`       |
| Keyboard shortcuts window | `?` |

The digits follow the fixed tool order in the table, not the order of the grouped tool row. The playback and cursor keys act only in a tool that shows the timeline.

**Mouse on the chart:**

| Action     | Mouse          |
| ---------- | -------------- |
| Move the cursor | Click |
| Select a range for statistics | `Shift` + drag, or **Select range**, then a drag |
| Clear the range | `Shift` + click |
| Plot menu | Right-click |

---

## Tech Stack

| Component        | Technology                                                                                                     |
| ---------------- | -------------------------------------------------------------------------------------------------------------- |
| Language         | Rust (Edition 2024, MSRV 1.95)                                                                                            |
| GUI Framework    | [eframe](https://github.com/emilk/egui/tree/master/crates/eframe) / [egui](https://github.com/emilk/egui) 0.37 |
| Charting         | [egui_plot](https://github.com/emilk/egui/tree/master/crates/egui_plot) 0.38                                   |
| File Dialogs     | [rfd](https://github.com/PolyMeilex/rfd) 0.18                                                                  |
| Image Processing | [image](https://github.com/image-rs/image) 0.25                                                                |
| PDF Generation   | [printpdf](https://github.com/fschutt/printpdf) 0.12                                                            |
| Export rendering | [vello_cpu](https://github.com/linebender/vello) 0.2 / [skrifa](https://github.com/googlefonts/fontations) 0.44 |
| Icons            | [Phosphor](https://phosphoricons.com) via egui-phosphor 0.14                                                   |
| Serialization    | serde / serde_json 1.0                                                                                         |
| Error Handling   | thiserror 2.0                                                                                                  |
| Logging          | tracing / tracing-subscriber 0.3                                                                               |

---

## Development

```bash
# Run in debug mode (faster compile, slower runtime)
cargo run

# Run in release mode (slower compile, faster runtime)
cargo run --release

# Run the parser test utility
cargo run --bin test_parser -- path/to/logfile.csv

# Run tests
cargo test

# Check code formatting
cargo fmt --all -- --check

# Run lints
cargo clippy -- -D warnings
```

### Project Structure

```
UltraLog/
├── src/
│   ├── main.rs            # Application entry point
│   ├── app.rs             # Main application state and logic
│   ├── state.rs           # Core data types and structures
│   ├── units.rs           # Unit conversion system
│   ├── normalize.rs       # Field name normalization
│   ├── computed.rs        # Computed channels system
│   ├── expression.rs      # Formula parsing and evaluation
│   ├── parsers/           # ECU format parsers
│   │   ├── haltech.rs     # Haltech CSV parser
│   │   ├── ecumaster.rs   # ECUMaster CSV parser
│   │   ├── romraider.rs   # RomRaider CSV parser
│   │   ├── speeduino.rs   # Speeduino MLG parser
│   │   ├── aim.rs         # AiM XRK/DRK parser
│   │   ├── link.rs        # Link ECU LLG parser
│   │   ├── emerald.rs     # Emerald ECU parser
│   │   ├── bluedriver.rs  # BlueDriver OBD-II parser
│   │   ├── mhd.rs        # MHD Tuning parser
│   │   ├── msl.rs         # TunerStudio MSL (legacy ASCII) parser
│   │   ├── tactrix.rs     # Tactrix OpenPort standalone log parser
│   │   ├── torque.rs      # Torque Pro trackLog CSV parser
│   │   └── woolich.rs     # Woolich Racing Tuned CSV parser
│   ├── analysis/          # Analysis tools
│   │   ├── filters.rs     # Signal processing filters
│   │   ├── statistics.rs  # Statistical analysis
│   │   ├── afr.rs         # AFR analysis tools
│   │   └── derived.rs     # Derived channel calculations
│   ├── ipc/               # MCP inter-process communication
│   │   ├── commands.rs    # IPC command/response types
│   │   ├── handler.rs     # Command handler implementation
│   │   └── server.rs      # TCP server for MCP bridge
│   ├── mcp/               # Model Context Protocol server
│   │   ├── server.rs      # MCP HTTP server (58 tools)
│   │   └── client.rs      # GUI client for IPC
│   └── ui/                # User interface components
│       ├── activity_bar.rs        # VS Code-style activity bar
│       ├── files_panel.rs         # Files panel
│       ├── channels_panel.rs      # Channels panel
│       ├── tools_panel.rs         # Tools panel
│       ├── settings_panel.rs      # Settings panel
│       ├── chart.rs               # Main chart and LTTB algorithm
│       ├── histogram.rs           # Histogram tool
│       ├── scatter_plot.rs        # Scatter plot tool
│       ├── analysis_panel.rs      # Analysis tools panel
│       ├── timeline.rs            # Playback controls
│       └── ...
├── assets/              # Icons and fonts
├── exampleLogs/         # Sample log files for testing
└── Cargo.toml           # Project manifest
```

---

## Troubleshooting

### "File format not recognized"
- Ensure the file is from a supported ECU system
- For ECUMaster, export to CSV from EMU Pro software (native `.emuprolog` not supported)
- Check that the file is not corrupted

### "Application won't start on macOS"
- Right-click the application and select "Open"
- Go to System Preferences → Security & Privacy and allow the app
- If downloaded from the internet, you may need to remove the quarantine flag:
  ```bash
  xattr -d com.apple.quarantine /path/to/ultralog
  ```

### "Chart is slow or laggy"
- UltraLog handles large files well, but extremely large files (100MB+) may need a moment to process
- Try closing other applications to free up memory
- Ensure you're running the release build, not debug

### "Channels show wrong units"
- Check your unit preferences in Settings → Units
- Some ECU systems report data in specific units - UltraLog attempts to convert automatically but may need manual adjustment

### "My ECU format isn't supported"
- Open an issue on [GitHub](https://github.com/ClassicMiniDIY/UltraLog/issues) with a sample log file
- Include the ECU system name and software version used to export

---

## Legal Notices

### License

This project is licensed under the GNU Affero General Public License v3.0 (AGPL-3.0) - see the [LICENSE](LICENSE.md) file for details.

### Trademark Disclaimer

UltraLog is an independent, open-source project created for **interoperability purposes** under fair use principles. This software reads data log files exported by various ECU systems to enable users to analyze their own vehicle data.

The following trademarks are the property of their respective owners:

- **Haltech** is a trademark of Haltech Engine Management Systems
- **ECUMaster** and **EMU Pro** are trademarks of ECUMaster
- **AiM**, **MXP**, **MXG**, **MXL2**, **EVO5**, and **MyChron5** are trademarks of AiM Technologies
- **Link ECU** is a trademark of Link Engine Management Ltd
- **Emerald** and **Emerald ECU** are trademarks of Emerald ECU Ltd
- **Speeduino** is a trademark of the Speeduino project
- **rusEFI** is a trademark of the rusEFI project
- **RomRaider** is a trademark of the RomRaider project
- **Subaru** is a trademark of Subaru Corporation
- **MegaSquirt** is a trademark of Bowling and Grippo
- **BlueDriver** is a trademark of Lemur Vehicle Monitors
- **MHD** is a trademark of MHD Tuning LLC
- **Woolich Racing** and **Woolich Racing Tuned** are trademarks of Woolich Racing
- **Tactrix** and **OpenPort** are trademarks of Tactrix Inc.
- **Mazda** and **MX-5** are trademarks of Mazda Motor Corporation
- **Torque Pro** is a trademark of its owner (torque-bhp.com)
- **AEM** is a trademark of AEM Performance Electronics
- **MoTeC** is a trademark of MoTeC Pty Ltd
- **MaxxECU** is a trademark of MaxxECU

**UltraLog is not affiliated with, endorsed by, or sponsored by any of these companies or projects.** All product names, logos, and brands are property of their respective owners and are used solely for identification and interoperability purposes.

### Interoperability Statement

This software is developed under the principles established by [Sega v. Accolade](https://en.wikipedia.org/wiki/Sega_Enterprises,_Ltd._v._Accolade,_Inc.) and similar legal precedents that recognize the legitimacy of reverse engineering for interoperability. UltraLog:

1. **Reads publicly exported data** - Parses CSV, binary, and other log formats that users export from their own ECU software
2. **Does not circumvent copy protection** - Works only with user-accessible exported data files
3. **Enables data portability** - Allows users to analyze their vehicle telemetry in a unified, cross-platform tool
4. **Documents format specifications** - Publishes technical details for community benefit and defensive purposes

For technical format specifications, see [docs/FORMAT_SPECIFICATIONS.md](docs/FORMAT_SPECIFICATIONS.md).

### Open Invention Network

<a href="https://openinventionnetwork.com">
  <img src="https://openinventionnetwork.com/wp-content/uploads/2024/01/oin-logo-blue.png" alt="Open Invention Network Community Member" width="200">
</a>

UltraLog is a community member of the [Open Invention Network](https://openinventionnetwork.com) (OIN), a shared defensive patent pool with the mission to protect Linux and open-source software from patent aggression.

OIN's cross-license agreement is available royalty-free to any party that agrees not to assert its patents against the Linux System. As of 2024, OIN has grown to include over 3,800 community members committed to defending open-source software.

By joining OIN, UltraLog commits to:

- **Patent non-aggression** - Not asserting patents against the Linux System
- **Community defense** - Contributing to a shared defensive patent pool
- **Open-source values** - Supporting the free exchange of ideas and innovation

Learn more at [openinventionnetwork.com](https://openinventionnetwork.com).

---

## Author

**Cole Gentry**

- GitHub: [@ClassicMiniDIY](https://github.com/ClassicMiniDIY)
- Website: [Classic Mini DIY](https://classicminidiy.com)

---

## Related Projects

- [Classic Mini DIY](https://classicminidiy.com) - Classic Mini enthusiast website with tools, calculators, and resources

---

## Contributing

Contributions are welcome! Please feel free to submit a Pull Request.

1. Fork the repository
2. Create your feature branch (`git checkout -b feature/AmazingFeature`)
3. Commit your changes (`git commit -m 'Add some AmazingFeature'`)
4. Push to the branch (`git push origin feature/AmazingFeature`)
5. Open a Pull Request

---

## Acknowledgments

- [egui](https://github.com/emilk/egui) - The immediate mode GUI library that makes this possible
- Masataka Okabe and Kei Ito's colour-blind safe palette, and the cividis colour map (Nuñez, Anderton and Renslow)
- [Phosphor Icons](https://phosphoricons.com), [Outfit](https://fonts.google.com/specimen/Outfit), [Saira](https://fonts.google.com/specimen/Saira), [JetBrains Mono](https://www.jetbrains.com/lp/mono/) and Noto
- The automotive tuning community for feedback and feature requests
