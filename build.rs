fn main() {
    println!(
        "cargo:rustc-env=DM_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
}
