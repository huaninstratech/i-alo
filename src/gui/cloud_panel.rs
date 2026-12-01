//! Settings tab "Lưu trữ đám mây": IDrive e2 connection settings and the connection probe.

use super::*;

/// State of the encrypted-backup section.
#[derive(Default)]
pub(crate) struct BackupUiState {
    pub(crate) key_present: bool,
    /// Recovery key on screen until the user confirms they saved it.
    pub(crate) recovery_key: Option<zeroize::Zeroizing<String>>,
    pub(crate) recovery_ack: bool,
    pub(crate) list: Option<Vec<crate::cloud::s3::ObjectInfo>>,
    pub(crate) status: Option<String>,
    pub(crate) busy: bool,
    /// Recovery key typed on a new machine.
    pub(crate) import_input: String,
    /// App-lock PIN asked before revealing the recovery key.
    pub(crate) reveal_pin: String,
    pub(crate) reveal_pin_open: bool,
    pub(crate) reveal_error: Option<String>,
    /// Backup the user asked to restore, awaiting confirmation.
    pub(crate) restore_confirm: Option<String>,
}

fn send_cmd(cmd: WorkerCmd) {
    if let Some(tx) = WORKER_TX.get() {
        let _ = tx.send(cmd);
    }
}

impl ZaloGuiApp {
    /// Connection form, write-only secret field and probe results.
    pub(super) fn render_cloud_settings(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.label(
            RichText::new("IDrive e2 (S3)")
                .color(pal.text_primary)
                .size(13.5)
                .strong(),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Dùng để chép ảnh, ghi âm, tệp, video và bản sao lưu tin nhắn (đã mã hoá) lên bucket riêng của bạn, không phụ thuộc kho lưu trữ của Zalo.",
            )
            .color(pal.text_secondary)
            .size(11.8),
        );
        ui.add_space(10.0);
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                let field = |ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str| {
                    ui.label(RichText::new(label).color(pal.text_primary).size(12.2));
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(4.0);
                };
                field(
                    ui,
                    "Endpoint",
                    &mut self.cloud_cfg.endpoint,
                    "https://s3.us-west-1.idrivee2.com",
                );
                field(ui, "Region", &mut self.cloud_cfg.region, "us-west-1");
                field(ui, "Bucket", &mut self.cloud_cfg.bucket, "ten-bucket");
                field(
                    ui,
                    "Access key ID",
                    &mut self.cloud_cfg.access_key_id,
                    "Access key của IDrive e2",
                );
                ui.label(
                    RichText::new("Secret access key")
                        .color(pal.text_primary)
                        .size(12.2),
                );
                if self.cloud_secret_stored {
                    ui.label(
                        RichText::new("Đã lưu trong kho khoá hệ điều hành. Nhập key mới để thay.")
                            .color(pal.text_secondary)
                            .size(11.5),
                    );
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.cloud_secret_draft)
                        .hint_text("Dán secret key (không lưu vào tệp cấu hình)")
                        .password(true)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.cloud_cfg.path_style,
                    "Địa chỉ kiểu path-style (khuyên dùng)",
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Lưu").clicked() {
                        let secret = if self.cloud_secret_draft.trim().is_empty() {
                            None
                        } else {
                            Some(zeroize::Zeroizing::new(std::mem::take(
                                &mut self.cloud_secret_draft,
                            )))
                        };
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::CloudSaveConfig {
                                cfg: self.cloud_cfg.clone(),
                                secret,
                            });
                        }
                    }
                    if self.cloud_secret_stored && ui.button("Xoá secret key").clicked() {
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::CloudSaveConfig {
                                cfg: self.cloud_cfg.clone(),
                                secret: Some(zeroize::Zeroizing::new(String::new())),
                            });
                        }
                    }
                    if ui
                        .add_enabled(
                            !self.cloud_test_pending,
                            egui::Button::new("Kiểm tra kết nối"),
                        )
                        .clicked()
                    {
                        if let Some(tx) = WORKER_TX.get() {
                            self.cloud_test_pending = true;
                            self.cloud_test = None;
                            let _ = tx.send(WorkerCmd::CloudTestConnection);
                        }
                    }
                });
                if self.cloud_test_pending {
                    ui.label(
                        RichText::new("Đang kiểm tra…")
                            .color(pal.text_secondary)
                            .size(11.8),
                    );
                }
                if let Some(steps) = &self.cloud_test {
                    ui.add_space(6.0);
                    for step in steps {
                        let (mark, color, detail) = match &step.result {
                            Ok(()) => ("✅", pal.text_primary, String::new()),
                            Err(e) => ("❌", pal.danger, format!(": {e}")),
                        };
                        ui.label(
                            RichText::new(format!("{mark} {}{detail}", step.label))
                                .color(color)
                                .size(11.8),
                        );
                    }
                }
                if let Some(msg) = &self.cloud_status {
                    ui.add_space(4.0);
                    ui.label(RichText::new(msg).color(pal.text_muted).size(11.5));
                }
            });
        ui.add_space(14.0);
        self.render_mirror_settings(ui, pal);
        ui.add_space(14.0);
        self.render_backup_settings(ui, pal);
    }

    fn save_cloud_cfg(&self) {
        send_cmd(WorkerCmd::CloudSaveConfig {
            cfg: self.cloud_cfg.clone(),
            secret: None,
        });
    }

    fn render_backup_settings(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.label(
            RichText::new("Sao lưu tin nhắn (mã hoá)")
                .color(pal.text_primary)
                .size(13.5)
                .strong(),
        );
        ui.add_space(4.0);
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Cơ sở dữ liệu tin nhắn được nén và mã hoá AES-256-GCM trên máy trước khi tải lên e2. Không kèm phiên đăng nhập hay cookie. Mất khoá khôi phục thì không mở được bản sao lưu.",
                    )
                    .color(pal.text_secondary)
                    .size(11.8),
                );
                ui.add_space(6.0);
                if !self.cloud_backup.key_present {
                    if ui.button("Tạo khoá sao lưu").clicked() {
                        send_cmd(WorkerCmd::CloudBackupCreateKey);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.cloud_backup.import_input)
                                .hint_text("…hoặc nhập khoá khôi phục đã có")
                                .password(true)
                                .desired_width(300.0),
                        );
                        if ui.button("Lưu khoá").clicked()
                            && !self.cloud_backup.import_input.trim().is_empty()
                        {
                            send_cmd(WorkerCmd::CloudBackupImportKey(zeroize::Zeroizing::new(
                                std::mem::take(&mut self.cloud_backup.import_input),
                            )));
                        }
                    });
                } else {
                    let backup = &mut self.cloud_cfg.backup;
                    let mut changed = ui
                        .checkbox(&mut backup.enabled, "Tự sao lưu định kỳ")
                        .changed();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Mỗi (giờ)")
                                .color(pal.text_secondary)
                                .size(12.0),
                        );
                        changed |= ui
                            .add(egui::DragValue::new(&mut backup.interval_hours).range(1..=168))
                            .changed();
                        ui.label(
                            RichText::new("Giữ (bản)")
                                .color(pal.text_secondary)
                                .size(12.0),
                        );
                        changed |= ui
                            .add(egui::DragValue::new(&mut backup.keep).range(1..=60))
                            .changed();
                    });
                    if changed {
                        self.save_cloud_cfg();
                    }
                    ui.horizontal_wrapped(|ui| {
                        let idle = !self.cloud_backup.busy;
                        if ui
                            .add_enabled(idle, egui::Button::new("Sao lưu ngay"))
                            .clicked()
                        {
                            self.cloud_backup.busy = true;
                            self.cloud_backup.status = Some("Đang sao lưu…".into());
                            send_cmd(WorkerCmd::CloudBackupNow);
                        }
                        if ui
                            .add_enabled(idle, egui::Button::new("Danh sách bản sao lưu"))
                            .clicked()
                        {
                            self.cloud_backup.busy = true;
                            send_cmd(WorkerCmd::CloudBackupList);
                        }
                        if ui.button("Hiện khoá khôi phục").clicked() {
                            if self.app_lock_config.enabled {
                                self.cloud_backup.reveal_pin_open = true;
                                self.cloud_backup.reveal_error = None;
                            } else {
                                send_cmd(WorkerCmd::CloudBackupRevealKey);
                            }
                        }
                    });
                    if self.cloud_backup.reveal_pin_open {
                        self.render_reveal_pin(ui, pal);
                    }
                    if let Some(items) = self.cloud_backup.list.clone() {
                        ui.add_space(6.0);
                        if items.is_empty() {
                            ui.label(
                                RichText::new("Chưa có bản sao lưu nào trên e2.")
                                    .color(pal.text_muted)
                                    .size(11.5),
                            );
                        }
                        for item in items.iter().take(30) {
                            ui.horizontal(|ui| {
                                let name = item.key.rsplit('/').next().unwrap_or_default();
                                ui.label(
                                    RichText::new(format!(
                                        "{name} · {:.1} MB",
                                        item.size as f64 / (1024.0 * 1024.0)
                                    ))
                                    .color(pal.text_primary)
                                    .size(11.8),
                                );
                                if ui.small_button("Khôi phục (gộp)").clicked() {
                                    self.cloud_backup.restore_confirm = Some(item.key.clone());
                                }
                            });
                        }
                    }
                    if let Some(key) = self.cloud_backup.restore_confirm.clone() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Gộp tin nhắn trong bản sao lưu vào dữ liệu hiện tại? Tin đã có được giữ nguyên.",
                            )
                            .color(pal.text_primary)
                            .size(11.8),
                        );
                        ui.horizontal(|ui| {
                            if ui.button("Khôi phục").clicked() {
                                self.cloud_backup.restore_confirm = None;
                                self.cloud_backup.busy = true;
                                self.cloud_backup.status = Some("Đang khôi phục…".into());
                                send_cmd(WorkerCmd::CloudBackupRestore { key });
                            }
                            if ui.button("Huỷ").clicked() {
                                self.cloud_backup.restore_confirm = None;
                            }
                        });
                    }
                }
                if let Some(status) = &self.cloud_backup.status {
                    ui.add_space(4.0);
                    ui.label(RichText::new(status).color(pal.text_muted).size(11.5));
                }
            });
        self.render_recovery_key_window(ui.ctx(), pal);
    }

    fn render_reveal_pin(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Mã khoá ứng dụng")
                    .color(pal.text_secondary)
                    .size(12.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.cloud_backup.reveal_pin)
                    .password(true)
                    .desired_width(90.0),
            );
            if ui.button("Xác nhận").clicked() {
                let pin = std::mem::take(&mut self.cloud_backup.reveal_pin);
                let now = crate::login::unix_now();
                let outcome = self.app_lock_config.verify_attempt(&pin, now);
                if let Err(e) = super::app_lock_ui::persist_app_lock_config(&self.app_lock_config) {
                    self.cloud_backup.reveal_error = Some(e);
                }
                if outcome == crate::app_lock::VerifyOutcome::Unlocked {
                    self.cloud_backup.reveal_pin_open = false;
                    send_cmd(WorkerCmd::CloudBackupRevealKey);
                } else {
                    self.cloud_backup.reveal_error = Some("Sai mã khoá ứng dụng".into());
                }
            }
            if ui.button("Huỷ").clicked() {
                self.cloud_backup.reveal_pin_open = false;
                self.cloud_backup.reveal_pin.clear();
            }
        });
        if let Some(err) = &self.cloud_backup.reveal_error {
            ui.label(RichText::new(err).color(pal.danger).size(11.5));
        }
    }

    fn render_recovery_key_window(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let Some(key) = self.cloud_backup.recovery_key.clone() else {
            return;
        };
        let mut close = false;
        egui::Window::new("Khoá khôi phục sao lưu")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(pal.bg_elevated)
                    .inner_margin(Margin::symmetric(18.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label(
                    RichText::new(
                        "Cất khoá này ở nơi an toàn (trình quản lý mật khẩu, giấy cất kỹ). Cần nó để mở bản sao lưu trên máy khác hoặc khi cài lại Windows. Mất khoá thì không ai mở được bản sao lưu.",
                    )
                    .color(pal.text_primary),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(key.as_str())
                        .monospace()
                        .size(14.0)
                        .color(pal.primary_hover),
                );
                ui.add_space(6.0);
                if ui.button("Sao chép").clicked() {
                    ui.ctx().copy_text(key.to_string());
                }
                ui.add_space(8.0);
                ui.checkbox(
                    &mut self.cloud_backup.recovery_ack,
                    "Tôi đã cất khoá khôi phục ở nơi an toàn",
                );
                if ui
                    .add_enabled(self.cloud_backup.recovery_ack, egui::Button::new("Xong"))
                    .clicked()
                {
                    close = true;
                }
            });
        if close {
            self.cloud_backup.recovery_key = None;
            if !self.cloud_cfg.backup.enabled {
                self.cloud_cfg.backup.enabled = true;
                self.save_cloud_cfg();
            }
        }
    }

    fn render_mirror_settings(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.label(
            RichText::new("Chép tệp lên e2")
                .color(pal.text_primary)
                .size(13.5)
                .strong(),
        );
        ui.add_space(4.0);
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                let mirror = &mut self.cloud_cfg.mirror;
                let mut changed = ui
                    .checkbox(
                        &mut mirror.enabled,
                        "Tự chép tệp đính kèm lên e2 (chỉ trên máy giữ phiên Zalo)",
                    )
                    .changed();
                ui.horizontal_wrapped(|ui| {
                    changed |= ui.checkbox(&mut mirror.photos, "Ảnh").changed();
                    changed |= ui.checkbox(&mut mirror.voice, "Ghi âm").changed();
                    changed |= ui.checkbox(&mut mirror.files, "Tài liệu").changed();
                    changed |= ui.checkbox(&mut mirror.videos, "Video").changed();
                });
                changed |= ui
                    .checkbox(&mut mirror.backfill, "Chép cả tệp của tin nhắn cũ")
                    .changed();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Bỏ qua tệp lớn hơn (MB)")
                            .color(pal.text_secondary)
                            .size(12.0),
                    );
                    changed |= ui
                        .add(egui::DragValue::new(&mut mirror.max_file_mb).range(1..=2000))
                        .changed();
                });
                if changed {
                    if let Some(tx) = WORKER_TX.get() {
                        let _ = tx.send(WorkerCmd::CloudSaveConfig {
                            cfg: self.cloud_cfg.clone(),
                            secret: None,
                        });
                    }
                }
                ui.add_space(6.0);
                if let Some(st) = &self.cloud_mirror_stats {
                    ui.label(
                        RichText::new(format!(
                            "Đã chép {} · đang chờ {} · mất trên Zalo {} · lỗi {} · dung lượng {:.1} MB",
                            st.uploaded,
                            st.pending + st.queued,
                            st.gone,
                            st.failed,
                            st.stored_bytes as f64 / (1024.0 * 1024.0)
                        ))
                        .color(pal.text_secondary)
                        .size(11.8),
                    );
                }
                if let Some(msg) = &self.cloud_mirror_message {
                    ui.label(RichText::new(msg).color(pal.danger).size(11.5));
                }
                ui.horizontal(|ui| {
                    if ui.small_button("Làm mới").clicked() {
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::CloudMirrorStatus);
                        }
                    }
                    if ui.small_button("Thử lại mục lỗi").clicked() {
                        if let Some(tx) = WORKER_TX.get() {
                            let _ = tx.send(WorkerCmd::CloudMirrorRetryFailed);
                        }
                    }
                });
                ui.label(
                    RichText::new(
                        "Tệp được lưu một lần theo nội dung (SHA-256). Khi link Zalo hết hạn, ứng dụng tự lấy bản trên e2.",
                    )
                    .color(pal.text_muted)
                    .size(11.0),
                );
            });
    }
}
