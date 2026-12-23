#!/bin/sh
# Installs one package on this system and checks that it runs: check-package.sh skyplane-desktop.rpm
# Meant for a fresh container. A voice model is not needed.
set -eu
package=$(realpath "$1")

# What the .tar.gz and the .AppImage expect of every desktop. The other two ask for it themselves.
libraries() {
	if command -v dnf >/dev/null; then
		dnf install -y -q --setopt=install_weak_deps=False pipewire-libs libxkbcommon libstdc++ ca-certificates
	else
		apt-get update -qq
		apt-get install -y -qq --no-install-recommends libpipewire-0.3-0t64 libxkbcommon0 libstdc++6 ca-certificates
	fi
}

case $package in
*.deb)
	apt-get update -qq
	apt-get install -y -qq --no-install-recommends "$package"
	program=skyplane-desktop
	;;
*.rpm)
	dnf install -y -q --setopt=install_weak_deps=False "$package"
	program=skyplane-desktop
	;;
*.tar.gz)
	libraries
	tar xzf "$package" -C /opt
	program=$(echo /opt/skyplane-desktop-*/bin/skyplane-desktop)
	;;
*.AppImage)
	libraries
	chmod +x "$package"
	# Containers have no FUSE.
	export APPIMAGE_EXTRACT_AND_RUN=1
	program=$package
	;;
esac

"$program" --version
"$program" voice models
# Without a desktop it says so and ends.
if said=$("$program" 2>&1); then
	echo "It started without a desktop"
	exit 1
fi
echo "$said" | grep -q "needs a desktop with Wayland" || {
	echo "It ended with: $said"
	exit 1
}
echo "ok: $(basename "$package")"
