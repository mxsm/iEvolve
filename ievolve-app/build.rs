fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Listing the commands here turns them from "allowed everywhere" into
    // permissions that each window has to be granted in `capabilities/`.
    println!("cargo:rerun-if-changed=app-commands.in");
    let commands = tauri_build::AppManifest::new().commands(include!("app-commands.in"));
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands))?;
    Ok(())
}
