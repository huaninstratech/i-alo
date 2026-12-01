//! Settings tab "Lưu trữ đám mây": IDrive e2 connection settings and the connection probe.

use super::*;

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
