fn main() {
    if let Err(e) = vidcut_media::verify_kernels() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
