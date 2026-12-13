//! "Công việc" tab: a customer/tag sidebar and a Kanban board of the tasks the AI found in
//! conversations the user enabled (ADR 0007).

use super::*;
use crate::ai_tasks::{AiTaskChange, AiTaskRow, DuePreset, TaskColumn};

/// Due-date filter for the open columns of the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TasksFilter {
    #[default]
    All,
    Overdue,
    Today,
}

impl TasksFilter {
    const ALL: [TasksFilter; 3] = [TasksFilter::All, TasksFilter::Overdue, TasksFilter::Today];

    fn label(self) -> &'static str {
        match self {
            TasksFilter::All => "Mọi hạn",
            TasksFilter::Overdue => "Quá hạn",
            TasksFilter::Today => "Hôm nay",
        }
    }

    /// Applies to open tasks only; the closed columns always show their cards.
    fn matches(self, t: &AiTaskRow, now_ms: i64) -> bool {
        match self {
            TasksFilter::All => true,
            TasksFilter::Overdue => t.due_at_ms.is_some_and(|d| d < now_ms),
            TasksFilter::Today => t
                .due_at_ms
                .is_some_and(|d| crate::ai_tasks::is_same_local_day(d, now_ms)),
        }
    }
}

/// What the Công việc sidebar has selected.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum TaskScope {
    #[default]
    All,
    /// Tasks whose source message @mentions the account.
    Mentions,
    /// Every conversation that carries this customer tag.
    Tag(String),
    /// One untagged conversation, by thread id (names can repeat or change).
    Thread(String),
}

impl TaskScope {
    fn contains(&self, t: &AiTaskRow) -> bool {
        match self {
            TaskScope::All => true,
            TaskScope::Mentions => t.is_mention,
            TaskScope::Tag(tag) => &t.tag == tag,
            TaskScope::Thread(thread_id) => t.tag.is_empty() && &t.thread_id == thread_id,
        }
    }

    /// Sidebar group a task is counted in.
    fn of(t: &AiTaskRow) -> Self {
        if t.tag.is_empty() {
            TaskScope::Thread(t.thread_id.clone())
        } else {
            TaskScope::Tag(t.tag.clone())
        }
    }

    fn is_tag(&self) -> bool {
        matches!(self, TaskScope::Tag(_))
    }
}

/// Dialog state for the customer tag of one conversation.
pub(crate) struct AiTagDraft {
    pub(crate) thread_id: String,
    pub(crate) thread_name: String,
    pub(crate) text: String,
    /// Put the cursor in the text field on the first frame.
    pub(crate) needs_focus: bool,
}

/// Open-task counts of one sidebar group (a customer tag or an untagged conversation).
struct GroupStats {
    scope: TaskScope,
    label: String,
    thread_ids: Vec<String>,
    todo: usize,
    doing: usize,
    overdue: usize,
}

/// Index of the group for `scope`, added with `label` when missing.
fn group_index(groups: &mut Vec<GroupStats>, scope: TaskScope, label: &str) -> usize {
    if let Some(i) = groups.iter().position(|g| g.scope == scope) {
        return i;
    }
    groups.push(GroupStats {
        scope,
        label: label.to_string(),
        thread_ids: Vec::new(),
        todo: 0,
        doing: 0,
        overdue: 0,
    });
    groups.len() - 1
}

/// Open-task counts over `tasks`: not started, in progress, overdue.
fn open_counts<'a>(tasks: impl Iterator<Item = &'a AiTaskRow>, now: i64) -> (usize, usize, usize) {
    let mut counts = (0, 0, 0);
    for t in tasks.filter(|t| t.status == "open") {
        if t.is_started {
            counts.1 += 1;
        } else {
            counts.0 += 1;
        }
        if t.due_at_ms.is_some_and(|d| d < now) {
            counts.2 += 1;
        }
    }
    counts
}

fn counts_text(counts: (usize, usize, usize)) -> String {
    format!("{} cần làm · {} đang làm", counts.0, counts.1)
}

/// Drag payload: the id of the task card being moved between Kanban columns.
struct TaskDrag(String);

/// What one Kanban column needs to draw itself.
struct ColumnView<'a> {
    column: TaskColumn,
    cards: &'a [AiTaskRow],
    width: f32,
    height: f32,
    is_collapsed: bool,
    now: i64,
    prev_seen: i64,
    /// Cards name their group (the board shows more than one group).
    shows_group: bool,
}

/// Consent dialog state for turning AI reading on for one thread.
pub(crate) struct AiConsentDraft {
    pub(crate) thread_id: String,
    pub(crate) thread_name: String,
    pub(crate) host: String,
    pub(crate) model: String,
    pub(crate) analyze_recent: bool,
    /// Summarize the thread once reading is on (consent asked from a summary button).
    pub(crate) then_summarize: bool,
}

/// Progress of one AI summary.
pub(crate) enum AiSummaryState {
    Loading,
    Ready(String),
    Failed(String),
}

/// Summary window for one thread.
pub(crate) struct AiSummaryView {
    pub(crate) thread_id: String,
    pub(crate) thread_name: String,
    pub(crate) is_group: bool,
    pub(crate) state: AiSummaryState,
    pub(crate) saved_to_note: bool,
}

enum SummaryIntent {
    Copy(String),
    SaveNote(String),
    Retry,
    Close,
}

