%global debug_package %{nil}
%global _build_id_links none
%global __brp_strip %{nil}
%global __brp_strip_comment_note %{nil}
%global __brp_strip_static_archive %{nil}
%global __brp_check_rpaths %{nil}
%global __os_install_post %{nil}

Name:           freedive
Version:        %{_version}
Release:        1
Summary:        Voice-controlled Linux desktop assistant
License:        AGPL-3.0-only
URL:            https://github.com/nng-tsp/FreeDive
ExclusiveArch:  x86_64
AutoReqProv:    no
Requires:       pipewire-libs

%description
FreeDive is a voice-controlled desktop assistant for Linux (Wayland and X11)
with a bundled standalone Python runtime, local voice pipeline, click-through
screen overlay, and floating status HUD.

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}/opt/freedive
mkdir -p %{buildroot}/usr/bin
mkdir -p %{buildroot}/usr/share/applications
mkdir -p %{buildroot}/usr/share/icons/hicolor/scalable/apps
mkdir -p %{buildroot}/usr/share/metainfo

cp -a "%{_appdir}/." %{buildroot}/opt/freedive/
rm -f %{buildroot}/opt/freedive/.DirIcon
ln -sfn usr/bin %{buildroot}/opt/freedive/bin

if [ -d "%{_assets_dir}" ] && [ ! -e %{buildroot}/opt/freedive/assets ]; then
  cp -a "%{_assets_dir}" %{buildroot}/opt/freedive/assets
fi

cat > %{buildroot}/usr/bin/freedive <<'EOF'
#!/bin/sh
exec /opt/freedive/AppRun "$@"
EOF
chmod 0755 %{buildroot}/usr/bin/freedive

install -m 0644 "%{_packaging_dir}/freedive.desktop" \
  %{buildroot}/usr/share/applications/freedive.desktop
install -m 0644 "%{_packaging_dir}/freedive.svg" \
  %{buildroot}/usr/share/icons/hicolor/scalable/apps/freedive.svg
install -m 0644 "%{_packaging_dir}/io.github.nng_tsp.FreeDive.metainfo.xml" \
  %{buildroot}/usr/share/metainfo/io.github.nng_tsp.FreeDive.metainfo.xml

%post
if [ -d /etc/yum.repos.d ] && [ ! -f /etc/yum.repos.d/freedive.repo ]; then
  cat > /etc/yum.repos.d/freedive.repo <<'REPOEOF' || true
[freedive]
name=FreeDive Linux Repository
baseurl=https://nng-tsp.github.io/FreeDive/rpm
enabled=1
gpgcheck=0
REPOEOF
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi

%postun
if [ "$1" -eq 0 ]; then
  rm -f /etc/yum.repos.d/freedive.repo || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi

%files
%defattr(-,root,root,-)
/opt/freedive
/usr/bin/freedive
/usr/share/applications/freedive.desktop
/usr/share/icons/hicolor/scalable/apps/freedive.svg
/usr/share/metainfo/io.github.nng_tsp.FreeDive.metainfo.xml

%changelog
* Tue Dec 29 2026 FreeDive Contributors <maintainers@freedive.local> - %{_version}-1
- Self-contained FreeDive Linux RPM package
