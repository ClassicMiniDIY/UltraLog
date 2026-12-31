//! MCP Server implementation for UltraLog
//!
//! This module implements the MCP protocol server that allows MCP clients
//! (Claude, Google Antigravity, and others) to interact with UltraLog through
//! the Model Context Protocol.
//!
//! The server runs as a Streamable HTTP service on a configurable port
//! (default 52453) at `http://localhost:52453/mcp`.

use axum::Router;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, ErrorCode, ErrorData as McpError, Implementation,
    ProtocolVersion, ServerCapabilities, ServerConfig,
};
use rmcp::schemars::JsonSchema;
use rmcp::transport::streamable_http_server::StreamableHttpService;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use serde::Deserialize;
use std::borrow::Cow;
use std::sync::Arc;
use tokio::sync::oneshot;

use super::client::GuiClient;
use crate::ipc::DEFAULT_IPC_PORT;
use crate::ipc::commands::{
    DEFAULT_MAX_PLACES, DEFAULT_MAX_POINTS, HealthLimitsParam, HistogramParams, IpcCommand,
    IpcResponse, LapLineParams, LapOverlayParams, LapSectorsParams, MAX_EVENTS_LIMIT,
    MAX_HISTOGRAM_BINS, MAX_PEAKS, MAX_PLACES_LIMIT, MAX_POINTS_LIMIT, MAX_RANGE_STATS_CHANNELS,
    MAX_TABLE_FILES, PullSetupParams, ResponseData, SaveVehicleParams, TableRunParams,
};

/// Maximum size of a single tool-result payload, in bytes.
///
/// Streamable-HTTP MCP clients cap a single SSE event at 1 MiB
/// (`DEFAULT_MAX_EVENT_SIZE_BYTES` in the reference client). An event above the
/// cap is discarded by the client's SSE decoder without surfacing anything to
/// the caller, so an oversized tool result reads as a hang: no value, no error,
/// not even after the IPC layer's own 30s timeout would have fired (issue #88).
///
/// Payloads are bounded well before this point by the sample budget in
/// `src/ipc/handler.rs`; this is the backstop that turns any remaining
/// oversized response into an actionable error instead of silence.
pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;

// The sample budget is quoted as a literal in the `#[schemars(description)]`
// attributes below, which cannot interpolate constants. Fail the build if the
// constants move so the tool schemas can never advertise stale numbers.
const _: () = assert!(DEFAULT_MAX_POINTS == 2000, "update the tool descriptions");
const _: () = assert!(MAX_POINTS_LIMIT == 10_000, "update the tool descriptions");
const _: () = assert!(MAX_PEAKS == 500, "update the find_peaks description");

const _: () = assert!(
    DEFAULT_MAX_PLACES == 200,
    "update the find_places description"
);
const _: () = assert!(
    MAX_PLACES_LIMIT == 500,
    "update the find_places description"
);
const _: () = assert!(
    MAX_RANGE_STATS_CHANNELS == 50,
    "update the get_range_stats description"
);
// The next three are quoted in the schema text of `TableRunParams` / `HistogramParams`
// (src/ipc/commands.rs) and in the tool descriptions below.
const _: () = assert!(MAX_TABLE_FILES == 8, "update the file_ids description");
const _: () = assert!(
    MAX_EVENTS_LIMIT == 1000,
    "update the max_events description"
);
const _: () = assert!(
    MAX_HISTOGRAM_BINS == 64,
    "update the get_histogram descriptions"
);

/// Default port for the MCP HTTP server
/// Port 52453 = 5-2-4-5-3, a nod to the 1-2-4-5-3 firing order of legendary inline-5 engines
/// (Audi Quattro, RS3, Volvo 5-cylinder, etc.) with a leading 5 to stay in the dynamic port range
pub const DEFAULT_MCP_PORT: u16 = 52453;

/// Handle to control the running MCP server
pub struct McpServerHandle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    port: u16,
}

impl McpServerHandle {
    /// Get the port the server is running on
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Get the URL for Claude Desktop configuration
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    /// Signal the server to shut down
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for McpServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Start the MCP HTTP server in a background thread
///
/// Returns a handle that can be used to get the server URL and shut it down.
pub fn start_mcp_server(mcp_port: u16, ipc_port: u16) -> Result<McpServerHandle, String> {
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("Failed to create tokio runtime");

        rt.block_on(async move {
            if let Err(e) = run_mcp_http_server(mcp_port, ipc_port, shutdown_rx).await {
                tracing::error!("MCP server error: {}", e);
            }
        });
    });

    Ok(McpServerHandle {
        shutdown_tx: Some(shutdown_tx),
        port: mcp_port,
    })
}

/// Run the MCP HTTP server
async fn run_mcp_http_server(
    mcp_port: u16,
    ipc_port: u16,
    shutdown_rx: oneshot::Receiver<()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Create the MCP service that creates new server instances for each session
    let service = StreamableHttpService::new(
        move || Ok(UltraLogMcpServer::with_ipc_port(ipc_port)),
        LocalSessionManager::default().into(),
        Default::default(),
    );

    // Create the router with the MCP service at /mcp
    let router = Router::new().nest_service("/mcp", service);

    // Bind to the port
    let addr = format!("127.0.0.1:{}", mcp_port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;

    tracing::info!(
        "MCP HTTP server started at http://{}/mcp",
        listener.local_addr()?
    );

    // Run the server with graceful shutdown
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.await;
            tracing::info!("MCP HTTP server shutting down");
        })
        .await?;

    Ok(())
}

/// UltraLog MCP Server
#[derive(Clone)]
pub struct UltraLogMcpServer {
    client: Arc<GuiClient>,
}

impl UltraLogMcpServer {
    pub fn new() -> Self {
        Self::with_ipc_port(DEFAULT_IPC_PORT)
    }

