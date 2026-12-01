fn main() {
    if let Err(e) = vidcut_av::verify_kernels() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
