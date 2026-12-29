fn main() {
    // macOS reads the identifier and the permission text from a section embedded in the binary.
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{dir}/Info.plist");
    println!("cargo:rerun-if-changed=Info.plist");
}
