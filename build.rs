#[cfg(windows)]
fn main() {
    let mut resource = winres::WindowsResource::new();
    resource.set_icon("assets/ramster.ico");
    resource.compile().expect("cannot embed Windows icon");
}

#[cfg(not(windows))]
fn main() {}
