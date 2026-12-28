{ pkgs ? import <nixpkgs> {} }:
let
  runtimeLibs = with pkgs; [
    alsa-lib
    systemd
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    (pkgs.libx11 or pkgs.xorg.libX11)
    (pkgs.libxcursor or pkgs.xorg.libXcursor)
    (pkgs.libxrandr or pkgs.xorg.libXrandr)
    (pkgs.libxi or pkgs.xorg.libXi)
  ];
in
pkgs.mkShell {
  nativeBuildInputs = [ pkgs.pkg-config ];
  buildInputs = runtimeLibs;
  # Bevy loads Vulkan / Wayland / xkbcommon dynamically at runtime.
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
}
