{
  description = "Terminal UI for herdr-core";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # The commit of the vendor/ghostty submodule: a flake fetched from GitHub
    # comes without submodules. tools/check-flake-ghostty.sh compares the two.
    ghostty = {
      url = "github:ghostty-org/ghostty/1e5cdb865807abc990181efb8ebfa9122955cce2";
      flake = false;
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      ghostty,
    }:
    let
      forAllSystems = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
    in
    {
      packages = forAllSystems (system: rec {
        hc-tui = nixpkgs.legacyPackages.${system}.callPackage ./nix/package.nix {
          src = self;
          inherit ghostty;
        };
        default = hc-tui;
      });
    };
}
