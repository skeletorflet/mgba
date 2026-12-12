//! Frame-time viewer: a ring of per-frame wall time and emulated cycles, shown as a graph.
//!
//! The buffer keeps the last [`HISTORY`] presented frames. Statistics are computed over that
//! window: minimum/average/maximum FPS and the number of frames whose wall time exceeded the
//! 60 Hz budget. The graph is drawn directly with the egui painter (no charting dependency).

use std::collections::VecDeque;
use std::time::Duration;

use eframe::egui;

/// Frames kept for the graph.
pub const HISTORY: usize = 600;
/// One 60 Hz frame: anything slower is over budget.
pub const FRAME_BUDGET: Duration = Duration::from_nanos(16_666_667);

/// One recorded frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameSample {
    /// Wall-clock time spent executing the frame.
    pub wall: Duration,
    /// Emulated cycles executed by the frame.
    pub cycles: u32,
}

/// Aggregated statistics for the current window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    pub frames: usize,
    /// Frames whose wall time exceeded [`FRAME_BUDGET`].
    pub over_budget: usize,
    pub min_fps: f32,
    pub avg_fps: f32,
    pub max_fps: f32,
    pub avg_ms: f32,
    pub avg_cycles: f32,
}

/// The history and window state.
pub struct FrameView {
    /// Whether the window is open.
    pub open: bool,
    /// While paused the graph keeps its samples but ignores new ones.
    pub paused: bool,
    samples: VecDeque<FrameSample>,
}

impl Default for FrameView {
    fn default() -> Self {
        Self {
            open: false,
            paused: false,
            samples: VecDeque::with_capacity(HISTORY),
        }
    }
}

impl FrameView {
    /// Records one frame unless the view is paused.
    pub fn record(&mut self, wall: Duration, cycles: i32) {
        if self.paused || wall.is_zero() {
            return;
        }
        if self.samples.len() == HISTORY {
            self.samples.pop_front();
        }
        self.samples.push_back(FrameSample {
            wall,
            cycles: cycles.max(0) as u32,
        });
    }

    /// Clears the history.
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Drops the history after a ROM change.
    pub fn reset(&mut self) {
        self.clear();
    }

    /// The number of samples in the window.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Whether the window holds no samples.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Statistics over the current window.
    #[must_use]
    pub fn stats(&self) -> FrameStats {
        if self.samples.is_empty() {
            return FrameStats::default();
        }
        let mut over_budget = 0usize;
        let mut wall_sum = 0.0f64;
        let mut cycles_sum = 0.0f64;
        let mut min_fps = f32::INFINITY;
        let mut max_fps = 0.0f32;
        for sample in &self.samples {
            let seconds = sample.wall.as_secs_f64();
            let fps = if seconds > 0.0 {
                (1.0 / seconds) as f32
            } else {
                0.0
            };
            min_fps = min_fps.min(fps);
            max_fps = max_fps.max(fps);
            wall_sum += seconds;
            cycles_sum += f64::from(sample.cycles);
            if sample.wall > FRAME_BUDGET {
                over_budget += 1;
            }
        }
        let count = self.samples.len();
        let avg_seconds = (wall_sum / count as f64) as f32;
        FrameStats {
            frames: count,
            over_budget,
            min_fps,
            avg_fps: if avg_seconds > 0.0 {
                1.0 / avg_seconds
            } else {
                0.0
            },
            max_fps,
            avg_ms: avg_seconds * 1000.0,
            avg_cycles: (cycles_sum / count as f64) as f32,
        }
    }

