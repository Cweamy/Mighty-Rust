fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=logo.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("logo.ico")
            .set("ProductName", "Mighty Rust")
            .set("FileDescription", "Mighty Rust")
            .compile()?;
    }
    Ok(())
}
