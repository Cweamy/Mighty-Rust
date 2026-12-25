fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=logo.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("logo.ico")
            .set("ProductName", "Cream's Macro")
            .set("FileDescription", "Cream's Macro");
        // MSVC preserves the backslash winresource adds before apostrophes.
        let rc = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("app.rc");
        resource.write_resource_file(&rc)?;
        let text = std::fs::read_to_string(&rc)?.replace(r"Cream\'s Macro", "Cream's Macro");
        std::fs::write(&rc, text)?;
        resource
            .set_resource_file(&rc.to_string_lossy())
            .compile()?;
    }
    Ok(())
}
