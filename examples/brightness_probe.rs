//! One-shot brightness read-path probe: what the library actually returns.
fn main() {
    for attempt in 0..3 {
        let value = minibook_toolkit::syscontrol::read_brightness();
        println!("attempt {attempt}: read_brightness -> {value:?}");
        std::thread::sleep(std::time::Duration::from_millis(700));
    }
}
