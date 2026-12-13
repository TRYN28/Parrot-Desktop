fn main() {
    let png_path = std::path::Path::new("assets/parrot_logo.png");
    let ico_path = std::path::Path::new("assets/parrot.ico");

    if png_path.exists() {
        if let Ok(img) = image::open(png_path) {
            let resized = img.resize_exact(256, 256, image::imageops::FilterType::Lanczos3);
            let _ = resized.save_with_format(ico_path, image::ImageFormat::Ico);
        }
    }

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && ico_path.exists() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/parrot.ico");
        res.set("ProductName", "Parrot Browser");
        res.set("FileDescription", "Parrot Browser for Windows (Rust)");
        let _ = res.compile();
    }
}
