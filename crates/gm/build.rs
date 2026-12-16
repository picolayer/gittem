fn main() {
    // Re-embed the web GUI whenever it is rebuilt.
    println!("cargo:rerun-if-changed=../../web/dist");
}
