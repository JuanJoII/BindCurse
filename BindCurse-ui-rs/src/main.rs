#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod bg_field;
mod ipc;
mod palette;

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::theme::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use bg_field::{FIELD_HEIGHT, FIELD_WIDTH, FieldShape, ReactiveFieldRenderer};
use ipc::{DaemonStatus, DeviceInfo, IpcBridge, format_bytes};

const WINDOW_TITLE: &str = "Bind Curse";

fn build_ip_labels(local_ips: &[(String, String)], fallback_ip: &str) -> Vec<SharedString> {
    if local_ips.is_empty() {
        vec![format!("{}  [Principal]", fallback_ip).into()]
    } else {
        local_ips
            .iter()
            .map(|(label, ip)| format!("{}  [{}]", ip, label).into())
            .collect()
    }
}

fn find_ip_index(local_ips: &[(String, String)], selected_ip: &str) -> Option<IndexPath> {
    let idx = local_ips
        .iter()
        .position(|(_, ip)| ip == selected_ip)
        .unwrap_or(0);
    Some(IndexPath::new(idx))
}

fn format_vu_db(level: f64) -> String {
    if level > 1e-4 {
        let db = 20.0 * level.log10();
        format!("{:.1} dB ({:.0}%)", db, (level * 100.0).min(100.0))
    } else {
        "-inf dB".to_string()
    }
}

fn now_unix_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn section_title(label: &'static str, cx: &App) -> impl IntoElement {
    h_flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(4.0))
                .h(px(18.0))
                .rounded(px(2.0))
                .bg(cx.theme().warning),
        )
        .child(
            div()
                .font_family(palette::FONT_DISPLAY)
                .text_size(palette::SIZE_SECTION_TITLE)
                .line_height(px(22.0))
                .text_color(cx.theme().primary)
                .child(label),
        )
}

fn card_surface(cx: &App) -> StyleRefinement {
    let mut style = StyleRefinement::default();
    style.background = Some(cx.theme().group_box.opacity(0.76).into());
    style
}

struct ReactiveBgView {
    renderer: ReactiveFieldRenderer,
    image: Arc<RenderImage>,
    prev_image: Option<Arc<RenderImage>>,
}

impl ReactiveBgView {
    fn new(shape: FieldShape, window: &Window) -> Self {
        let renderer = ReactiveFieldRenderer::new(shape);
        let vp = window.viewport_size();
        let aspect = if f32::from(vp.height) > 1.0 {
            f32::from(vp.width) / f32::from(vp.height)
        } else {
            900.0 / 680.0
        };
        let image = renderer.render_frame(aspect);
        Self {
            renderer,
            image,
            prev_image: None,
        }
    }

    fn tick(
        &mut self,
        dt: f32,
        mic_level: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let active = self.renderer.step(dt, mic_level);
        let vp = window.viewport_size();
        let aspect = if f32::from(vp.height) > 1.0 {
            f32::from(vp.width) / f32::from(vp.height)
        } else {
            900.0 / 680.0
        };
        let next_img = self.renderer.render_frame(aspect);
        if let Some(old_img) = self.prev_image.take() {
            let _ = window.drop_image(old_img);
        }
        let replaced = std::mem::replace(&mut self.image, next_img);
        self.prev_image = Some(replaced);
        cx.notify();
        active
    }
}

impl Render for ReactiveBgView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // Overscan by >1 full source texel on all 4 sides and clip to the
        // viewport so GPUI's padding=0 DirectX sprite atlas never bleeds
        // neighboring tiles into the visible window borders.
        let vp = window.viewport_size();
        let ox = (f32::from(vp.width) / (FIELD_WIDTH as f32 - 2.0)).ceil().max(12.0) + 2.0;
        let oy = (f32::from(vp.height) / (FIELD_HEIGHT as f32 - 2.0)).ceil().max(12.0) + 2.0;

        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left(px(-ox))
                    .right(px(-ox))
                    .top(px(-oy))
                    .bottom(px(-oy))
                    .child(
                        img(self.image.clone())
                            .size_full()
                            .object_fit(ObjectFit::Fill),
                    ),
            )
    }
}

