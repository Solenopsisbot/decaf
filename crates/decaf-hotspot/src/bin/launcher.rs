//! The `decaf-hotspot` command. Everything lives in the library (`src/main.rs`) so the mod can
//! embed the same launcher (`decaf_hotspot::embed`, docs/hotspot/mod-integration.md).
fn main() -> std::process::ExitCode {
    decaf_hotspot::main()
}
