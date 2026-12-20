# Colis

Colis (“parcel” in French) is a terminal package manager for Arch Linux and CachyOS. Browse repositories, the AUR and installed packages from one screen, then review installs, removals and cache cleanup. Its indigo parcel with gold packing tape joins the Noctalia terminal family alongside Rossignol, Sillage and Navette.

![Colis browsing a demo package catalog](docs/screenshot.png)

Built in Rust with Ratatui, Colis inherits Kitty’s Noctalia ANSI colors. The **Colis** desktop launcher opens a dedicated Kitty window with app ID `local.colis.Packages`.

## Run

```sh
mise exec -- cargo run --locked -- [repo|aur|installed|clean|updates]
```

Leave out the mode to start in Repositories. The Arch package provides both `colis` and `pkg` as terminal commands.

### Package workflows

- **Repositories and AUR:** Filter by name (including fuzzy matches), inspect metadata, and mark several packages for one transaction. Repository choices follow Pacman’s configured priority. An install review lists every package Pacman would add, dependencies included, with the most it would download, and stops early when the packages are already up to date. AUR packages you already have show as installed, with their local version. The first AUR browse can take a moment while Paru fetches its catalog.
- **Installed:** Review the full dependency removal plan, install reasons, and reverse dependencies. Removal stops if the plan includes a protected package or changes before execution.
- **Updates:** Lists pending upgrades with old → new versions and the repository (`checkupdates` for the repositories, `paru -Qua` for the AUR; neither needs root or touches the real sync database). `Enter` reviews a system upgrade of the whole list, and `Y` hands the terminal to `paru -Syu` (or `sudo pacman -Syu` without Paru). Without `checkupdates` (pacman-contrib) the view says so.
- **Cleanup:** Review orphans, preview how much space the Pacman cache cleanup would free, or open Paru’s interactive AUR cache cleanup.

Press `Y` from a transaction review to open the command in the terminal. Pacman and Paru keep their normal prompts. Colis reads the existing package databases and never refreshes Pacman’s sync database on its own. It stores no configuration or session data. Where the local `pkglist-update` Fish function is present, Colis runs it after install or removal attempts.

## Shortcuts

| Key | Action |
| --- | --- |
| `1`–`5` / `Alt+R`, `Alt+A`, `Alt+I`, `Alt+C`, `Alt+G` | Repositories, AUR, Installed, Cleanup, Updates |
| `↑` / `↓`, `PgUp` / `PgDn` | Move through the list, or scroll the focused details or review |
| `Home` / `End` | Jump to the first or last line |
| `/`, then `Enter` or `Esc` | Filter by package name and leave the editor |
| `Ctrl+U` | Clear the filter while typing |
| `Tab` | Mark or unmark a package and move down |
| `Esc` | Clear the filter, then the marks (never quits) |
| `Alt+P` | Toggle full-width details |
| `Alt+J` / `Alt+K`, `Alt+D` / `Alt+U` | Scroll details |
| `Enter`, then `Y` | Review and run a transaction |
| `Esc` / `N` | Cancel a transaction review |
| `F5` | Reload package data, keeping marks and the highlighted package |
| `?` / `F1` | Show or hide keyboard shortcuts |
| `q` / `Ctrl+Q` | Quit, or close the open review or help |

You can click tabs, package rows, and bottom-bar actions. The mouse wheel scrolls the pane under the pointer.

## Arch package

From a committed checkout:

```sh
git archive --prefix=colis-0.3.0/ -o packaging/arch/colis-0.2.0.tar.gz HEAD
mkdir -p dist
PKGDEST="$PWD/dist" mise exec -- makepkg -D packaging/arch -Cf
sudo pacman -U dist/colis-0.3.0-1-x86_64.pkg.tar.zst
```

When using the Rust toolchain from mise instead of the Arch `rust` package, use `-Cfd` after verifying the other build dependencies are installed.

## License

GPL-3.0-or-later.

## Credits

Thanks to these open source projects:

- [Rossignol](https://codeberg.org/souzaricardo/rossignol) (GPL-3.0-or-later): terminal layout, interaction and icon style reference.
- [Noctalia](https://noctalia.dev/) (MIT): terminal palette and app family design.
- [Ratatui](https://ratatui.rs/) (MIT): terminal widgets and rendering.
- [Pacman](https://gitlab.archlinux.org/pacman/pacman) (GPL-2.0-or-later), [pacman-contrib](https://gitlab.archlinux.org/pacman/pacman-contrib) (GPL-2.0-or-later) and [Paru](https://github.com/Morganamilo/paru) (GPL-3.0-or-later): package and cache operations.
