fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=logo.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("logo.ico")
            .set("ProductName", "Cream's Macro")
            .set("FileDescription", "Cream's Macro")
            .compile()?;
    }
    Ok(())
}
