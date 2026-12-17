#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Torbor desktop entry point.
//!
//! All backend logic (and the Android in-process engine) lives in the library
//! so the same crate can be built as an Android native library.

fn main() {
    torbor_ui_lib::run()
}
