//! Using one Zalo account on several machines without the command line (ADR 0004): the
//! gateway card in Settings (turn on, pairing code, paired devices) and the pairing card on
//! the login screen of a second machine (scan the private network, pick, enter the code).

use super::*;
use crate::gateway::PairedDevice;
use crate::gateway_discovery::FoundGateway;

/// UI state of both cards.
#[derive(Default)]
pub(crate) struct GatewayUi {
    /// egui time of the last state request; the card reloads while it is on screen.
    requested_at: Option<f64>,
    /// egui time the pairing code was put on screen.
    pair_code_shown_at: f64,
    /// `ip:port` this process serves the gateway on.
    listening: Vec<String>,
    /// Private addresses of this machine.
    local_addrs: Vec<String>,
    devices: Vec<PairedDevice>,
    /// Gateway this data folder is paired with, when it is a client.
    client_url: Option<String>,
    /// Address chosen for the gateway to listen on.
    pick_addr: String,
    /// Pairing code on screen and its expiry (Unix seconds).
    pair_code: Option<(String, i64)>,
    notice: Option<String>,
    pub(super) is_scanning: bool,
    has_scanned: bool,
    found: Vec<FoundGateway>,
    join_url: String,
    join_code: String,
    join_profile: String,
    is_joining: bool,
    join_error: Option<String>,
}

/// Seconds between state reloads while the gateway card is on screen.
const STATE_REFRESH_SECS: f64 = 3.0;
/// Seconds a new pairing code is kept whatever a state report says: a report that was
/// already on its way when the code was created still says "no code waiting".
const CODE_SETTLE_SECS: f64 = 2.0;

fn send_cmd(cmd: WorkerCmd) {
    if let Some(tx) = WORKER_TX.get() {
        let _ = tx.send(cmd);
    }
}

fn section_title(ui: &mut egui::Ui, pal: &ThemePalette, text: &str) {
    ui.label(
        RichText::new(text)
            .color(pal.text_primary)
            .size(13.5)
            .strong(),
    );
}

fn note(ui: &mut egui::Ui, pal: &ThemePalette, text: impl Into<String>) {
    ui.label(RichText::new(text).color(pal.text_muted).size(11.4));
}

