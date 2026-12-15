fn main() {
    if let Err(e) = vidcut_media::verify_kernels(&mut std::io::stdout()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
