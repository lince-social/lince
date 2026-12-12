// OCCT 7.8/7.9, Linux shared libraries. STEP moved to TKDESTEP in 7.8.
fn main() {
    println!("cargo:rerun-if-changed=src/driver.cpp");
    println!("cargo:rerun-if-env-changed=OCCT_INCLUDE_DIR");
    println!("cargo:rerun-if-env-changed=OCCT_LIB_DIR");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .include(
            std::env::var_os("OCCT_INCLUDE_DIR")
                .unwrap_or_else(|| "/usr/include/opencascade".into()),
        )
        .file("src/driver.cpp")
        .compile("occt_probe");
    if let Ok(dir) = std::env::var("OCCT_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
    }
    for lib in [
        "TKDESTEP",
        "TKXSBase",
        "TKHLR",
        "TKOffset",
        "TKFillet",
        "TKShHealing",
        "TKBool",
        "TKBO",
        "TKPrim",
        "TKTopAlgo",
        "TKGeomAlgo",
        "TKBRep",
        "TKGeomBase",
        "TKG3d",
        "TKG2d",
        "TKMath",
        "TKernel",
    ] {
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
}
