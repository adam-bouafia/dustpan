# Spec for Fedora COPR and the openSUSE Build Service. It builds without network:
# Source1 holds every crate (made by `cargo vendor` in the Release workflow and attached to the release).

# No debuginfo subpackage: Cargo's release profile strips the binary (unless the distribution's
# RUSTFLAGS override it), and an empty debuginfo list fails the build.
%global debug_package %{nil}

Name:           dustpan
Version:        0.1.2
Release:        1%{?dist}
Summary:        Clean, speed up and look after your Linux system

License:        GPL-3.0-or-later AND MIT AND (MIT OR Apache-2.0)
URL:            https://github.com/adam-bouafia/dustpan
Source0:        %{url}/archive/v%{version}/%{name}-%{version}.tar.gz
Source1:        %{url}/releases/download/v%{version}/%{name}-%{version}-vendor.tar.xz

ExclusiveArch:  x86_64 aarch64
BuildRequires:  cargo >= 1.92
BuildRequires:  rust >= 1.92
BuildRequires:  gcc
BuildRequires:  pkgconfig(gtk4) >= 4.14
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  desktop-file-utils
# appstream-util; OBS does not resolve file paths, so name the package per distribution.
%if 0%{?suse_version}
BuildRequires:  appstream-glib
%else
BuildRequires:  libappstream-glib
%endif

Requires:       polkit
Requires:       hicolor-icon-theme
Recommends:     smartmontools
Recommends:     libnotify

%description
DustPan is an all-in-one maintenance app for the Linux desktop: Health Check,
junk and browser cleaning, issue fixing, startup manager, app sleep mode,
software updater, uninstaller, disk analyzer, duplicate finder, drive wiper,
snapshot manager and system information, plus scheduled cleaning.

%prep
%autosetup -n %{name}-%{version} -a 1

%build
cargo build --release --locked --offline \
    --config 'source.crates-io.replace-with="vendored-sources"' \
    --config 'source.vendored-sources.directory="vendor"'

%install
DESTDIR=%{buildroot} PREFIX=%{_prefix} sh ./install.sh install

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.adam_bouafia.DustPan.desktop
appstream-util validate-relax --nonet %{buildroot}%{_datadir}/metainfo/io.github.adam_bouafia.DustPan.metainfo.xml

%files
%license LICENSE THIRD_PARTY_NOTICES.md
%doc README.md CHANGELOG.md
%{_bindir}/dustpan
%{_datadir}/applications/io.github.adam_bouafia.DustPan.desktop
%{_datadir}/icons/hicolor/*/apps/io.github.adam_bouafia.DustPan.png
%{_datadir}/metainfo/io.github.adam_bouafia.DustPan.metainfo.xml
%{_datadir}/polkit-1/actions/io.github.adam_bouafia.DustPan.policy
%{_mandir}/man1/dustpan.1*

%changelog
* Fri Dec 25 2026 Adam Bouafia <adam.bouafia@hotmail.com> - 0.1.2-1
- Man page

* Thu Dec 24 2026 Adam Bouafia <adam.bouafia@hotmail.com> - 0.1.1-1
- Startup fix, store links, self-contained AppImage

* Wed Dec 23 2026 Adam Bouafia <adam.bouafia@hotmail.com> - 0.1.0-1
- First release
