//! "Công việc" page: tasks the AI found in conversations the user enabled (ADR 0007).

use super::*;
use crate::ai_tasks::{AiTaskChange, AiTaskRow, DuePreset};

/// Which tasks the page lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TasksFilter {
    #[default]
    Open,
    Overdue,
    Today,
    Done,
    Dismissed,
}

impl TasksFilter {
    const ALL: [TasksFilter; 5] = [
        TasksFilter::Open,
        TasksFilter::Overdue,
        TasksFilter::Today,
        TasksFilter::Done,
        TasksFilter::Dismissed,
    ];

    fn label(self) -> &'static str {
        match self {
            TasksFilter::Open => "Đang mở",
            TasksFilter::Overdue => "Quá hạn",
            TasksFilter::Today => "Hôm nay",
            TasksFilter::Done => "Đã xong",
            TasksFilter::Dismissed => "Đã bỏ qua",
        }
    }

    fn matches(self, t: &AiTaskRow, now_ms: i64) -> bool {
        let open = t.status == "open";
        match self {
            TasksFilter::Open => open,
            TasksFilter::Overdue => open && t.due_at_ms.is_some_and(|d| d < now_ms),
            TasksFilter::Today => {
                open && t
                    .due_at_ms
                    .is_some_and(|d| crate::ai_tasks::is_same_local_day(d, now_ms))
            }
            TasksFilter::Done => t.status == "done",
            TasksFilter::Dismissed => t.status == "dismissed",
        }
    }
}

/// Consent dialog state for turning AI reading on for one thread.
pub(crate) struct AiConsentDraft {
    pub(crate) thread_id: String,
    pub(crate) thread_name: String,
    pub(crate) host: String,
    pub(crate) model: String,
    pub(crate) analyze_recent: bool,
}

enum TaskIntent {
    Change(String, AiTaskChange),
    Jump(String, String),
    RunNow(String),
    Disable(String, String),
    OpenSettings,
}

fn category_label(id: &str) -> &'static str {
    crate::ai_tasks::TASK_CATEGORIES
        .iter()
        .find(|(cid, _)| *cid == id)
        .map(|(_, label)| *label)
        .unwrap_or("Khác")
}

fn send_cmd(cmd: WorkerCmd) {
    if let Some(tx) = WORKER_TX.get() {
        let _ = tx.send(cmd);
    }
}

impl ZaloGuiApp {
    /// Push the AI settings the worker scheduler should use.
    pub(super) fn send_ai_config(&self) {
        send_cmd(WorkerCmd::SetAiConfig(crate::ai_tasks::AiRuntimeConfig {
            enabled: self.settings.ai_tasks_enabled,
            base_url: self.settings.llm_base_url.clone(),
            model: self.settings.llm_model.clone(),
            max_calls_per_hour: self.settings.ai_max_calls_per_hour.clamp(1, 300),
        }));
    }

    /// Open tasks that are overdue or arrived since the page was last opened.
    pub(super) fn ai_tasks_badge_count(&self) -> usize {
        let now = crate::ai_tasks::now_ms();
        self.ai_tasks
            .iter()
            .filter(|t| {
                t.status == "open"
                    && (t.due_at_ms.is_some_and(|d| d <= now)
                        || t.created_at_ms > self.settings.ai_tasks_seen_at_ms)
            })
            .count()
    }

    /// Toggle the "Công việc" page from the navigation rail.
    pub(super) fn toggle_tasks_page(&mut self) {
        self.tasks_view_open = !self.tasks_view_open;
        if self.tasks_view_open {
            self.feed_modal_open = false;
            self.contacts_view_open = false;
            self.ai_tasks_prev_seen_ms = self.settings.ai_tasks_seen_at_ms;
            self.settings.ai_tasks_seen_at_ms = crate::ai_tasks::now_ms();
            self.settings.save();
            send_cmd(WorkerCmd::AiLoadState);
        }
    }

    /// Start enabling (consent dialog) or disable AI reading for a thread.
    pub(super) fn request_ai_toggle(
        &mut self,
        thread_id: String,
        thread_name: String,
        enable: bool,
        is_vanish: bool,
    ) {
        if !enable {
            send_cmd(WorkerCmd::AiSetThreadEnabled {
                thread_id,
                enabled: false,
                host: String::new(),
                analyze_recent: false,
            });
            self.show_toast(format!(
                "Đã tắt AI cho «{thread_name}»; công việc cũ vẫn giữ"
            ));
            return;
        }
        if is_vanish {
            self.show_toast("Không bật AI cho hội thoại có tin nhắn tự huỷ");
            return;
        }
        if !self.settings.ai_tasks_enabled {
            self.show_toast("Bật «AI tách công việc» trong Cài đặt → Tiện ích trước");
            return;
        }
        let Some(ep) = crate::llm::resolve_endpoint_strict(
            &self.settings.llm_base_url,
            "",
            &self.settings.llm_model,
        ) else {
            self.show_toast("Cấu hình Base URL và model AI trong Cài đặt → Tiện ích trước");
            return;
        };
        self.ai_consent = Some(AiConsentDraft {
            thread_id,
            thread_name,
            host: crate::llm::endpoint_host(&ep),
            model: ep.model,
            analyze_recent: true,
        });
    }

