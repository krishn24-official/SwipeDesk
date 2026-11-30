// Embeds the app icon (assets/reel.ico) into reel.exe as resource id 1.
fn main() {
    println!("cargo:rerun-if-changed=reel.rc");
    println!("cargo:rerun-if-changed=assets/reel.ico");
    embed_resource::compile("reel.rc", embed_resource::NONE).manifest_optional().unwrap();
}
