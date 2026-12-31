//! Math shared by layout, rendering, themes and simulation.
//!
//! Use the host Math functions in browser builds to keep libm's tables
//! and range reduction out of the download. Native builds use the standard
//! library, including when testing all features.

#[cfg(all(target_arch = "wasm32", feature = "wasm"))]
use wasm_bindgen::prelude::*;

#[cfg(all(target_arch = "wasm32", feature = "wasm"))]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Math)]
    pub(crate) fn sin(radians: f64) -> f64;
    #[wasm_bindgen(js_namespace = Math)]
    pub(crate) fn cos(radians: f64) -> f64;
    #[wasm_bindgen(js_namespace = Math)]
    pub(crate) fn atan2(y: f64, x: f64) -> f64;
    #[wasm_bindgen(js_namespace = Math)]
    pub(crate) fn pow(base: f64, exponent: f64) -> f64;
    #[wasm_bindgen(js_namespace = Math)]
    pub(crate) fn acos(x: f64) -> f64;
    #[wasm_bindgen(js_namespace = Math)]
    pub(crate) fn exp(x: f64) -> f64;
    #[wasm_bindgen(js_namespace = Math)]
    pub(crate) fn log1p(x: f64) -> f64;
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
#[inline]
pub(crate) fn sin(radians: f64) -> f64 {
    radians.sin()
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
#[inline]
pub(crate) fn cos(radians: f64) -> f64 {
    radians.cos()
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
#[inline]
pub(crate) fn atan2(y: f64, x: f64) -> f64 {
    y.atan2(x)
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
#[inline]
pub(crate) fn pow(base: f64, exponent: f64) -> f64 {
    base.powf(exponent)
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
#[inline]
pub(crate) fn acos(x: f64) -> f64 {
    x.acos()
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
#[inline]
pub(crate) fn exp(x: f64) -> f64 {
    x.exp()
}

#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
#[inline]
pub(crate) fn log1p(x: f64) -> f64 {
    x.ln_1p()
}
