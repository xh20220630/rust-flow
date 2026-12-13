
#![cfg_attr(target_family = "wasm", no_main)]

use gpui::{
    div, prelude::*, rgb,
    App, Context, Window, WindowOptions,
};

use gpui_platform::application;

use gpui::TaskExt;

struct HelloWorld;

impl Render for HelloWorld {
    fn render(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0xf4f5f7))
            .text_color(rgb(0x18181b))
            .font_family("IBM Plex Sans")
            .text_xl()
            .child("Hello, GPUI Web!")
    }
}

#[cfg(target_family = "wasm")]
fn load_fonts(cx: &App) {
    use std::borrow::Cow;

    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(
                include_bytes!(
                    "../assets/fonts/IBMPlexSans-Regular.ttf"
                ).as_slice()
            ),
        ])
        .expect("Failed to load fonts");
}

fn run_app() {
    application().run(|cx: &mut App| {

        #[cfg(target_family = "wasm")]
        load_fonts(cx);

        cx.open_window(
            WindowOptions::default(),
            |_, cx| cx.new(|_| HelloWorld),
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
    run_app();
}
