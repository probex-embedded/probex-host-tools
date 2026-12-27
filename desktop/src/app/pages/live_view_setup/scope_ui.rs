// SPDX-License-Identifier: BSD-3-Clause

use super::*;

impl DirectWatch {
    fn single_sample_count(&self) -> usize {
        let count = (self.window_ms * f64::from(self.effective_hz()) / 1000.) as usize;
        count.clamp(2, SAMPLE_LIMIT)
    }
}

#[test]
fn single_trigger_uses_the_capture_rate_after_switching_to_polling() {
    let mut watch = DirectWatch {
        hz: 5000,
        window_ms: 1_000.,
        ..Default::default()
    };
    assert_eq!(watch.single_sample_count(), 5000);
    watch.method = Method::Poll;
    assert_eq!(watch.single_sample_count(), 100);
    watch.window_ms = 2.;
    assert_eq!(watch.single_sample_count(), 2);
}

impl App {
    pub(super) fn render_watch(&mut self, ui: &mut egui::Ui) {
        let l = self.prefs.language;
        let Some(last) = self
            .direct_watch
            .samples
            .back()
            .map(|sample| sample.time_ms)
        else {
            return;
        };
        let first = self.direct_watch.samples.front().unwrap().time_ms;
        let single_sample_count = self.direct_watch.single_sample_count();
        let trigger = &mut self.direct_watch.trigger;
        ui.horizontal_wrapped(|ui| {
            if let Some(variable) = self.direct_watch.recorded.get(trigger.channel) {
                ComboBox::from_id_salt("watch-trigger-channel")
                    .selected_text(&variable.name)
                    .show_ui(ui, |ui| {
                        for (index, variable) in self.direct_watch.recorded.iter().enumerate() {
                            ui.selectable_value(&mut trigger.channel, index, &variable.name);
                        }
                    });
                ComboBox::from_id_salt("watch-trigger-edge")
                    .selected_text(if trigger.falling {
                        l.t("Falling", "下降沿")
                    } else {
                        l.t("Rising", "上升沿")
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut trigger.falling, false, l.t("Rising", "上升沿"));
                        ui.selectable_value(&mut trigger.falling, true, l.t("Falling", "下降沿"));
                    });
                ui.add(
                    egui::DragValue::new(&mut trigger.level)
                        .prefix(l.t("Level ", "阈值 "))
                        .speed(0.05),
                );
                if ui
                    .add_enabled(
                        self.direct_watch.task.is_some(),
                        egui::Button::new(l.t("Single", "单次触发")),
                    )
                    .clicked()
                {
                    trigger.arm(single_sample_count);
                    self.direct_watch.paused_at = None;
                }
                if trigger.armed() && ui.button(l.t("Disarm", "解除触发")).clicked() {
                    trigger.reset();
                }
                if trigger.frozen {
                    ui.label(l.t("Triggered", "已触发"));
                }
            }
        });
        let mut export = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button(l.t("Follow live", "跟随实时")).clicked() {
                self.direct_watch.paused_at = None;
            }
            if ui.button(l.t("Pause", "暂停")).clicked() {
                self.direct_watch.paused_at = Some(last);
            }
            if let Some(at) = &mut self.direct_watch.paused_at {
                *at = at.clamp(first, last);
                ui.add(egui::Slider::new(at, first..=last).suffix(" ms"));
            }
            ui.label(l.t("Time window", "时间窗"));
            ui.add(
                egui::Slider::new(&mut self.direct_watch.window_ms, 2. ..=60_000.)
                    .logarithmic(true)
                    .suffix(" ms"),
            );
            if let Some(recording) = &self.direct_watch.recording {
                recording.set_window_ms(self.direct_watch.window_ms);
            }
            export = ui
                .add_enabled(
                    self.direct_watch.recording.is_some()
                        && !self.async_ops.in_flight(Operation::WatchExport),
                    egui::Button::new(l.t("Export CSV…", "导出 CSV…")),
                )
                .on_hover_text(format!(
                    "{} {}",
                    self.direct_watch.recording.as_ref().map_or(0, |r| r.count),
                    l.t(
                        "rows, including raw bytes and probe timestamps.",
                        "行，包含原始字节和探针时间戳。",
                    )
                ))
                .clicked();
        });
        if let Some(path) = export
            .then(|| {
                rfd::FileDialog::new()
                    .set_file_name("direct-watch.csv")
                    .save_file()
            })
            .flatten()
        {
            let Some(recording) = self.direct_watch.recording.clone() else {
                return;
            };
            let variables = self.direct_watch.recorded.clone();
            self.run_async(
                Operation::WatchExport,
                move || {
                    let file = std::fs::File::create(path).map_err(format_error)?;
                    recording.csv(&variables, file).map_err(format_error)
                },
                |app, result| {
                    if let Err(error) = result {
                        app.error = Some(error);
                    }
                },
            );
        }
        let end = self.direct_watch.paused_at.unwrap_or(last);
        let start = (end - self.direct_watch.window_ms).max(first);
        let visible = self
            .direct_watch
            .samples
            .iter()
            .filter(|sample| (start..=end).contains(&sample.time_ms))
            .collect::<Vec<_>>();
        let signals = self
            .direct_watch
            .recorded
            .iter()
            .enumerate()
            .map(|(index, variable)| ViewSignal {
                id: format!("variable{index}"),
                label: variable.name.clone(),
                unit: String::new(),
                color: COLORS[index],
                range: None,
            })
            .collect::<Vec<_>>();
        let rows = vec![vec![ViewWidget {
            kind: ViewWidgetKind::Waveform,
            title: Some(l.t("Target variables", "目标变量").into()),
            signals: signals.iter().map(|signal| signal.id.clone()).collect(),
            window_ms: None,
            span: 1,
        }]];
        ui.push_id(("direct-watch", self.direct_watch.file_revision), |ui| {
            self.dashboard(
                ui,
                &rows,
                &signals,
                DashboardData {
                    samples: &visible,
                    all_samples: &self.direct_watch.samples.iter().collect::<Vec<_>>(),
                    trace: &[],
                    snapshot: None,
                    clock_id: None,
                    start_ms: start,
                    end_ms: end.max(start + 0.001),
                },
            );
        });
        for (index, signal) in signals.iter().enumerate() {
            let values = visible
                .iter()
                .filter_map(|sample| sample.values.get(index).copied().flatten());
            let (low, high, last) = values.fold(
                (f64::INFINITY, f64::NEG_INFINITY, None),
                |(low, high, _), value| (low.min(value), high.max(value), Some(value)),
            );
            if let Some(value) = last {
                ui.label(format!(
                    "{} · {} {value:.4} · {} {low:.4} · {} {high:.4}",
                    signal.label,
                    l.t("current", "当前"),
                    l.t("min", "最小"),
                    l.t("max", "最大")
                ));
            }
        }
    }
}
