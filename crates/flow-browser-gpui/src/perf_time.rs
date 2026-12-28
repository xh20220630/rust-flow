//! 跨原生与 WASM 的毫秒时钟。
//!
//! `std::time::Instant` 在 `wasm32-unknown-unknown` 上会直接 panic（time not
//! implemented），性能指标必须使用浏览器提供的 `Date.now()`。原生端使用
//! 系统时钟即可满足 HUD 的毫秒级计时。

#[inline]
pub fn now_ms() -> f64 {
    #[cfg(target_family = "wasm")]
    {
        web_sys::window()
            .and_then(|window| window.performance())
            .map(|performance| performance.now())
            .unwrap_or_else(js_sys::Date::now)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs_f64() * 1000.0)
            .unwrap_or(0.0)
    }
}
