fn main() {
    #[cfg(target_os = "windows")]
    {
        if std::path::Path::new("assets/icon.ico").exists() {
            let mut res = winres::WindowsResource::new();
            res.set_icon("assets/icon.ico");
            res.set("ProductName", "CapCut Cutter");
            res.set("FileDescription", "Silence cutter and color matcher for CapCut drafts");
            res.set("LegalCopyright", "CapCut Cutter");
            if let Err(e) = res.compile() {
                println!("cargo:warning=Could not embed Windows icon: {e}");
            }
        }
    }
}