enum TaskIntent {
    Change(String, AiTaskChange),
    Jump(String, String),
    RunNow(String),
    Summarize(String),
    /// Open the customer-tag dialog: (thread, name).
    EditTag(String, String),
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

/// Highest daily token cap the Settings field accepts, in thousands of tokens.
const MAX_DAILY_CAP_THOUSANDS: u64 = 100_000;
/// Seconds between run-log reloads while the log is on screen.
const RUN_LOG_REFRESH_SECS: f64 = 30.0;
/// Height of the run-log list. It is also the minimum scrolled height: inside the Settings
/// scroll area a nested list would otherwise get egui's 64 px default and show one row.
const RUN_LOG_HEIGHT: f32 = 240.0;

/// One run of the AI run log: when and where, then what it did and what it cost.
fn render_run_row(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    run: &crate::ai_tasks::AiRunRow,
    now_ms: i64,
) {
    let thread = if run.thread_name.trim().is_empty() {
        "Hội thoại không còn trên máy"
    } else {
        run.thread_name.as_str()
    };
    ui.label(
        RichText::new(format!(
            "{} · {thread}",
            crate::ai_tasks::format_due(run.started_at_ms, now_ms)
        ))
        .color(pal.text_primary)
        .size(11.8),
    );
    let is_failed = crate::ai_tasks::is_failed_outcome(&run.outcome);
    let mut parts = vec![crate::ai_tasks::run_outcome_label(&run.outcome).to_string()];
    if run.outcome == "ok" {
        parts.push(format!("{} việc mới", run.new_tasks));
    }
    if run.msg_count > 0 {
        parts.push(format!("đọc {} tin", run.msg_count));
    }
    let approx = if run.is_token_estimate {
        "khoảng "
    } else {
        ""
    };
    parts.push(format!(
        "{approx}{} token",
        crate::ai_tasks::group_digits(run.tokens)
    ));
    parts.push(run.model.clone());
    ui.label(
        RichText::new(parts.join(" · "))
            .color(if is_failed {
                pal.danger_text
            } else {
                pal.text_muted
            })
            .size(11.2),
    );
    ui.add_space(4.0);
}

impl ZaloGuiApp {
    /// Push the AI settings the worker scheduler should use.
    pub(super) fn send_ai_config(&self) {
        send_cmd(WorkerCmd::SetAiConfig(crate::ai_tasks::AiRuntimeConfig {
            enabled: self.settings.ai_tasks_enabled,
            base_url: self.settings.llm_base_url.clone(),
            model: self.settings.llm_model.clone(),
            max_calls_per_hour: self.settings.ai_max_calls_per_hour.clamp(1, 300),
            max_tokens_per_day: self.settings.ai_max_tokens_per_day,
            self_name: self.user_name.clone(),
        }));
    }

