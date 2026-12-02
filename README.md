# Rust MC File Manager

Rust MC File Manager is a dual-pane terminal file manager inspired by GNU Midnight Commander. It uses familiar function keys and runs as a standalone Windows executable.

## Run

Download `rust-mc-file-manager-windows-x64.exe` from the Assets section of the [latest GitHub release](https://github.com/pbedn/rust-mc-file-manager/releases/latest) and open it. Both panes start in the working directory unless you supply one or two directories.

```powershell
& '.\rust-mc-file-manager-windows-x64.exe' 'C:\Users' 'D:\'
```

| Key | Action |
| --- | --- |
| Tab | Switch panels |
| Enter / Backspace | Open the selected item or go to its parent directory |
| Insert / Space | Mark an item for a batch operation |
| F1 / F2 / F9 | Help, panel commands, file commands |
| F3 / F4 | Text or hex viewer, UTF-8 editor |
| Shift+F4 | Create a text file |
| F5 / F6 | Copy or move, with the other panel as the default destination |
| Shift+F6 | Rename the selected item |
| F7 / F8 | Create a folder or confirm permanent deletion |
| Ctrl+L / Alt+D | Go to a path or choose a drive |
| / | Filter names in the active panel |
| Ctrl+O | Open a shell in the active directory |
| F10 | Quit |

Copy and move stop on a destination conflict. Esc cancels a running operation at the next safe point. Items already completed stay in place. Copying symbolic links and Windows reparse points is unsupported. The editor accepts UTF-8 files up to 1 MiB and saves with F2 or Ctrl+S.

## Build on Windows

Use the stable Rust MSVC toolchain, the MSVC C++ build tools, and the Windows SDK. Cargo embeds the [Windows icon](assets/app-icon.ico) in the standalone executable. The [editable icon artwork](assets/app-icon.svg) is included in the repository.

```powershell
cargo build --locked --release
& '.\target\release\rust-mc-file-manager.exe'
```

## Publish a Windows release

The [Windows workflow](.github/workflows/windows.yml) tests and builds on pushes and pull requests to `main`. Pushing a version tag such as `v0.1.1` also publishes a GitHub release with the standalone Windows x64 executable.

Push the branch first, then push the tag. To publish a later version, update the version in `Cargo.toml`, refresh `Cargo.lock`, and tag that commit with the matching version.

```powershell
git push -u origin main
git push origin v0.1.1
```
