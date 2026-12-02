// Embeds the app icon (assets/swipedesk.ico) into swipedesk.exe as resource id 1.
fn main() {
    println!("cargo:rerun-if-changed=swipedesk.rc");
    println!("cargo:rerun-if-changed=assets/swipedesk.ico");
    embed_resource::compile("swipedesk.rc", embed_resource::NONE).manifest_optional().unwrap();
}