    pub fn with_ipc_port(ipc_port: u16) -> Self {
        tracing::info!(
            "Creating new UltraLogMcpServer instance for IPC port {}",
            ipc_port
        );
        // rmcp 3.x resolves the router statically via `Self::tool_router()` inside
        // `#[tool_handler]`, so the instance no longer needs to hold one. Build it
        // once here purely to log the registered tool count.
        tracing::info!(
            "Tool router created with {} tools",
            Self::tool_router().list_all().len()
        );
        Self {
            client: Arc::new(GuiClient::with_port(ipc_port)),
        }
    }

    /// Async wrapper for send_command that uses spawn_blocking to avoid blocking the async runtime
    async fn send_command_async(&self, command: IpcCommand) -> Result<IpcResponse, McpError> {
        let client = self.client.clone();
        tokio::task::spawn_blocking(move || client.send_command(command))
            .await
            .map_err(|e| Self::mcp_error(format!("Task join error: {}", e)))?
            .map_err(Self::mcp_error)
    }

    /// Serialize a tool result compactly and refuse to emit anything the
    /// transport would silently drop.
    ///
    /// Compact rather than pretty: pretty-printing a numeric array puts one
    /// value per line, which roughly doubles the payload for no benefit to the
    /// caller.
    pub fn json_result<T: serde::Serialize + ?Sized>(
        value: &T,
    ) -> Result<CallToolResult, McpError> {
        let text = serde_json::to_string(value)
            .map_err(|e| Self::mcp_error(format!("Failed to serialize response: {}", e)))?;

        if text.len() > MAX_RESPONSE_BYTES {
            return Err(Self::mcp_error(format!(
                "Response is {} bytes, over the {} byte limit this transport can deliver. \
                 Narrow the time range (start_time/end_time) or lower max_points.",
                text.len(),
                MAX_RESPONSE_BYTES
            )));
        }

        Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
    }

    fn mcp_error(message: impl Into<String>) -> McpError {
        McpError {
            code: ErrorCode(-32603),
            message: Cow::Owned(message.into()),
            data: None,
        }
    }
}

