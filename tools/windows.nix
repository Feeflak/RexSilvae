# Cross toolchain for the Windows client (used by tools/build_windows.sh).
let
  flake = builtins.getFlake "git+file://${toString ../.}";
  pkgs = flake.inputs.nixpkgs.legacyPackages.x86_64-linux;
  cross = pkgs.pkgsCross.mingwW64;
in cross.mkShell {
  nativeBuildInputs = [ cross.buildPackages.rustc cross.buildPackages.cargo pkgs.zip ];
  depsBuildBuild = [ pkgs.stdenv.cc ];
  # pthreads only for the Windows target, not for the Linux build scripts.
  CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = "-L native=${cross.windows.pthreads}/lib";
}
