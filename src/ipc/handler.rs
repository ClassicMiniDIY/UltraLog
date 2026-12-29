//! IPC command handler - processes commands from the MCP server
//!
//! This module contains the logic for handling IPC commands and generating responses.

use std::path::PathBuf;

use crate::analysis::scatter::ZStat;
use crate::analysis::tables::binning::finite_bounds;
use crate::app::UltraLogApp;
use crate::computed::{ComputedChannel, ComputedChannelTemplate};
use crate::expression;
use crate::state::{ActiveTool, ScatterZ};

use super::commands::*;

/// Min and max of the finite values, as the GUI's channel cards show them. `None` for a
/// channel with no finite value (before, an all-NaN column reported +inf / -inf, which
/// JSON writes as null anyway, and one infinite sample hid the real range).
fn finite_min_max(data: &[f64]) -> (Option<f64>, Option<f64>) {
    finite_bounds(data).map_or((None, None), |(lo, hi)| (Some(lo), Some(hi)))
}

impl UltraLogApp {
    /// Handle an incoming IPC command and return a response
    pub fn handle_ipc_command(&mut self, command: IpcCommand) -> IpcResponse {
        match command {
            IpcCommand::Ping => IpcResponse::ok_with_data(ResponseData::Pong),

            IpcCommand::GetState => self.handle_get_state(),

            IpcCommand::LoadFile { path } => self.handle_load_file(path),

            IpcCommand::CloseFile { file_id } => self.handle_close_file(&file_id),

            IpcCommand::SetTimeUnit { file_id, unit } => self.handle_set_time_unit(&file_id, &unit),

            IpcCommand::ListChannels { file_id } => self.handle_list_channels(&file_id),

            IpcCommand::ListMarkers { file_id } => self.handle_list_markers(&file_id),

            IpcCommand::FindPulls { file_id } => match self.file_index(&file_id) {
                Ok(idx) => IpcResponse::ok_with_data(ResponseData::Pulls(self.pulls_info(idx))),
                Err(e) => IpcResponse::error(e),
            },

            IpcCommand::GetHealthReport { file_id, limits } => {
                let result = self
                    .file_index(&file_id)
                    .and_then(|idx| self.health_info(idx, limits.as_ref()));
                self.respond(result, ResponseData::Health)
            }

            IpcCommand::GetLaps { file_id } => match self.file_index(&file_id) {
                Ok(idx) => IpcResponse::ok_with_data(ResponseData::Laps(self.laps_info(idx))),
                Err(e) => IpcResponse::error(e),
            },

            IpcCommand::GetPullCurve { file_id, pull } => {
                let curve = self
                    .file_index(&file_id)
                    .and_then(|idx| self.pull_curve_info(idx, pull));
                match curve {
                    Ok(curve) => IpcResponse::ok_with_data(ResponseData::PullCurve(curve)),
                    Err(e) => IpcResponse::error(e),
                }
            }

            IpcCommand::FindPlaces {
                file_id,
                formula,
                start_time,
                end_time,
                max_places,
            } => self.respond(
                self.find_places_info(&file_id, &formula, start_time, end_time, max_places),
                ResponseData::Places,
            ),

            IpcCommand::GetRangeStats {
                file_id,
                channels,
                start_time,
                end_time,
            } => self.respond(
                self.range_stats_info(&file_id, &channels, start_time, end_time),
                ResponseData::RangeStats,
            ),

            IpcCommand::GetSpectrum {
                file_id,
                channel_name,
                start_time,
                end_time,
                max_points,
            } => self.respond(
                self.spectrum_info(&file_id, &channel_name, start_time, end_time, max_points),
                |s| ResponseData::Spectrum(Box::new(s)),
            ),

            IpcCommand::RunTableGenerator(params) => {
                let result = self.table_run_info(&params);
                self.respond(result, |r| ResponseData::TableRun(Box::new(r)))
            }

            IpcCommand::GetHistogram(params) => self.respond(self.histogram_info(&params), |h| {
                ResponseData::Histogram(Box::new(h))
            }),

            IpcCommand::ListVehicles => {
                IpcResponse::ok_with_data(ResponseData::Vehicles(self.vehicles_info()))
            }

            IpcCommand::SaveVehicle(p) => {
                let result = self.save_vehicle_info(&p);
                self.respond(result, ResponseData::Vehicle)
            }

            IpcCommand::DeleteVehicle { vehicle, confirm } => {
                let result = self.delete_vehicle_info(&vehicle, confirm);
                self.respond(result, ResponseData::VehicleDeleted)
            }

            IpcCommand::SetPullSetup(p) => {
                let result = self.set_pull_setup_info(&p);
                self.respond(result, ResponseData::Pulls)
            }

            IpcCommand::SetLapLine(p) => {
                let result = self.set_lap_line_info(&p);
                self.respond(result, ResponseData::Laps)
            }

            IpcCommand::SetLapSectors(p) => {
                let result = self.set_lap_sectors_info(&p);
                self.respond(result, ResponseData::Laps)
            }

            IpcCommand::SetReferenceLap {
                file_id,
                lap,
                compare_file_id,
            } => {
                let result = self.set_reference_lap_info(&file_id, lap, compare_file_id.as_deref());
                self.respond(result, ResponseData::Laps)
            }

            IpcCommand::ShowLapDelta { file_id, show } => {
                let result = self.show_lap_delta_info(&file_id, show);
                self.respond(result, ResponseData::Laps)
            }

            IpcCommand::SaveTrack {
                file_id,
                name,
                replace,
            } => {
                let result = self.save_track_info(&file_id, &name, replace);
                self.respond(result, ResponseData::TrackSaved)
            }

            IpcCommand::GetLapOverlay(p) => {
                let result = self.lap_overlay_info(&p).map(Box::new);
                self.respond(result, ResponseData::LapOverlay)
            }

            IpcCommand::EditMarker {
                file_id,
                marker_id,
                text,
            } => {
                let result = self.edit_marker_info(&file_id, &marker_id, &text);
                self.respond(result, ResponseData::Markers)
            }

            IpcCommand::MarkPlaces {
                file_id,
                formula,
                text,
                start_time,
                end_time,
            } => {
                let result = self.mark_places_info(
                    &file_id,
                    &formula,
                    text.as_deref(),
                    start_time,
                    end_time,
                );
                self.respond(result, ResponseData::PlacesMarked)
            }

            IpcCommand::SetHealthPicks { file_id, channels } => {
                let result = self.set_health_picks_info(&file_id, &channels);
                self.respond(result, ResponseData::Health)
            }

            IpcCommand::ListStarterViews { file_id } => {
                let result = self.starter_views_info(&file_id);
                self.respond(result, ResponseData::StarterViews)
            }

            IpcCommand::ApplyStarterView { file_id, view } => {
                let result = self.apply_starter_view_info(&file_id, &view);
                self.respond(result, ResponseData::ViewApplied)
            }

            IpcCommand::SetSameScale { file_id, plot, on } => {
                let result = self.set_same_scale_info(&file_id, plot, on);
                self.respond(result, ResponseData::Tab)
            }

            IpcCommand::CompareLogs {
                file_id,
                compare_file_id,
                action,
                offset_s,
            } => {
                let result = self.compare_logs_info(&file_id, &compare_file_id, &action, offset_s);
                self.respond(result, ResponseData::Tab)
            }

            IpcCommand::SetActiveTool { tool } => match self.set_active_tool_info(&tool) {
                Ok(()) => IpcResponse::ok(),
                Err(e) => IpcResponse::error(e),
            },

            IpcCommand::ShowSpectrum {
                file_id,
                channel_name,
                start_time,
                end_time,
            } => {
                let result = self.show_spectrum_info(&file_id, &channel_name, start_time, end_time);
                self.respond(result, ResponseData::Tab)
            }

            IpcCommand::GetTune { file_id } => self.respond(
                self.file_index(&file_id).map(|i| self.tune_info(i)),
                ResponseData::Tune,
            ),

            IpcCommand::GetTuneTable {
                file_id,
                table,
                as_lambda,
            } => self.respond(
                self.tune_table_info(&file_id, &table, as_lambda),
                ResponseData::TuneTable,
            ),

            IpcCommand::AttachTune { file_id, path } => {
                let result = self.file_index(&file_id).and_then(|i| {
                    self.attach_tune_from(i, PathBuf::from(&path))
                        .map(|()| self.tune_info(i))
                });
                self.respond(result, ResponseData::Tune)
            }

            IpcCommand::AddMarker {
                file_id,
                time,
                end_time,
                text,
            } => self.handle_add_marker(&file_id, time, end_time, &text),

            IpcCommand::DeleteMarker { file_id, marker_id } => {
                self.handle_delete_marker(&file_id, marker_id)
            }

            IpcCommand::GetChannelData {
                file_id,
                channel_name,
                time_range,
                max_points,
            } => self.handle_get_channel_data(&file_id, &channel_name, time_range, max_points),

            IpcCommand::GetChannelStats {
                file_id,
                channel_name,
                time_range,
            } => self.handle_get_channel_stats(&file_id, &channel_name, time_range),

            IpcCommand::SelectChannel {
                file_id,
                channel_name,
            } => self.handle_select_channel(&file_id, &channel_name),

            IpcCommand::DeselectChannel {
                file_id,
                channel_name,
            } => self.handle_deselect_channel(&file_id, &channel_name),

            IpcCommand::DeselectAllChannels => self.handle_deselect_all_channels(),

            IpcCommand::CreateComputedChannel {
                name,
                formula,
                unit,
                description,
            } => self.handle_create_computed_channel(name, formula, unit, description),

            IpcCommand::DeleteComputedChannel { name } => {
                self.handle_delete_computed_channel(&name)
            }

            IpcCommand::ListComputedChannels => self.handle_list_computed_channels(),

            IpcCommand::EvaluateFormula {
                file_id,
                formula,
                time_range,
                max_points,
            } => self.handle_evaluate_formula(&file_id, &formula, time_range, max_points),

            IpcCommand::SetTimeRange { start, end } => self.handle_set_time_range(start, end),

            IpcCommand::SetCursor { time } => self.handle_set_cursor(time),

            IpcCommand::Play { speed } => self.handle_play(speed),

            IpcCommand::Pause => self.handle_pause(),

            IpcCommand::Stop => self.handle_stop(),

            IpcCommand::GetCursorValues { file_id } => self.handle_get_cursor_values(&file_id),

            IpcCommand::FindPeaks {
                file_id,
                channel_name,
                min_prominence,
            } => self.handle_find_peaks(&file_id, &channel_name, min_prominence),

            IpcCommand::CorrelateChannels {
                file_id,
                channel_a,
                channel_b,
            } => self.handle_correlate_channels(&file_id, &channel_a, &channel_b),

            IpcCommand::ShowScatterPlot {
                file_id,
                x_channel,
                y_channel,
                z_channel,
                z_stat,
            } => self.handle_show_scatter_plot(
                &file_id,
                &x_channel,
                &y_channel,
                z_channel.as_deref(),
                z_stat.as_deref(),
            ),

            IpcCommand::ShowChart => self.handle_show_chart(),
        }
    }

