{
  description = "Zero-dependency visual terminal Command Builder TUI and preset-only daemon";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.lib.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "zsh-suggestd";
          version = "0.1.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          doCheck = true;
          meta = with pkgs.lib; {
            description = "Visual terminal Command Builder TUI and preset-only autocomplete daemon";
            license = licenses.mit;
            platforms = platforms.unix;
            mainProgram = "zsh-suggestd";
          };
        };
      });
    };
}
