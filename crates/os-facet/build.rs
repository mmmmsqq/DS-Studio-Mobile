// Compiles the Facet engine (src/facet/, WTdusk's AGPL-3.0 C++ headers — standard C++ only) behind the C ABI of
// src/facet_c.h.

fn main() {
    println!("cargo:rerun-if-changed=src/facet_c.cpp");
    println!("cargo:rerun-if-changed=src/facet_c.h");
    println!("cargo:rerun-if-changed=src/facet");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .file("src/facet_c.cpp")
        .include("src")
        // Facet's headers use `size_t` without including <cstddef> (JUCE included it for them).
        .flag("-include")
        .flag("cstddef")
        .opt_level(2)
        .compile("facet_c");
}
