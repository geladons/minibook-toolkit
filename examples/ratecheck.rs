fn main() {
    match minibook_toolkit::displayctl::current_mode() {
        Ok(m) => {
            println!("current: {}x{} @ {} Hz", m.width, m.height, m.hz);
            let rates = minibook_toolkit::displayctl::enumerate_rates(m.width, m.height);
            println!("rates at {}x{}: {:?}", m.width, m.height, rates);
        }
        Err(e) => println!("current mode error: {e}"),
    }
}
