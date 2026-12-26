fn main() {
    println!("cargo:rerun-if-changed=../ooz/kraken_core.cpp");
    println!("cargo:rerun-if-changed=../ooz/stubs.cpp");
    println!("cargo:rerun-if-changed=../ooz/stdafx.h");

    // Note: kraken_core.cpp MUST be compiled with -O0 (matches ooz/build.sh);
    // higher optimization levels cause silent decompression corruption.
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .opt_level(0)
        .flag("-fno-strict-aliasing")
        .flag("-fsigned-char")
        .flag("-w")
        .include("../ooz")
        .file("../ooz/kraken_core.cpp")
        .file("../ooz/stubs.cpp")
        .compile("ooz");
}
