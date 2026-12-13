fn main() {
    // Link flags a Node addon needs (on macOS, leaving the N-API symbols
    // to be resolved from the host process at load time).
    napi_build::setup();
}
