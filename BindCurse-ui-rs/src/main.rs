#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use gpui::{
    div, prelude::*, px, rgb, size, App, Application, Bounds, Context, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};

const WINDOW_TITLE: &str = "Bind Curse";

struct HelloWorldView {
    control_port: SharedString,
    pid: u32,
}

impl Render for HelloWorldView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .justify_center()
            .items_center()
            .gap_3()
            .bg(rgb(0x111318))
            .text_color(rgb(0xe6edf3))
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("Hello World — Bind Curse (GPUI)"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x8b949e))
                    .child(format!(
                        "IPC port: {}  |  Rust UI PID: {}",
                        self.control_port, self.pid
                    )),
            )
    }
}

fn main() {
    let control_port: SharedString = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "sin puerto (standalone)".to_string())
        .into();
    let pid = std::process::id();

    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(520.0), px(320.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(WINDOW_TITLE.into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        cx.open_window(options, |_, cx| {
            cx.new(|_| HelloWorldView {
                control_port: control_port.clone(),
                pid,
            })
        })
        .expect("Failed to open BindCurse GPUI window");

        cx.activate(true);
    });
}