impl Default for UltraLogMcpServer {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Tool Input Types
// ============================================================================

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LoadFileRequest {
    #[schemars(description = "Path to the ECU log file to load")]
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetTimeUnitRequest {
    #[schemars(description = "ID of the loaded file (use get_state to see loaded files)")]
    pub file_id: String,
    #[schemars(description = "Unit to read the file's time column as: \"s\" or \"ms\"")]
    pub unit: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddMarkerRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Time of the marker in seconds, in the file's own time")]
    pub time: f64,
    #[schemars(description = "End of the range in seconds. Leave out to mark one point")]
    #[serde(default)]
    pub end_time: Option<f64>,
    #[schemars(description = "Short note shown beside the marker (at most 200 characters)")]
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PullCurveRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Number of the pull, from find_pulls (the first is 1)")]
    pub pull: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FindPlacesRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(
        description = "Condition as a formula, true where non-zero. Same syntax as evaluate_formula, plus < <= > >= == != && || ! and if(c, a, b). Quote channel names with spaces: \"Manifold Pressure\" > 150 && RPM > 3000. A missing reading (NaN) is never true."
    )]
    pub formula: String,
    #[schemars(description = "Optional start of the searched range, in seconds of file time")]
    #[serde(default)]
    pub start_time: Option<f64>,
    #[schemars(description = "Optional end of the searched range, in seconds of file time")]
    #[serde(default)]
    pub end_time: Option<f64>,
    #[schemars(description = "Most places to return (default 200, max 500), the first in time")]
    #[serde(default)]
    pub max_places: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RangeStatsRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Channel names (log or computed channels), at most 50")]
    pub channels: Vec<String>,
    #[schemars(description = "Start of the range, in seconds of file time (included)")]
    pub start_time: f64,
    #[schemars(description = "End of the range, in seconds of file time (included)")]
    pub end_time: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SpectrumRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Name of the channel (log or computed)")]
    pub channel_name: String,
    #[schemars(description = "Start of the range, in seconds of file time")]
    pub start_time: f64,
    #[schemars(description = "End of the range, in seconds of file time")]
    pub end_time: f64,
    #[schemars(
        description = "Most spectrum points to return (default 2000, max 10000). Each point is the largest amplitude of its bucket of bins, so a narrow peak survives"
    )]
    #[serde(default)]
    pub max_points: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TuneTableRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Table name from get_tune (veTable, afrTable1, ignitionTable, ...)")]
    pub table: String,
    #[schemars(
        description = "Read an AFR target table as lambda (divided by the tune's stoichiometric ratio). Only for tables get_tune lists with as_lambda"
    )]
    #[serde(default)]
    pub as_lambda: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AttachTuneRequest {
    #[schemars(description = "ID of the loaded file to attach the tune to")]
    pub file_id: String,
    #[schemars(description = "Absolute path of a TunerStudio .msq file")]
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HealthReportRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(
        description = "Limits to check with, for this answer only: lean_pct, duty_pct, fuel_pressure_pct (%), knock_deg (degrees), coolant_c (°C), battery_low_v, battery_high_v (V). A limit left out is the app's"
    )]
    #[serde(default)]
    pub limits: Option<HealthLimitsParam>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteVehicleRequest {
    #[schemars(description = "Car id or name from list_vehicles")]
    pub vehicle: String,
    #[schemars(description = "Must be true: deleting a car cannot be undone")]
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReferenceLapRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Lap number; leave out for the best lap")]
    #[serde(default)]
    pub lap: Option<usize>,
    #[schemars(
        description = "A log compared in this file's tab (compare_logs) whose lap is the reference; lap is then its lap number on this log's line"
    )]
    #[serde(default)]
    pub compare_file_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LapDeltaRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "true: make the lap channels; false: remove them")]
    pub show: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveTrackRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Track name")]
    pub name: String,
    #[schemars(description = "Replace a saved track of this name")]
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditMarkerRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Marker ID from list_markers")]
    pub marker_id: String,
    #[schemars(description = "The new text (one line)")]
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MarkPlacesRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "A condition formula, as find_places takes it")]
    pub formula: String,
    #[schemars(description = "Marker text; default: the formula")]
    #[serde(default)]
    pub text: Option<String>,
    #[schemars(description = "Search from this time, seconds")]
    #[serde(default)]
    pub start_time: Option<f64>,
    #[schemars(description = "Search to this time, seconds")]
    #[serde(default)]
    pub end_time: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HealthPicksRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(
        description = "Channel per role id (rpm, map, accelerator_pedal, tps, barometer, lambda, lambda_target, fuel_cut, cut_active, injector_duty, fuel_pressure, fuel_pressure_expected, coolant_temp, battery, ...). An empty name means none; \"auto\" gives the role back to UltraLog's own pick"
    )]
    pub channels: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApplyStarterViewRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(
        description = "overview, fuel, boost, ignition, temperatures or track (from list_starter_views)"
    )]
    pub view: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SameScaleRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(
        description = "Stacked mode: the plot index from the tab's plots (0 is the top). Leave out for every plot. Single mode has one plot"
    )]
    #[serde(default)]
    pub plot: Option<usize>,
    #[schemars(description = "true: channels with the same display unit share one range")]
    pub on: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CompareLogsRequest {
    #[schemars(description = "ID of the loaded file whose tab compares (log A)")]
    pub file_id: String,
    #[schemars(description = "ID of the other loaded file (it becomes log B or C)")]
    pub compare_file_id: String,
    #[schemars(description = "add, remove or offset")]
    pub action: String,
    #[schemars(
        description = "Seconds added to the compared log's times to line it up with log A (add or offset)"
    )]
    #[serde(default)]
    pub offset_s: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetActiveToolRequest {
    #[schemars(
        description = "chart, scatter, histogram, lambda_delay, accel_enrich, fuel_correction, pulls, health or knock_map"
    )]
    pub tool: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShowSpectrumRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Name of the channel (log or computed)")]
    pub channel_name: String,
    #[schemars(description = "Start of the range, in seconds of file time")]
    pub start_time: f64,
    #[schemars(description = "End of the range, in seconds of file time")]
    pub end_time: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteMarkerRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "ID of the marker (from list_markers or add_marker)")]
    pub marker_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FileIdRequest {
    #[schemars(description = "ID of the loaded file (use get_state to see loaded files)")]
    pub file_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChannelRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Name of the channel")]
    pub channel_name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChannelDataRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Name of the channel")]
    pub channel_name: String,
    #[schemars(description = "Optional start time in seconds")]
    #[serde(default)]
    pub start_time: Option<f64>,
    #[schemars(description = "Optional end time in seconds")]
    #[serde(default)]
    pub end_time: Option<f64>,
    #[schemars(
        description = "Maximum samples to return (default 2000, max 10000). Longer series are downsampled with LTTB, which preserves peaks and dropouts. Use start_time/end_time for full resolution over a narrower window."
    )]
    #[serde(default)]
    pub max_points: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateComputedChannelRequest {
    #[schemars(description = "Name for the computed channel")]
    pub name: String,
    #[schemars(
        description = "Mathematical formula (e.g., 'RPM * 0.5 + Boost'). Use channel names as variables."
    )]
    pub formula: String,
    #[schemars(description = "Unit for the computed channel (e.g., 'kPa', 'RPM', 'deg')")]
    pub unit: String,
    #[schemars(description = "Optional description")]
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EvaluateFormulaRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Mathematical formula to evaluate")]
    pub formula: String,
    #[schemars(description = "Optional start time in seconds")]
    #[serde(default)]
    pub start_time: Option<f64>,
    #[schemars(description = "Optional end time in seconds")]
    #[serde(default)]
    pub end_time: Option<f64>,
    #[schemars(
        description = "Maximum samples to return (default 2000, max 10000). Longer series are downsampled with LTTB; the returned stats are always computed over every record in range, not just the returned samples."
    )]
    #[serde(default)]
    pub max_points: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetTimeRangeRequest {
    #[schemars(description = "Start time in seconds")]
    pub start: f64,
    #[schemars(description = "End time in seconds")]
    pub end: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetCursorRequest {
    #[schemars(description = "Cursor position in seconds")]
    pub time: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlayRequest {
    #[schemars(description = "Playback speed multiplier (0.25 to 8.0, default 1.0)")]
    #[serde(default)]
    pub speed: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FindPeaksRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Name of the channel")]
    pub channel_name: String,
    #[schemars(description = "Minimum prominence for peak detection (default 0.1)")]
    #[serde(default)]
    pub min_prominence: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CorrelateChannelsRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "First channel name")]
    pub channel_a: String,
    #[schemars(description = "Second channel name")]
    pub channel_b: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShowScatterPlotRequest {
    #[schemars(description = "ID of the loaded file")]
    pub file_id: String,
    #[schemars(description = "Channel for X axis")]
    pub x_channel: String,
    #[schemars(description = "Channel for Y axis")]
    pub y_channel: String,
    #[schemars(
        description = "Optional channel that colours each cell (e.g. AFR over RPM x Boost). Omit to colour by hit count."
    )]
    #[serde(default)]
    pub z_channel: Option<String>,
    #[schemars(
        description = "Statistic of the Z channel's samples in each cell: mean (default), min or max. For AFR or lambda, min is the richest reading and max the leanest."
    )]
    #[serde(default)]
    pub z_stat: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteComputedChannelRequest {
    #[schemars(description = "Name of the computed channel to delete")]
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EmptyRequest {}

// ============================================================================
// Tool Implementations
// ============================================================================

#[tool_router]
impl UltraLogMcpServer {
    #[tool(
        description = "Get the current state of UltraLog including loaded files, selected channels, cursor position, and view mode. A file whose time_unit_assumed is \"s\" or \"ms\" named no time unit, so its times may be 1000x off; check duration against the drive and correct it with set_time_unit."
    )]
    async fn get_state(
        &self,
        Parameters(_): Parameters<EmptyRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self.send_command_async(IpcCommand::GetState).await? {
            IpcResponse::Ok(Some(ResponseData::State(state))) => Self::json_result(&state),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Load an ECU log file. The format is detected from the contents. Supported: Haltech NSP CSV, ECUMaster CSV, RomRaider CSV (also generic Time-first OBD-II CSVs such as OBDLink), Speeduino/rusEFI MLG, AiM XRK/DRK, Link LLG, Emerald LG1/LG2, MegaSquirt TunerStudio CSV, TunerStudio MSL, MHD CSV, Motorsport Electronics ME Tuner CSV, RaceChrono CSV v3, Tactrix OpenPort standalone CSV, Torque Pro trackLog CSV, BlueDriver CSV, DynamicEFI CSV, Locomotive CSV and Woolich Racing Tuned CSV. Any other delimited text log loads as Generic CSV. Tune and project files (.msq, .mjlj, MaxxECU saves, DTAfast maps) are refused."
    )]
    async fn load_file(
        &self,
        Parameters(req): Parameters<LoadFileRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::LoadFile { path: req.path })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::FileLoaded(info))) => Self::json_result(&info),
            IpcResponse::Ok(Some(ResponseData::Ack)) => {
                Ok(CallToolResult::success(vec![ContentBlock::text(
                    "File is being loaded. Use get_state to check when ready.",
                )]))
            }
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Change the time unit of a file whose unit was assumed (time_unit_assumed in get_state is not null). Rescales every time in the file, the same as the s | ms switch in the Files panel, and returns the updated file info. Refused for a file that states its unit."
    )]
    async fn set_time_unit(
        &self,
        Parameters(req): Parameters<SetTimeUnitRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetTimeUnit {
                file_id: req.file_id,
                unit: req.unit,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::FileLoaded(info))) => Self::json_result(&info),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(description = "Close a loaded file.")]
    async fn close_file(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::CloseFile {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "File closed",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(
        description = "List all available channels in a loaded file, including computed channels."
    )]
    async fn list_channels(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ListChannels {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Channels(channels))) => Self::json_result(&channels),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Get time series data for a specific channel. Optionally filter by time range. Returns at most max_points samples (default 2000); longer series are downsampled with LTTB and the response reports total_samples and downsampled so you can tell."
    )]
    async fn get_channel_data(
        &self,
        Parameters(req): Parameters<ChannelDataRequest>,
    ) -> Result<CallToolResult, McpError> {
        let time_range = match (req.start_time, req.end_time) {
            (Some(start), Some(end)) => Some((start, end)),
            _ => None,
        };

        match self
            .send_command_async(IpcCommand::GetChannelData {
                file_id: req.file_id,
                channel_name: req.channel_name,
                time_range,
                max_points: req.max_points,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::ChannelData {
                times,
                values,
                total_samples,
                downsampled,
            })) => Self::json_result(&serde_json::json!({
                "sample_count": times.len(),
                "total_samples": total_samples,
                "downsampled": downsampled,
                "times": times,
                "values": values
            })),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(description = "Get statistics (min, max, mean, std_dev, median) for a channel.")]
    async fn get_channel_stats(
        &self,
        Parameters(req): Parameters<ChannelDataRequest>,
    ) -> Result<CallToolResult, McpError> {
        let time_range = match (req.start_time, req.end_time) {
            (Some(start), Some(end)) => Some((start, end)),
            _ => None,
        };

        match self
            .send_command_async(IpcCommand::GetChannelStats {
                file_id: req.file_id,
                channel_name: req.channel_name,
                time_range,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Stats(stats))) => Self::json_result(&stats),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Add a channel to the chart display. The user will see this channel visualized in the UltraLog GUI."
    )]
    async fn select_channel(
        &self,
        Parameters(req): Parameters<ChannelRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SelectChannel {
                file_id: req.file_id,
                channel_name: req.channel_name,
            })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Channel selected",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "Remove a channel from the chart display.")]
    async fn deselect_channel(
        &self,
        Parameters(req): Parameters<ChannelRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::DeselectChannel {
                file_id: req.file_id,
                channel_name: req.channel_name,
            })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Channel deselected",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "Remove all channels from the chart display.")]
    async fn deselect_all_channels(
        &self,
        Parameters(_): Parameters<EmptyRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::DeselectAllChannels)
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "All channels deselected",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(
        description = "Create a new computed channel from a mathematical formula. Supports: +, -, *, /, ^, sin, cos, tan, sqrt, abs, ln, log10, min, max; comparisons < <= > >= == != (1 true, 0 false), && || ! and if(cond, a, b). Centred time windows in seconds: smooth(x, 0.5) is the mean, rate(x, 0.5) the slope per second. Estimated wheel power in hp: accel_hp(speed, mass_kg, seconds), aero_hp(speed, cd, area_m2), roll_hp(speed, mass_kg, crr); a speed channel (also inside smooth, abs, min, max) is read in the log's own unit, math with * / ^ on a speed is read as km/h; lb(x) converts pounds to kg. Time-shifting: RPM[-1] (previous sample), RPM@-0.1s (100ms ago)."
    )]
    async fn create_computed_channel(
        &self,
        Parameters(req): Parameters<CreateComputedChannelRequest>,
    ) -> Result<CallToolResult, McpError> {
        let name = req.name.clone();
        match self
            .send_command_async(IpcCommand::CreateComputedChannel {
                name: req.name,
                formula: req.formula,
                unit: req.unit,
                description: req.description,
            })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(format!(
                "Computed channel '{}' created",
                name
            ))])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "Delete a computed channel.")]
    async fn delete_computed_channel(
        &self,
        Parameters(req): Parameters<DeleteComputedChannelRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::DeleteComputedChannel { name: req.name })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Computed channel deleted",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "List all saved computed channel templates.")]
    async fn list_computed_channels(
        &self,
        Parameters(_): Parameters<EmptyRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ListComputedChannels)
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::ComputedChannels(channels))) => {
                Self::json_result(&channels)
            }
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Evaluate a mathematical formula against the log data without creating a permanent channel. Returns the computed values and statistics. Returns at most max_points samples (default 2000); longer series are downsampled with LTTB, but the statistics always cover every record in range."
    )]
    async fn evaluate_formula(
        &self,
        Parameters(req): Parameters<EvaluateFormulaRequest>,
    ) -> Result<CallToolResult, McpError> {
        let time_range = match (req.start_time, req.end_time) {
            (Some(start), Some(end)) => Some((start, end)),
            _ => None,
        };

        match self
            .send_command_async(IpcCommand::EvaluateFormula {
                file_id: req.file_id,
                formula: req.formula,
                time_range,
                max_points: req.max_points,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::FormulaResult {
                times,
                values,
                stats,
                total_samples,
                downsampled,
            })) => Self::json_result(&serde_json::json!({
                "sample_count": times.len(),
                "total_samples": total_samples,
                "downsampled": downsampled,
                "stats": stats,
                "times": times,
                "values": values
            })),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Set the visible time range on the chart. Use this to zoom into a specific time window."
    )]
    async fn set_time_range(
        &self,
        Parameters(req): Parameters<SetTimeRangeRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetTimeRange {
                start: req.start,
                end: req.end,
            })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Time range set",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(
        description = "Set the cursor position on the timeline. The user will see channel values at this time."
    )]
    async fn set_cursor(
        &self,
        Parameters(req): Parameters<SetCursorRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetCursor { time: req.time })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Cursor set",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "Start playback of the log data. The cursor will move through time.")]
    async fn play(
        &self,
        Parameters(req): Parameters<PlayRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::Play { speed: req.speed })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Playback started",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "Pause playback.")]
    async fn pause(
        &self,
        Parameters(_): Parameters<EmptyRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self.send_command_async(IpcCommand::Pause).await? {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Playback paused",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "Stop playback and reset cursor to the start.")]
    async fn stop(
        &self,
        Parameters(_): Parameters<EmptyRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self.send_command_async(IpcCommand::Stop).await? {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Playback stopped",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(description = "Get channel values at the current cursor position.")]
    async fn get_cursor_values(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetCursorValues {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::CursorValues(values))) => Self::json_result(&values),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Find peaks (local maxima) in a channel. Useful for finding acceleration events, boost spikes, etc. At most 500 peaks are returned, selected by prominence and listed chronologically; check total_peaks and truncated before treating peak_count as an event count, and raise min_prominence to cut noise."
    )]
    async fn find_peaks(
        &self,
        Parameters(req): Parameters<FindPeaksRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::FindPeaks {
                file_id: req.file_id,
                channel_name: req.channel_name,
                min_prominence: req.min_prominence,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Peaks {
                peaks,
                total_peaks,
                truncated,
            })) => Self::json_result(&serde_json::json!({
                "peak_count": peaks.len(),
                "total_peaks": total_peaks,
                "truncated": truncated,
                "peaks": peaks,
            })),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Calculate the correlation between two channels. Returns Pearson correlation coefficient and interpretation."
    )]
    async fn correlate_channels(
        &self,
        Parameters(req): Parameters<CorrelateChannelsRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::CorrelateChannels {
                file_id: req.file_id,
                channel_a: req.channel_a,
                channel_b: req.channel_b,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Correlation {
                coefficient,
                interpretation,
            })) => {
                let result = serde_json::json!({
                    "coefficient": coefficient,
                    "interpretation": interpretation
                });
                Self::json_result(&result)
            }
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Switch to scatter plot view to visualize correlation between two channels, optionally coloured by a third channel (z_channel) instead of hit count."
    )]
    async fn show_scatter_plot(
        &self,
        Parameters(req): Parameters<ShowScatterPlotRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ShowScatterPlot {
                file_id: req.file_id,
                x_channel: req.x_channel,
                y_channel: req.y_channel,
                z_channel: req.z_channel,
                z_stat: req.z_stat,
            })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Scatter plot displayed",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(
        description = "List the markers (named points and ranges) on a log, in time order. The user sees them as flags on the chart."
    )]
    async fn list_markers(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ListMarkers {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Markers(m))) => Self::json_result(&m),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Mark a point or a range on a log with a short note, so the user can find it on the chart. Markers are saved and come back the next time the log is opened. Returns the new marker with its ID."
    )]
    async fn add_marker(
        &self,
        Parameters(req): Parameters<AddMarkerRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::AddMarker {
                file_id: req.file_id,
                time: req.time,
                end_time: req.end_time,
                text: req.text,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Markers(m))) => Self::json_result(&m),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Delete one marker from a log by its ID. Only delete a marker the user asked to delete or one you added."
    )]
    async fn delete_marker(
        &self,
        Parameters(req): Parameters<DeleteMarkerRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::DeleteMarker {
                file_id: req.file_id,
                marker_id: req.marker_id,
            })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Marker deleted",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(
        description = "Get the health report of a log: places that are worth a look, such as lean running under load, high injector duty, low fuel pressure, knock, hot coolant, battery voltage, trigger errors, sensors without a reading and ECU warning lamps. Each finding has its worst value, its limit and its places in time. The findings are evidence from the log, not a verdict on the engine. Pass on the checks that could not run and why: they say nothing about the engine. Values are in the units health works in (°C, λ, %, V, degrees, s, Hz), named in `unit`. `limits` checks again with other limits for this answer only (the app keeps its own); `display_unit` is what the user's screen shows when it differs. Text is English; `id`, `check` and `reason_id` are stable."
    )]
    async fn get_health_report(
        &self,
        Parameters(req): Parameters<HealthReportRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetHealthReport {
                file_id: req.file_id,
                limits: req.limits,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Health(h))) => Self::json_result(&h),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Get the laps of a log with GPS: lap and sector times, the best lap, the theoretical best (sum of the best sectors), out and in laps, and laps with a stop. Laps are timed where the car crosses a start/finish line. When the line was placed automatically (line = auto) it is the first place the car comes back to, which may not be the circuit's real start/finish line; say so. The user can move the line and the sector splits on the Track Map. Lap delta, lap distance and lap number are channels (Lap delta, Lap distance, Lap number) once the user turns on the delta in the Laps window."
    )]
    async fn get_laps(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetLaps {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Laps(l))) => Self::json_result(&l),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Find the full-throttle pulls in a log: time, RPM range, gear and, when the user has chosen a car for the log in the Pulls tool, the estimated peak power and torque at the wheels. Power is worked out from the car's weight and acceleration, so it is an estimate, and it is not valid for a log from a dyno. Peaks are in W and N·m (`value`, `unit`), with `display_value` and `display_unit` in the unit the user's screen shows (hp or kW). `no_power_id` says why a pull has no power: too_short, slip, no_ratio or no_car. Reading the pulls changes nothing in the app."
    )]
    async fn find_pulls(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::FindPulls {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Pulls(p))) => Self::json_result(&p),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Get the estimated wheel power and torque curve of one pull, in 50 RPM steps, power in W and torque in N·m. Multiply by `display_power_per_watt` / `display_torque_per_newton_metre` for the unit the user's screen shows. Needs a car with a weight, chosen by the user in the Pulls tool. Pass on the notes with the figures."
    )]
    async fn get_pull_curve(
        &self,
        Parameters(req): Parameters<PullCurveRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetPullCurve {
                file_id: req.file_id,
                pull: req.pull,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::PullCurve(c))) => Self::json_result(&c),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Find the places in a log where a condition is true: runs of consecutive records, with start and end time, duration and records, in time order. Use it to find events such as boost above a limit, lean running under load, or knock. Times are file time in seconds. records_true and total count every matching record and place even when the list is cut. Reading changes nothing in the app."
    )]
    async fn find_places(
        &self,
        Parameters(req): Parameters<FindPlacesRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::FindPlaces {
                file_id: req.file_id,
                formula: req.formula,
                start_time: req.start_time,
                end_time: req.end_time,
                max_places: req.max_places,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Places(p))) => Self::json_result(&p),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Min, mean, max and change (last minus first) of up to 50 channels over a time range, from every sample in the range, in the log's own units, with the time and record of the min and max. A channel with no finite sample in the range has an error instead of figures."
    )]
    async fn get_range_stats(
        &self,
        Parameters(req): Parameters<RangeStatsRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetRangeStats {
                file_id: req.file_id,
                channels: req.channels,
                start_time: req.start_time,
                end_time: req.end_time,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::RangeStats(r))) => Self::json_result(&r),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "The amplitude spectrum of one channel over a time range: the frequencies in it, such as an oscillating boost controller, idle hunting or a resonance. Gives up to three peaks (frequency, period, amplitude), the resolution and the spectrum. A range across a recording join, a time gap or a stretch of held values, or one that is too short, too long or constant, is refused with refusal_id and the reason, never drawn wrong. Above held_above_hz the channel may only be held values. A peak can be an alias: say so. Amplitudes are in the channel's own unit."
    )]
    async fn get_spectrum(
        &self,
        Parameters(req): Parameters<SpectrumRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetSpectrum {
                file_id: req.file_id,
                channel_name: req.channel_name,
                start_time: req.start_time,
                end_time: req.end_time,
                max_points: req.max_points,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Spectrum(s))) => Self::json_result(&s),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "The TunerStudio tune of a log and the tables UltraLog can read from it (fuel, target and ignition, with the load each is looked up with). source = log means TunerStudio wrote the tune into the MLG log: the tune the ECU ran. source = file means the user (or attach_tune) opened a .msq. has_tune = false when there is none."
    )]
    async fn get_tune(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetTune {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Tune(t))) => Self::json_result(&t),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "One table of the log's tune, as TunerStudio shows it: RPM across, load rows from the highest load down, values in the table's units (or lambda with as_lambda)."
    )]
    async fn get_tune_table(
        &self,
        Parameters(req): Parameters<TuneTableRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetTuneTable {
                file_id: req.file_id,
                table: req.table,
                as_lambda: req.as_lambda,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::TuneTable(t))) => Self::json_result(&t),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Read a TunerStudio .msq tune and attach it to a loaded log for this session, as File > Open tune does. It is used before a tune written into the log. Nothing is saved, and closing the log drops it. Returns the tune as get_tune does."
    )]
    async fn attach_tune(
        &self,
        Parameters(req): Parameters<AttachTuneRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::AttachTune {
                file_id: req.file_id,
                path: req.path,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Tune(t))) => Self::json_result(&t),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Build a tuning table from one or more logs, as the app's table tools do: lambda_delay (injector-to-wideband delay, ms), accel_enrich (tip-in enrichment), fuel_correction (the fuel change per cell that would have put lambda on target; needs a lambda target channel) or knock_map (knock events over RPM and load). Channels are suggested per file; check each file's mapping (role, channel, score, tie) and pass mapping for roles that are wrong. Returns per-file reports (events found, rejected by reason id, for fuel_correction the samples used and why the rest were not), one measure of the grid as row-major column arrays (values, counts, confidence; low-confidence cells are not used in a table), Fuel Correction's flagged cells, and the measures you can ask for. Fuel Correction can bin on a tune table (axes_from_tune) or a pasted table. Runs headless: the app does not change unless show is true. A correction is a suggestion from the log, not a verdict; flagged and low-confidence cells need a look before use."
    )]
    async fn run_table_generator(
        &self,
        Parameters(req): Parameters<TableRunParams>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::RunTableGenerator(Box::new(req)))
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::TableRun(r))) => Self::json_result(&r),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "A 2-D histogram of a log without changing the app: samples binned over X and Y (up to 64 x 64 cells), each cell holding the hit count or the mean, min or max of a Z channel, for example lambda over RPM and MAP. Range filters and a formula filter choose the samples (an invalid formula is an error). Values are row-major (row 0 is the lowest Y cell), in the log's own units, null where a cell has fewer than min_hits samples."
    )]
    async fn get_histogram(
        &self,
        Parameters(req): Parameters<HistogramParams>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetHistogram(Box::new(req)))
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Histogram(h))) => Self::json_result(&h),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "The saved cars of the Pulls tool (virtual dyno): mass (kg), CdA (m²), rolling resistance, inertia (kg·m²), drivetrain loss (%) and gears (km/h per 1000 RPM), each with its id."
    )]
    async fn list_vehicles(&self) -> Result<CallToolResult, McpError> {
        match self.send_command_async(IpcCommand::ListVehicles).await? {
            IpcResponse::Ok(Some(ResponseData::Vehicles(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Add a car for the Pulls tool, or change one (by id, or by name with replace: true). Fields left out keep their value. Gears are km/h per 1000 RPM, or gearbox ratio × final drive × tyre circumference (mm). Power needs a mass; a crank figure needs a drivetrain loss. Saved to the user's cars file at once."
    )]
    async fn save_vehicle(
        &self,
        Parameters(req): Parameters<SaveVehicleParams>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SaveVehicle(Box::new(req)))
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Vehicle(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Delete a saved car. Needs confirm: true; it cannot be undone. Returns the logs whose pull settings named the car: they have no car afterwards."
    )]
    async fn delete_vehicle(
        &self,
        Parameters(req): Parameters<DeleteVehicleRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::DeleteVehicle {
                vehicle: req.vehicle,
                confirm: req.confirm,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::VehicleDeleted(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Change the Pulls settings of a log and save them: the car, the unit of a speed channel that states none, the channel per role, full throttle, outside air and SAE correction, the gear of a pull (by find_pulls number), and the curve smoothing (for every log). Fields left out are kept. Returns the pulls again, as find_pulls does."
    )]
    async fn set_pull_setup(
        &self,
        Parameters(req): Parameters<PullSetupParams>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetPullSetup(Box::new(req)))
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Pulls(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Place the start/finish line of a log: at a point (lat and lon in degrees, or a time), square to the track at the nearest point; or auto: true for UltraLog's own line; or a saved track's line and splits by name. Lap times then start there. Returns the laps, as get_laps does."
    )]
    async fn set_lap_line(
        &self,
        Parameters(req): Parameters<LapLineParams>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetLapLine(Box::new(req)))
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Laps(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Set the number of sectors (1 to 10; the best lap is cut into equal sectors), or move one split to a point (lat and lon, or a time). Returns the laps with their sector times."
    )]
    async fn set_lap_sectors(
        &self,
        Parameters(req): Parameters<LapSectorsParams>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetLapSectors(Box::new(req)))
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Laps(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Choose the lap the delta is measured against: the best lap (default), a lap number, or a lap of a log compared in this file's tab (compare_logs first). The lap channels follow when they are shown."
    )]
    async fn set_reference_lap(
        &self,
        Parameters(req): Parameters<ReferenceLapRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetReferenceLap {
                file_id: req.file_id,
                lap: req.lap,
                compare_file_id: req.compare_file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Laps(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Make or remove the lap channels of a log (Lap delta in s, Lap distance in m, Lap number; NaN outside full laps), as Show delta does in the app. The delta is added to the chart of the file's tab. Read them with get_channel_data."
    )]
    async fn show_lap_delta(
        &self,
        Parameters(req): Parameters<LapDeltaRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ShowLapDelta {
                file_id: req.file_id,
                show: req.show,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Laps(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Save the log's start/finish line, splits and best lap's path as a track, so the next log of the same track is offered it. Needs a full lap. A name in use needs replace: true."
    )]
    async fn save_track(
        &self,
        Parameters(req): Parameters<SaveTrackRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SaveTrack {
                file_id: req.file_id,
                name: req.name,
                replace: req.replace,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::TrackSaved(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "A log channel over two laps of the same log by distance (both measured along the second lap's path, so they meet by place), in the log's own unit, and the time delta of the first lap to the second (s, negative is ahead). Each series is downsampled to max_points."
    )]
    async fn get_lap_overlay(
        &self,
        Parameters(req): Parameters<LapOverlayParams>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::GetLapOverlay(Box::new(req)))
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::LapOverlay(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Change a marker's text. Refused while the user has that marker's note open in UltraLog. Returns the log's markers."
    )]
    async fn edit_marker(
        &self,
        Parameters(req): Parameters<EditMarkerRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::EditMarker {
                file_id: req.file_id,
                marker_id: req.marker_id,
                text: req.text,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Markers(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Mark every place where a condition formula is true (as find_places finds them) as a range marker, at most 100 per call and 500 per log. A place already marked with the same text is left out. Saved at once."
    )]
    async fn mark_places(
        &self,
        Parameters(req): Parameters<MarkPlacesRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::MarkPlaces {
                file_id: req.file_id,
                formula: req.formula,
                text: req.text,
                start_time: req.start_time,
                end_time: req.end_time,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::PlacesMarked(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Choose the channel each health check reads, by role, and save it for the log. The checks run again; returns the health report."
    )]
    async fn set_health_picks(
        &self,
        Parameters(req): Parameters<HealthPicksRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetHealthPicks {
                file_id: req.file_id,
                channels: req.channels,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Health(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "The ready-made stacked views a log has channels for (overview, fuel, boost, ignition, temperatures, track), with the channels of each plot. Reading changes nothing in the app."
    )]
    async fn list_starter_views(
        &self,
        Parameters(req): Parameters<FileIdRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ListStarterViews {
                file_id: req.file_id,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::StarterViews(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Show a starter view in the Log Viewer: the file's tab comes to the front and its plots are replaced with the view's stacked plots, each with Same scale on. Compared logs stay. Returns what was added and the tab's plots."
    )]
    async fn apply_starter_view(
        &self,
        Parameters(req): Parameters<ApplyStarterViewRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ApplyStarterView {
                file_id: req.file_id,
                view: req.view,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::ViewApplied(v))) => Self::json_result(&v),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Turn Same scale on or off in the Log Viewer for the file's tab: channels with the same display unit share one range in a plot, so a measured value and its target (lambda and lambda target, boost and boost target) are drawn in the right order. Off, each channel fills the plot on its own range."
    )]
    async fn set_same_scale(
        &self,
        Parameters(req): Parameters<SameScaleRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetSameScale {
                file_id: req.file_id,
                plot: req.plot,
                on: req.on,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Tab(t))) => Self::json_result(&t),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Compare logs in the Log Viewer: add another loaded log to a file's tab as log B or C (up to two), remove it, or set its time offset. Channels with the same name are drawn together on one scale, log B dashed and log C dotted. Cursor values (get_cursor_values) then include every compared log. Returns the tab's compared logs and offsets."
    )]
    async fn compare_logs(
        &self,
        Parameters(req): Parameters<CompareLogsRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::CompareLogs {
                file_id: req.file_id,
                compare_file_id: req.compare_file_id,
                action: req.action,
                offset_s: req.offset_s,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Tab(t))) => Self::json_result(&t),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(
        description = "Switch the app to one of its nine tools: chart (Log Viewer), scatter, histogram, lambda_delay, accel_enrich, fuel_correction, pulls, health or knock_map. get_state's view_mode says which is shown."
    )]
    async fn set_active_tool(
        &self,
        Parameters(req): Parameters<SetActiveToolRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::SetActiveTool { tool: req.tool })
            .await?
        {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Tool switched",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }

    #[tool(
        description = "Open the Frequency window in the app on a channel over a time range of a file, so the user sees the spectrum: the channel is added to the chart if needed and the range is selected. Use get_spectrum to read the figures yourself."
    )]
    async fn show_spectrum(
        &self,
        Parameters(req): Parameters<ShowSpectrumRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self
            .send_command_async(IpcCommand::ShowSpectrum {
                file_id: req.file_id,
                channel_name: req.channel_name,
                start_time: req.start_time,
                end_time: req.end_time,
            })
            .await?
        {
            IpcResponse::Ok(Some(ResponseData::Tab(t))) => Self::json_result(&t),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
            _ => Err(Self::mcp_error("Unexpected response")),
        }
    }

    #[tool(description = "Switch back to time series chart view.")]
    async fn show_chart(
        &self,
        Parameters(_): Parameters<EmptyRequest>,
    ) -> Result<CallToolResult, McpError> {
        match self.send_command_async(IpcCommand::ShowChart).await? {
            IpcResponse::Ok(_) => Ok(CallToolResult::success(vec![ContentBlock::text(
                "Chart view displayed",
            )])),
            IpcResponse::Error { message } => Err(Self::mcp_error(message)),
        }
    }
}

