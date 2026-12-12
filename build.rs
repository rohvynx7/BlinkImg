fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("ProductName", "BlinkImg")
        .set("FileDescription", "BlinkImg");
    res.compile().expect("could not embed resources");
}