    /// Daily token cap row for Settings, edited in thousands of tokens. Returns whether the
    /// value changed.
    pub(super) fn render_ai_daily_cap(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) -> bool {
        let mut thousands = self.settings.ai_max_tokens_per_day / 1000;
        let mut is_changed = false;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Trần token mỗi ngày (nghìn token, 0 = không giới hạn)")
                    .color(pal.text_secondary)
                    .size(12.0),
            );
            is_changed = ui
                .add(
                    egui::DragValue::new(&mut thousands)
                        .range(0..=MAX_DAILY_CAP_THOUSANDS)
                        .speed(10.0),
                )
                .changed();
        });
        if is_changed {
            self.settings.ai_max_tokens_per_day = thousands * 1000;
        }
        is_changed
    }

    /// Usage against both AI limits and the newest runs, for Settings. Asks the worker for
    /// fresh rows while it is on screen.
    pub(super) fn render_ai_run_log(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let now_s = ui.input(|i| i.time);
        let is_fresh = matches!(
            self.ai_runs_requested_at,
            Some(at) if now_s - at <= RUN_LOG_REFRESH_SECS
        );
        if !is_fresh {
            self.ai_runs_requested_at = Some(now_s);
            send_cmd(WorkerCmd::AiLoadRuns);
        }
        let cap = self.settings.ai_max_tokens_per_day;
        let cap_text = if cap == 0 {
            "không giới hạn".to_string()
        } else {
            format!("{} token", crate::ai_tasks::group_digits(cap))
        };
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "Hôm nay đã dùng {} token (trần: {cap_text}) · {} / {} lượt gọi trong giờ này",
                crate::ai_tasks::group_digits(self.ai_usage.tokens_today),
                self.ai_usage.calls_last_hour,
                self.settings.ai_max_calls_per_hour.clamp(1, 300),
            ))
            .color(pal.text_secondary)
            .size(11.8),
        );
        let title = format!("Nhật ký AI ({} lần chạy gần nhất)", self.ai_runs.len());
        egui::CollapsingHeader::new(RichText::new(title).color(pal.text_primary).size(12.2))
            .id_salt("ai_run_log")
            .show(ui, |ui| {
                if self.ai_runs.is_empty() {
                    ui.label(
                        RichText::new("Chưa có lần chạy nào trong 30 ngày qua.")
                            .color(pal.text_muted)
                            .size(11.8),
                    );
                    return;
                }
                let now_ms = crate::ai_tasks::now_ms();
                egui::ScrollArea::vertical()
                    .id_salt("ai_run_log_rows")
                    .min_scrolled_height(RUN_LOG_HEIGHT)
                    .max_height(RUN_LOG_HEIGHT)
                    .show(ui, |ui| {
                        for run in &self.ai_runs {
                            render_run_row(ui, pal, run, now_ms);
                        }
                    });
            });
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
                then_summarize: false,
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
            then_summarize: false,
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
                if draft.then_summarize {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Sau khi bật, AI sẽ tóm tắt hội thoại này ngay.")
                            .color(pal.text_secondary),
                    );
                }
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
                    if d.then_summarize {
                        self.open_summary_view(d.thread_id.clone(), d.thread_name.clone());
                    }
                    send_cmd(WorkerCmd::AiSetThreadEnabled {
                        thread_id: d.thread_id,
                        enabled: true,
                        host: d.host,
                        analyze_recent: d.analyze_recent,
                        then_summarize: d.then_summarize,
                    });
                    self.show_toast(format!("Đã bật AI cho «{}»", d.thread_name));
                }
            }
            Some(false) => self.ai_consent = None,
            None => {}
        }
    }

    /// Show the summary window in its loading state.
    fn open_summary_view(&mut self, thread_id: String, thread_name: String) {
        let is_group = self.threads.iter().any(|t| t.id == thread_id && t.is_group);
        self.ai_summary = Some(AiSummaryView {
            thread_id,
            thread_name,
            is_group,
            state: AiSummaryState::Loading,
            saved_to_note: false,
        });
    }

    /// Active AI endpoint host configured in Settings, or empty when unset.
    pub(super) fn current_ai_host(&self) -> String {
        crate::llm::resolve_endpoint_strict(
            &self.settings.llm_base_url,
            "",
            &self.settings.llm_model,
        )
        .map(|ep| crate::llm::endpoint_host(&ep))
        .unwrap_or_default()
    }

    /// True when `thread_id` has AI reading enabled for the currently configured endpoint host.
    pub(super) fn is_thread_ai_consented(&self, thread_id: &str) -> bool {
        let host = self.current_ai_host();
        !host.is_empty()
            && self
                .ai_thread_states
                .get(thread_id)
                .is_some_and(|s| s.is_enabled && s.consent_host == host)
    }

    /// Summarize a thread with AI; asks for consent first when AI reading is off for it.
    pub(super) fn request_ai_summary(&mut self, thread_id: String) {
        let busy = self.ai_summary.as_ref().is_some_and(|v| {
            v.thread_id == thread_id && matches!(v.state, AiSummaryState::Loading)
        });
        if busy {
            return;
        }
        let thread_name = self.thread_name_for(&thread_id);
        let enabled = self.is_thread_ai_consented(&thread_id);
        if !enabled {
            let is_vanish = self
                .threads
                .iter()
                .any(|t| t.id == thread_id && t.vanish.as_ref().is_some_and(|v| v.enabled()));
            self.request_ai_toggle(thread_id, thread_name, true, is_vanish);
            if let Some(d) = self.ai_consent.as_mut() {
                d.then_summarize = true;
            }
            return;
        }
        self.open_summary_view(thread_id.clone(), thread_name);
        send_cmd(WorkerCmd::AiSummarize { thread_id });
    }

    /// Store a finished summary when its window is still open for that thread.
    pub(super) fn on_ai_summary_ready(&mut self, thread_id: &str, result: Result<String, String>) {
        if let Some(view) = self
            .ai_summary
            .as_mut()
            .filter(|v| v.thread_id == thread_id)
        {
            view.state = match result {
                Ok(text) => AiSummaryState::Ready(text),
                Err(reason) => AiSummaryState::Failed(reason),
            };
        }
    }

    /// Append a summary to the group note and save it. Same small synchronous write as
    /// [`Self::flush_group_note_pending`]; the in-memory draft wins when it is loaded or edited.
    fn save_summary_to_group_note(&mut self, thread_id: &str, summary: &str) -> Result<(), String> {
        let db = crate::store::db_path_for_account(&self.user_uin);
        let mut st = crate::store::MessageStore::open(&db).map_err(|e| e.to_string())?;
        let draft_is_current = self.group_note_loaded.contains(thread_id)
            || self.group_note_edited_at.contains_key(thread_id);
        let current = if draft_is_current {
            self.group_note_drafts
                .get(thread_id)
                .cloned()
                .unwrap_or_default()
        } else {
            st.get_group_note(thread_id)
        };
        let now = crate::ai_tasks::now_ms();
        let merged = crate::ai_tasks::append_summary_note(&current, summary, now);
        st.set_group_note(thread_id, &merged, now / 1000)
            .map_err(|e| e.to_string())?;
        self.group_note_drafts.insert(thread_id.to_string(), merged);
        self.group_note_edited_at.remove(thread_id);
        self.group_note_saved_label.insert(
            thread_id.to_string(),
            format!("Đã lưu {}", crate::clock::message_time(now)),
        );
        Ok(())
    }

    /// Window with the AI summary: selectable text, copy, save to the group note, retry.
    pub(super) fn render_ai_summary_window(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some(view) = self.ai_summary.as_ref() else {
            return;
        };
        let thread_id = view.thread_id.clone();
        let mut open = true;
        let mut intent: Option<SummaryIntent> = None;
        egui::Window::new("Tóm tắt bằng AI")
            .id(egui::Id::new("ai_summary_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(pal.bg_elevated)
                    .inner_margin(Margin::symmetric(18.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(560.0);
                ui.label(
                    RichText::new(format!("«{}»", view.thread_name))
                        .size(15.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.add_space(8.0);
                match &view.state {
                    AiSummaryState::Loading => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("AI đang đọc các tin gần nhất…")
                                    .color(pal.text_secondary),
                            );
                        });
                    }
                    AiSummaryState::Failed(reason) => {
                        ui.label(RichText::new(format!("⚠ {reason}")).color(pal.danger_text));
                        ui.add_space(8.0);
                        if ui.button("Thử lại").clicked() {
                            intent = Some(SummaryIntent::Retry);
                        }
                    }
                    AiSummaryState::Ready(text) => {
                        egui::ScrollArea::vertical()
                            .id_salt("ai_summary_scroll")
                            .max_height(360.0)
                            .show(ui, |ui| {
                                let mut shown = text.as_str();
                                ui.add(
                                    egui::TextEdit::multiline(&mut shown)
                                        .desired_width(f32::INFINITY)
                                        .frame(false)
                                        .text_color(pal.text_primary),
                                );
                            });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "AI có thể tóm tắt sai; đối chiếu tin gốc trước khi dùng.",
                            )
                            .size(11.0)
                            .color(pal.text_muted),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("Sao chép").clicked() {
                                intent = Some(SummaryIntent::Copy(text.clone()));
                            }
                            if view.is_group {
                                let label = if view.saved_to_note {
                                    "Đã lưu vào ghi chú nhóm"
                                } else {
                                    "Lưu vào ghi chú nhóm"
                                };
                                if ui
                                    .add_enabled(!view.saved_to_note, egui::Button::new(label))
                                    .clicked()
                                {
                                    intent = Some(SummaryIntent::SaveNote(text.clone()));
                                }
                            }
                            if ui.button("Tóm tắt lại").clicked() {
                                intent = Some(SummaryIntent::Retry);
                            }
                        });
                    }
                }
            });
        if !open {
            intent = Some(SummaryIntent::Close);
        }
        match intent {
            Some(SummaryIntent::Copy(text)) => {
                ctx.copy_text(text);
                self.show_toast("Đã sao chép bản tóm tắt");
            }
            Some(SummaryIntent::SaveNote(text)) => {
                match self.save_summary_to_group_note(&thread_id, &text) {
                    Ok(()) => {
                        if let Some(v) = self.ai_summary.as_mut() {
                            v.saved_to_note = true;
                        }
                        self.show_toast("Đã lưu bản tóm tắt vào ghi chú nhóm");
                    }
                    Err(e) => self.show_toast(format!("Không lưu được ghi chú nhóm: {e}")),
                }
            }
            Some(SummaryIntent::Retry) => {
                self.ai_summary = None;
                self.request_ai_summary(thread_id);
            }
            Some(SummaryIntent::Close) => self.ai_summary = None,
            None => {}
        }
    }

    /// Display name of a conversation: the loaded thread list first, then the name stored with
    /// its AI state or one of its tasks (conversations that are not loaded), then the id.
    fn thread_name_for(&self, thread_id: &str) -> String {
        let loaded = self
            .threads
            .iter()
            .find(|t| t.id == thread_id)
            .map(|t| t.name.as_str());
        let from_state = self
            .ai_thread_states
            .get(thread_id)
            .map(|s| s.thread_name.as_str());
        let from_task = self
            .ai_tasks
            .iter()
            .find(|t| t.thread_id == thread_id)
            .map(|t| t.thread_name.as_str());
        [loaded, from_state, from_task]
            .into_iter()
            .flatten()
            .find(|name| !name.is_empty())
            .unwrap_or(thread_id)
            .to_string()
    }

    /// Open the customer-tag dialog for one conversation.
    pub(super) fn open_tag_dialog(&mut self, thread_id: String, thread_name: String) {
        let text = self
            .ai_thread_tags
            .get(&thread_id)
            .cloned()
            .unwrap_or_default();
        self.ai_tag_draft = Some(AiTagDraft {
            thread_id,
            thread_name,
            text,
            needs_focus: true,
        });
        send_cmd(WorkerCmd::AiLoadState);
    }

    /// Dialog that sets the customer tag of a conversation. Conversations that share a tag
    /// are gathered into one group on the Công việc tab.
    pub(super) fn render_tag_dialog(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let mut suggestions: Vec<String> = self.ai_thread_tags.values().cloned().collect();
        suggestions.sort();
        suggestions.dedup();
        let Some(draft) = self.ai_tag_draft.as_mut() else {
            return;
        };
        let mut saved: Option<String> = None;
        let mut cancelled = false;
        egui::Window::new("Tag khách hàng")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(pal.bg_elevated)
                    .inner_margin(Margin::symmetric(18.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(
                    RichText::new(format!("Gom công việc của «{}» vào tag", draft.thread_name))
                        .size(14.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut draft.text)
                        .hint_text("Ví dụ: tên khách hàng")
                        .desired_width(f32::INFINITY)
                        .char_limit(crate::ai_tasks::MAX_TAG_CHARS),
                );
                if draft.needs_focus {
                    edit.request_focus();
                    draft.needs_focus = false;
                }
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    saved = Some(draft.text.clone());
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancelled = true;
                }
                if !suggestions.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Tag đã có:")
                            .size(11.0)
                            .color(pal.text_secondary),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for tag in &suggestions {
                            if ui.small_button(tag).clicked() {
                                draft.text = tag.clone();
                            }
                        }
                    });
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Các nhóm cùng tag được gom chung trong tab Công việc. Việc mới của nhóm tự vào tag này.",
                    )
                    .size(11.5)
                    .color(pal.text_secondary),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Lưu").clicked() {
                        saved = Some(draft.text.clone());
                    }
                    if ui.button("Bỏ tag").clicked() {
                        saved = Some(String::new());
                    }
                    if ui.button("Huỷ").clicked() {
                        cancelled = true;
                    }
                });
            });
        if let Some(raw) = saved {
            if let Some(d) = self.ai_tag_draft.take() {
                let tag = crate::ai_tasks::normalize_tag(&raw);
                let old_tag = if tag.is_empty() {
                    self.ai_thread_tags.remove(&d.thread_id)
                } else {
                    self.ai_thread_tags.insert(d.thread_id.clone(), tag.clone())
                };
                for t in self
                    .ai_tasks
                    .iter_mut()
                    .filter(|t| t.thread_id == d.thread_id)
                {
                    t.tag = tag.clone();
                }
                let is_viewed_group_moved = match &self.ai_tasks_scope {
                    TaskScope::Thread(id) => id == &d.thread_id,
                    TaskScope::Tag(viewed) => {
                        old_tag.as_ref() == Some(viewed)
                            && !self.ai_thread_tags.values().any(|other| other == viewed)
                    }
                    _ => false,
                };
                if is_viewed_group_moved {
                    self.ai_tasks_scope = if tag.is_empty() {
                        TaskScope::Thread(d.thread_id.clone())
                    } else {
                        TaskScope::Tag(tag.clone())
                    };
                }
                if tag.is_empty() {
                    self.show_toast(format!("Đã bỏ tag của «{}»", d.thread_name));
                } else {
                    self.show_toast(format!("Đã gắn «{}» vào tag {tag}", d.thread_name));
                }
                send_cmd(WorkerCmd::AiSetThreadTag {
                    thread_id: d.thread_id,
                    tag,
                });
            }
        } else if cancelled {
            self.ai_tag_draft = None;
        }
    }

    /// Sidebar groups: every customer tag and every untagged conversation that has tasks or
    /// AI reading on, with open-task counts. Tags first, then conversations, each by name, so
    /// rows do not jump when a count changes.
    fn task_groups(&self, now: i64) -> Vec<GroupStats> {
        let mut groups: Vec<GroupStats> = Vec::new();
        let add_thread = |groups: &mut Vec<GroupStats>, i: usize, thread_id: &str| {
            if !groups[i].thread_ids.iter().any(|id| id == thread_id) {
                groups[i].thread_ids.push(thread_id.to_string());
            }
        };
        for (thread_id, tag) in &self.ai_thread_tags {
            let i = group_index(&mut groups, TaskScope::Tag(tag.clone()), tag);
            add_thread(&mut groups, i, thread_id);
        }
        for state in self.ai_thread_states.values().filter(|s| s.is_enabled) {
            if !self.ai_thread_tags.contains_key(&state.thread_id) {
                let name = self.thread_name_for(&state.thread_id);
                let scope = TaskScope::Thread(state.thread_id.clone());
                let i = group_index(&mut groups, scope, &name);
                add_thread(&mut groups, i, &state.thread_id);
            }
        }
        for t in &self.ai_tasks {
            let scope = TaskScope::of(t);
            let label = match &scope {
                TaskScope::Tag(tag) => tag.clone(),
                _ => self.thread_name_for(&t.thread_id),
            };
            let i = group_index(&mut groups, scope, &label);
            add_thread(&mut groups, i, &t.thread_id);
            if t.status == "open" {
                if t.is_started {
                    groups[i].doing += 1;
                } else {
                    groups[i].todo += 1;
                }
                if t.due_at_ms.is_some_and(|d| d < now) {
                    groups[i].overdue += 1;
                }
            }
        }
        groups.sort_by(|a, b| {
            b.scope
                .is_tag()
                .cmp(&a.scope.is_tag())
                .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
                .then_with(|| a.thread_ids.cmp(&b.thread_ids))
        });
        groups
    }

    /// Công việc tab: customer/tag sidebar with counts on the left, Kanban board on the right.
    pub(super) fn render_tasks_page(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let now = crate::ai_tasks::now_ms();
        let filter = self.ai_tasks_filter;
        let groups = self.task_groups(now);
        let scope = match &self.ai_tasks_scope {
            gone @ (TaskScope::Tag(_) | TaskScope::Thread(_))
                if !groups.iter().any(|g| &g.scope == gone) =>
            {
                TaskScope::All
            }
            other => other.clone(),
        };
        let scoped: Vec<&AiTaskRow> = self.ai_tasks.iter().filter(|t| scope.contains(t)).collect();
        let mut columns: Vec<(TaskColumn, Vec<AiTaskRow>)> =
            TaskColumn::ALL.iter().map(|c| (*c, Vec::new())).collect();
        for t in &scoped {
            let column = TaskColumn::of(t);
            let is_open = matches!(column, TaskColumn::Todo | TaskColumn::Doing);
            if is_open && !filter.matches(t, now) {
                continue;
            }
            if let Some((_, cards)) = columns.iter_mut().find(|(c, _)| *c == column) {
                cards.push((*t).clone());
            }
        }
        let filter_counts: Vec<(TasksFilter, usize)> = TasksFilter::ALL
            .iter()
            .map(|f| {
                (
                    *f,
                    scoped
                        .iter()
                        .filter(|t| t.status == "open" && f.matches(t, now))
                        .count(),
                )
            })
            .collect();
        let all_counts = open_counts(self.ai_tasks.iter(), now);
        let mention_counts = open_counts(self.ai_tasks.iter().filter(|t| t.is_mention), now);
        let scope_counts = open_counts(scoped.iter().copied(), now);
        let active_host = self.current_ai_host();
        let mut enabled_threads: Vec<(String, String, String, String)> = self
            .ai_thread_states
            .values()
            .filter(|s| s.is_enabled && (active_host.is_empty() || s.consent_host == active_host))
            .map(|s| {
                (
                    s.thread_id.clone(),
                    self.thread_name_for(&s.thread_id),
                    s.last_error.clone(),
                    self.ai_thread_tags
                        .get(&s.thread_id)
                        .cloned()
                        .unwrap_or_default(),
                )
            })
            .collect();
        enabled_threads.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let scope_title = match &scope {
            TaskScope::All => "Tất cả công việc".to_string(),
            TaskScope::Mentions => "Việc nhắc tên tôi".to_string(),
            TaskScope::Tag(tag) => tag.clone(),
            TaskScope::Thread(thread_id) => self.thread_name_for(thread_id),
        };
        let untagged_thread: Option<(String, String)> = match &scope {
            TaskScope::Thread(thread_id) => {
                Some((thread_id.clone(), self.thread_name_for(thread_id)))
            }
            _ => None,
        };
        let shows_group = matches!(scope, TaskScope::All | TaskScope::Mentions);
        let prev_seen = self.ai_tasks_prev_seen_ms;
        let master_on = self.settings.ai_tasks_enabled;
        let status_line = self.ai_status_line.clone();
        let mut new_filter = filter;
        let mut new_scope = scope.clone();
        let mut show_dismissed = self.ai_tasks_show_dismissed;
        let mut intents: Vec<TaskIntent> = Vec::new();

        egui::SidePanel::left("ai_tasks_sidebar")
            .exact_width(280.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_sidebar)
                    .inner_margin(Margin::symmetric(10.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Công việc")
                        .size(18.0)
                        .family(font_family_semibold())
                        .strong()
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new(format!(
                        "AI đang đọc {} hội thoại bạn đã bật",
                        enabled_threads.len()
                    ))
                    .size(11.5)
                    .color(pal.text_secondary),
                );
                if !master_on {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("AI tách công việc đang tắt.")
                            .size(11.5)
                            .color(pal.danger_text),
                    );
                    if ui.small_button("Mở Cài đặt").clicked() {
                        intents.push(TaskIntent::OpenSettings);
                    }
                }
                if let Some(status) = status_line.as_deref() {
                    ui.label(RichText::new(status).size(11.0).color(pal.text_muted));
                }
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .id_salt("ai_tasks_sidebar_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if scope_row(
                            ui,
                            pal,
                            new_scope == TaskScope::All,
                            "Tất cả",
                            &counts_text(all_counts),
                            all_counts.2,
                        ) {
                            new_scope = TaskScope::All;
                        }
                        if scope_row(
                            ui,
                            pal,
                            new_scope == TaskScope::Mentions,
                            "@ Nhắc tên tôi",
                            &counts_text(mention_counts),
                            mention_counts.2,
                        ) {
                            new_scope = TaskScope::Mentions;
                        }
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("Khách hàng / hội thoại")
                                .size(11.0)
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.add_space(2.0);
                        if groups.is_empty() {
                            ui.label(
                                RichText::new(
                                    "Chưa có nhóm nào. Chuột phải một hội thoại → «Bật AI tách công việc».",
                                )
                                .size(11.5)
                                .color(pal.text_muted),
                            );
                        }
                        for g in &groups {
                            let kind = if g.scope.is_tag() {
                                format!("Tag · {} nhóm", g.thread_ids.len())
                            } else {
                                "Hội thoại".to_string()
                            };
                            let subtitle =
                                format!("{kind} · {}", counts_text((g.todo, g.doing, g.overdue)));
                            let is_selected = new_scope == g.scope;
                            if scope_row(ui, pal, is_selected, &g.label, &subtitle, g.overdue) {
                                new_scope = g.scope.clone();
                            }
                        }
                        if !enabled_threads.is_empty() {
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("Hội thoại AI đang đọc")
                                    .size(11.0)
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            ui.add_space(2.0);
                            for (tid, name, last_error, tag) in &enabled_threads {
                                ui.horizontal(|ui| {
                                    ui.menu_button("Thao tác", |ui| {
                                        if ui.button("Chạy ngay").clicked() {
                                            intents.push(TaskIntent::RunNow(tid.clone()));
                                            ui.close_menu();
                                        }
                                        if ui.button("Tóm tắt bằng AI").clicked() {
                                            intents.push(TaskIntent::Summarize(tid.clone()));
                                            ui.close_menu();
                                        }
                                        if ui.button("Gắn tag khách hàng…").clicked() {
                                            intents
                                                .push(TaskIntent::EditTag(tid.clone(), name.clone()));
                                            ui.close_menu();
                                        }
                                        if ui.button("Tắt AI").clicked() {
                                            intents
                                                .push(TaskIntent::Disable(tid.clone(), name.clone()));
                                            ui.close_menu();
                                        }
                                    });
                                    ui.vertical(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(name)
                                                    .size(12.5)
                                                    .color(pal.text_primary),
                                            )
                                            .truncate(),
                                        );
                                        let tag_line = if tag.is_empty() {
                                            "Chưa gắn tag".to_string()
                                        } else {
                                            format!("Tag: {tag}")
                                        };
                                        ui.label(
                                            RichText::new(tag_line)
                                                .size(10.5)
                                                .color(pal.text_secondary),
                                        );
                                        if !last_error.is_empty() {
                                            ui.label(
                                                RichText::new(format!("Lỗi: {last_error}"))
                                                    .size(10.5)
                                                    .color(pal.danger_text),
                                            );
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                            }
                        }
                    });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_app)
                    .inner_margin(Margin::symmetric(16.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&scope_title)
                            .size(17.0)
                            .family(font_family_semibold())
                            .strong()
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new(counts_text(scope_counts))
                            .size(12.0)
                            .color(pal.text_secondary),
                    );
                    if scope_counts.2 > 0 {
                        ui.label(
                            RichText::new(format!("{} quá hạn", scope_counts.2))
                                .size(12.0)
                                .color(pal.danger_text),
                        );
                    }
                    ui.add_space(8.0);
                    for (f, n) in &filter_counts {
                        let is_selected = *f == new_filter;
                        let text =
                            RichText::new(format!("{} ({n})", f.label())).color(if is_selected {
                                pal.primary_hover
                            } else {
                                pal.text_secondary
                            });
                        if ui.selectable_label(is_selected, text).clicked() {
                            new_filter = *f;
                        }
                    }
                    if let Some((tid, name)) = &untagged_thread {
                        if ui.small_button("Gắn tag khách hàng…").clicked() {
                            intents.push(TaskIntent::EditTag(tid.clone(), name.clone()));
                        }
                    }
                });
                ui.add_space(8.0);
                let gap = 10.0_f32;
                let narrow_w = 150.0_f32;
                let (wide_cols, fixed_w) = if show_dismissed {
                    (4.0_f32, 0.0_f32)
                } else {
                    (3.0_f32, narrow_w)
                };
                let col_w = ((ui.available_width() - fixed_w - gap * 3.0) / wide_cols).max(230.0);
                let board_h = (ui.available_height() - 14.0).max(220.0);
                egui::ScrollArea::horizontal()
                    .id_salt("ai_kanban_h")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (column, cards) in &columns {
                                let is_collapsed =
                                    *column == TaskColumn::Dismissed && !show_dismissed;
                                let view = ColumnView {
                                    column: *column,
                                    cards,
                                    width: if is_collapsed { narrow_w } else { col_w },
                                    height: board_h,
                                    is_collapsed,
                                    now,
                                    prev_seen,
                                    shows_group,
                                };
                                ui.allocate_ui_with_layout(
                                    Vec2::new(view.width, view.height),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        render_kanban_column(
                                            ui,
                                            pal,
                                            &view,
                                            &mut show_dismissed,
                                            &mut intents,
                                        );
                                    },
                                );
                            }
                        });
                    });
            });

        self.ai_tasks_filter = new_filter;
        self.ai_tasks_scope = new_scope;
        self.ai_tasks_show_dismissed = show_dismissed;
        for intent in intents {
            match intent {
                TaskIntent::Change(task_id, change) => {
                    let mut hidden_title: Option<String> = None;
                    if let AiTaskChange::MoveTo(column) = &change {
                        let is_column_collapsed = !self.ai_tasks_show_dismissed;
                        let Some(task) = self.ai_tasks.iter_mut().find(|t| t.task_id == task_id)
                        else {
                            continue;
                        };
                        if TaskColumn::of(task) == *column {
                            continue;
                        }
                        // Move the card at once; the worker's reload confirms it.
                        match column {
                            TaskColumn::Todo | TaskColumn::Doing => {
                                task.status = "open".into();
                                task.is_started = *column == TaskColumn::Doing;
                            }
                            TaskColumn::Done => task.status = "done".into(),
                            TaskColumn::Dismissed => task.status = "dismissed".into(),
                        }
                        if *column == TaskColumn::Dismissed && is_column_collapsed {
                            hidden_title = Some(task.title.chars().take(60).collect());
                        }
                    }
                    send_cmd(WorkerCmd::AiUpdateTask { task_id, change });
                    if let Some(title) = hidden_title {
                        self.show_toast(format!(
                            "Đã bỏ qua «{title}». Bấm «Mở» ở cột Bỏ qua để xem lại."
                        ));
                    }
                }
                TaskIntent::Jump(thread_id, msg_id) => {
                    self.tasks_view_open = false;
                    self.jump_to_reminder(&thread_id, &msg_id);
                }
                TaskIntent::RunNow(thread_id) => {
                    send_cmd(WorkerCmd::AiRunNow { thread_id });
                    self.show_toast("AI đang đọc hội thoại…");
                }
                TaskIntent::Summarize(thread_id) => {
                    self.request_ai_summary(thread_id);
                }
                TaskIntent::EditTag(thread_id, name) => {
                    self.open_tag_dialog(thread_id, name);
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
        self.render_ai_summary_window(ctx, pal);
        self.render_tag_dialog(ctx, pal);
    }
}

/// One selectable sidebar row; returns `true` when clicked.
fn scope_row(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    is_selected: bool,
    title: &str,
    subtitle: &str,
    overdue: usize,
) -> bool {
    let fill = if is_selected {
        pal.bg_selected
    } else {
        Color32::TRANSPARENT
    };
    let response = egui::Frame::none()
        .fill(fill)
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.style_mut().interaction.selectable_labels = false;
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .size(13.0)
                        .strong()
                        .color(pal.text_primary),
                )
                .truncate(),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new(subtitle).size(10.5).color(pal.text_secondary));
                if overdue > 0 {
                    ui.label(
                        RichText::new(format!("{overdue} quá hạn"))
                            .size(10.5)
                            .color(pal.danger_text),
                    );
                }
            });
        })
        .response;
    response
        .interact(Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// One Kanban column: a drop zone holding draggable task cards.
fn render_kanban_column(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    view: &ColumnView<'_>,
    show_dismissed: &mut bool,
    intents: &mut Vec<TaskIntent>,
) {
    let frame = egui::Frame::none()
        .fill(pal.bg_chat_canvas)
        .rounding(Rounding::same(10.0))
        .inner_margin(Margin::same(8.0));
    let mut prepared = frame.begin(ui);
    {
        let ui = &mut prepared.content_ui;
        ui.set_width(view.width - 16.0);
        ui.set_min_height(view.height - 16.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(view.column.label())
                    .size(13.0)
                    .family(font_family_semibold())
                    .strong()
                    .color(pal.text_primary),
            );
            ui.label(
                RichText::new(view.cards.len().to_string())
                    .size(12.0)
                    .color(pal.text_secondary),
            );
            if view.column == TaskColumn::Dismissed {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if view.is_collapsed {
                        "Mở"
                    } else {
                        "Thu gọn"
                    };
                    if ui.small_button(label).clicked() {
                        *show_dismissed = view.is_collapsed;
                    }
                });
            }
        });
        ui.add_space(6.0);
        if view.is_collapsed {
            ui.label(
                RichText::new("Kéo thẻ vào đây để bỏ qua.")
                    .size(11.0)
                    .color(pal.text_muted),
            );
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("ai_kanban_col", view.column))
                .auto_shrink([false, false])
                .max_height((view.height - 56.0).max(80.0))
                .drag_to_scroll(false)
                .show(ui, |ui| {
                    if view.cards.is_empty() {
                        let hint = match view.column {
                            TaskColumn::Todo => "Chưa có việc cần làm.",
                            TaskColumn::Doing => "Kéo thẻ vào đây khi bắt đầu làm.",
                            TaskColumn::Done => "Việc xong trong 14 ngày gần đây hiện ở đây.",
                            TaskColumn::Dismissed => "Kéo thẻ vào đây để bỏ qua.",
                        };
                        ui.label(RichText::new(hint).size(11.0).color(pal.text_muted));
                    }
                    for t in view.cards {
                        draggable_task_card(ui, pal, t, view, intents);
                        ui.add_space(6.0);
                    }
                });
        }
    }
    let response = prepared.allocate_space(ui);
    let is_drop_target =
        egui::DragAndDrop::has_payload_of_type::<TaskDrag>(ui.ctx()) && response.contains_pointer();
    if is_drop_target {
        prepared.frame.fill = pal.bg_selected;
        prepared.frame.stroke = Stroke::new(1.5_f32, pal.primary);
    }
    prepared.paint(ui);
    if let Some(drag) = response.dnd_release_payload::<TaskDrag>() {
        intents.push(TaskIntent::Change(
            drag.0.clone(),
            AiTaskChange::MoveTo(view.column),
        ));
    }
}

