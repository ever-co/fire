// SPDX-License-Identifier: Apache-2.0
fn main() {
    let commands = &[
        "choose_release",
        "choose_file",
        "media",
        "run_creator",
        "progress",
    ];
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(commands)),
    )
    .expect("USB creator configuration");
}
