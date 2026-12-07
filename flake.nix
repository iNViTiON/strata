{
  description = "Strata, a keyboard-first file manager for Linux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  # Only the dev shell uses it, to pin the Rust toolchain from mise.toml.
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      # The package links UnRAR (unfree); nothing else here is allowed to be.
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          config.allowUnfreePredicate = pkg: nixpkgs.lib.getName pkg == "strata";
        };
    in
    {
      packages = forAllSystems (
        system:
        let
          strata = (pkgsFor system).callPackage ./nix/strata.nix {
            revision = self.rev or self.dirtyRev or null;
            shortRevision = self.shortRev or self.dirtyShortRev or "unknown";
          };
        in
        {
          inherit strata;
          default = strata;
        }
      );

      checks = forAllSystems (
        system:
        let
          inherit (self.packages.${system}) strata;
        in
        {
          inherit strata;
          inherit (strata) fileChooserPortal fileManagerService;
        }
      );

      devShells = forAllSystems (system: {
        default = (pkgsFor system).callPackage ./nix/dev-shell.nix {
          inherit rust-overlay;
          strata = self.packages.${system}.strata;
        };
      });
    };
}