/// A task card that can be dragged to another column while its buttons stay clickable.
///
/// `Ui::dnd_drag_source` lays a drag-only area over the whole card, and egui then ignores
/// clicks on anything under it. Here the drag area is registered before the card, from the
/// rectangle the card had in the previous frame, so the card's buttons sit on top of it.
fn draggable_task_card(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    t: &AiTaskRow,
    view: &ColumnView<'_>,
    intents: &mut Vec<TaskIntent>,
) {
    let id = Id::new(("ai_task_card", t.task_id.as_str()));
    if ui.ctx().is_being_dragged(id) {
        egui::DragAndDrop::set_payload(ui.ctx(), TaskDrag(t.task_id.clone()));
        let layer_id = egui::LayerId::new(egui::Order::Tooltip, id);
        let response = ui
            .with_layer_id(layer_id, |ui| render_task_card(ui, pal, t, view, intents))
            .response;
        if let Some(pointer) = ui.ctx().pointer_interact_pos() {
            let delta = pointer - response.rect.center();
            ui.ctx().transform_layer_shapes(
                layer_id,
                egui::emath::TSTransform::from_translation(delta),
            );
        }
        return;
    }
    let rect_id = id.with("rect");
    if let Some(rect) = ui.ctx().data(|d| d.get_temp::<Rect>(rect_id)) {
        ui.interact(rect, id, Sense::drag())
            .on_hover_cursor(CursorIcon::Grab);
    }
    let response = ui
        .scope(|ui| render_task_card(ui, pal, t, view, intents))
        .response;
    ui.ctx().data_mut(|d| d.insert_temp(rect_id, response.rect));
}

