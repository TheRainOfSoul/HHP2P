// Без консольного окна в release на Windows
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    hhp2p_app_lib::run()
}
