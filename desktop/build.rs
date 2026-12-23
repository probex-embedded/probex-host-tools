// SPDX-License-Identifier: BSD-3-Clause

fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/probex.ico");
        tauri_winres::WindowsResource::new()
            .set_icon("assets/probex.ico")
            .compile()
            .expect("embed ProbeX application icon");
    }
}
