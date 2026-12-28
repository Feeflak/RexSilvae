{
  description = "Rex Silvae — LAN board game (Bevy client, Rust server)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in {
      devShells = forAll (pkgs:
        let
          runtimeLibs = with pkgs; [
            alsa-lib systemd wayland libxkbcommon vulkan-loader libGL
            libx11 libxcursor libxrandr libxi
          ];
        in {
          default = pkgs.mkShell {
            packages = with pkgs; [
              rustc cargo clippy rustfmt rust-analyzer
              lld                         # wasm32 linker
              wasm-bindgen-cli_0_2_128    # must match the wasm-bindgen crate (pinned in crates/client)
              binaryen                    # wasm-opt (optional size optimisation)
              pkg-config python3
            ];
            buildInputs = runtimeLibs;
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
            shellHook = ''
              echo "Rex Silvae dev shell"
              echo "  tools/build_web.sh          # build the browser client into web/pkg"
              echo "  cargo run -p rexsilvae-server   # then open http://<this-ip>:7979"
            '';
          };
        });
    };
}