/// `12345678` as `1234 5678`, easier to read aloud.
fn spaced_code(code: &str) -> String {
    let digits: Vec<char> = code.chars().collect();
    digits
        .chunks(4)
        .map(|chunk| chunk.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

impl ZaloGuiApp {
    /// Start the gateway at launch when Settings say so.
    pub(super) fn start_saved_gateway(&self) {
        let ip = self.settings.gateway_listen_ip.trim();
        if !ip.is_empty() {
            send_cmd(WorkerCmd::GatewayStart { ip: ip.to_string() });
        }
    }

    /// Ask the worker for the gateway state now and then every [`STATE_REFRESH_SECS`]
    /// while the card is drawn, so a device that pairs shows up without reopening Settings.
    fn refresh_gateway_state(&mut self, ui: &egui::Ui) {
        let now_s = ui.input(|i| i.time);
        let is_fresh = matches!(
            self.gateway_ui.requested_at,
            Some(at) if now_s - at <= STATE_REFRESH_SECS
        );
        if !is_fresh {
            self.gateway_ui.requested_at = Some(now_s);
            send_cmd(WorkerCmd::GatewayLoadState);
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(STATE_REFRESH_SECS));
    }

    pub(super) fn on_gateway_state(
        &mut self,
        listening: Vec<String>,
        local_addrs: Vec<String>,
        devices: Vec<PairedDevice>,
        client_url: Option<String>,
        is_pairing_open: bool,
        now_s: f64,
    ) {
        let g = &mut self.gateway_ui;
        let is_code_settled = now_s - g.pair_code_shown_at > CODE_SETTLE_SECS;
        if g.pair_code.is_some() && !is_pairing_open && is_code_settled {
            g.pair_code = None;
            g.notice = Some(if devices.len() > g.devices.len() {
                "Đã ghép đôi một thiết bị mới.".to_string()
            } else {
                "Mã ghép đôi đã hết hiệu lực. Tạo mã mới nếu cần.".to_string()
            });
        }
        if g.pick_addr.is_empty() || !local_addrs.contains(&g.pick_addr) {
            let saved = self.settings.gateway_listen_ip.trim().to_string();
            g.pick_addr = if local_addrs.contains(&saved) {
                saved
            } else {
                local_addrs.first().cloned().unwrap_or_default()
            };
        }
        g.listening = listening;
        g.local_addrs = local_addrs;
        g.devices = devices;
        g.client_url = client_url;
    }

    pub(super) fn on_gateway_pair_code(&mut self, code: String, expires_at: i64, now_s: f64) {
        self.gateway_ui.pair_code = Some((code, expires_at));
        self.gateway_ui.pair_code_shown_at = now_s;
        self.gateway_ui.notice = None;
    }

    pub(super) fn on_gateway_notice(&mut self, text: String) {
        self.show_toast(text.clone());
        self.gateway_ui.notice = Some(text);
    }

    pub(super) fn on_gateway_scan_done(&mut self, found: Vec<FoundGateway>) {
        let g = &mut self.gateway_ui;
        g.is_scanning = false;
        g.has_scanned = true;
        if let Some(first) = found.first() {
            if g.join_url.trim().is_empty() || !found.iter().any(|f| f.url == g.join_url) {
                g.join_url = first.url.clone();
            }
        }
        g.found = found;
    }

    pub(super) fn on_gateway_join_done(
        &mut self,
        ctx: &egui::Context,
        result: Result<String, String>,
        is_restarting: bool,
    ) {
        self.gateway_ui.is_joining = false;
        match result {
            Ok(url) if is_restarting => {
                self.show_toast(format!("Đã ghép đôi với {url} — đang mở lại i-alo…"));
                self.allow_quit = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Ok(url) => {
                self.gateway_ui.join_error = Some(format!(
                    "Đã ghép đôi với {url}. Hãy thoát hẳn i-alo rồi mở lại để dùng tài khoản."
                ));
            }
            Err(reason) => self.gateway_ui.join_error = Some(reason),
        }
    }

    pub(super) fn on_gateway_join_profile_done(&mut self, result: Result<String, String>) {
        self.gateway_ui.is_joining = false;
        match result {
            Ok(msg) => {
                self.gateway_ui.join_code.clear();
                self.gateway_ui.join_error = None;
                self.gateway_ui.notice = Some(msg.clone());
                self.show_toast(msg);
            }
            Err(reason) => self.gateway_ui.join_error = Some(reason),
        }
    }

    /// Settings card: scan LAN machines for gateways, pair into a new window/client, or share
    /// this account on the private network.
    pub(super) fn render_gateway_settings(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        self.refresh_gateway_state(ui);
        if let Some(url) = self.gateway_ui.client_url.clone() {
            ui.add_space(6.0);
            section_title(ui, pal, "Trạng thái máy đại diện hiện tại");
            ui.add_space(6.0);
            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(14.0, 12.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.render_gateway_client_info(ui, pal, &url);
                });
        }

        ui.add_space(10.0);
        section_title(ui, pal, "Quét máy tính trong mạng LAN");
        ui.add_space(6.0);
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(14.0, 12.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let local_ips: Vec<std::net::Ipv4Addr> = self
                    .gateway_ui
                    .local_addrs
                    .iter()
                    .filter_map(|s| s.parse().ok())
                    .collect();
                let subnets = crate::gateway_discovery::subnet_labels(&local_ips);
                if subnets.is_empty() {
                    note(
                        ui,
                        pal,
                        "Chưa phát hiện dải mạng riêng (LAN / Tailscale) trên máy này.",
                    );
                } else {
                    note(
                        ui,
                        pal,
                        format!(
                            "Dải mạng cục bộ: {} (kèm Tailscale nếu có). Tự động tìm các máy khác đang mở i-alo trên cổng {}.",
                            subnets.join(", "),
                            crate::gateway::DEFAULT_GATEWAY_PORT
                        ),
                    );
                }
                ui.add_space(6.0);
                self.render_gateway_scan(ui, pal);
                if self.gateway_ui.client_url.is_none() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);
                    self.render_gateway_join_form(ui, pal);
                }
            });

        if self.gateway_ui.client_url.is_none() {
            ui.add_space(14.0);
            section_title(
                ui,
                pal,
                "Chia sẻ tài khoản này trên mạng LAN (Máy đại diện)",
            );
            ui.add_space(6.0);
            egui::Frame::none()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(14.0, 12.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.render_gateway_host(ui, pal);
                });
        }

        if let Some(text) = &self.gateway_ui.notice {
            ui.add_space(8.0);
            ui.label(RichText::new(text).color(pal.warning).size(11.8));
        }
    }

    fn render_gateway_client_info(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, url: &str) {
        ui.label(
            RichText::new(format!(
                "Máy này đang dùng tài khoản qua máy đại diện {url}."
            ))
            .color(pal.text_primary)
            .size(12.4),
        );
        note(
            ui,
            pal,
            "Đăng nhập, gọi thoại và đồng bộ từ điện thoại làm trên máy đại diện.",
        );
        ui.add_space(6.0);
        if ui.button("Bỏ ghép đôi và mở lại").clicked() {
            send_cmd(WorkerCmd::GatewayLeave);
        }
        note(ui, pal, "Lịch sử tin nhắn trên máy này vẫn được giữ.");
    }

    fn render_gateway_host(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let listening = self.gateway_ui.listening.clone();
        if listening.is_empty() {
            ui.label(
                RichText::new("Chưa bật. Máy khác chưa thể dùng tài khoản này.")
                    .color(pal.text_secondary)
                    .size(12.4),
            );
        } else {
            ui.label(
                RichText::new(format!(
                    "Đang bật: máy khác kết nối tới {}",
                    listening.join(", ")
                ))
                .color(pal.accent_online)
                .size(12.4),
            );
        }
        ui.add_space(6.0);
        if self.gateway_ui.local_addrs.is_empty() {
            note(
                ui,
                pal,
                "Không tìm thấy địa chỉ mạng riêng nào trên máy này (LAN, Tailscale).",
            );
        } else {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Địa chỉ của máy này")
                        .color(pal.text_secondary)
                        .size(12.0),
                );
                let addrs = self.gateway_ui.local_addrs.clone();
                egui::ComboBox::from_id_salt("gateway_listen_addr")
                    .selected_text(self.gateway_ui.pick_addr.clone())
                    .show_ui(ui, |ui| {
                        for addr in addrs {
                            ui.selectable_value(&mut self.gateway_ui.pick_addr, addr.clone(), addr);
                        }
                    });
                let pick = self.gateway_ui.pick_addr.clone();
                let is_on = listening.iter().any(|l| l.starts_with(&format!("{pick}:")));
                if ui.add_enabled(!is_on, egui::Button::new("Bật")).clicked() {
                    self.settings.gateway_listen_ip = pick.clone();
                    self.settings.save();
                    self.gateway_ui.notice = None;
                    send_cmd(WorkerCmd::GatewayStart { ip: pick });
                }
                if !self.settings.gateway_listen_ip.is_empty() && ui.button("Tắt").clicked() {
                    self.settings.gateway_listen_ip.clear();
                    self.settings.save();
                    self.gateway_ui.notice =
                        Some("Máy đại diện sẽ tắt từ lần mở i-alo sau.".to_string());
                }
            });
            note(
                ui,
                pal,
                "Chỉ nhận địa chỉ mạng riêng. Khi đã bật, i-alo tự bật lại mỗi lần mở.",
            );
        }
        if listening.is_empty() {
            return;
        }
        ui.add_space(8.0);
        if ui.button("Tạo mã ghép đôi").clicked() {
            send_cmd(WorkerCmd::GatewayCreatePairCode);
        }
        self.render_pair_code(ui, pal);
        ui.add_space(8.0);
        self.render_paired_devices(ui, pal);
    }

    fn render_pair_code(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let Some((code, expires_at)) = self.gateway_ui.pair_code.clone() else {
            note(
                ui,
                pal,
                "Mã dùng một lần, hết hạn sau 10 phút. Trong lúc mã còn hạn, máy thứ 2 quét mạng sẽ thấy máy này.",
            );
            return;
        };
        let left = expires_at - crate::gateway::now_secs();
        if left <= 0 {
            self.gateway_ui.pair_code = None;
            return;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(spaced_code(&code))
                .font(FontId::new(26.0, crate::gui::theme::font_family_semibold()))
                .color(pal.primary),
        );
        note(
            ui,
            pal,
            format!(
                "Hết hạn sau {} phút {:02} giây. Trên máy thứ 2: Cài đặt → Mạng LAN (hoặc màn hình đăng nhập) → Quét máy tính trong mạng LAN.",
                left / 60,
                left % 60
            ),
        );
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }

    fn render_paired_devices(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let devices = self.gateway_ui.devices.clone();
        ui.label(
            RichText::new(format!("Thiết bị đã ghép đôi ({})", devices.len()))
                .color(pal.text_primary)
                .size(12.2),
        );
        if devices.is_empty() {
            note(ui, pal, "Chưa có thiết bị nào.");
        }
        for device in devices {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} · {}", device.name, device.id))
                        .color(pal.text_secondary)
                        .size(11.8),
                );
                if ui.small_button("Thu hồi").clicked() {
                    send_cmd(WorkerCmd::GatewayRevoke { id: device.id });
                }
            });
        }
    }

    /// Login-screen card: use the account that is signed in on another machine.
    pub(super) fn render_gateway_join_on_login(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.add_space(16.0);
        egui::Frame::none()
            .fill(pal.bg_elevated)
            .rounding(Rounding::same(14.0))
            .stroke(Stroke::new(1.0_f32, pal.border))
            .inner_margin(Margin::symmetric(20.0, 16.0))
            .show(ui, |ui| {
                ui.set_width(376.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.label(
                        RichText::new("Dùng tài khoản đã đăng nhập ở máy khác")
                            .size(13.2)
                            .color(pal.text_primary)
                            .strong(),
                    );
                    ui.add_space(2.0);
                    note(
                        ui,
                        pal,
                        "Trên máy kia: Cài đặt → Mạng LAN → bật máy đại diện rồi tạo mã ghép đôi.",
                    );
                    ui.add_space(8.0);
                    self.render_gateway_scan(ui, pal);
                    ui.add_space(8.0);
                    self.render_gateway_join_form(ui, pal);
                });
            });
    }

    fn render_gateway_scan(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.horizontal(|ui| {
            let label = if self.gateway_ui.is_scanning {
                "Đang quét mạng LAN…".to_string()
            } else {
                format!("{} Quét máy tính trong mạng LAN", lucide::SEARCH)
            };
            let btn = egui::Button::new(RichText::new(label).color(pal.primary).strong())
                .fill(pal.primary.linear_multiply(0.12))
                .stroke(Stroke::new(1.0_f32, pal.primary.linear_multiply(0.45)))
                .rounding(Rounding::same(6.0));
            if ui
                .add_enabled(!self.gateway_ui.is_scanning, btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                self.gateway_ui.is_scanning = true;
                self.gateway_ui.join_error = None;
                send_cmd(WorkerCmd::GatewayScan);
            }
            if self.gateway_ui.is_scanning {
                ui.spinner();
            }
        });
        if !self.gateway_ui.has_scanned || self.gateway_ui.is_scanning {
            return;
        }
        if self.gateway_ui.found.is_empty() {
            note(
                ui,
                pal,
                "Không thấy máy tính nào đang mở i-alo trong mạng LAN. Kiểm tra hai máy cùng mạng riêng, máy kia đã bật chia sẻ ở Cài đặt → Mạng LAN và tường lửa cho phép cổng 17900; hoặc nhập địa chỉ bên dưới.",
            );
            return;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "Tìm thấy {} máy tính đang chạy i-alo trong mạng LAN:",
                self.gateway_ui.found.len()
            ))
            .color(pal.text_primary)
            .size(12.2),
        );
        for found in self.gateway_ui.found.clone() {
            let state = if found.is_pairing {
                "đang chờ ghép đôi"
            } else {
                "chưa tạo mã ghép đôi"
            };
            let host = found.url.trim_start_matches("http://");
            ui.radio_value(
                &mut self.gateway_ui.join_url,
                found.url.clone(),
                format!("{} · {host} · {state}", found.name),
            );
        }
    }

    fn render_gateway_join_form(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.label(
            RichText::new("Địa chỉ máy đại diện")
                .color(pal.text_secondary)
                .size(12.0),
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.gateway_ui.join_url)
                .hint_text("192.168.1.10 hoặc http://192.168.1.10:17900")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("Mã ghép đôi")
                .color(pal.text_secondary)
                .size(12.0),
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.gateway_ui.join_code)
                .hint_text("8 chữ số hiện trên máy kia")
                .desired_width(220.0),
        );
        let needs_profile = self.is_logged_in || self.pending_add_account_uin.is_some();
        if needs_profile {
            if self.gateway_ui.join_profile.is_empty() {
                self.gateway_ui.join_profile = "lan-client".to_string();
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("Tên hồ sơ cửa sổ mới")
                    .color(pal.text_secondary)
                    .size(12.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.gateway_ui.join_profile)
                    .hint_text("lan-client")
                    .desired_width(220.0),
            );
        }
        ui.add_space(8.0);
        let url = crate::gateway_discovery::normalize_gateway_url(&self.gateway_ui.join_url);
        let code: String = self
            .gateway_ui
            .join_code
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let is_ready = url.is_some() && !code.is_empty() && !self.gateway_ui.is_joining;
        let label = if self.gateway_ui.is_joining {
            "Đang ghép đôi…"
        } else if needs_profile {
            "Ghép đôi & mở cửa sổ mới"
        } else {
            "Ghép đôi"
        };
        if ui.add_enabled(is_ready, egui::Button::new(label)).clicked() {
            if let Some(url) = url {
                self.gateway_ui.is_joining = true;
                self.gateway_ui.join_error = None;
                if needs_profile {
                    send_cmd(WorkerCmd::GatewayJoinProfile {
                        url,
                        code,
                        profile: self.gateway_ui.join_profile.clone(),
                    });
                } else {
                    send_cmd(WorkerCmd::GatewayJoin { url, code });
                }
            }
        }
        if let Some(text) = &self.gateway_ui.join_error {
            ui.add_space(4.0);
            ui.label(RichText::new(text).color(pal.danger_text).size(11.8));
        }
    }
}
