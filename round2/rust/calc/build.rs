//! Shrinks the wasm stack from 1 MiB to 32 KiB. Every call pays to allocate the contract's memory,
//! and this takes it from 17 pages to 1. The stack sits below the data, so an overflow still traps.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("wasm") {
        println!("cargo:rustc-cdylib-link-arg=-zstack-size=32768");
    }
}
