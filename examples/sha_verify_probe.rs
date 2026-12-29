fn main() {
    let Some(path) = std::env::args_os().nth(1).map(std::path::PathBuf::from) else {
        eprintln!("usage: sha_verify_probe <path-to-gfx6987.cab>");
        std::process::exit(2);
    };
    match minibook_toolkit::driverfetch::sha256_file_base64(&path) {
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
