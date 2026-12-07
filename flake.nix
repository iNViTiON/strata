{
  description = "Strata, a keyboard-first file manager for Linux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  # Only the dev shell uses it, to pin the Rust toolchain from mise.toml.
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  # Offered to someone who runs a command on this flake. A configuration that takes the flake
  # as an input names the cache in its own `nix.settings`.
  nixConfig = {
    extra-substituters = [ "https://invition.cachix.org" ];
    extra-trusted-public-keys = [ "invition.cachix.org-1:UBnayz18duoQrchGIMu740K49/WVsaa8dThirDR/Hd4=" ];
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
      homeModule = import ./nix/home-module.nix self;
      # The package links UnRAR (unfree); nothing else here is allowed to be.
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          config.allowUnfreePredicate = pkg: nixpkgs.lib.getName pkg == "strata";
        };
      strataFor =
        pkgs:
        pkgs.callPackage ./nix/strata.nix {
          revision = self.rev or self.dirtyRev or null;
          shortRevision = self.shortRev or self.dirtyShortRev or "unknown";
        };
    in
    {
      packages = forAllSystems (
        system:
        let
          strata = strataFor (pkgsFor system);
        in
        {
          inherit strata;
          default = strata;
        }
      );

      # Builds Strata against the nixpkgs the overlay is applied to, so that build is not the
      # one the binary cache serves.
      overlays.default = final: _prev: {
        strata = strataFor final;
      };

      nixosModules.default = import ./nix/nixos-module.nix self;
      homeManagerModules.default = homeModule;
      homeModules.default = homeModule;

      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          inherit (self.packages.${system}) strata;
        in
        {
          default = pkgs.mkShell {
            inputsFrom = [ strata ];
            packages = [
              pkgs.clippy
              pkgs.rustfmt
              pkgs.rust-analyzer
              pkgs.nixfmt
            ]
            ++ strata.runtimeHelpers;
            RUST_SRC_PATH = pkgs.rustPlatform.rustLibSrc;
            # A cargo-built binary has no run path for the libraries it loads by name.
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath strata.runtimeLibraries;
          };
        }
      );

      formatter = forAllSystems (system: nixpkgs.legacyPackages.${system}.nixfmt);

      checks = forAllSystems (
        system:
        let
          inherit (self.packages.${system}) strata;
        in
        {
          inherit strata;
          inherit (strata) fileChooserPortal fileManagerService;
          modules = import ./nix/checks.nix {
            inherit self nixpkgs;
            pkgs = nixpkgs.legacyPackages.${system};
          };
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
