// quick timing measurement
fn main() {
    use std::time::Instant;
    for round in 0..3 {
        let t = Instant::now();
        let radios = power_mode::syscontrol::enumerate_radios();
        let enum_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let b = power_mode::syscontrol::read_brightness();
        let br_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let v = power_mode::syscontrol::read_volume();
        let vol_ms = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "round {round}: enum {:.1}ms ({} radios) brightness {:.1}ms ({:?}) volume {:.1}ms ({:?})",
            enum_ms,
            radios.map(|r| r.len()).unwrap_or(0),
            br_ms, b, vol_ms, v
        );
    }
}