    /// Modal asking the user to confirm what AI reading sends and where.
    pub(super) fn render_ai_consent_dialog(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some(draft) = self.ai_consent.as_mut() else {
            return;
        };
        let mut decision: Option<bool> = None;
        egui::Window::new("Bật AI tách công việc")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(pal.bg_elevated)
                    .inner_margin(Margin::symmetric(18.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.label(
                    RichText::new(format!("Cho AI đọc «{}»?", draft.thread_name))
                        .size(15.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "Nội dung văn bản và tên người gửi của hội thoại này sẽ được gửi tới {} (model {}) để tìm việc cần làm.",
                        draft.host, draft.model
                    ))
                    .color(pal.text_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Ảnh, tệp và số điện thoại không được gửi. Ứng dụng không bao giờ tự gửi tin nhắn thay bạn.",
                    )
                    .color(pal.text_secondary),
                );
                ui.add_space(8.0);
                ui.checkbox(
                    &mut draft.analyze_recent,
                    format!(
                        "Phân tích ngay {} tin gần nhất",
                        crate::ai_tasks::RECENT_ON_ENABLE
                    ),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Đồng ý bật").clicked() {
                        decision = Some(true);
                    }
                    if ui.button("Huỷ").clicked() {
                        decision = Some(false);
                    }
                });
            });
        match decision {
            Some(true) => {
                if let Some(d) = self.ai_consent.take() {
                    send_cmd(WorkerCmd::AiSetThreadEnabled {
                        thread_id: d.thread_id,
                        enabled: true,
                        host: d.host,
                        analyze_recent: d.analyze_recent,
                    });
                    self.show_toast(format!("Đã bật AI cho «{}»", d.thread_name));
                }
            }
            Some(false) => self.ai_consent = None,
            None => {}
        }
    }

    fn thread_name_for(&self, thread_id: &str) -> String {
        self.threads
            .iter()
            .find(|t| t.id == thread_id)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| thread_id.to_string())
    }

    /// Full-window task list with filters, actions and the threads AI is reading.
    pub(super) fn render_tasks_page(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let now = crate::ai_tasks::now_ms();
        let filter = self.ai_tasks_filter;
        let rows: Vec<AiTaskRow> = self
            .ai_tasks
            .iter()
            .filter(|t| filter.matches(t, now))
            .cloned()
            .collect();
        let counts: Vec<(TasksFilter, usize)> = TasksFilter::ALL
            .iter()
            .map(|f| {
                (
                    *f,
                    self.ai_tasks.iter().filter(|t| f.matches(t, now)).count(),
                )
            })
            .collect();
        let enabled_threads: Vec<(String, String, String)> = self
            .ai_thread_states
            .values()
            .filter(|s| s.is_enabled)
            .map(|s| {
                (
                    s.thread_id.clone(),
                    self.thread_name_for(&s.thread_id),
                    s.last_error.clone(),
                )
            })
            .collect();
        let prev_seen = self.ai_tasks_prev_seen_ms;
        let master_on = self.settings.ai_tasks_enabled;
        let status_line = self.ai_status_line.clone();
        let mut new_filter = filter;
        let mut intents: Vec<TaskIntent> = Vec::new();

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_app)
                    .inner_margin(Margin::symmetric(24.0, 18.0)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Công việc")
                        .size(20.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new(format!(
                        "AI đang đọc {} hội thoại · chỉ những hội thoại bạn đã bật",
                        enabled_threads.len()
                    ))
                    .size(12.0)
                    .color(pal.text_secondary),
                );
                if !master_on {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("AI tách công việc đang tắt.").color(pal.danger),
                        );
                        if ui.button("Mở Cài đặt").clicked() {
                            intents.push(TaskIntent::OpenSettings);
                        }
                    });
                }
                if let Some(status) = status_line.as_deref() {
                    ui.label(RichText::new(status).size(11.5).color(pal.text_muted));
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    for (f, n) in &counts {
                        let selected = *f == new_filter;
                        let text = RichText::new(format!("{} ({n})", f.label())).color(
                            if selected {
                                pal.primary_hover
                            } else {
                                pal.text_secondary
                            },
                        );
                        if ui.selectable_label(selected, text).clicked() {
                            new_filter = *f;
                        }
                    }
                });
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("ai_tasks_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if rows.is_empty() {
                            ui.add_space(24.0);
                            ui.label(
                                RichText::new(
                                    "Chưa có công việc nào ở mục này. Chuột phải một hội thoại → «Bật AI tách công việc».",
                                )
                                .color(pal.text_muted),
                            );
                        }
                        for t in &rows {
                            render_task_row(ui, pal, t, now, prev_seen, &mut intents);
                            ui.add_space(6.0);
                        }
                        if !enabled_threads.is_empty() {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new("Hội thoại AI đang đọc")
                                    .size(13.5)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            ui.add_space(4.0);
                            for (tid, name, last_error) in &enabled_threads {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(name).color(pal.text_primary));
                                    if !last_error.is_empty() {
                                        ui.label(
                                            RichText::new(format!("⚠ {last_error}"))
                                                .size(11.0)
                                                .color(pal.danger),
                                        );
                                    }
                                    if ui.small_button("Chạy ngay").clicked() {
                                        intents.push(TaskIntent::RunNow(tid.clone()));
                                    }
                                    if ui.small_button("Tắt").clicked() {
                                        intents.push(TaskIntent::Disable(tid.clone(), name.clone()));
                                    }
                                });
                            }
                        }
                    });
            });

        self.ai_tasks_filter = new_filter;
        for intent in intents {
            match intent {
                TaskIntent::Change(task_id, change) => {
                    send_cmd(WorkerCmd::AiUpdateTask { task_id, change });
                }
                TaskIntent::Jump(thread_id, msg_id) => {
                    self.tasks_view_open = false;
                    self.jump_to_reminder(&thread_id, &msg_id);
                }
                TaskIntent::RunNow(thread_id) => {
                    send_cmd(WorkerCmd::AiRunNow { thread_id });
                    self.show_toast("AI đang đọc hội thoại…");
                }
                TaskIntent::Disable(thread_id, name) => {
                    self.request_ai_toggle(thread_id, name, false, false);
                }
                TaskIntent::OpenSettings => {
                    self.settings_modal_open = true;
                    self.settings_tab = SettingsTab::Utilities;
                }
            }
        }
        self.render_ai_consent_dialog(ctx, pal);
    }
}