    /// Draws the window.
    pub fn window(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new("Frame viewer")
            .open(&mut open)
            .default_size([640.0, 320.0])
            .resizable(true)
            .show(ctx, |ui| {
                let stats = self.stats();
                ui.horizontal(|ui| {
                    let label = if self.paused { "Resume" } else { "Pause" };
                    if ui.button(label).clicked() {
                        self.paused = !self.paused;
                    }
                    if ui.button("Clear").clicked() {
                        self.clear();
                    }
                    ui.separator();
                    ui.label(format!(
                        "min {:.1} fps · avg {:.1} fps · max {:.1} fps",
                        stats.min_fps, stats.avg_fps, stats.max_fps
                    ));
                });
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} frame(s) · {:.2} ms avg · {:.0} cycles avg",
                        stats.frames, stats.avg_ms, stats.avg_cycles
                    ));
                    ui.separator();
                    let color = if stats.over_budget > 0 {
                        egui::Color32::from_rgb(0xE0, 0x70, 0x40)
                    } else {
                        egui::Color32::LIGHT_GREEN
                    };
                    ui.colored_label(
                        color,
                        format!("{} over the 16.67 ms budget", stats.over_budget),
                    );
                    if self.paused {
                        ui.separator();
                        ui.label("paused");
                    }
                });
                ui.separator();
                self.graph(ui);
            });
        self.open = open;
    }

    fn graph(&self, ui: &mut egui::Ui) {
        let height = 180.0;
        let (response, painter) = ui.allocate_painter(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let rect = response.rect;
        painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(0x18, 0x18, 0x1C));
        if self.len() < 2 {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Waiting for frames…",
                egui::FontId::monospace(12.0),
                egui::Color32::GRAY,
            );
            return;
        }
        let max_ms = self
            .samples
            .iter()
            .map(|sample| sample.wall.as_secs_f32() * 1000.0)
            .fold(16.7, f32::max)
            .max(1.0);
        let max_cycles = self
            .samples
            .iter()
            .map(|sample| sample.cycles as f32)
            .fold(1.0, f32::max);
        let x = |index: usize| {
            rect.left() + (index as f32 / (self.samples.len() - 1) as f32) * rect.width()
        };
        let y_time = |sample: &FrameSample| {
            rect.bottom() - (sample.wall.as_secs_f32() * 1000.0 / max_ms) * rect.height()
        };
        let y_cycles = |sample: &FrameSample| {
            rect.bottom() - (sample.cycles as f32 / max_cycles) * rect.height()
        };

        // The 60 Hz budget line.
        let budget_y =
            rect.bottom() - (FRAME_BUDGET.as_secs_f32() * 1000.0 / max_ms) * rect.height();
        painter.line_segment(
            [
                egui::pos2(rect.left(), budget_y),
                egui::pos2(rect.right(), budget_y),
            ],
            egui::Stroke::new(1.0, egui::Color32::from_rgb(0x60, 0x40, 0x40)),
        );

        let time_color = egui::Color32::from_rgb(0x60, 0xC8, 0xFF);
        let cycle_color = egui::Color32::from_rgb(0xFF, 0xA0, 0x40);
        for (index, (left, right)) in self
            .samples
            .iter()
            .zip(self.samples.iter().skip(1))
            .enumerate()
        {
            painter.line_segment(
                [
                    egui::pos2(x(index), y_time(left)),
                    egui::pos2(x(index + 1), y_time(right)),
                ],
                egui::Stroke::new(1.0, time_color),
            );
            painter.line_segment(
                [
                    egui::pos2(x(index), y_cycles(left)),
                    egui::pos2(x(index + 1), y_cycles(right)),
                ],
                egui::Stroke::new(1.0, cycle_color),
            );
        }
        painter.text(
            rect.left_top() + egui::vec2(6.0, 4.0),
            egui::Align2::LEFT_TOP,
            format!("frame time (max {max_ms:.1} ms)"),
            egui::FontId::monospace(11.0),
            time_color,
        );
        painter.text(
            rect.right_top() + egui::vec2(-6.0, 4.0),
            egui::Align2::RIGHT_TOP,
            format!("cycles (max {max_cycles:.0})"),
            egui::FontId::monospace(11.0),
            cycle_color,
        );
    }
}

/// Smoke check of the statistics with a deterministic synthetic window.
pub fn smoke() -> Result<(), String> {
    let mut view = FrameView::default();
    for index in 0..HISTORY {
        let millis = if index % 100 == 0 { 25.0 } else { 10.0 };
        view.record(Duration::from_secs_f32(millis / 1000.0), 280_896);
    }
    let stats = view.stats();
    if stats.frames != HISTORY {
        return Err(format!(
            "frame history holds {} samples, expected {HISTORY}",
            stats.frames
        ));
    }
    if stats.over_budget != 6 {
        return Err(format!(
            "frame history counted {} over-budget frames, expected 6",
            stats.over_budget
        ));
    }
    if !(stats.min_fps > 39.9 && stats.min_fps < 40.1)
        || !(stats.max_fps > 99.9 && stats.max_fps < 100.1)
        || !(stats.avg_fps > 98.0 && stats.avg_fps < 99.0)
    {
        return Err(format!(
            "frame history fps stats are wrong: {:.2}/{:.2}/{:.2}",
            stats.min_fps, stats.avg_fps, stats.max_fps
        ));
    }
    view.clear();
    if !view.is_empty() {
        return Err("clearing the frame history left samples".to_owned());
    }
    println!(
        "frame viewer: {HISTORY} samples, {:.1}/{:.1}/{:.1} fps, {} over budget, clear ok",
        stats.min_fps, stats.avg_fps, stats.max_fps, stats.over_budget
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_history_and_reports_stats() {
        let mut view = FrameView::default();
        view.record(Duration::from_millis(10), 100);
        view.record(Duration::from_millis(20), 200);
        let stats = view.stats();
        assert_eq!(stats.frames, 2);
        assert_eq!(stats.over_budget, 1);
        assert!((stats.min_fps - 50.0).abs() < 0.01);
        assert!((stats.max_fps - 100.0).abs() < 0.01);
        assert!((stats.avg_cycles - 150.0).abs() < 0.01);

        view.clear();
        for index in 0..HISTORY + 10 {
            view.record(Duration::from_millis(10 + index as u64 % 3), index as i32);
        }
        assert_eq!(view.len(), HISTORY);
    }

    #[test]
    fn paused_view_ignores_samples() {
        let mut view = FrameView {
            paused: true,
            ..FrameView::default()
        };
        view.record(Duration::from_millis(5), 1);
        assert!(view.is_empty());
    }
}
