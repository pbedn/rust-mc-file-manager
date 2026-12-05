# Developer Guide

For user instructions and the feature overview, see the [main README](../README.md).

## Build on Windows

From the repository root, use the stable Rust MSVC toolchain, the MSVC C++ build tools, and the Windows SDK. Cargo embeds the [Windows icon](../assets/app-icon.ico) in the standalone executable. The [editable icon artwork](../assets/app-icon.svg) is included in the repository.

```powershell
cargo build --locked --release
& '.\target\release\rust-mc-file-manager.exe'
```

## Publish a Windows release

The [Windows workflow](../.github/workflows/windows.yml) tests and builds on pushes and pull requests to `main`. Pushing a version tag such as `v0.1.1` also publishes a GitHub release with the standalone Windows x64 executable.

Push the branch first, then push the tag. To publish a later version, update the version in [`Cargo.toml`](../Cargo.toml), refresh [`Cargo.lock`](../Cargo.lock), and tag that commit with the matching version.

```powershell
git push -u origin main
git push origin v0.1.1
```