    // ========================================================================
    // Command Handlers
    // ========================================================================

    fn handle_get_state(&self) -> IpcResponse {
        let files: Vec<FileInfo> = self
            .files
            .iter()
            .enumerate()
            .map(|(idx, f)| self.file_to_info(idx, f))
            .collect();

        let active_file = self.active_tab.map(|t| self.tabs[t].file_index.to_string());

        let selected_channels: Vec<SelectedChannelInfo> = self
            .get_selected_channels()
            .iter()
            .map(|c| {
                let [r, g, b, _] = self.series_style(c.color_index).0.to_array();
                SelectedChannelInfo {
                    file_id: c.file_index.to_string(),
                    channel_name: c.channel.name(),
                    color: format!("#{r:02x}{g:02x}{b:02x}"),
                }
            })
            .collect();

        let state = AppState {
            files,
            active_file,
            selected_channels,
            cursor_time: self.get_cursor_time(),
            visible_time_range: self.get_time_range(),
            is_playing: self.is_playing,
            view_mode: super::views::tool_id(self.active_tool).to_string(),
            tabs: (0..self.tabs.len()).map(|t| self.tab_info(t)).collect(),
        };

        IpcResponse::ok_with_data(ResponseData::State(state))
    }

    fn handle_load_file(&mut self, path: String) -> IpcResponse {
        let path_buf = PathBuf::from(&path);

        if !path_buf.exists() {
            return IpcResponse::error(format!("File not found: {}", path));
        }

        // Check if already loaded
        if let Some(idx) = self.files.iter().position(|f| f.path == path_buf) {
            let info = self.file_to_info(idx, &self.files[idx]);
            return IpcResponse::ok_with_data(ResponseData::FileLoaded(info));
        }

        // Start loading - this is async, so we need to return immediately
        // The file will be available on the next GetState call
        // Not a file the user opened: it does not go in the recent list
        self.start_loading_file_unlisted(path_buf);

        IpcResponse::ok_with_data(ResponseData::Ack)
    }