#[tool_handler]
impl ServerHandler for UltraLogMcpServer {
    fn get_info(&self) -> ServerConfig {
        tracing::info!("get_info called - returning server capabilities");
        // `ServerInfo` and `Implementation` are `#[non_exhaustive]` in rmcp 3.x,
        // so they must be built through their constructors rather than a struct
        // literal.
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build());
        info.protocol_version = ProtocolVersion::V_2024_11_05;
        info.server_info = Implementation::new("ultralog", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(
            "UltraLog MCP Server - Control the UltraLog ECU log viewer application. \
                Use get_state to see loaded files and current view. \
                Load files, select channels to display, create computed channels, \
                and analyze ECU telemetry data."
                .to_string(),
        );
        info
    }
}

#[cfg(test)]
mod tests {
    use crate::parsers::types::EcuType;

    /// Every format with a parser must be named in the `load_file` tool description,
    /// so Claude Desktop is told what it can open. The match is exhaustive on purpose:
    /// a new `EcuType` variant does not compile until it is classified here.
    #[test]
    fn load_file_description_names_every_supported_format() {
        let source = include_str!("server.rs");
        let start = source.find("Load an ECU log file.").unwrap();
        let description = &source[start..start + source[start..].find("\")]").unwrap()];
        let lower = description.to_lowercase();
        let all = [
            EcuType::Haltech,
            EcuType::Aim,
            EcuType::BlueDriver,
            EcuType::DynamicEfi,
            EcuType::Tactrix,
            EcuType::Emerald,
            EcuType::EcuMaster,
            EcuType::Generic,
            EcuType::MegaSquirt,
            EcuType::Mhd,
            EcuType::MotorsportElectronics,
            EcuType::Msl,
            EcuType::RaceChrono,
            EcuType::Aem,
            EcuType::MaxxEcu,
            EcuType::MotEc,
            EcuType::Link,
            EcuType::Locomotive,
            EcuType::RomRaider,
            EcuType::Speeduino,
            EcuType::TorquePro,
            EcuType::Woolich,
            EcuType::Unknown,
        ];
        for ecu in all {
            let has_parser = match ecu {
                EcuType::Aem | EcuType::MaxxEcu | EcuType::MotEc | EcuType::Unknown => false,
                EcuType::Haltech
                | EcuType::Aim
                | EcuType::BlueDriver
                | EcuType::DynamicEfi
                | EcuType::Tactrix
                | EcuType::Emerald
                | EcuType::EcuMaster
                | EcuType::Generic
                | EcuType::MegaSquirt
                | EcuType::Mhd
                | EcuType::MotorsportElectronics
                | EcuType::Msl
                | EcuType::RaceChrono
                | EcuType::Link
                | EcuType::Locomotive
                | EcuType::RomRaider
                | EcuType::Speeduino
                | EcuType::TorquePro
                | EcuType::Woolich => true,
            };
            if has_parser {
                assert!(
                    lower.contains(&ecu.name().to_lowercase()),
                    "load_file description does not name {}",
                    ecu.name()
                );
            }
        }
    }
}