/// Small one-line tag on a card. It moves to the next row whole instead of breaking in the
/// middle when the column is narrow.
fn chip(ui: &mut egui::Ui, text: impl Into<String>, color: Color32) {
    ui.add(
        egui::Label::new(RichText::new(text).size(10.5).color(color))
            .wrap_mode(egui::TextWrapMode::Extend),
    );
}

/// One task card: tags, title, source, and the actions its column allows.
fn render_task_card(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    t: &AiTaskRow,
    view: &ColumnView<'_>,
    intents: &mut Vec<TaskIntent>,
) {
    let now = view.now;
    let is_open = t.status == "open";
    let is_overdue = is_open && t.due_at_ms.is_some_and(|d| d < now);
    let is_due_today = is_open
        && !is_overdue
        && t.due_at_ms
            .is_some_and(|d| crate::ai_tasks::is_same_local_day(d, now));
    egui::Frame::none()
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(
            1.0_f32,
            if is_overdue { pal.danger } else { pal.border },
        ))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.style_mut().interaction.selectable_labels = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                chip(ui, category_label(&t.category), pal.primary_hover);
                if t.is_mention {
                    chip(ui, "@ Nhắc tôi", pal.warning);
                }
                if is_open && t.created_at_ms > view.prev_seen {
                    chip(ui, "Mới", pal.accent_online);
                }
                if let Some(due) = t.due_at_ms {
                    let color = if is_overdue {
                        pal.danger_text
                    } else if is_due_today {
                        pal.warning
                    } else {
                        pal.text_secondary
                    };
                    chip(
                        ui,
                        format!("Hạn {}", crate::ai_tasks::format_due(due, now)),
                        color,
                    );
                }
            });
            let title = RichText::new(&t.title).size(13.0).strong();
            ui.label(if is_open {
                title.color(pal.text_primary)
            } else {
                title.color(pal.text_muted).strikethrough()
            });
            let mut meta: Vec<String> = Vec::new();
            if view.shows_group {
                meta.push(t.group_label().to_string());
            } else if !t.tag.is_empty() && !t.thread_name.is_empty() {
                meta.push(t.thread_name.clone());
            }
            if !t.requested_by.is_empty() {
                meta.push(format!("Nhờ: {}", t.requested_by));
            }
            if t.created_by == "ai" {
                meta.push(format!("AI {:.0}%", t.confidence * 100.0));
            }
            ui.label(
                RichText::new(meta.join(" · "))
                    .size(10.5)
                    .color(pal.text_secondary),
            );
            if !t.detail.is_empty() {
                let mut detail: String = t.detail.chars().take(160).collect();
                if t.detail.chars().count() > 160 {
                    detail.push('…');
                }
                ui.label(RichText::new(detail).size(11.0).color(pal.text_muted));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                // Same height for the "Khác" menu button as for the small buttons beside it.
                ui.spacing_mut().button_padding.y = 0.0;
                let change = |c: AiTaskChange| TaskIntent::Change(t.task_id.clone(), c);
                let move_to = |column: TaskColumn| change(AiTaskChange::MoveTo(column));
                match view.column {
                    TaskColumn::Todo => {
                        if ui.small_button("Bắt đầu").clicked() {
                            intents.push(move_to(TaskColumn::Doing));
                        }
                        if ui.small_button("Xong").clicked() {
                            intents.push(move_to(TaskColumn::Done));
                        }
                    }
                    TaskColumn::Doing => {
                        if ui.small_button("Xong").clicked() {
                            intents.push(move_to(TaskColumn::Done));
                        }
                        if ui.small_button("Về Cần làm").clicked() {
                            intents.push(move_to(TaskColumn::Todo));
                        }
                    }
                    TaskColumn::Done | TaskColumn::Dismissed => {
                        if ui.small_button("Mở lại").clicked() {
                            intents.push(change(AiTaskChange::Reopen));
                        }
                    }
                }
                if !t.source_msg_id.is_empty() && ui.small_button("Đến tin gốc").clicked() {
                    intents.push(TaskIntent::Jump(
                        t.thread_id.clone(),
                        t.source_msg_id.clone(),
                    ));
                }
                if is_open {
                    ui.menu_button("Khác", |ui| {
                        let presets = [
                            ("Hạn: hôm nay 17:00", DuePreset::TodayEvening),
                            ("Hạn: ngày mai 09:00", DuePreset::TomorrowMorning),
                            ("Hạn: thứ Hai tới 09:00", DuePreset::NextMonday),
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
                        ui.separator();
                        if ui.button("Bỏ qua việc này").clicked() {
                            intents.push(move_to(TaskColumn::Dismissed));
                            ui.close_menu();
                        }
                    });
                }
            });
        });
}
