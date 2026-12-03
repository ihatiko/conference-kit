# rusty_v8 prebuilt archives

Official release archives of [rusty_v8](https://github.com/denoland/rusty_v8)
v137.3.0 (the `v8` crate in `src-tauri/Cargo.lock`), for Apple Silicon and
Intel Macs. `src-tauri/.cargo/config.toml` points `RUSTY_V8_MIRROR` here, so
the build copies the archive instead of downloading it.

When `v8` is upgraded in Cargo.lock, add the new version's two files from
`https://github.com/denoland/rusty_v8/releases/download/v<version>/` and
delete the old folder.
