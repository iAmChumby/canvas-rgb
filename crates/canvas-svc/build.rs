//! What Windows shows in canvas-rgb-svc.exe's file properties (#1110). The version comes from
//! the package.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    tauri_winres::WindowsResource::new()
        .set("ProductName", "canvas-rgb")
        .set("FileDescription", "canvas-rgb fan and lighting service")
        .compile()
        .expect("embed the name and version in the program");
}
