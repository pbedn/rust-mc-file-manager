# Rust MC File Manager

Rust MC File Manager is a dual-pane terminal file manager inspired by GNU Midnight Commander. It uses familiar function keys and runs as a standalone Windows executable.

<img src="docs/screen.png" width="720" alt="Screenshot of Rust MC File Manager">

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