struct BindCurseView {
    bridge: IpcBridge,
    status: DaemonStatus,
    last_version: u64,
    last_local_ips: Vec<(String, String)>,
    copy_notice: Option<SharedString>,
    ip_select: Entity<SelectState<SearchableVec<SharedString>>>,
    mic_gain_slider: Entity<SliderState>,
    monitor_vol_slider: Entity<SliderState>,
    bg_view: Entity<ReactiveBgView>,
    _subscriptions: Vec<Subscription>,
}

impl BindCurseView {
    fn new(control_port: u16, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (bridge, initial) = IpcBridge::start(control_port);
        let initial_version = bridge.version();

        let ip_items = build_ip_labels(&initial.local_ips, &initial.ip);
        let ip_idx = find_ip_index(&initial.local_ips, &initial.ip);
        let ip_select = cx.new(|cx| {
            SelectState::new(SearchableVec::new(ip_items), ip_idx, window, cx)
        });

        let mic_gain_pct = (initial.mic_gain * 100.0).clamp(0.0, 250.0);
        let monitor_vol_pct = (initial.monitor_volume * 100.0).clamp(0.0, 200.0);

        let mic_gain_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(250.0)
                .step(1.0)
                .default_value(mic_gain_pct)
        });
        let monitor_vol_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(200.0)
                .step(1.0)
                .default_value(monitor_vol_pct)
        });

        let mut subscriptions = Vec::new();

        subscriptions.push(cx.subscribe(
            &ip_select,
            |this, _state, event: &SelectEvent<SearchableVec<SharedString>>, cx| {
                let SelectEvent::Confirm(Some(label)) = event else {
                    return;
                };
                if let Some(ip) = label.split_whitespace().next() {
                    let ip_str = ip.to_string();
                    this.status.ip = ip_str.clone();
                    this.copy_notice = None;
                    this.bridge.mutate_optimistic(|s| s.ip = ip_str.clone());
                    this.bridge.send_async(format!("SET_IP|{}", ip_str));
                    cx.notify();
                }
            },
        ));

        subscriptions.push(cx.subscribe(
            &mic_gain_slider,
            |this, _slider, event: &SliderEvent, cx| {
                let (SliderEvent::Change(val) | SliderEvent::Release(val)) = event;
                let pct = val.end();
                let gain = pct / 100.0;
                this.status.mic_gain = gain;
                this.bridge.mutate_optimistic(|s| s.mic_gain = gain);
                this.bridge.send_async(format!("SET_GAIN|{:.1}", pct));
                cx.notify();
            },
        ));

        subscriptions.push(cx.subscribe(
            &monitor_vol_slider,
            |this, _slider, event: &SliderEvent, cx| {
                let (SliderEvent::Change(val) | SliderEvent::Release(val)) = event;
                let pct = val.end();
                let vol = pct / 100.0;
                this.status.monitor_volume = vol;
                this.bridge.mutate_optimistic(|s| s.monitor_volume = vol);
                this.bridge.send_async(format!("SET_MONITOR_VOL|{:.1}", pct));
                cx.notify();
            },
        ));

        let last_local_ips = initial.local_ips.clone();
        let bg_view = cx.new(|_| ReactiveBgView::new(FieldShape::Horizon, window));
        let bg_view_for_loop = bg_view.clone();

        // Adaptive IPC sync + isolated reactive background entity loop:
        // Only notifies BindCurseView when IPC status changes; only notifies
        // ReactiveBgView on animation ticks (~30 FPS active audio, ~15 FPS calm breathing).
        cx.spawn_in(window, async move |weak_view, cx| {
            let mut last_tick = Instant::now();
            let mut next_delay = Duration::from_millis(66);

            loop {
                cx.background_executor().timer(next_delay).await;
                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f32();
                last_tick = now;

                let step_result = cx.update(|window, cx| {
                    let Some(view) = weak_view.upgrade() else {
                        return (false, false);
                    };
                    let mut should_quit = false;
                    let mut mic_level = 0.0f32;

                    view.update(cx, |this, cx| {
                        if this.bridge.should_close() {
                            should_quit = true;
                            return;
                        }
                        let ver = this.bridge.version();
                        if ver != this.last_version {
                            this.last_version = ver;
                            let next = this.bridge.snapshot();
                            if next.should_close {
                                should_quit = true;
                                return;
                            }
                            this.apply_remote_status(next, window, cx);
                        }

                        mic_level = if this.status.mic_muted {
                            0.0
                        } else {
                            this.status
                                .current_peak
                                .max(this.status.current_rms * 1.45)
                                .min(1.0) as f32
                        };
                    });

                    if should_quit {
                        cx.quit();
                        return (false, false);
                    }

                    let audio_active = bg_view_for_loop
                        .update(cx, |bg, cx| bg.tick(dt, mic_level, window, cx));

                    (true, audio_active)
                });

                match step_result {
                    Ok((true, active)) => {
                        next_delay = if active {
                            Duration::from_millis(33)
                        } else {
                            Duration::from_millis(66)
                        };
                    }
                    _ => break,
                }
            }
        })
        .detach();

        Self {
            bridge,
            status: initial,
            last_version: initial_version,
            last_local_ips,
            copy_notice: None,
            ip_select,
            mic_gain_slider,
            monitor_vol_slider,
            bg_view,
            _subscriptions: subscriptions,
        }
    }

    fn apply_remote_status(
        &mut self,
        next: DaemonStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if next.local_ips != self.last_local_ips {
            self.last_local_ips = next.local_ips.clone();
            let labels = build_ip_labels(&next.local_ips, &next.ip);
            let idx = find_ip_index(&next.local_ips, &next.ip);
            self.ip_select.update(cx, |sel, cx| {
                sel.set_items(SearchableVec::new(labels), window, cx);
                sel.set_selected_index(idx, window, cx);
            });
        }

        let gain_pct = (next.mic_gain * 100.0).clamp(0.0, 250.0);
        if (self.mic_gain_slider.read(cx).value().end() - gain_pct).abs() > 1.5 {
            self.mic_gain_slider.update(cx, |s, cx| {
                s.set_value(gain_pct, window, cx);
            });
        }

        let mon_pct = (next.monitor_volume * 100.0).clamp(0.0, 200.0);
        if (self.monitor_vol_slider.read(cx).value().end() - mon_pct).abs() > 1.5 {
            self.monitor_vol_slider.update(cx, |s, cx| {
                s.set_value(mon_pct, window, cx);
            });
        }

        self.status = next;
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .px_1()
            .pb_1()
            .child(
                h_flex()
                    .items_baseline()
                    .gap_3()
                    .child(
                        div()
                            .font_family(palette::FONT_DISPLAY)
                            .text_size(palette::SIZE_APP_TITLE)
                            .line_height(px(32.0))
                            .text_color(cx.theme().primary)
                            .child("BIND CURSE"),
                    )
                    .child(
                        div()
                            .text_size(palette::SIZE_CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child("MICRÓFONO VIRTUAL UDP"),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("btn-hide-bg")
                            .small()
                            .label("Minimizar a 2do Plano")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bridge.send_sync_and_stop("HIDE_BG");
                                cx.quit();
                            })),
                    )
                    .child(
                        Button::new("btn-quit")
                            .small()
                            .danger()
                            .label("Apagar y Salir")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bridge.send_sync_and_stop("STOP");
                                cx.quit();
                            })),
                    ),
            )
    }

    fn render_connection_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let copy_notice = self.copy_notice.clone();

        GroupBox::new()
            .id("connection-group")
            .outline()
            .content_style(card_surface(cx))
            .title(section_title(
                "CONEXIÓN PARA DISPOSITIVO MÓVIL (TRANSMISOR UDP)",
                cx,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap_4()
                            .child(
                                h_flex()
                                    .items_baseline()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_family(palette::FONT_DISPLAY)
                                            .text_size(palette::SIZE_SUBTITLE)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("IP"),
                                    )
                                    .child(
                                        div()
                                            .font_family(palette::FONT_DISPLAY)
                                            .text_size(palette::SIZE_HERO)
                                            .line_height(px(28.0))
                                            .text_color(cx.theme().warning)
                                            .child(self.status.ip.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(palette::SIZE_SUBTITLE)
                                    .text_color(cx.theme().border)
                                    .child("|"),
                            )
                            .child(
                                h_flex()
                                    .items_baseline()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_family(palette::FONT_DISPLAY)
                                            .text_size(palette::SIZE_SUBTITLE)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("PUERTO UDP"),
                                    )
                                    .child(
                                        div()
                                            .font_family(palette::FONT_DISPLAY)
                                            .text_size(palette::SIZE_HERO)
                                            .line_height(px(28.0))
                                            .text_color(cx.theme().warning)
                                            .child(self.status.udp_port.to_string()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(palette::SIZE_CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child("Formato requerido: PCM 16-bit (s16le)  •  48000 Hz  •  Mono (1 canal)  •  Socket UDP"),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(palette::FONT_DISPLAY)
                                    .text_size(palette::SIZE_SUBTITLE)
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Interfaz de red:"),
                            )
                            .child(
                                div().w(px(260.0)).child(
                                    Select::new(&self.ip_select)
                                        .small()
                                        .placeholder("Seleccionar IP"),
                                ),
                            )
                            .child(
                                Button::new("btn-copy-addr")
                                    .small()
                                    .primary()
                                    .label("Copiar IP:Puerto")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let target = format!(
                                            "{}:{}",
                                            this.status.ip, this.status.udp_port
                                        );
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            target.clone(),
                                        ));
                                        this.copy_notice =
                                            Some(format!("Copiado: {}", target).into());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("btn-refresh-ips")
                                    .small()
                                    .label("Actualizar IPs")
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.bridge.send_async("REFRESH_IPS");
                                    })),
                            )
                            .when_some(copy_notice, |el, msg| {
                                el.child(
                                    div()
                                        .text_size(palette::SIZE_CAPTION)
                                        .text_color(cx.theme().warning)
                                        .child(msg),
                                )
                            }),
                    ),
            )
    }

    fn render_audio_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mic_tag = if self.status.virtual_mic_ready {
            Tag::success()
                .small()
                .child(format!("ACTIVO — {}", self.status.device_label))
        } else {
            Tag::danger()
                .small()
                .child(format!("ERROR — {}", self.status.status_message))
        };

        let display_level = self
            .status
            .current_peak
            .max(self.status.current_rms * 1.4)
            .min(1.0);
        let vu_pct = (display_level * 100.0) as f32;
        let vu_label = format_vu_db(display_level);

        let mic_gain_pct = (self.status.mic_gain * 100.0).round() as i32;
        let monitor_vol_pct = (self.status.monitor_volume * 100.0).round() as i32;

        GroupBox::new()
            .id("audio-group")
            .outline()
            .content_style(card_surface(cx))
            .title(section_title(
                "MICRÓFONO VIRTUAL Y MONITOREO DE AUDIO",
                cx,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_family(palette::FONT_DISPLAY)
                                            .text_size(palette::SIZE_SUBTITLE)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Estado del Micrófono:"),
                                    )
                                    .child(mic_tag),
                            )
                            .child(
                                div()
                                    .text_size(palette::SIZE_CAPTION)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Backend: {}", self.status.backend_name)),
                            ),
                    )
                    .child(Separator::horizontal())
                    .child(
                        h_flex()
                            .items_center()
                            .gap_4()
                            .child({
                                let can_monitor = self.status.active_devices > 0
                                    || self
                                        .status
                                        .devices
                                        .iter()
                                        .any(|d| d.active && !d.blocked);
                                Checkbox::new("chk-monitor")
                                    .label("Escuchar micrófono por el output del sistema (Monitor)")
                                    .checked(can_monitor && self.status.monitor_enabled)
                                    .disabled(!can_monitor)
                                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                        let active = this.status.active_devices > 0
                                            || this
                                                .status
                                                .devices
                                                .iter()
                                                .any(|d| d.active && !d.blocked);
                                        if !active {
                                            return;
                                        }
                                        let v = *checked;
                                        this.status.monitor_enabled = v;
                                        this.bridge.mutate_optimistic(|s| s.monitor_enabled = v);
                                        this.bridge.send_async(format!(
                                            "SET_MONITOR|{}",
                                            if v { 1 } else { 0 }
                                        ));
                                        cx.notify();
                                    }))
                            })
                            .child(
                                Checkbox::new("chk-mute")
                                    .label("Silenciar micrófono virtual (Mute)")
                                    .checked(self.status.mic_muted)
                                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                        let v = *checked;
                                        this.status.mic_muted = v;
                                        this.bridge.mutate_optimistic(|s| s.mic_muted = v);
                                        this.bridge.send_async(format!(
                                            "SET_MUTE|{}",
                                            if v { 1 } else { 0 }
                                        ));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Checkbox::new("chk-keep-bg")
                            .label("Mantener activo en segundo plano al cerrar la ventana (ahorro de GPU/CPU)")
                            .checked(self.status.keep_in_background)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                let v = *checked;
                                this.status.keep_in_background = v;
                                this.bridge
                                    .mutate_optimistic(|s| s.keep_in_background = v);
                                this.bridge.send_async(format!(
                                    "SET_KEEP_BG|{}",
                                    if v { 1 } else { 0 }
                                ));
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_4()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_1()
                                    .child(
                                        h_flex()
                                            .items_baseline()
                                            .gap_1()
                                            .w(px(140.0))
                                            .child(
                                                div()
                                                    .font_family(palette::FONT_DISPLAY)
                                                    .text_size(palette::SIZE_SUBTITLE)
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("Ganancia Mic:"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(palette::SIZE_BODY)
                                                    .text_color(cx.theme().warning)
                                                    .child(format!("{}%", mic_gain_pct)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Slider::new(&self.mic_gain_slider)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_1()
                                    .child(
                                        h_flex()
                                            .items_baseline()
                                            .gap_1()
                                            .w(px(150.0))
                                            .child(
                                                div()
                                                    .font_family(palette::FONT_DISPLAY)
                                                    .text_size(palette::SIZE_SUBTITLE)
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("Vol. Monitor:"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(palette::SIZE_BODY)
                                                    .text_color(cx.theme().warning)
                                                    .child(format!("{}%", monitor_vol_pct)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(Slider::new(&self.monitor_vol_slider)),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(palette::FONT_DISPLAY)
                                    .text_size(palette::SIZE_SUBTITLE)
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Nivel de Entrada:"),
                            )
                            .child(
                                div().flex_1().child(
                                    Progress::new("vu-progress").value(vu_pct),
                                ),
                            )
                            .child(
                                div()
                                    .text_size(palette::SIZE_CAPTION)
                                    .w(px(110.0))
                                    .text_color(cx.theme().primary)
                                    .child(vu_label),
                            )
                            .child(
                                Button::new("btn-test-tone")
                                    .small()
                                    .label("Probar Tono UDP")
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.bridge.send_async("TEST_TONE");
                                    })),
                            )
                            .child(
                                Button::new("btn-recreate-mic")
                                    .small()
                                    .label("Reiniciar Mic")
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.bridge.send_async("RECREATE_MIC");
                                    })),
                            ),
                    ),
            )
    }

    fn render_device_row(
        &self,
        dev: &DeviceInfo,
        idx: usize,
        now: f64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let display_name = if !dev.display_name.is_empty() {
            dev.display_name.clone()
        } else if !dev.address.is_empty() {
            dev.address.clone()
        } else {
            dev.ip.clone()
        };

        let status_tag = if dev.blocked {
            Tag::danger().small().child("BLOQUEADO")
        } else if dev.state == "DESCONECTADO" {
            Tag::secondary().small().child("DESCONECTADO")
        } else if dev.active && dev.packets > 0 {
            Tag::success().small().child("TRANSMITIENDO")
        } else if dev.active {
            Tag::info().small().child("ENLAZADO")
        } else {
            Tag::secondary().small().child("INACTIVO")
        };

        let peak_pct = (dev.peak_level.clamp(0.0, 1.0) * 100.0) as f32;
        let rate = format!("{:.0} kbps ({:.0} pkt/s)", dev.kbps, dev.pps);
        let loss = if dev.lost > 0 {
            format!(", {} perd", dev.lost)
        } else {
            String::new()
        };
        let traffic = format!("{} ({} pkts{})", format_bytes(dev.bytes), dev.packets, loss);
        let ago = format!("hace {:.1}s", (now - dev.last_seen).max(0.0));
        let ip_for_btn = dev.ip.clone();
        let btn_label = if dev.blocked { "Permitir" } else { "Bloquear" };

        h_flex()
            .id(("dev-row", idx))
            .items_center()
            .gap_2()
            .py_1()
            .px_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_size(palette::SIZE_CAPTION)
            .child(div().w(px(160.0)).truncate().child(display_name))
            .child(div().w(px(110.0)).child(status_tag))
            .child(
                h_flex()
                    .w(px(110.0))
                    .items_center()
                    .gap_1()
                    .child(
                        div().flex_1().child(
                            Progress::new(("dev-vu", idx))
                                .value(peak_pct)
                                .small(),
                        ),
                    )
                    .child(div().w(px(30.0)).child(format!("{:.0}%", peak_pct))),
            )
            .child(div().w(px(130.0)).truncate().child(rate))
            .child(div().flex_1().truncate().child(traffic))
            .child(div().w(px(72.0)).child(ago))
            .child(
                Button::new(("dev-block-btn", idx))
                    .xsmall()
                    .label(btn_label)
                    .on_click(cx.listener(move |this, _, _, _| {
                        this.bridge
                            .send_async(format!("TOGGLE_BLOCK|{}", ip_for_btn));
                    })),
            )
    }

    fn render_devices_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_unix_secs();
        let traffic_summary = format!(
            "Total: {} paquetes ({})",
            self.status.total_packets,
            format_bytes(self.status.total_bytes)
        );

        let mut rows_container = v_flex().w_full();
        if self.status.devices.is_empty() {
            rows_container = rows_container.child(
                div()
                    .py_4()
                    .px_2()
                    .text_size(palette::SIZE_CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "Esperando paquetes UDP en puerto {}...",
                        self.status.udp_port
                    )),
            );
        } else {
            for (idx, dev) in self.status.devices.iter().enumerate() {
                rows_container =
                    rows_container.child(self.render_device_row(dev, idx, now, cx));
            }
        }

        GroupBox::new()
            .id("devices-group")
            .outline()
            .content_style(card_surface(cx))
            .title(section_title(
                "DISPOSITIVOS CONECTADOS (CLIENTES UDP)",
                cx,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(palette::SIZE_CAPTION)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(traffic_summary),
                            )
                            .child(
                                Button::new("btn-clear-inactive")
                                    .small()
                                    .label("Limpiar Inactivos")
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.bridge.send_async("CLEAR_INACTIVE");
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .px_2()
                            .bg(cx.theme().secondary)
                            .rounded(px(4.0))
                            .font_family(palette::FONT_DISPLAY)
                            .text_size(palette::SIZE_SUBTITLE)
                            .text_color(cx.theme().primary)
                            .child(div().w(px(160.0)).child("Dispositivo"))
                            .child(div().w(px(110.0)).child("Estado"))
                            .child(div().w(px(110.0)).child("Nivel"))
                            .child(div().w(px(130.0)).child("Velocidad"))
                            .child(div().flex_1().child("Datos Recibidos"))
                            .child(div().w(px(72.0)).child("Señal"))
                            .child(div().w(px(64.0)).child("Acción")),
                    )
                    .child(rows_container),
            )
    }
}

impl Render for BindCurseView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .bg(rgb(palette::BACKDROP_HEX))
            .font_family(palette::FONT_BODY)
            .text_size(palette::SIZE_BODY)
            .text_color(cx.theme().foreground)
            .child(self.bg_view.clone())
            .child(
                v_flex()
                    .relative()
                    .size_full()
                    .p_3()
                    .gap_3()
                    .overflow_y_scrollbar()
                    .child(self.render_header(cx))
                    .child(self.render_connection_section(cx))
                    .child(self.render_audio_section(cx))
                    .child(self.render_devices_section(cx)),
            )
    }
}

fn main() {
    let control_port: u16 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5006);

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            palette::register_fonts(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            palette::apply_bindcurse_theme(cx);

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(900.0), px(680.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(WINDOW_TITLE.into()),
                    ..Default::default()
                }),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| BindCurseView::new(control_port, window, cx))
            })
            .detach_and_log_err(cx);

            cx.activate(true);
        });
}
