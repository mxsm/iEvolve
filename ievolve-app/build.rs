fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Listing the commands here turns them from "allowed everywhere" into
    // permissions that each window has to be granted in `capabilities/`.
    let commands = tauri_build::AppManifest::new().commands(&["ui_ready"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands))?;
    Ok(())
}
