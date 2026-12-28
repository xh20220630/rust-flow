#![cfg_attr(target_family = "wasm", no_main)]

#[cfg(target_family = "wasm")]
mod wgpu_content;
#[cfg(target_family = "wasm")]
mod wgpu_preview;

use flow_browser_gpui::FlowStudio;
use gpui::{App, AppContext, Bounds, TaskExt, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;

fn load_fonts(system: &gpui::TextSystem) {
    use std::borrow::Cow;

    system
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/NotoSansSC-Regular.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/NotoSansArabic.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/NotoSansHebrew.ttf").as_slice()),
        ])
        .expect("Failed to load fonts");
}

fn run_app() {
    application().run(|cx: &mut App| {
        load_fonts(cx.text_system());

        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: true,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| FlowStudio::new(window, cx)),
        )
        .detach_and_log_err(cx);

        #[cfg(not(target_family = "wasm"))]
        cx.activate(true);
    });
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    run_app();
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    if wgpu_preview::requested() {
        return;
    }
    flow_web_sdk::ensure_linked();
    run_app();
}
