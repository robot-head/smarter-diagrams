//! Trigonometry shared by angled planes, zone contours and labels.
//!
//! Use the host Math functions in browser builds to keep libm's large
//! range reduction out of the download. Native builds use the standard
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