    fn handle_close_file(&mut self, file_id: &str) -> IpcResponse {
        match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => {
                self.remove_file(idx);
                IpcResponse::ok()
            }
            _ => IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        }
    }

    pub(crate) fn file_index(&self, file_id: &str) -> Result<usize, String> {
        file_id
            .parse::<usize>()
            .ok()
            .filter(|idx| *idx < self.files.len())
            .ok_or_else(|| format!("Invalid file ID: {file_id}"))
    }

    pub(crate) fn marker_infos(&self, file_index: usize) -> Vec<MarkerInfo> {
        let times = self.files[file_index].log.get_times_as_f64();
        self.markers(file_index)
            .iter()
            .filter_map(|m| {
                let (time, end_time) = m.span(times)?;
                Some(MarkerInfo {
                    id: m.id.clone(),
                    time,
                    end_time,
                    text: m.text.clone(),
                })
            })
            .collect()
    }

    fn handle_list_markers(&self, file_id: &str) -> IpcResponse {
        match self.file_index(file_id) {
            Ok(idx) => IpcResponse::ok_with_data(ResponseData::Markers(self.marker_infos(idx))),
            Err(e) => IpcResponse::error(e),
        }
    }

    fn handle_add_marker(
        &mut self,
        file_id: &str,
        time: f64,
        end_time: Option<f64>,
        text: &str,
    ) -> IpcResponse {
        use crate::markers::{MAX_MARKERS, Marker};

        let idx = match self.file_index(file_id) {
            Ok(idx) => idx,
            Err(e) => return IpcResponse::error(e),
        };
        let file = &self.files[idx];
        let times = file.log.get_times_as_f64();
        if end_time.is_some_and(|end| end < time) {
            return IpcResponse::error("end_time is before time");
        }
        let at = |t: f64| crate::state::record_at(times, t);
        let (Some(first), true) = (at(time), end_time.is_none_or(|end| at(end).is_some())) else {
            return IpcResponse::error(format!(
                "The time is outside the log ({} to {} s)",
                times.first().unwrap_or(&0.0),
                times.last().unwrap_or(&0.0)
            ));
        };
        let last = end_time.and_then(at);
        if last == Some(first) {
            return IpcResponse::error("The range has only one record. Leave out end_time");
        }
        let Some(marker) = Marker::new(file, first, last, text) else {
            return IpcResponse::error("The log has no record at that time");
        };
        let id = marker.id.clone();
        if self.add_markers(idx, vec![marker]) == 0 {
            return IpcResponse::error(format!("A log can have {MAX_MARKERS} markers"));
        }
        let mut infos = self.marker_infos(idx);
        infos.retain(|m| m.id == id);
        IpcResponse::ok_with_data(ResponseData::Markers(infos))
    }

    fn handle_delete_marker(&mut self, file_id: &str, marker_id: String) -> IpcResponse {
        let idx = match self.file_index(file_id) {
            Ok(idx) => idx,
            Err(e) => return IpcResponse::error(e),
        };
        if self.delete_markers(idx, std::slice::from_ref(&marker_id), false) == 0 {
            return IpcResponse::error(format!("No marker with ID {marker_id}"));
        }
        IpcResponse::ok()
    }

    fn handle_set_time_unit(&mut self, file_id: &str, unit: &str) -> IpcResponse {
        use crate::state::TimeUnit;

        let idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        };
        let unit = match unit.trim().to_ascii_lowercase().as_str() {
            "s" | "sec" | "seconds" => TimeUnit::Seconds,
            "ms" | "msec" | "milliseconds" => TimeUnit::Milliseconds,
            other => {
                return IpcResponse::error(format!(
                    "Unknown time unit '{}': use \"s\" or \"ms\"",
                    other
                ));
            }
        };
        if self.files[idx].assumed_time_unit.is_none() {
            return IpcResponse::error(format!(
                "File {} states its time unit; only an assumed unit can be changed",
                file_id
            ));
        }
        // No change when the unit is already the one asked for.
        self.set_assumed_time_unit(idx, unit);
        let info = self.file_to_info(idx, &self.files[idx]);
        IpcResponse::ok_with_data(ResponseData::FileLoaded(info))
    }

    fn handle_list_channels(&self, file_id: &str) -> IpcResponse {
        let file_idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        };

        let file = &self.files[file_idx];
        let mut channels: Vec<ChannelInfo> = file
            .log
            .channels
            .iter()
            .enumerate()
            .map(|(idx, c)| {
                let (min_val, max_val) =
                    finite_min_max(file.get_channel_column(idx).unwrap_or(&[]));

                ChannelInfo {
                    name: c.name(),
                    unit: c.unit().to_string(),
                    channel_type: c.type_name(),
                    is_computed: false,
                    min_value: min_val,
                    max_value: max_val,
                }
            })
            .collect();

        // Add computed channels
        if let Some(computed) = self.file_computed_channels.get(&file_idx) {
            for c in computed {
                let (min_val, max_val) = c
                    .cached_data
                    .as_deref()
                    .map_or((None, None), finite_min_max);

                channels.push(ChannelInfo {
                    name: c.name().to_string(),
                    unit: c.unit().to_string(),
                    channel_type: "Computed".to_string(),
                    is_computed: true,
                    min_value: min_val,
                    max_value: max_val,
                });
            }
        }

        IpcResponse::ok_with_data(ResponseData::Channels(channels))
    }

    /// Resolve a channel (raw or computed) to its full, un-downsampled series.
    ///
    /// Callers that need exact aggregates - stats, peaks, correlation - must go
    /// through this rather than [`Self::handle_get_channel_data`], whose
    /// response is downsampled for transport.
    fn channel_series(
        &self,
        file_id: &str,
        channel_name: &str,
        time_range: Option<(f64, f64)>,
    ) -> Result<(Vec<f64>, Vec<f64>), String> {
        let file_idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return Err(format!("Invalid file ID: {}", file_id)),
        };

        let file = &self.files[file_idx];

        // Find channel by name
        let channel_idx = file
            .log
            .channels
            .iter()
            .position(|c| c.name().eq_ignore_ascii_case(channel_name));

        if let Some(idx) = channel_idx {
            let all_times = file.log.get_times_as_f64().to_vec();
            // Same values as `Log::get_channel_data`, copied from the column
            let all_values = file.get_channel_column(idx).unwrap_or(&[]).to_vec();
            Self::require_aligned(channel_name, &all_times, &all_values)?;
            return Ok(self.filter_by_time_range(all_times, all_values, time_range));
        }

        // Check computed channels
        let Some(computed) = self.file_computed_channels.get(&file_idx) else {
            return Err(format!("Channel not found: {}", channel_name));
        };
        let Some(c) = computed
            .iter()
            .find(|c| c.name().eq_ignore_ascii_case(channel_name))
        else {
            return Err(format!("Channel not found: {}", channel_name));
        };
        let Some(data) = &c.cached_data else {
            return Err("Computed channel not evaluated yet".to_string());
        };

        let all_times = file.log.get_times_as_f64().to_vec();
        Self::require_aligned(channel_name, &all_times, data)?;
        Ok(self.filter_by_time_range(all_times, data.clone(), time_range))
    }

    /// Reject a times/values pair whose lengths disagree.
    ///
    /// `Log::get_channel_data` is a `filter_map` that drops a row missing the
    /// column entirely, and an analysis-derived `cached_data` is only as long as
    /// the algorithm made it, so a ragged log can yield fewer values than times.
    /// Such a pair is not merely short, it is misaligned from the first dropped
    /// row onward - and `filter_by_time_range`'s `zip` would quietly paper over
    /// the mismatch while `downsample_lttb` indexes `values` off `times.len()`
    /// and panics on the GUI thread.
    ///
    /// `src/ui/chart.rs` refuses to plot this case for the same reason; the data
    /// API refuses to serve it rather than return numbers attributed to the
    /// wrong timestamps.
    pub fn require_aligned(
        channel_name: &str,
        times: &[f64],
        values: &[f64],
    ) -> Result<(), String> {
        if times.len() != values.len() {
            return Err(format!(
                "Channel '{}' has {} values for {} timestamps; the log rows are ragged, \
                 so samples cannot be matched to times",
                channel_name,
                values.len(),
                times.len()
            ));
        }
        Ok(())
    }

    fn handle_get_channel_data(
        &self,
        file_id: &str,
        channel_name: &str,
        time_range: Option<(f64, f64)>,
        max_points: Option<usize>,
    ) -> IpcResponse {
        let (times, values) = match self.channel_series(file_id, channel_name, time_range) {
            Ok(series) => series,
            Err(message) => return IpcResponse::error(message),
        };

        let total_samples = times.len();
        let (times, values, downsampled) = Self::limit_samples(times, values, max_points);

        IpcResponse::ok_with_data(ResponseData::ChannelData {
            times,
            values,
            total_samples,
            downsampled,
        })
    }

    /// Reduce a series to at most `max_points` samples for transport.
    ///
    /// An unbounded per-record array is not deliverable over MCP: streamable-HTTP
    /// clients silently discard any SSE event above 1 MiB, leaving the caller
    /// hanging with neither a result nor an error (issue #88). LTTB is used
    /// rather than plain striding so peaks and dropouts survive the reduction.
    ///
    /// Returns the reduced series plus whether any reduction actually happened.
    pub fn limit_samples(
        times: Vec<f64>,
        values: Vec<f64>,
        max_points: Option<usize>,
    ) -> (Vec<f64>, Vec<f64>, bool) {
        let budget = resolve_max_points(max_points);
        if times.len() <= budget {
            return (times, values, false);
        }

        // LTTB needs at least 3 buckets; below that, keep evenly spaced samples.
        if budget < 3 {
            let step = times.len().div_ceil(budget);
            let t = times.iter().step_by(step).copied().take(budget).collect();
            let v = values.iter().step_by(step).copied().take(budget).collect();
            return (t, v, true);
        }

        let points = Self::downsample_lttb(&times, &values, budget);
        let t = points.iter().map(|p| p[0]).collect();
        let v = points.iter().map(|p| p[1]).collect();
        (t, v, true)
    }

    fn handle_get_channel_stats(
        &self,
        file_id: &str,
        channel_name: &str,
        time_range: Option<(f64, f64)>,
    ) -> IpcResponse {
        // Stats must be exact, so they run over the full series rather than the
        // downsampled payload `handle_get_channel_data` returns.
        let (times, values) = match self.channel_series(file_id, channel_name, time_range) {
            Ok(series) => series,
            Err(message) => return IpcResponse::error(message),
        };

        if values.is_empty() {
            return IpcResponse::error("No data in range");
        }

        let stats = self.compute_stats(&times, &values);
        IpcResponse::ok_with_data(ResponseData::Stats(stats))
    }

    fn handle_select_channel(&mut self, file_id: &str, channel_name: &str) -> IpcResponse {
        let file_idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        };

        // Ensure we have a tab for this file
        if self.tabs.iter().all(|t| t.file_index != file_idx) {
            self.switch_to_file_tab(file_idx);
        } else {
            // Switch to the existing tab
            if let Some(tab_idx) = self.tabs.iter().position(|t| t.file_index == file_idx) {
                self.active_tab = Some(tab_idx);
                self.selected_file = Some(file_idx);
            }
        }

        let file = &self.files[file_idx];

        // Find channel by name
        if let Some(idx) = file
            .log
            .channels
            .iter()
            .position(|c| c.name().eq_ignore_ascii_case(channel_name))
        {
            self.add_channel(file_idx, idx);
            IpcResponse::ok()
        } else {
            // Check computed channels
            if let Some(computed) = self.file_computed_channels.get(&file_idx) {
                if let Some(comp_idx) = computed
                    .iter()
                    .position(|c| c.name().eq_ignore_ascii_case(channel_name))
                {
                    // The active tab is this file's (above). A computed channel is not in
                    // `log.channels`, so it goes through its own path
                    // A channel already on the chart is selected: that is not an error.
                    // A full chart is, with the reason
                    let index = self.files[file_idx].log.channels.len() + comp_idx;
                    let selected = self.active_tab.is_some_and(|t| {
                        self.tabs[t]
                            .selected_channels
                            .iter()
                            .any(|c| c.file_index == file_idx && c.channel_index == index)
                    });
                    match self.add_computed_to_chart_in(file_idx, comp_idx, crate::i18n::MCP_LOCALE)
                    {
                        Err(reason) if !selected => IpcResponse::error(reason),
                        _ => IpcResponse::ok(),
                    }
                } else {
                    IpcResponse::error(format!("Channel not found: {}", channel_name))
                }
            } else {
                IpcResponse::error(format!("Channel not found: {}", channel_name))
            }
        }
    }

    fn handle_deselect_channel(&mut self, file_id: &str, channel_name: &str) -> IpcResponse {
        let file_idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        };

        // Find the channel in selected channels
        if let Some(tab_idx) = self.active_tab {
            let tab = &self.tabs[tab_idx];
            if let Some(idx) = tab.selected_channels.iter().position(|c| {
                c.file_index == file_idx && c.channel.name().eq_ignore_ascii_case(channel_name)
            }) {
                self.remove_channel(idx);
                return IpcResponse::ok();
            }
        }

        IpcResponse::error(format!("Channel not selected: {}", channel_name))
    }

    fn handle_deselect_all_channels(&mut self) -> IpcResponse {
        // Through the one removal path, so plot areas and the track-map colour slot follow.
        // The compare choice (log B) stays: it is a log choice, not a channel.
        if let Some(tab_idx) = self.active_tab {
            let tab = &mut self.tabs[tab_idx];
            for idx in (0..tab.selected_channels.len()).rev() {
                tab.remove_selected_channel(idx);
            }
        }
        IpcResponse::ok()
    }

    fn handle_create_computed_channel(
        &mut self,
        name: String,
        formula: String,
        unit: String,
        description: Option<String>,
    ) -> IpcResponse {
        // Validate the formula
        let available_channels = self.get_available_channel_names();
        let active_log = self
            .active_tab
            .and_then(|idx| self.files.get(self.tabs[idx].file_index))
            .map(|file| &file.log);
        let valid = match active_log {
            Some(log) => expression::validate_for_log(&formula, log),
            None => expression::validate_formula(&formula, &available_channels),
        };
        if let Err(e) = valid {
            return IpcResponse::error(format!("Invalid formula: {}", e));
        }

        // Create the template
        let template = ComputedChannelTemplate::new(
            name.clone(),
            formula.clone(),
            unit,
            description.unwrap_or_default(),
        );

        // Add to library
        self.computed_library.add_template(template.clone());
        let _ = self.computed_library.save();

        // Create and add computed channel to active file
        let mut computed = ComputedChannel::from_template(template);

        // Evaluate it for the active file
        if let Some(tab_idx) = self.active_tab {
            let file_idx = self.tabs[tab_idx].file_index;
            if file_idx < self.files.len() {
                let file = &self.files[file_idx];

                // Build bindings
                let refs = expression::extract_channel_references(&formula);
                match expression::build_channel_bindings(&refs, &available_channels) {
                    Ok(bindings) => {
                        computed.channel_bindings = bindings.clone();

                        match expression::evaluate_for_log(&formula, &bindings, &file.log) {
                            Ok(values) => {
                                computed.cached_data = Some(values);
                            }
                            Err(e) => {
                                computed.error = Some(e);
                            }
                        }
                    }
                    Err(e) => {
                        computed.error = Some(e);
                    }
                }

                self.add_computed_channel(computed);
            }
        }

        IpcResponse::ok()
    }

    fn handle_delete_computed_channel(&mut self, name: &str) -> IpcResponse {
        // Remove from library
        if let Some(pos) = self
            .computed_library
            .templates
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name))
        {
            self.computed_library.templates.remove(pos);
            let _ = self.computed_library.save();
        }

        // Remove from active file's computed channels
        if let Some(tab_idx) = self.active_tab {
            let file_idx = self.tabs[tab_idx].file_index;
            // A lap channel: the three go together, as *Hide delta* takes them away
            let lap = self.file_computed_channels.get(&file_idx).is_some_and(|c| {
                c.iter().any(|c| {
                    c.name().eq_ignore_ascii_case(name)
                        && matches!(c.source, crate::computed::ComputedSource::Lap(_))
                })
            });
            if lap {
                // Taking the channels away cannot be refused
                let _ = self.set_lap_channels(file_idx, false);
            } else if let Some(pos) = self
                .file_computed_channels
                .get(&file_idx)
                .and_then(|c| c.iter().position(|c| c.name().eq_ignore_ascii_case(name)))
            {
                // The GUI's own removal: every tab's selection, the other views and the caches
                self.remove_file_computed_channel(file_idx, pos);
            }
        }

        IpcResponse::ok()
    }

    fn handle_list_computed_channels(&self) -> IpcResponse {
        let channels: Vec<ComputedChannelInfo> = self
            .computed_library
            .templates
            .iter()
            .map(|t| ComputedChannelInfo {
                id: t.id.clone(),
                name: t.name.clone(),
                formula: t.formula.clone(),
                unit: t.unit.clone(),
                description: t.description.clone(),
            })
            .collect();

        IpcResponse::ok_with_data(ResponseData::ComputedChannels(channels))
    }

    fn handle_evaluate_formula(
        &self,
        file_id: &str,
        formula: &str,
        time_range: Option<(f64, f64)>,
        max_points: Option<usize>,
    ) -> IpcResponse {
        let file_idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        };

        let file = &self.files[file_idx];
        let available_channels: Vec<String> = file.log.channels.iter().map(|c| c.name()).collect();

        // Validate formula
        if let Err(e) = expression::validate_for_log(formula, &file.log) {
            return IpcResponse::error(format!("Invalid formula: {}", e));
        }

        // Build bindings and evaluate
        let refs = expression::extract_channel_references(formula);
        let bindings = match expression::build_channel_bindings(&refs, &available_channels) {
            Ok(b) => b,
            Err(e) => return IpcResponse::error(e),
        };

        let all_values = match expression::evaluate_for_log(formula, &bindings, &file.log) {
            Ok(v) => v,
            Err(e) => return IpcResponse::error(e),
        };

        let all_times = file.log.get_times_as_f64().to_vec();
        // Same alignment precondition as `channel_series`: the evaluator emits
        // one value per record, so a disagreement here means the log itself is
        // ragged and `limit_samples` would index past the end of `values`.
        if let Err(e) = Self::require_aligned(formula, &all_times, &all_values) {
            return IpcResponse::error(e);
        }
        let (times, values) = self.filter_by_time_range(all_times, all_values, time_range);

        // Stats are computed before downsampling so they describe every record
        // in range, not just the samples that fit in the response.
        let stats = self.compute_stats(&times, &values);

        let total_samples = times.len();
        let (times, values, downsampled) = Self::limit_samples(times, values, max_points);

        IpcResponse::ok_with_data(ResponseData::FormulaResult {
            times,
            values,
            stats,
            total_samples,
            downsampled,
        })
    }

    fn handle_set_time_range(&mut self, start: f64, end: f64) -> IpcResponse {
        self.set_time_range(Some((start, end)));
        self.set_chart_interacted(true);
        IpcResponse::ok()
    }

    fn handle_set_cursor(&mut self, time: f64) -> IpcResponse {
        self.set_cursor_time(Some(time));
        let record = self.find_record_at_time(time);
        self.set_cursor_record(record);
        IpcResponse::ok()
    }

    fn handle_play(&mut self, speed: Option<f64>) -> IpcResponse {
        if let Some(s) = speed {
            self.playback_speed = s.clamp(0.25, 8.0);
        }
        self.is_playing = true;
        self.last_frame_time = Some(std::time::Instant::now());
        IpcResponse::ok()
    }

    fn handle_pause(&mut self) -> IpcResponse {
        self.is_playing = false;
        IpcResponse::ok()
    }

    fn handle_stop(&mut self) -> IpcResponse {
        self.is_playing = false;
        if let Some((min, _)) = self.get_time_range() {
            self.set_cursor_time(Some(min));
            self.set_cursor_record(Some(0));
        }
        IpcResponse::ok()
    }

    fn handle_get_cursor_values(&self, file_id: &str) -> IpcResponse {
        let file_idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        };

        // Every file is looked up at the cursor time (log B minus its offset), with no values
        // outside its own span (R4): the same rule as the chart legend.
        let Some(cursor_time) = self.get_cursor_time() else {
            return IpcResponse::error("No cursor position set");
        };
        let Some(cursor_record) = self.record_at(file_idx, cursor_time) else {
            return IpcResponse::error(format!(
                "File {file_id} has no data at the cursor time {cursor_time:.3} s"
            ));
        };

        let file = &self.files[file_idx];
        let mut values = Vec::new();

        for (idx, channel) in file.log.channels.iter().enumerate() {
            if let Some(value) = self.get_value_at_record(file_idx, idx, cursor_record) {
                values.push(CursorValue {
                    channel_name: channel.name(),
                    value,
                    unit: channel.unit().to_string(),
                });
            }
        }

        IpcResponse::ok_with_data(ResponseData::CursorValues(values))
    }

    fn handle_find_peaks(
        &self,
        file_id: &str,
        channel_name: &str,
        min_prominence: Option<f64>,
    ) -> IpcResponse {
        let (times, values) = match self.channel_series(file_id, channel_name, None) {
            Ok(series) => series,
            Err(message) => return IpcResponse::error(message),
        };

        let mut peaks = self.find_peaks_in_data(&times, &values, min_prominence.unwrap_or(0.1));

        // Peak count scales with channel noise, not with anything the caller
        // asked for, so a noisy channel can otherwise produce a payload too
        // large to deliver (issue #88). Select the most prominent, then restore
        // chronological order so the series still reads as a timeline.
        //
        // `total_peaks` is reported alongside because a bare truncated list is
        // indistinguishable from a complete one: a caller asked "how many boost
        // spikes?" would read exactly MAX_PEAKS off a channel with thousands and
        // believe it.
        let total_peaks = peaks.len();
        let truncated = total_peaks > MAX_PEAKS;
        if truncated {
            peaks.sort_by(|a, b| {
                b.prominence
                    .partial_cmp(&a.prominence)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            peaks.truncate(MAX_PEAKS);
            peaks.sort_by(|a, b| {
                a.time
                    .partial_cmp(&b.time)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }

        IpcResponse::ok_with_data(ResponseData::Peaks {
            peaks,
            total_peaks,
            truncated,
        })
    }

    fn handle_correlate_channels(
        &self,
        file_id: &str,
        channel_a: &str,
        channel_b: &str,
    ) -> IpcResponse {
        let (_, a) = match self.channel_series(file_id, channel_a, None) {
            Ok(series) => series,
            Err(message) => return IpcResponse::error(message),
        };
        let (_, b) = match self.channel_series(file_id, channel_b, None) {
            Ok(series) => series,
            Err(message) => return IpcResponse::error(message),
        };

        if a.len() != b.len() || a.is_empty() {
            return IpcResponse::error("Channels have different lengths or are empty");
        }
        // Lap channels are NaN outside full laps: correlate the records where both have a value
        let (a, b): (Vec<f64>, Vec<f64>) = a
            .iter()
            .zip(&b)
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .map(|(x, y)| (*x, *y))
            .unzip();
        if a.len() < 2 {
            return IpcResponse::error("Fewer than 2 records have a value in both channels");
        }

        let coefficient = self.compute_correlation(&a, &b);
        let interpretation = self.interpret_correlation(coefficient);

        IpcResponse::ok_with_data(ResponseData::Correlation {
            coefficient,
            interpretation,
        })
    }

    fn handle_show_scatter_plot(
        &mut self,
        file_id: &str,
        x_channel: &str,
        y_channel: &str,
        z_channel: Option<&str>,
        z_stat: Option<&str>,
    ) -> IpcResponse {
        let file_idx = match file_id.parse::<usize>() {
            Ok(idx) if idx < self.files.len() => idx,
            _ => return IpcResponse::error(format!("Invalid file ID: {}", file_id)),
        };

        // Find channel indices first (while we only have immutable borrow). Computed channels
        // follow the log's own channels, as in the scatter plot's channel lists.
        let file = &self.files[file_idx];
        let base = file.log.channels.len();
        let computed = self.file_computed_channels.get(&file_idx);
        let find = |name: &str| {
            file.log
                .channels
                .iter()
                .position(|c| c.name().eq_ignore_ascii_case(name))
                .or_else(|| {
                    computed?
                        .iter()
                        .position(|c| c.name().eq_ignore_ascii_case(name))
                        .map(|i| base + i)
                })
        };
        let Some(x) = find(x_channel) else {
            return IpcResponse::error(format!("Channel not found: {}", x_channel));
        };
        let Some(y) = find(y_channel) else {
            return IpcResponse::error(format!("Channel not found: {}", y_channel));
        };
        let stat = match z_stat.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("mean") => ZStat::Mean,
            Some("min") => ZStat::Min,
            Some("max") => ZStat::Max,
            Some(other) => {
                return IpcResponse::error(format!(
                    "Invalid z_stat: {other} (expected mean, min or max)"
                ));
            }
        };
        let z = match z_channel {
            None if z_stat.is_some() => {
                return IpcResponse::error("z_stat needs a z_channel".to_string());
            }
            None => ScatterZ::Hits,
            Some(name) => match find(name) {
                Some(index) => ScatterZ::Channel { index, stat },
                None => return IpcResponse::error(format!("Channel not found: {}", name)),
            },
        };

        // Scatter state lives on the tab, and the indices belong to this file,
        // so the file's tab must be the active one before the state is written.
        self.switch_to_file_tab(file_idx);
        self.set_active_tool(ActiveTool::ScatterPlot);

        if let Some(state) = self.get_scatter_plot_state_mut() {
            state.left.x_channel = Some(x);
            state.left.y_channel = Some(y);
            if state.left.z != z {
                state.left.z_range = None;
            }
            state.left.z = z;
            state.left.selected_point = None;
        }

        IpcResponse::ok()
    }

    fn handle_show_chart(&mut self) -> IpcResponse {
        self.set_active_tool(ActiveTool::LogViewer);
        IpcResponse::ok()
    }

    // ========================================================================
    // Helper Functions
    // ========================================================================

    fn file_to_info(&self, idx: usize, file: &crate::state::LoadedFile) -> FileInfo {
        let times = file.log.get_times_as_f64();
        let duration = if times.len() >= 2 {
            times.last().unwrap_or(&0.0) - times.first().unwrap_or(&0.0)
        } else {
            0.0
        };

        let sample_rate = if duration > 0.0 && times.len() > 1 {
            (times.len() - 1) as f64 / duration
        } else {
            0.0
        };

        FileInfo {
            id: idx.to_string(),
            path: file.path.to_string_lossy().to_string(),
            name: file.name.clone(),
            ecu_type: file.ecu_type.name().to_string(),
            channel_count: file.log.channels.len(),
            record_count: file.log.record_count(),
            duration,
            sample_rate,
            time_unit_assumed: file.assumed_time_unit.map(|u| u.label().to_string()),
            tune: file.tune().map(|t| match t.source {
                crate::tune::TuneSource::Log => "log".to_string(),
                crate::tune::TuneSource::File(_) => "file".to_string(),
            }),
        }
    }

    fn filter_by_time_range(
        &self,
        times: Vec<f64>,
        values: Vec<f64>,
        time_range: Option<(f64, f64)>,
    ) -> (Vec<f64>, Vec<f64>) {
        if let Some((start, end)) = time_range {
            let filtered: Vec<(f64, f64)> = times
                .into_iter()
                .zip(values)
                .filter(|(t, _)| *t >= start && *t <= end)
                .collect();

            let times: Vec<f64> = filtered.iter().map(|(t, _)| *t).collect();
            let values: Vec<f64> = filtered.iter().map(|(_, v)| *v).collect();
            (times, values)
        } else {
            (times, values)
        }
    }

    fn compute_stats(&self, times: &[f64], values: &[f64]) -> ChannelStats {
        // NaN is "no value" (a lap channel outside a lap): left out, or one NaN would make the
        // mean, deviation and median NaN, which serde_json writes as null.
        if values.iter().any(|v| !v.is_finite()) {
            let (t, v): (Vec<f64>, Vec<f64>) = values
                .iter()
                .enumerate()
                .filter(|(_, v)| v.is_finite())
                .map(|(i, &v)| (times.get(i).copied().unwrap_or(0.0), v))
                .unzip();
            return self.compute_stats(&t, &v);
        }
        if values.is_empty() {
            return ChannelStats {
                min: 0.0,
                max: 0.0,
                mean: 0.0,
                std_dev: 0.0,
                median: 0.0,
                count: 0,
                min_time: 0.0,
                max_time: 0.0,
                change: None,
            };
        }

        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut min_time = 0.0;
        let mut max_time = 0.0;
        let mut sum = 0.0;

        for (i, &v) in values.iter().enumerate() {
            if v < min {
                min = v;
                min_time = times.get(i).copied().unwrap_or(0.0);
            }
            if v > max {
                max = v;
                max_time = times.get(i).copied().unwrap_or(0.0);
            }
            sum += v;
        }

        let mean = sum / values.len() as f64;

        let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
        let std_dev = variance.sqrt();

        let mut sorted = values.to_vec();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = if sorted.len().is_multiple_of(2) {
            (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) / 2.0
        } else {
            sorted[sorted.len() / 2]
        };

        ChannelStats {
            min,
            max,
            mean,
            std_dev,
            median,
            count: values.len(),
            min_time,
            max_time,
            change: Some(values[values.len() - 1] - values[0]),
        }
    }

    fn find_peaks_in_data(&self, times: &[f64], values: &[f64], min_prominence: f64) -> Vec<Peak> {
        let mut peaks = Vec::new();

        if values.len() < 3 {
            return peaks;
        }

        // Simple peak detection: local maxima
        for i in 1..values.len() - 1 {
            if values[i] > values[i - 1] && values[i] > values[i + 1] {
                // Calculate prominence (height above surrounding valleys)
                let left_min = values[..i]
                    .iter()
                    .rev()
                    .take(10)
                    .cloned()
                    .fold(f64::INFINITY, f64::min);
                let right_min = values[i + 1..]
                    .iter()
                    .take(10)
                    .cloned()
                    .fold(f64::INFINITY, f64::min);
                let prominence = values[i] - left_min.max(right_min);

                if prominence >= min_prominence {
                    peaks.push(Peak {
                        time: times[i],
                        value: values[i],
                        prominence,
                    });
                }
            }
        }

        peaks
    }

    fn compute_correlation(&self, a: &[f64], b: &[f64]) -> f64 {
        let n = a.len() as f64;
        let mean_a = a.iter().sum::<f64>() / n;
        let mean_b = b.iter().sum::<f64>() / n;

        let mut cov = 0.0;
        let mut var_a = 0.0;
        let mut var_b = 0.0;

        for (ai, bi) in a.iter().zip(b.iter()) {
            let da = ai - mean_a;
            let db = bi - mean_b;
            cov += da * db;
            var_a += da * da;
            var_b += db * db;
        }

        if var_a == 0.0 || var_b == 0.0 {
            return 0.0;
        }

        cov / (var_a.sqrt() * var_b.sqrt())
    }

    fn interpret_correlation(&self, r: f64) -> String {
        let abs_r = r.abs();
        let strength = if abs_r >= 0.9 {
            "very strong"
        } else if abs_r >= 0.7 {
            "strong"
        } else if abs_r >= 0.5 {
            "moderate"
        } else if abs_r >= 0.3 {
            "weak"
        } else {
            "very weak or no"
        };

        let direction = if r > 0.0 { "positive" } else { "negative" };

        format!(
            "{} {} correlation (r={:.3})",
            strength.chars().next().unwrap().to_uppercase().to_string() + &strength[1..],
            direction,
            r
        )
    }
}

/// The 4.1.0 read tools (P2 of `docs/plans/2026-12-17-mcp-parity.md`). Times are file time;
/// values are in the log's own units.
impl UltraLogApp {
    fn respond<T>(
        &self,
        result: Result<T, String>,
        wrap: impl FnOnce(T) -> ResponseData,
    ) -> IpcResponse {
        match result {
            Ok(data) => IpcResponse::ok_with_data(wrap(data)),
            Err(e) => IpcResponse::error(e),
        }
    }

    /// A channel of a file by name (case ignored): log channels first, then computed ones.
    /// Returns its index (as `get_channel_data_ref` takes it), its name and its unit.
    pub(crate) fn channel_by_name(
        &self,
        file_index: usize,
        name: &str,
    ) -> Option<(usize, String, String)> {
        let log = &self.files.get(file_index)?.log;
        if let Some(i) = log
            .channels
            .iter()
            .position(|c| c.name().eq_ignore_ascii_case(name))
        {
            let c = &log.channels[i];
            return Some((i, c.name(), c.unit().to_string()));
        }
        let computed = self.file_computed_channels.get(&file_index)?;
        let j = computed
            .iter()
            .position(|c| c.name().eq_ignore_ascii_case(name))?;
        let c = &computed[j];
        Some((
            log.channels.len() + j,
            c.name().to_string(),
            c.unit().to_string(),
        ))
    }

    pub(crate) fn find_places_info(
        &self,
        file_id: &str,
        formula: &str,
        start_time: Option<f64>,
        end_time: Option<f64>,
        max_places: Option<usize>,
    ) -> Result<PlacesInfo, String> {
        let idx = self.file_index(file_id)?;
        let log = &self.files[idx].log;
        let times = log.get_times_as_f64();
        let mut hits = crate::expression::filter::evaluate_filter(formula, log)?;
        let lo = start_time.map_or(0, |t| times.partition_point(|&x| x < t));
        let hi = end_time.map_or(times.len(), |t| times.partition_point(|&x| x <= t));
        // Outside the range nothing is a place, so a place that crosses an end is cut there
        for (i, hit) in hits.iter_mut().enumerate() {
            if i < lo || i >= hi {
                *hit = false;
            }
        }
        let records_true = hits.iter().filter(|h| **h).count();
        let places: Vec<PlaceInfo> = crate::find::places(&hits)
            .into_iter()
            .map(|p| PlaceInfo {
                start_time: times[p.first],
                end_time: times[p.last],
                duration: times[p.last] - times[p.first],
                first_record: p.first,
                last_record: p.last,
            })
            .collect();
        let cap = resolve_cap(max_places, DEFAULT_MAX_PLACES, MAX_PLACES_LIMIT);
        Ok(PlacesInfo {
            formula: formula.to_string(),
            places: Capped::first(places, cap),
            records_true,
            records_searched: hi.saturating_sub(lo),
        })
    }

    pub(crate) fn range_stats_info(
        &self,
        file_id: &str,
        channels: &[String],
        start_time: f64,
        end_time: f64,
    ) -> Result<Vec<RangeStatsInfo>, String> {
        let idx = self.file_index(file_id)?;
        if channels.is_empty() {
            return Err("Name at least one channel".to_string());
        }
        if channels.len() > MAX_RANGE_STATS_CHANNELS {
            return Err(format!(
                "At most {MAX_RANGE_STATS_CHANNELS} channels per call; {} were named",
                channels.len()
            ));
        }
        if !(start_time.is_finite() && end_time.is_finite() && start_time <= end_time) {
            return Err("start_time must be a time at or before end_time".to_string());
        }
        let times = self.files[idx].log.get_times_as_f64();
        Ok(channels
            .iter()
            .map(|name| {
                let mut info = RangeStatsInfo {
                    channel: name.clone(),
                    unit: String::new(),
                    min: None,
                    mean: None,
                    max: None,
                    change: None,
                    samples: 0,
                    min_time: None,
                    min_record: None,
                    max_time: None,
                    max_record: None,
                    error: None,
                };
                let Some((ci, real, unit)) = self.channel_by_name(idx, name) else {
                    info.error = Some(format!("Channel not found: {name}"));
                    return info;
                };
                (info.channel, info.unit) = (real, unit);
                let data = self.get_channel_data_ref(idx, ci);
                if data.len() != times.len() {
                    info.error = Some(format!(
                        "The channel has {} values for {} records, so values cannot be matched to times",
                        data.len(),
                        times.len()
                    ));
                    return info;
                }
                match crate::range_stats::range_stats(times, data, start_time, end_time, |v| v) {
                    Some(s) => {
                        info.min = Some(s.min);
                        info.mean = Some(s.mean);
                        info.max = Some(s.max);
                        info.change = Some(s.change);
                        info.samples = s.samples;
                        info.min_time = Some(times[s.min_index]);
                        info.min_record = Some(s.min_index);
                        info.max_time = Some(times[s.max_index]);
                        info.max_record = Some(s.max_index);
                    }
                    None => info.error = Some("No finite sample in the range".to_string()),
                }
                info
            })
            .collect())
    }

    pub(crate) fn spectrum_info(
        &self,
        file_id: &str,
        channel_name: &str,
        start_time: f64,
        end_time: f64,
        max_points: Option<usize>,
    ) -> Result<SpectrumInfo, String> {
        use crate::i18n::MCP_LOCALE;
        let idx = self.file_index(file_id)?;
        if !(start_time.is_finite() && end_time.is_finite() && start_time < end_time) {
            return Err("start_time must be before end_time".to_string());
        }
        let (ci, channel, unit) = self
            .channel_by_name(idx, channel_name)
            .ok_or_else(|| format!("Channel not found: {channel_name}"))?;
        let mut info = SpectrumInfo {
            channel,
            unit: unit.clone(),
            start_time,
            end_time,
            refusal_id: None,
            refusal: None,
            peaks: Vec::new(),
            resolution_hz: None,
            nyquist_hz: None,
            held_above_hz: None,
            frequencies_hz: Vec::new(),
            amplitudes: Vec::new(),
            downsampled: false,
            notes: vec![
                "Amplitude spectrum of the resampled, detrended range (Hann window), in the channel's unit"
                    .to_string(),
                "A logger has no anti-alias filter, so a peak can be an alias of a faster signal"
                    .to_string(),
            ],
        };
        match self.spectrum_for(idx, ci, start_time, end_time, &unit, false) {
            Err(r) => {
                info.refusal_id = Some(r.id().to_string());
                info.refusal = Some(crate::ui::spectrum::refusal_text(
                    &r,
                    |t| format!("{t:.3} s"),
                    MCP_LOCALE,
                ));
            }
            Ok(spec) => {
                let max = resolve_max_points(max_points);
                let points = spec.display_points(max);
                info.downsampled = points.len() < spec.amps.len();
                info.frequencies_hz = points.iter().map(|p| p[0]).collect();
                info.amplitudes = points.iter().map(|p| p[1]).collect();
                info.peaks = spec
                    .peaks
                    .iter()
                    .map(|p| SpectrumPeak {
                        frequency_hz: p.freq,
                        period_s: 1.0 / p.freq,
                        amplitude: p.amp,
                    })
                    .collect();
                info.resolution_hz = Some(spec.resolution);
                info.nyquist_hz = Some(spec.nyquist());
                info.held_above_hz = spec.held_above;
            }
        }
        Ok(info)
    }

    pub(crate) fn tune_info(&self, file_index: usize) -> TuneInfo {
        use crate::tune::{TableKind, TuneSource};
        let Some(tune) = self.files.get(file_index).and_then(|f| f.tune()) else {
            return TuneInfo {
                has_tune: false,
                source: None,
                path: None,
                family: None,
                signature: None,
                firmware: None,
                write_date: None,
                stoich: None,
                tables: Vec::new(),
            };
        };
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        TuneInfo {
            has_tune: true,
            source: Some(match tune.source {
                TuneSource::Log => "log".to_string(),
                TuneSource::File(_) => "file".to_string(),
            }),
            path: match &tune.source {
                TuneSource::File(p) => Some(p.display().to_string()),
                TuneSource::Log => None,
            },
            family: tune.family.map(|f| f.label().to_string()),
            signature: some(&tune.signature),
            firmware: some(&tune.firmware),
            write_date: some(&tune.write_date),
            stoich: tune.stoich(),
            tables: tune
                .tables()
                .into_iter()
                .map(|t| TuneTableSummary {
                    name: t.name.to_string(),
                    kind: match t.kind {
                        TableKind::Fuel => "fuel",
                        TableKind::Target => "target",
                        TableKind::Ignition => "ignition",
                    }
                    .to_string(),
                    load: t.load.label().to_string(),
                    rpm_points: t.size.0,
                    load_points: t.size.1,
                    units: t.units,
                    as_lambda: t.as_lambda,
                })
                .collect(),
        }
    }

    pub(crate) fn tune_table_info(
        &self,
        file_id: &str,
        table: &str,
        as_lambda: bool,
    ) -> Result<TuneTableInfo, String> {
        let idx = self.file_index(file_id)?;
        let tune = self.files[idx]
            .tune()
            .ok_or("The log has no tune. Attach a .msq with attach_tune")?;
        let t = tune
            .tables()
            .into_iter()
            .find(|t| t.name.eq_ignore_ascii_case(table) && t.as_lambda.is_some() == as_lambda)
            .ok_or_else(|| {
                format!(
                    "The tune has no table {table}{}. Call get_tune for the tables",
                    if as_lambda { " read as lambda" } else { "" }
                )
            })?;
        let grid = tune.grid(&t)?;
        Ok(TuneTableInfo {
            name: t.name.to_string(),
            units: if t.as_lambda.is_some() {
                "λ".to_string()
            } else {
                t.units.clone()
            },
            load: t.load.label().to_string(),
            as_lambda: t.as_lambda,
            rpm_axis: grid.col_breakpoints,
            load_axis: grid.row_breakpoints,
            values: grid.values,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::parsers::aim::AimChannel;
    use crate::parsers::types::Meta;
    use crate::parsers::{Channel, ColumnStore, EcuType, Log, Value};
    use crate::state::{LoadedFile, Tab};

    /// A 60 s log at 50 Hz: RPM steps over 3000 three times, Boost is a 2 Hz sine.
    fn read_tool_app() -> UltraLogApp {
        let mut s = crate::analysis::tables::synthetic::SyntheticLog::new(50.0, 60.0);
        let n = s.times.len();
        let rpm = (0..n)
            .map(|i| if (i / 500) % 2 == 1 { 4000.0 } else { 2000.0 })
            .collect();
        s.add("RPM", rpm);
        let boost = s
            .times
            .iter()
            .map(|t| 100.0 + 20.0 * (2.0 * std::f64::consts::PI * 2.0 * t).sin())
            .collect();
        s.add("Boost", boost);
        s.add("Flat", vec![1.0; n]);
        let mut app = UltraLogApp::default();
        app.files.push(LoadedFile::new(
            "x.mlg".into(),
            "x.mlg".into(),
            EcuType::Speeduino,
            s.log,
        ));
        app
    }

    #[test]
    fn find_places_lists_runs_clips_at_the_range_and_says_what_was_cut() {
        let app = read_tool_app();
        let all = app
            .find_places_info("0", "RPM > 3000", None, None, None)
            .unwrap();
        assert_eq!((all.places.total, all.places.truncated), (3, false));
        let first = &all.places.items[0];
        assert_eq!((first.first_record, first.last_record), (500, 999));
        assert!((first.start_time - 10.0).abs() < 1e-9 && (first.duration - 9.98).abs() < 1e-9);
        assert_eq!(all.records_true, 1500);
        // A place across the range start is cut there
        let clipped = app
            .find_places_info("0", "RPM > 3000", Some(15.0), Some(35.0), None)
            .unwrap();
        assert_eq!(clipped.places.items[0].first_record, 750);
        assert_eq!(clipped.places.total, 2);
        let capped = app
            .find_places_info("0", "RPM > 3000", None, None, Some(1))
            .unwrap();
        assert_eq!(
            (
                capped.places.items.len(),
                capped.places.total,
                capped.places.truncated
            ),
            (1, 3, true)
        );
        assert!(
            app.find_places_info("0", "Nope > 1", None, None, None)
                .is_err()
        );
        assert!(
            app.find_places_info("7", "RPM > 1", None, None, None)
                .is_err()
        );
    }

    #[test]
    fn range_stats_read_every_sample_and_name_missing_channels() {
        let app = read_tool_app();
        let names = vec!["rpm".to_string(), "Boost".to_string(), "Nope".to_string()];
        let stats = app.range_stats_info("0", &names, 5.0, 15.0).unwrap();
        assert_eq!(stats[0].channel, "RPM");
        assert_eq!((stats[0].min, stats[0].max), (Some(2000.0), Some(4000.0)));
        assert_eq!(stats[0].min_record, Some(250));
        assert_eq!(stats[0].samples, 501);
        assert!((stats[1].max.unwrap() - 120.0).abs() < 0.1);
        assert!(stats[2].error.as_deref().unwrap().contains("Nope"));
        assert!(app.range_stats_info("0", &names, 15.0, 5.0).is_err());
        assert!(app.range_stats_info("0", &[], 0.0, 1.0).is_err());
    }

    #[test]
    fn spectrum_finds_the_peak_or_says_why_not() {
        let app = read_tool_app();
        let spec = app
            .spectrum_info("0", "Boost", 0.0, 40.0, Some(500))
            .unwrap();
        assert_eq!(spec.refusal_id, None);
        assert!(
            (spec.peaks[0].frequency_hz - 2.0).abs() < 0.05,
            "{:?}",
            spec.peaks
        );
        assert!((spec.peaks[0].amplitude - 20.0).abs() < 1.0);
        assert!(spec.amplitudes.len() <= 500 && spec.downsampled);
        assert_eq!(spec.frequencies_hz.len(), spec.amplitudes.len());
        let flat = app.spectrum_info("0", "Flat", 0.0, 40.0, None).unwrap();
        assert_eq!(flat.refusal_id.as_deref(), Some("constant"));
        assert!(flat.refusal.unwrap().is_ascii());
        assert!(app.spectrum_info("0", "Boost", 5.0, 5.0, None).is_err());
    }

    fn load(path: &str) -> UltraLogApp {
        let mut app = UltraLogApp::default();
        let crate::state::LoadResult::Success(file) =
            UltraLogApp::load_file_sync(PathBuf::from(path))
        else {
            panic!("{path} does not load");
        };
        app.files.push(*file);
        app
    }

    #[test]
    fn tune_tools_read_the_tune_in_the_log_and_an_attached_msq() {
        let app = load("exampleLogs/rusefi/rusefilog.mlg");
        let tune = app.tune_info(0);
        assert!(tune.has_tune);
        assert_eq!(tune.source.as_deref(), Some("log"));
        assert_eq!(tune.family.as_deref(), Some("rusEFI"));
        let ve = tune
            .tables
            .iter()
            .find(|t| t.name == "veTable")
            .expect("veTable");
        let table = app.tune_table_info("0", "vetable", false).unwrap();
        assert_eq!(table.rpm_axis.len(), ve.rpm_points);
        assert_eq!(table.load_axis.len(), ve.load_points);
        assert_eq!(table.values.len(), ve.load_points);
        // Highest load first, as TunerStudio shows it
        assert!(table.load_axis[0] > table.load_axis[ve.load_points - 1]);
        assert!(app.tune_table_info("0", "veTable", true).is_err());
        crate::ipc::commands::assert_response_fits("tune table", &table);

        let mut app = load("exampleLogs/speeduino/speeduino.mlg");
        assert!(!app.tune_info(0).has_tune);
        assert!(app.tune_table_info("0", "veTable", false).is_err());
        let not_tune =
            app.attach_tune_from(0, PathBuf::from("exampleLogs/not-a-log/BadWolfTurbo.map"));
        assert!(not_tune.is_err());
        assert!(!app.tune_info(0).has_tune);
        app.attach_tune_from(
            0,
            PathBuf::from("exampleLogs/not-a-log/BaseSpeeduinoMegaSquirt.msq"),
        )
        .unwrap();
        let tune = app.tune_info(0);
        assert_eq!(tune.source.as_deref(), Some("file"));
        assert!(tune.path.unwrap().ends_with(".msq"));
    }

    #[test]
    fn largest_read_tool_responses_fit_the_guard() {
        let app = read_tool_app();
        let spec = app
            .spectrum_info("0", "Boost", 0.0, 60.0, Some(MAX_POINTS_LIMIT))
            .unwrap();
        crate::ipc::commands::assert_response_fits("spectrum", &spec);
        // 120 places (each half wave of the sine); the cap holds any list to 500
        let places = app.find_places_info("0", "Boost > 100", None, None, Some(MAX_PLACES_LIMIT));
        crate::ipc::commands::assert_response_fits("places", &places.unwrap());
        let many: Vec<String> = (0..MAX_RANGE_STATS_CHANNELS)
            .map(|_| "Boost".to_string())
            .collect();
        crate::ipc::commands::assert_response_fits(
            "range stats",
            &app.range_stats_info("0", &many, 0.0, 60.0).unwrap(),
        );
    }

    fn file_with_channels(name: &str, channels: &[&str]) -> LoadedFile {
        let log = Log {
            meta: Meta::Empty,
            channels: channels
                .iter()
                .map(|c| {
                    Channel::Aim(AimChannel {
                        name: c.to_string(),
                        unit: String::new(),
                    })
                })
                .collect(),
            times: vec![0.0],
            columns: ColumnStore::from(vec![channels.iter().map(|_| Value::Float(0.0)).collect()]),
        };
        LoadedFile::new(PathBuf::from(name), name.to_string(), EcuType::Aim, log)
    }

    /// A log with one "RPM" channel at 10 Hz over 0..=`secs` s, value = time.
    fn timed_file(name: &str, secs: usize) -> LoadedFile {
        let times: Vec<f64> = (0..=secs * 10).map(|i| i as f64 * 0.1).collect();
        let log = Log {
            meta: Meta::Empty,
            channels: vec![Channel::Aim(AimChannel {
                name: "RPM".to_string(),
                unit: String::new(),
            })],
            columns: ColumnStore::from(
                times
                    .iter()
                    .map(|&t| vec![Value::Float(t)])
                    .collect::<Vec<_>>(),
            ),
            times,
        };
        LoadedFile::new(PathBuf::from(name), name.to_string(), EcuType::Aim, log)
    }

    #[test]
    fn cursor_values_for_log_b_use_its_own_record() {
        let mut app = UltraLogApp::default();
        app.files.push(timed_file("a.csv", 10));
        app.files.push(timed_file("b.csv", 5));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.choose_compare_file(0, Some(1));
        app.set_b_offset(0, 2.0);
        app.handle_set_cursor(4.0);

        let value = |app: &UltraLogApp, file: &str| match app.handle_get_cursor_values(file) {
            IpcResponse::Ok(Some(ResponseData::CursorValues(v))) => Ok(v[0].value),
            IpcResponse::Error { message } => Err(message),
            _ => Err("unexpected".into()),
        };
        assert!((value(&app, "0").unwrap() - 4.0).abs() < 1e-9);
        // Log B at tab time 4.0 is its file time 2.0.
        assert!((value(&app, "1").unwrap() - 2.0).abs() < 1e-9);
        // Past log B's end (5 + 2 = 7 s): an error, not log A's record read from B.
        app.handle_set_cursor(9.0);
        assert!(value(&app, "1").is_err());
    }

    #[test]
    fn deselect_all_clears_plot_areas_and_keeps_log_b() {
        let mut app = UltraLogApp::default();
        app.files.push(timed_file("a.csv", 10));
        app.files.push(timed_file("b.csv", 5));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        app.choose_compare_file(0, Some(1));
        app.add_channel(0, 0);
        // Single mode: the channels are in no plot area until the tab goes to stacked plots
        app.tabs[0].place_unplaced_channels();
        assert_eq!(app.tabs[0].plot_areas[0].channel_indices, vec![0, 1]);

        app.handle_deselect_all_channels();
        assert!(app.tabs[0].selected_channels.is_empty());
        assert!(app.tabs[0].plot_areas[0].channel_indices.is_empty());
        assert_eq!(app.tabs[0].compare_file(), Some(1));
    }

    #[test]
    fn show_scatter_plot_targets_the_requested_files_tab() {
        let mut app = UltraLogApp::default();
        app.files
            .push(file_with_channels("a.xrk", &["Speed", "RPM", "MAP"]));
        app.files
            .push(file_with_channels("b.xrk", &["Dwell", "Cut"]));
        app.tabs.push(Tab::new(0, "a.xrk".to_string()));
        app.tabs.push(Tab::new(1, "b.xrk".to_string()));
        // The other file's tab is active, as after loading a second log.
        app.active_tab = Some(1);

        let response = app.handle_show_scatter_plot("0", "RPM", "MAP", None, None);

        assert!(matches!(response, IpcResponse::Ok(_)));
        assert_eq!(app.active_tab, Some(0));
        assert_eq!(app.tabs[0].scatter_plot_state.left.x_channel, Some(1));
        assert_eq!(app.tabs[0].scatter_plot_state.left.y_channel, Some(2));
        assert_eq!(app.tabs[1].scatter_plot_state.left.x_channel, None);
    }

    #[test]
    fn show_scatter_plot_rejects_unknown_channel() {
        let mut app = UltraLogApp::default();
        app.files.push(file_with_channels("a.xrk", &["RPM"]));
        app.tabs.push(Tab::new(0, "a.xrk".to_string()));
        app.active_tab = Some(0);

        let response = app.handle_show_scatter_plot("0", "RPM", "Boost", None, None);

        assert!(matches!(response, IpcResponse::Error { .. }));
        assert_eq!(app.tabs[0].scatter_plot_state.left.x_channel, None);
    }

    #[test]
    fn show_scatter_plot_sets_z_channel_and_stat() {
        let mut app = UltraLogApp::default();
        app.files
            .push(file_with_channels("a.xrk", &["RPM", "Boost", "AFR"]));
        app.tabs.push(Tab::new(0, "a.xrk".to_string()));
        app.active_tab = Some(0);

        let response = app.handle_show_scatter_plot("0", "RPM", "Boost", Some("afr"), Some("Max"));
        assert!(matches!(response, IpcResponse::Ok(_)));
        assert_eq!(
            app.tabs[0].scatter_plot_state.left.z,
            ScatterZ::Channel {
                index: 2,
                stat: ZStat::Max
            }
        );

        // Without z_channel the plot goes back to hit count.
        let response = app.handle_show_scatter_plot("0", "RPM", "Boost", None, None);
        assert!(matches!(response, IpcResponse::Ok(_)));
        assert_eq!(app.tabs[0].scatter_plot_state.left.z, ScatterZ::Hits);
    }

    #[test]
    fn show_scatter_plot_rejects_bad_z_arguments() {
        let mut app = UltraLogApp::default();
        app.files
            .push(file_with_channels("a.xrk", &["RPM", "Boost", "AFR"]));
        app.tabs.push(Tab::new(0, "a.xrk".to_string()));
        app.active_tab = Some(0);

        for (z, stat) in [
            (Some("Lambda"), None),
            (Some("AFR"), Some("median")),
            (None, Some("min")),
        ] {
            let response = app.handle_show_scatter_plot("0", "RPM", "Boost", z, stat);
            assert!(
                matches!(response, IpcResponse::Error { .. }),
                "{z:?} {stat:?}"
            );
        }
        assert_eq!(app.tabs[0].scatter_plot_state.left.z, ScatterZ::Hits);
    }

    fn file_info(response: IpcResponse) -> FileInfo {
        match response {
            IpcResponse::Ok(Some(ResponseData::FileLoaded(info))) => info,
            other => panic!("expected FileLoaded, got {:?}", other),
        }
    }

    #[test]
    fn set_time_unit_reports_and_corrects_an_assumed_unit() {
        use crate::state::TimeUnit;

        let mut app = UltraLogApp::default();
        // 0..=20 read as seconds (no unit in the file); really milliseconds
        let mut assumed = timed_file("guess.csv", 20);
        assumed.assumed_time_unit = Some(TimeUnit::Seconds);
        app.files.push(assumed);
        app.files.push(timed_file("stated.csv", 20));

        let IpcResponse::Ok(Some(ResponseData::State(state))) =
            app.handle_ipc_command(IpcCommand::GetState)
        else {
            panic!("expected State");
        };
        assert_eq!(state.files[0].time_unit_assumed.as_deref(), Some("s"));
        assert_eq!(state.files[1].time_unit_assumed, None);

        let info = file_info(app.handle_ipc_command(IpcCommand::SetTimeUnit {
            file_id: "0".into(),
            unit: "ms".into(),
        }));
        assert_eq!(info.time_unit_assumed.as_deref(), Some("ms"));
        assert!((info.duration - 0.02).abs() < 1e-9, "{}", info.duration);
        assert!((app.files[0].log.times[10] - 0.001).abs() < 1e-12);

        // Same unit again: no change, still succeeds
        let info = file_info(app.handle_ipc_command(IpcCommand::SetTimeUnit {
            file_id: "0".into(),
            unit: "milliseconds".into(),
        }));
        assert!((info.duration - 0.02).abs() < 1e-9);

        for (file_id, unit) in [("0", "minutes"), ("1", "ms"), ("7", "s")] {
            assert!(
                matches!(
                    app.handle_ipc_command(IpcCommand::SetTimeUnit {
                        file_id: file_id.into(),
                        unit: unit.into(),
                    }),
                    IpcResponse::Error { .. }
                ),
                "file {} unit {} must be refused",
                file_id,
                unit
            );
        }
        assert!(
            (app.files[1].log.times[10] - 1.0).abs() < 1e-12,
            "stated file untouched"
        );
    }

    #[test]
    fn markers_over_ipc() {
        let mut app = UltraLogApp::default();
        app.files.push(timed_file("a.csv", 20));
        let add = |time, end_time, text: &str| IpcCommand::AddMarker {
            file_id: "0".into(),
            time,
            end_time,
            text: text.into(),
        };
        let list = |app: &mut UltraLogApp| {
            let cmd = IpcCommand::ListMarkers {
                file_id: "0".into(),
            };
            match app.handle_ipc_command(cmd) {
                IpcResponse::Ok(Some(ResponseData::Markers(m))) => m,
                other => panic!("{other:?}"),
            }
        };
        app.handle_ipc_command(add(8.0, Some(12.0), "pull"));
        app.handle_ipc_command(add(3.0, None, "knock\nhere"));
        let got = list(&mut app);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].time, got[0].end_time), (3.0, None));
        assert_eq!(got[0].text, "knock here");
        assert_eq!((got[1].time, got[1].end_time), (8.0, Some(12.0)));

        for bad in [
            add(99.0, None, ""),
            add(5.0, Some(99.0), ""),
            add(5.0, Some(4.0), ""),
            add(5.0, Some(5.01), ""),
            add(f64::NAN, None, ""),
            IpcCommand::DeleteMarker {
                file_id: "0".into(),
                marker_id: "nope".into(),
            },
            IpcCommand::ListMarkers {
                file_id: "4".into(),
            },
        ] {
            let response = app.handle_ipc_command(bad);
            assert!(matches!(response, IpcResponse::Error { .. }));
        }
        app.handle_ipc_command(IpcCommand::DeleteMarker {
            file_id: "0".into(),
            marker_id: got[0].id.clone(),
        });
        assert_eq!(list(&mut app).len(), 1);
    }

    #[test]
    fn finite_min_max_skips_nan_and_infinity() {
        assert_eq!(
            finite_min_max(&[f64::NAN, 2.0, f64::INFINITY, -1.0]),
            (Some(-1.0), Some(2.0))
        );
        assert_eq!(finite_min_max(&[f64::NAN, f64::NEG_INFINITY]), (None, None));
        assert_eq!(finite_min_max(&[]), (None, None));
    }

    #[test]
    fn deleting_a_computed_channel_over_ipc_remaps_the_histogram() {
        let mut app = UltraLogApp::default();
        // No library on disk: the delete must not match or save a user template
        app.computed_library = crate::computed::ComputedChannelLibrary::default();
        app.files.push(file_with_channels("a.csv", &["RPM"]));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        for name in ["first", "second"] {
            let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
                name.into(),
                "RPM".into(),
                String::new(),
                String::new(),
            ));
            c.cached_data = Some(vec![0.0]);
            app.add_computed_channel(c);
        }
        // Channel 0 is RPM; computed channels are 1 ("first") and 2 ("second").
        let config = &mut app.tabs[0].histogram_state.config;
        config.x_channel = Some(0);
        config.y_channel = Some(2);
        config.z_channel = Some(1);

        assert!(matches!(
            app.handle_delete_computed_channel("first"),
            IpcResponse::Ok(_)
        ));

        let config = &app.tabs[0].histogram_state.config;
        assert_eq!(config.x_channel, Some(0));
        assert_eq!(config.y_channel, Some(1));
        assert_eq!(config.z_channel, None);
    }

    /// An app with RPM and two computed channels ("first", "second"), both on the chart.
    fn app_with_two_computed_on_chart() -> UltraLogApp {
        let mut app = UltraLogApp::default();
        app.computed_library = crate::computed::ComputedChannelLibrary::default();
        app.files.push(file_with_channels("a.csv", &["RPM"]));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        for (i, name) in ["first", "second"].into_iter().enumerate() {
            let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
                name.into(),
                "RPM".into(),
                String::new(),
                String::new(),
            ));
            c.cached_data = Some(vec![0.0]);
            app.add_computed_channel(c);
            app.add_computed_to_chart(0, i).unwrap();
        }
        app
    }

    /// The names and channel indices on the chart of tab 0.
    fn on_chart(app: &UltraLogApp) -> Vec<(String, usize)> {
        app.tabs[0]
            .selected_channels
            .iter()
            .map(|c| (c.channel.name(), c.channel_index))
            .collect()
    }

    /// Removing a computed channel takes it off the chart and moves the later one down one
    /// index. Until 4.2.0 both paths left the selection alone: the first card then drew the
    /// second channel's data under its own name, and the second card pointed past the end.
    #[test]
    fn removing_a_computed_channel_fixes_the_chart_selection() {
        let mut app = app_with_two_computed_on_chart();
        assert_eq!(
            on_chart(&app),
            [("first".to_string(), 1), ("second".to_string(), 2)]
        );
        assert!(matches!(
            app.handle_delete_computed_channel("first"),
            IpcResponse::Ok(_)
        ));
        assert_eq!(on_chart(&app), [("second".to_string(), 1)]);

        let mut app = app_with_two_computed_on_chart();
        app.remove_computed_channel(0);
        assert_eq!(on_chart(&app), [("second".to_string(), 1)]);
    }

    /// The reason a chart is full can be asked for in English whatever the UI language is:
    /// MCP `select_channel` and `show_lap_delta` pass `MCP_LOCALE`.
    #[test]
    fn a_full_chart_reason_follows_the_language_asked_for() {
        let mut app = UltraLogApp::default();
        app.computed_library = crate::computed::ComputedChannelLibrary::default();
        app.files.push(file_with_channels("a.csv", &["RPM"]));
        app.tabs.push(Tab::new(0, "a.csv".to_string()));
        app.active_tab = Some(0);
        for i in 0..=crate::state::MAX_CHANNELS {
            let mut c = ComputedChannel::from_template(ComputedChannelTemplate::new(
                format!("C{i}"),
                "RPM".into(),
                String::new(),
                String::new(),
            ));
            c.cached_data = Some(vec![0.0]);
            app.add_computed_channel(c);
            if i < crate::state::MAX_CHANNELS {
                app.add_computed_to_chart(0, i).unwrap();
            }
        }
        let english = app
            .add_computed_to_chart_in(0, crate::state::MAX_CHANNELS, crate::i18n::MCP_LOCALE)
            .unwrap_err();
        assert_eq!(english, UltraLogApp::plot_full_text_in("en"));
        let german = app.computed_chart_place_in(0, "de").unwrap_err();
        assert_ne!(english, german);
    }

    #[test]
    fn stats_leave_out_nan_values() {
        let app = UltraLogApp::default();
        let nan = f64::NAN;
        let s = app.compute_stats(&[0.0, 1.0, 2.0, 3.0], &[nan, 4.0, 2.0, nan]);
        assert_eq!(s.count, 2);
        assert_eq!((s.min, s.max, s.mean, s.median), (2.0, 4.0, 3.0, 3.0));
        assert_eq!((s.min_time, s.max_time), (2.0, 1.0));
        assert_eq!(app.compute_stats(&[0.0], &[nan]).count, 0);
    }
}
