# Multi-stage Ubuntu 26.04 desktop verification image for KeePassZ.
# Targets:
#   - gnome : GNOME Shell + Mutter (Wayland CSD) + Nautilus + Yaru/Adwaita
#   - kde   : KDE Plasma + KWin Wayland (Wayland SSD) + Dolphin + Breeze
#
# Built natively for the host CPU architecture (x86_64 or arm64) and runs
# GPU-free via Mesa lavapipe (software Vulkan) + llvmpipe (software GL).

FROM docker.io/library/ubuntu:26.04 AS base

ENV DEBIAN_FRONTEND=noninteractive

# Core Wayland headless host (sway + wayvnc + noVNC + grim), XWayland,
# software Vulkan/GL (lavapipe/llvmpipe), fonts, and KeePassZ native build deps.
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    git \
    build-essential \
    pkg-config \
    cmake \
    dbus \
    dbus-x11 \
    sway \
    wayvnc \
    novnc \
    websockify \
    grim \
    xwayland \
    wl-clipboard \
    xclip \
    x11-utils \
    xdg-utils \
    desktop-file-utils \
    shared-mime-info \
    mesa-vulkan-drivers \
    libgl1-mesa-dri \
    libegl-mesa0 \
    libvulkan1 \
    vulkan-tools \
    mesa-utils \
    libwayland-dev \
    libxkbcommon-dev \
    libxkbcommon-x11-dev \
    libxcb1-dev \
    libxcb-shape0-dev \
    libxcb-xfixes0-dev \
    libxcb-render0-dev \
    libfontconfig1-dev \
    libfreetype-dev \
    libssl-dev \
    libssh2-1-dev \
    zlib1g-dev \
    libvulkan-dev \
    fonts-noto-core \
    fonts-noto-cjk \
    fonts-dejavu-core \
    python3 \
    python3-pil \
    procps \
    psmisc \
    && rm -rf /var/lib/apt/lists/*

# Create non-root desktop user (reuse uid 1000 cleanly across host mounts).
RUN if id -u ubuntu >/dev/null 2>&1; then userdel -r ubuntu; fi \
    && useradd -m -u 1000 -s /bin/bash tester \
    && mkdir -p /home/tester/.local/bin /home/tester/.local/share /home/tester/.config /cargo /target /opt/linux-verify \
    && chown -R tester:tester /home/tester /cargo /target

# Install stable Rust toolchain via rustup (shared location for tester).
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/cargo \
    CARGO_TARGET_DIR=/target \
    PATH=/home/tester/.local/bin:/usr/local/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable --no-modify-path \
    && mkdir -p /usr/local/cargo/bin \
    && cp -a /cargo/bin/* /usr/local/cargo/bin/ \
    && chmod -R a+rX /usr/local/rustup /usr/local/cargo \
    && rm -rf /cargo/* \
    && mkdir -p /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix

USER tester
WORKDIR /workspace

# Software Vulkan (lavapipe) + GL (llvmpipe) defaults; override if GPU is passed through.
ENV LIBGL_ALWAYS_SOFTWARE=1 \
    GALLIUM_DRIVER=llvmpipe \
    MESA_LOADER_DRIVER_OVERRIDE=llvmpipe \
    WLR_RENDERER=pixman \
    XDG_RUNTIME_DIR=/tmp/runtime-tester \
    NO_AT_BRIDGE=1

EXPOSE 6080

ENTRYPOINT ["/opt/linux-verify/entrypoint.sh"]

# ---------------------------------------------------------------------------
# GNOME target (Ubuntu Yaru + Adwaita + GNOME Shell / Mutter + Nautilus)
# ---------------------------------------------------------------------------
FROM base AS gnome

USER root
RUN apt-get update && apt-get install -y --no-install-recommends \
    gnome-shell \
    mutter \
    mutter-common-bin \
    mutter-dev-bin \
    nautilus \
    yaru-theme-gtk \
    yaru-theme-icon \
    yaru-theme-gnome-shell \
    adwaita-icon-theme \
    xdg-desktop-portal \
    xdg-desktop-portal-gnome \
    xdg-desktop-portal-gtk \
    gsettings-desktop-schemas \
    libglib2.0-bin \
    libgtk-3-bin \
    librsvg2-common \
    && rm -rf /var/lib/apt/lists/*

COPY container/ /opt/linux-verify/
RUN chmod +x /opt/linux-verify/*.sh /opt/linux-verify/*.py

USER tester
ENV KPZ_DE=gnome \
    LANG=C.UTF-8 \
    LC_ALL=C.UTF-8

# ---------------------------------------------------------------------------
# KDE Plasma target (KWin Wayland + Plasma Desktop + Dolphin + Breeze)
# ---------------------------------------------------------------------------
FROM base AS kde

USER root
RUN apt-get update && apt-get install -y --no-install-recommends \
    kwin-wayland \
    plasma-workspace \
    plasma-desktop \
    dolphin \
    kscreen \
    breeze \
    breeze-icon-theme \
    breeze-gtk-theme \
    xdg-desktop-portal \
    xdg-desktop-portal-kde \
    kde-cli-tools \
    qt6-wayland \
    libqt6svg6 \
    kio-extras \
    qdbus-qt6 \
    libgtk-3-bin \
    librsvg2-common \
    && rm -rf /var/lib/apt/lists/*

# Strip file capabilities (cap_sys_nice) so kwin_wayland runs in rootless containers.
RUN cp --no-preserve=xattr /usr/bin/kwin_wayland /usr/bin/kwin_wayland.nocap \
    && mv /usr/bin/kwin_wayland.nocap /usr/bin/kwin_wayland

COPY container/ /opt/linux-verify/
RUN chmod +x /opt/linux-verify/*.sh /opt/linux-verify/*.py

USER tester
ENV KPZ_DE=kde \
    LANG=C.UTF-8 \
    LC_ALL=C.UTF-8 \
    XDG_MENU_PREFIX=plasma-
