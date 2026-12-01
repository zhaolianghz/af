#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::Utc;

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--tick") => {
            let dir = af_desktop_lib::store::home().expect("无法定位目录");
            let msg = af_desktop_lib::store::Store::open(&dir)
                .and_then(|mut s| s.tick(Utc::now()))
                .expect("执行盘后检查失败");
            println!("{msg}");
        }
        Some("--state") => {
            let dir = af_desktop_lib::store::home().expect("无法定位目录");
            let view = af_desktop_lib::store::Store::open(&dir)
                .and_then(|s| s.view())
                .expect("读取状态失败");
            println!("{view}");
        }
        _ => af_desktop_lib::run(),
    }
}
