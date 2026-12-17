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

            IpcCommand::GetHealthReport { file_id } => match self.file_index(&file_id) {
                Ok(idx) => IpcResponse::ok_with_data(ResponseData::Health(self.health_info(idx))),
                Err(e) => IpcResponse::error(e),
            },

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
            view_mode: match self.active_tool {
                ActiveTool::LogViewer => "chart".to_string(),
                ActiveTool::ScatterPlot => "scatter".to_string(),
                ActiveTool::Histogram => "histogram".to_string(),
                ActiveTool::LambdaDelay => "lambda_delay".to_string(),
                ActiveTool::AccelEnrich => "accel_enrich".to_string(),
                ActiveTool::FuelCorrection => "fuel_correction".to_string(),
                ActiveTool::Pulls => "pulls".to_string(),
                ActiveTool::Health => "health".to_string(),
                ActiveTool::KnockMap => "knock_map".to_string(),
            },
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
        self.start_loading_file(path_buf);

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

    fn file_index(&self, file_id: &str) -> Result<usize, String> {
        file_id
            .parse::<usize>()
            .ok()
            .filter(|idx| *idx < self.files.len())
            .ok_or_else(|| format!("Invalid file ID: {file_id}"))
    }

    fn marker_infos(&self, file_index: usize) -> Vec<MarkerInfo> {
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
                    self.add_computed_channel_to_chart(comp_idx);
                    IpcResponse::ok()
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
                self.set_lap_channels(file_idx, false);
            } else if let Some(computed) = self.file_computed_channels.get_mut(&file_idx)
                && let Some(pos) = computed
                    .iter()
                    .position(|c| c.name().eq_ignore_ascii_case(name))
            {
                computed.remove(pos);
                self.remap_selections_after_computed_removed(file_idx, pos);
                // Later computed channels shift down one index, so cached
                // downsampled points, min/max and scatter grids no longer line up.
                self.downsample_cache.clear();
                self.spectrum.clear();
                self.range_stats_cache.clear();
                self.minmax_cache.clear();
                self.scatter_histogram_cache.clear();
                self.histogram_grid_cache.clear();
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::parsers::aim::AimChannel;
    use crate::parsers::types::Meta;
    use crate::parsers::{Channel, ColumnStore, EcuType, Log, Value};
    use crate::state::{LoadedFile, Tab};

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
