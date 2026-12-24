# Spec for the Fedora repositories, following the Rust packaging guidelines for an
# application built with vendored crates. Source1 holds every crate (made by `cargo vendor`
# in the Release workflow and attached to the release). SQLite comes from the system, not
# from the copy inside libsqlite3-sys.

Name:           dustpan
Version:        0.1.2
Release:        1%{?dist}
Summary:        Clean, speed up and look after your Linux system

SourceLicense:  GPL-3.0-or-later
# The binary: DustPan itself and the crates compiled into it, from %%cargo_license_summary
# (per crate in LICENSE.dependencies).
License:        %{shrink:
    GPL-3.0-or-later AND
    (MIT OR Apache-2.0) AND
    Unicode-3.0 AND
    (CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception) AND
    (CC0-1.0 OR MIT-0 OR Apache-2.0) AND
    MIT AND
    MPL-2.0 AND
    (Unlicense OR MIT) AND
    Zlib
    }
URL:            https://github.com/adam-bouafia/dustpan
Source0:        %{url}/archive/v%{version}/%{name}-%{version}.tar.gz
Source1:        %{url}/releases/download/v%{version}/%{name}-%{version}-vendor.tar.xz

# The minimum GTK 4 and libadwaita, and Rust 1.92, are met on every Fedora release
# that is not end of life.
BuildRequires:  cargo-rpm-macros >= 26
BuildRequires:  pkgconfig(gtk4) >= 4.14
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  pkgconfig(sqlite3)
BuildRequires:  desktop-file-utils
BuildRequires:  libappstream-glib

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
%autosetup -n %{name}-%{version} -p1 -a1
# Link the system SQLite: drop the "bundled" feature and the SQLite sources inside the
# vendored libsqlite3-sys, and its SQLCipher copy (its checksum list is emptied so cargo accepts the change).
sed -i 's/rusqlite = { version = "\([^"]*\)", features = \["bundled"\] }/rusqlite = "\1"/' Cargo.toml
grep -q '^rusqlite = "' Cargo.toml
rm -r vendor/libsqlite3-sys/sqlite3 vendor/libsqlite3-sys/sqlcipher
sed -i 's/"files":{[^}]*}/"files":{}/' vendor/libsqlite3-sys/.cargo-checksum.json
%cargo_prep -v vendor

%build
%cargo_build
%{cargo_license_summary}
%{cargo_license} > LICENSE.dependencies
%cargo_vendor_manifest

%install
install -Dpm 0755 target/rpm/dustpan %{buildroot}%{_bindir}/dustpan
install -Dpm 0644 data/io.github.adam_bouafia.DustPan.desktop \
    %{buildroot}%{_datadir}/applications/io.github.adam_bouafia.DustPan.desktop
for s in 16 24 32 48 64 128 256 512; do
    install -Dpm 0644 data/icons/$s.png \
        %{buildroot}%{_datadir}/icons/hicolor/${s}x$s/apps/io.github.adam_bouafia.DustPan.png
done
install -Dpm 0644 data/io.github.adam_bouafia.DustPan.metainfo.xml \
    %{buildroot}%{_metainfodir}/io.github.adam_bouafia.DustPan.metainfo.xml
install -Dpm 0644 data/io.github.adam_bouafia.DustPan.policy \
    %{buildroot}%{_datadir}/polkit-1/actions/io.github.adam_bouafia.DustPan.policy
install -Dpm 0644 data/dustpan.1 %{buildroot}%{_mandir}/man1/dustpan.1

%check
%cargo_test
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.adam_bouafia.DustPan.desktop
appstream-util validate-relax --nonet %{buildroot}%{_metainfodir}/io.github.adam_bouafia.DustPan.metainfo.xml

%files
%license LICENSE LICENSE.dependencies cargo-vendor.txt THIRD_PARTY_NOTICES.md
%doc README.md CHANGELOG.md
%{_bindir}/dustpan
%{_datadir}/applications/io.github.adam_bouafia.DustPan.desktop
%{_datadir}/icons/hicolor/*/apps/io.github.adam_bouafia.DustPan.png
%{_metainfodir}/io.github.adam_bouafia.DustPan.metainfo.xml
%{_datadir}/polkit-1/actions/io.github.adam_bouafia.DustPan.policy
%{_mandir}/man1/dustpan.1*

%changelog
* Fri Dec 25 2026 Adam Bouafia <adam.bouafia@hotmail.com> - 0.1.2-1
- Initial package
