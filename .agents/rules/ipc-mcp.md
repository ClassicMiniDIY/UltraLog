---
trigger: glob
globs: "**/src/ipc/**, **/src/mcp/**, **/src/app.rs"
---

### IPC + MCP System (src/ipc/, src/mcp/)

UltraLog embeds an MCP (Model Context Protocol) HTTP server so Claude Desktop can drive the running GUI — select channels, add computed channels, and query log data.

- **`mcp/server.rs`** - The MCP server itself (`rmcp` + `axum`), served over HTTP at `http://localhost:52453/mcp` (`DEFAULT_MCP_PORT`). This is what Claude Desktop connects to.
- **`mcp/client.rs`** - A TCP client the MCP server uses internally to talk to the GUI's IPC server. Each command opens a fresh TCP connection (no persistent/stale connections).
- **`ipc/server.rs`** - A TCP server (`DEFAULT_IPC_PORT` = 52384) that runs in a background thread inside the GUI process and receives commands from `mcp/client.rs`.
- **`ipc/commands.rs`** - The shared `IpcCommand`/`IpcResponse` wire types.
- **`ipc/handler.rs`** - `UltraLogApp` methods that execute each `IpcCommand` against live app state.
- **`ipc/tables.rs`, `ipc/views.rs`, `ipc/setup.rs`** - the 4.1.0 tools. A handler that needs a
  tool's private state lives beside the GUI code as a `*_info` method (`pulls_info`,
  `set_lap_line_info`, `lap_overlay_info`, ...).

**MCP tool contract (4.1.0, 58 tools; design `docs/plans/2026-12-17-mcp-parity.md`, user page
wiki *Claude-and-MCP*):**

- **One implementation.** A tool calls the function the GUI calls (`run_generator`,
  `histogram_bins_for`, `spectrum_for`, `mark_places`, `save_track_as`, `change_pull_setup`,
  `apply_starter_view_to`, ...). When a GUI function mixes the work with toasts or screen state,
  split it so both call the same core; never copy an analysis into `src/ipc/`.
- **Read tools change nothing** (`get_*`, `find_*`, `list_*`, `run_*` without `show`): no cursor,
  selection, tool switch, ticked pull, toast or GUI cache write. `find_pulls` scans without the
  default tick (`settle_new_pulls` is the view's), `get_lap_overlay` does not touch
  `LapsState::overlay`, `get_health_report` with `limits` does not store its report.
- **Setup tools check every input before they change anything**, so a refused call changes
  nothing (tests assert it), save through the GUI's change functions, never replace a saved item
  of the same name without `replace: true`, and delete only with `confirm: true`.
- **View tools act on the file's own tab** (`front_tab`), never on whichever tab is active.
- **No MCP tool writes a file the user names** (no export to a path) and none changes
  `UserSettings`: `eframe::App::save` writes those fields on every auto-save.
- Each new tool gets a handler test through `UltraLogApp::default()` on `exampleLogs/` and, when
  its response can grow, an `assert_response_fits` test.
- `load_file_description_names_every_supported_format` and the server tests check descriptions;
  the wiki page lists every tool, so a new tool goes there too.

**Development copy:** `ULTRALOG_IPC_PORT=<port>` (1024 or above) moves the IPC port, so a build
from the worktree runs beside an installed UltraLog. The MCP HTTP port stays 52453, so the second
copy has IPC and no MCP endpoint. The default is unchanged.

**Load-bearing contract:** the IPC server wakes the GUI via a repaint callback (`request_repaint()`), not a polling timer — see `IpcServer::start_with_repaint` in `src/ipc/server.rs` and its wiring in `UltraLogApp::new`. Incoming commands are drained in `UltraLogApp::process_ipc_commands`, which caps processing at **10 commands per frame** to avoid blocking the UI thread; if more are queued, it requests another repaint to continue next frame.

**Response size contract (load-bearing):** every MCP tool result travels as a single
Server-Sent Event, and streamable-HTTP MCP clients cap one SSE event at **1 MiB**
(`DEFAULT_MAX_EVENT_SIZE_BYTES` in the reference client). An event over that cap is
discarded inside the client's SSE decoder — the caller receives no value *and* no error,
so the tool call simply never returns, even past the IPC layer's own 30s timeout. That
is issue #80's cousin for the MCP path: issue #88, where `evaluate_formula` worked up to
~22,000 rows and hung on everything larger.

Two defenses keep that from recurring, and both must stay in place:

1. **Sample budget** — `UltraLogApp::limit_samples` (`src/ipc/handler.rs`) reduces any
   per-record series to `DEFAULT_MAX_POINTS` (2000), clamped to `MAX_POINTS_LIMIT`
   (10,000), using the chart's LTTB so peaks and dropouts survive. `GetChannelData` and
   `EvaluateFormula` carry an optional `max_points`; responses report `total_samples` and
   `downsampled` so a caller can tell what it got. `FindPeaks` is capped at `MAX_PEAKS`
   (500) because peak count scales with channel noise rather than with anything the
   caller asked for; it *selects* by prominence but *returns* chronologically, and
   reports `total_peaks`/`truncated` — a bare truncated list is indistinguishable from a
   complete one, so a caller counting events would read exactly 500 and believe it.
2. **Byte guard** — `UltraLogMcpServer::json_result` (`src/mcp/server.rs`) serializes
   compactly (never `to_string_pretty`: one array element per line roughly doubles the
   payload for no benefit) and refuses anything over `MAX_RESPONSE_BYTES` (512 KiB) with
   an error naming `max_points` and the time range. An honest error beats silence.

**Language and units (4.1.0, `docs/plans/2026-12-17-mcp-parity.md` P1):** MCP text is English
(`i18n::MCP_LOCALE`, passed as `t!(key, locale = MCP_LOCALE)`; a GUI function whose refusal also reaches MCP has an `_in(.., locale)` form for that, as `computed_chart_place_in`, `add_computed_to_chart_in` and `set_lap_channels_in`; never switch the process locale
around a handler, it is global and the loader thread writes text too), with a stable id beside every
reason. Values are in the log's own units, the stored units (health: °C, λ, %, V, degrees) or SI for
derived quantities (power W, torque N·m), with the unit named; `display_unit` says what the screen
shows when it differs. A capped list is `Capped<T>` (`items`, `total`, `truncated`); a new tool's
largest response gets an `assert_response_fits` test.

**Corollary:** anything needing exact aggregates must read the *full* series, not a
downsampled response. `UltraLogApp::channel_series` is that accessor, and
`handle_get_channel_stats`, `handle_find_peaks` and `handle_correlate_channels` all go
through it. `handle_evaluate_formula` does not use it — it has already evaluated its own
series — but it holds the same invariant by calling `compute_stats` *before*
`limit_samples`. Either way the rule is the same: routing an aggregate through a
downsampled series would silently compute statistics over 2000 samples instead of 178,000.

`channel_series` also enforces that `times` and `values` are the same length
(`require_aligned`). In a ragged log a column is short (a row missing the column added no
value to it; see the Column Store Contract), and an analysis-derived `cached_data` is only as
long as the algorithm made it, so a ragged log yields a pair that is *misaligned*, not merely short — and
`downsample_lttb` indexes `values` off `times.len()`, which panics on the GUI thread.
`src/ui/chart.rs` refuses to plot that case; the data API refuses to serve it.
