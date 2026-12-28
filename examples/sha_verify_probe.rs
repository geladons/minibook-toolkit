fn main() {
    let path = std::path::Path::new(r"C:\Users\MiniBook\Desktop\Agents_Workspace\driver-candidates\gfx6987.cab");
    match minibook_toolkit::driverfetch::sha256_file_base64(path) {
        Ok(h) => {
            println!("actual  : {h}");
            println!("expected: SfMVCjJbS4WpBkSXytvnu3uwLB5NlcftaPMhGabi0LI=");
            if h == "SfMVCjJbS4WpBkSXytvnu3uwLB5NlcftaPMhGabi0LI=" {
                println!("SHA256 MATCH — payload authentic");
            } else {
                println!("MISMATCH — do not use");
                std::process::exit(1);
            }
        }
        Err(e) => { println!("error: {e}"); std::process::exit(1); }
    }
}
