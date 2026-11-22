fn main() {
    // The runtime package installs libbread-app.so here; this crate's examples find it there.
    println!("cargo:rustc-link-arg-examples=-Wl,--enable-new-dtags,-rpath,/opt/lib/bread-app-runtime");
}
