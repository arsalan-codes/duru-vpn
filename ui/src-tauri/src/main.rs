#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Duru VPN desktop entry point.
//!
//! All backend logic (and the Android in-process engine) lives in the library
//! so the same crate can be built as an Android native library.

fn main() {
    duru_vpn_ui_lib::run()
}
