// Desktop entry point, used only to preview the screens on a PC.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    zenden_mobile_lib::run();
}
