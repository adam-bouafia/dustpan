# Install

## Requirements

- A Linux desktop on Wayland or X11, x86_64. On aarch64 (arm64): COPR, the PPA or a build
  from source.
- GTK 4.14 and libadwaita 1.5 or newer: Ubuntu 24.04, Linux Mint 22, Fedora 40, Debian 13,
  Arch, openSUSE Tumbleweed and later. On older systems such as Debian 12 and Ubuntu 22.04,
  use the AppImage, which brings its own.
- polkit, for items that need your password.
- Optional: `smartctl` (smartmontools) for drive health, `fwupdmgr` for firmware
  updates, `flatpak`, `snap`, `snapper` or `timeshift`, `notify-send` (libnotify) for
  notifications after automatic cleaning.

## From a release

Each GitHub release carries:

| File | For |
|---|---|
| `dustpan_<version>-1_amd64.deb` | Debian, Ubuntu, Linux Mint, Pop!_OS |
| `DustPan-<version>-x86_64.AppImage` | Any distribution, no install |
| `dustpan-<version>-x86_64-linux.tar.gz` | Any distribution, with `install.sh` |
| `dustpan-<version>-vendor.tar.xz` | Building from source without network (every crate) |
| `dustpan-<version>-1.src.rpm` | Rebuilding the RPM (`rpmbuild --rebuild`) |
| `SHA256SUMS` | Checking the downloads |

```sh
sha256sum -c SHA256SUMS --ignore-missing
sudo apt install ./dustpan_0.1.2-1_amd64.deb
```

The AppImage works without installing on any distribution, including Ubuntu 22.04: it
carries GTK 4, libadwaita and the C library itself.

```sh
chmod +x DustPan-0.1.2-x86_64.AppImage
./DustPan-0.1.2-x86_64.AppImage
```

!!! note
    The polkit policy is not installed with the AppImage, so the password prompt shows
    the generic "run a program as another user" text instead of DustPan's own message.

## Fedora (COPR)

Fedora 44, 45 and Rawhide, x86_64 and aarch64:

```sh
sudo dnf copr enable adam-bouafia/dustpan
sudo dnf install dustpan
```

## Arch Linux (AUR)

Once the AUR package exists:

```sh
yay -S dustpan
```

## openSUSE Tumbleweed (OBS)

```sh
sudo zypper addrepo https://download.opensuse.org/repositories/home:adam-bouafia/openSUSE_Tumbleweed/home:adam-bouafia.repo
sudo zypper refresh
sudo zypper install dustpan
```

## Ubuntu (PPA)

Ubuntu 26.04, 26.10 and 27.04, x86_64 and arm64 (24.04 users: use the `.deb` above, because 24.04's
Rust is too old to build DustPan):

```sh
sudo add-apt-repository ppa:adam-bouafia/dustpan
sudo apt install dustpan
```

## From source

Rust 1.92 or newer and a C compiler (for the bundled SQLite). The build needs the GTK 4 and libadwaita development files:

| Distribution | Command |
|---|---|
| Fedora | `sudo dnf install gtk4-devel libadwaita-devel gcc` |
| Debian, Ubuntu, Mint | `sudo apt install libgtk-4-dev libadwaita-1-dev build-essential` |
| Arch | `sudo pacman -S gtk4 libadwaita base-devel` |
| openSUSE | `sudo zypper install gtk4-devel libadwaita-devel gcc` |


```sh
git clone https://github.com/adam-bouafia/dustpan
cd dustpan
cargo build --release
sudo ./install.sh
```

`install.sh` puts the binary in `/usr/bin`, plus the launcher, the icon, the AppStream
metadata and the polkit policy. Remove everything with `sudo ./install.sh remove`.

With `cargo install dustpan-linux` you get only the binary in `~/.cargo/bin`: it works, but
there is no launcher in the app menu.

## Uninstall

Turn off scheduled and automatic cleaning first (Settings, or `dustpan schedule off`),
then remove the package. Your settings stay in `~/.config/dustpan/`.
