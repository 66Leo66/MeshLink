fn main() {
    println!("cargo:rerun-if-changed=../../assets/meshlink.exe.manifest");
    println!("cargo:rerun-if-changed=../../assets/meshlink.ico");

    #[cfg(target_os = "windows")]
    {
        let manifest_path = std::path::PathBuf::from("../../assets/meshlink.exe.manifest");
        let icon_path = std::path::PathBuf::from("../../assets/meshlink.ico");
        let wintun_path = std::path::PathBuf::from("../../.deps/wintun/amd64/wintun.dll");

        println!("cargo:rerun-if-changed={}", wintun_path.display());
        if !wintun_path.exists() {
            panic!(
                "Missing {}. Run scripts/setup-deps.ps1 before building MeshLink for Windows.",
                wintun_path.display()
            );
        }

        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon_path.to_str().expect("icon path utf8"));
        res.set_manifest_file(manifest_path.to_str().expect("manifest path utf8"));
        res.set("ProductName", "MeshLink");
        res.set(
            "FileDescription",
            "MeshLink - Simple Mesh Networking for Gaming",
        );
        res.set("CompanyName", "MeshLink");
        res.set("LegalCopyright", "LGPL-3.0-or-later");
        // 仅正式客户端需要 UAC；离屏测试不创建虚拟网卡。
        res.compile_for("meshlink")
            .expect("failed to compile Windows resources");
    }
}