fn render_task_row(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    t: &AiTaskRow,
    now: i64,
    prev_seen: i64,
    intents: &mut Vec<TaskIntent>,
) {
    let open = t.status == "open";
    let overdue = open && t.due_at_ms.is_some_and(|d| d < now);
    egui::Frame::none()
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(
            1.0_f32,
            if overdue { pal.danger } else { pal.border },
        ))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(category_label(&t.category))
                        .size(11.0)
                        .color(pal.primary_hover),
                );
                let title = RichText::new(&t.title).size(13.5).strong();
                ui.label(if open {
                    title.color(pal.text_primary)
                } else {
                    title.color(pal.text_muted).strikethrough()
                });
                if open && t.created_at_ms > prev_seen {
                    ui.label(RichText::new("Mới").size(10.5).color(pal.accent_online));
                }
            });
            let mut meta = vec![t.thread_name.clone()];
            if let Some(due) = t.due_at_ms {
                meta.push(format!("Hạn: {}", crate::ai_tasks::format_due(due, now)));
            }
            if !t.requested_by.is_empty() {
                meta.push(format!("Người nhờ: {}", t.requested_by));
            }
            if t.created_by == "ai" {
                meta.push(format!("AI {:.0}%", t.confidence * 100.0));
            }
            ui.label(
                RichText::new(meta.join(" · "))
                    .size(11.5)
                    .color(if overdue {
                        pal.danger
                    } else {
                        pal.text_secondary
                    }),
            );
            if !t.detail.is_empty() {
                ui.label(RichText::new(&t.detail).size(11.5).color(pal.text_muted));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let change = |c: AiTaskChange| TaskIntent::Change(t.task_id.clone(), c);
                if open {
                    if ui.small_button("✓ Xong").clicked() {
                        intents.push(change(AiTaskChange::Done));
                    }
                    if ui.small_button("Bỏ qua").clicked() {
                        intents.push(change(AiTaskChange::Dismiss));
                    }
                    ui.menu_button("Sửa hạn", |ui| {
                        let presets = [
                            ("Hôm nay 17:00", DuePreset::TodayEvening),
                            ("Ngày mai 09:00", DuePreset::TomorrowMorning),
                            ("Thứ Hai tới 09:00", DuePreset::NextMonday),
                        ];
                        for (label, preset) in presets {
                            if ui.button(label).clicked() {
                                if let Some(due) = crate::ai_tasks::preset_due_ms(preset, now) {
                                    intents.push(change(AiTaskChange::SetDue(Some(due))));
                                }
                                ui.close_menu();
                            }
                        }
                        if ui.button("Bỏ hạn").clicked() {
                            intents.push(change(AiTaskChange::SetDue(None)));
                            ui.close_menu();
                        }
                    });
                } else if ui.small_button("Mở lại").clicked() {
                    intents.push(change(AiTaskChange::Reopen));
                }
                if !t.source_msg_id.is_empty() && ui.small_button("Đến tin gốc").clicked() {
                    intents.push(TaskIntent::Jump(
                        t.thread_id.clone(),
                        t.source_msg_id.clone(),
                    ));
                }
            });
        });
}
