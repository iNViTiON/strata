{
  lib,
  pkgs,
  rust-overlay,
  strata,
}:
let
  inherit (pkgs) stdenv;
  system = stdenv.hostPlatform.system;

  miseConfig = builtins.fromTOML (builtins.readFile ../mise.toml);
  miseLock = builtins.fromTOML (builtins.readFile ../mise.lock);
  rustPin = miseConfig.tools.rust;
  # mise.lock's platform names.
  misePlatform =
    {
      x86_64-linux = "linux-x64";
      aarch64-linux = "linux-arm64";
    }
    .${system};

  rust = (rust-overlay.lib.mkRustBin { } pkgs).stable.${rustPin.version}.default.override {
    extensions = lib.unique ((rustPin.components or [ ]) ++ [ "rust-src" ]);
  };

  # Prebuilt release binaries pinned (URL + checksum) by upstream's mise.lock,
  # found by repository so upstream can switch mise backends (aqua:, github:).
  lockedTool =
    repo: binary:
    let
      name = builtins.head (
        builtins.filter (key: builtins.match ".*:${repo}" key != null) (builtins.attrNames miseLock.tools)
      );
      entry = builtins.head miseLock.tools.${name};
      platform = entry."platforms.${misePlatform}";
      checksum = lib.splitString ":" platform.checksum;
    in
    stdenv.mkDerivation {
      pname = binary;
      inherit (entry) version;
      src = pkgs.fetchurl {
        inherit (platform) url;
        ${builtins.head checksum} = builtins.elemAt checksum 1;
      };
      sourceRoot = ".";
      nativeBuildInputs = [ pkgs.autoPatchelfHook ];
      buildInputs = [ stdenv.cc.cc.lib ];
      installPhase = ''
        install -Dm755 "$(find . -type f -name ${binary} | head -n1)" "$out/bin/${binary}"
      '';
    };

  lockedTools = [
    (lockedTool "EmbarkStudios/cargo-deny" "cargo-deny")
    (lockedTool "crate-ci/typos" "typos")
    (lockedTool "watchexec/cargo-watch" "cargo-watch")
  ];

  # nixpkgs' mise lags behind mise.toml's min_version; the static release runs as-is.
  mise = pkgs.stdenvNoCC.mkDerivation rec {
    pname = "mise";
    version = "2026.9.17";
    src = pkgs.fetchurl {
      url = "https://github.com/jdx/mise/releases/download/v${version}/mise-v${version}-${misePlatform}-musl.tar.gz";
      hash =
        {
          linux-x64 = "sha256-rpXf+BVubDwdVcDoTNxaeYl7iYUSDnDt3YWbKbjXC48=";
          linux-arm64 = "sha256-cGnqaJpQRnaGvFnq0I4e0ScUTjwB98FpX/VZQktjfp8=";
        }
        .${misePlatform};
    };
    installPhase = "install -Dm755 bin/mise $out/bin/mise";
  };

  # The libraries the binary opens by name at run time (wgpu's Vulkan loader, Wayland, X11, sound),
  # read from the run path package.nix adds after fixup. The string's context carries the store
  # paths, which builtins.match drops, so it is restored for them to be built.
  loadedLibraryPath =
    let
      match = builtins.match ".*--add-rpath \"([^\"]+)\".*" strata.postFixup;
    in
    if match == null then
      throw "package.nix no longer adds a run path in postFixup; update nix/dev-shell.nix"
    else
      builtins.appendContext (builtins.head match) (builtins.getContext strata.postFixup);

  # The build environment stdenv would give crates linking system libraries.
  buildEnvironment = stdenv.mkDerivation {
    name = "strata-build-environment";
    dontUnpack = true;
    nativeBuildInputs = [ pkgs.pkg-config ];
    inherit (strata) buildInputs;
    RUSTONIG_SYSTEM_LIBONIG = true;
    installPhase = ''
      export -p | grep -E '^declare -x (PKG_CONFIG_PATH|NIX_CFLAGS_COMPILE|NIX_LDFLAGS|RUSTONIG_SYSTEM_LIBONIG)=' > $out
    '';
  };

  dataPackages = [
    pkgs.gsettings-desktop-schemas
    pkgs.shared-mime-info
  ];

  xdgDataDirs = lib.concatStringsSep ":" (
    [
      "${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}"
    ]
    ++ map (package: "${package}/share") dataPackages
  );

  fontsConf = pkgs.makeFontsConf {
    fontDirectories = [
      pkgs.cantarell-fonts
      pkgs.dejavu_fonts
    ];
  };

  # Lavapipe, which the compositor tests default to when /usr/share/vulkan has none (docs/testing.md).
  vulkanIcd = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.${stdenv.hostPlatform.parsed.cpu.name}.json";

  # NixOS without virtualisation.podman has no /etc/containers, and podman
  # reads a user policy only from $HOME/.config/containers.
  podmanPolicy = pkgs.writeText "policy.json" (
    builtins.toJSON { default = [ { type = "insecureAcceptAnything"; } ]; }
  );

  # scripts/qa.sh and scripts/quality.sh prefer podman, whose --userns=keep-id keeps the
  # bind-mounted checkout writable; rootless Docker maps the container user to a subuid.
  podman = pkgs.symlinkJoin {
    name = "podman-with-policy";
    paths = [ pkgs.podman ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    postBuild = ''
      wrapProgram $out/bin/podman \
        --run 'export XDG_DATA_HOME="''${XDG_DATA_HOME:-$HOME/.local/share}"' \
        --run 'HOME="''${XDG_CACHE_HOME:-$HOME/.cache}/strata-podman-home"' \
        --run 'install -Dm644 ${podmanPolicy} "$HOME/.config/containers/policy.json"' \
        --run 'export HOME'
    '';
  };

  # scripts/test-headless.py hands cargo only PATH, so cargo carries its own build and
  # run-time environment. Always sourcing it also keeps build-script fingerprints
  # identical across callers.
  cargo = pkgs.symlinkJoin {
    name = "cargo-with-native-environment";
    paths = [ rust ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    postBuild = ''
      wrapProgram $out/bin/cargo \
        --run 'source ${buildEnvironment}' \
        --suffix LD_LIBRARY_PATH : ${lib.escapeShellArg loadedLibraryPath} \
        --suffix XDG_DATA_DIRS : ${lib.escapeShellArg xdgDataDirs} \
        --set-default FONTCONFIG_FILE ${fontsConf} \
        --set-default STRATA_VK_ICD ${vulkanIcd} \
        --set-default TZDIR ${pkgs.tzdata}/share/zoneinfo
    '';
  };
in
pkgs.mkShell {
  # Not inputsFrom: that would pull in the package's nixpkgs Rust hooks ahead of the pinned toolchain.
  inherit (strata) buildInputs;

  packages = [
    pkgs.pkg-config
    cargo
    mise
    pkgs.python314
    pkgs.git
    pkgs.util-linux

    # The helpers the preview sandbox runs and the integrations Strata shells out to.
    pkgs.bubblewrap
    pkgs.ffmpeg-headless
    pkgs.ffmpegthumbnailer
    pkgs.imagemagick
    pkgs.libraw
    pkgs.squashfsTools
    pkgs.xdg-utils
    pkgs.xdg-terminal-exec

    # mise run test-platform: private headless sway, Xwayland and session bus.
    pkgs.sway
    pkgs.xwayland
    pkgs.dbus
    podman
  ]
  ++ lockedTools;

  env = {
    RUSTONIG_SYSTEM_LIBONIG = true;
    LD_LIBRARY_PATH = loadedLibraryPath;
    FONTCONFIG_FILE = "${fontsConf}";
    STRATA_VK_ICD = vulkanIcd;
    XDG_DATA_DIRS = xdgDataDirs;
    TZDIR = "${pkgs.tzdata}/share/zoneinfo";
    # mise runs tasks only; every tool comes from this shell.
    MISE_DISABLE_TOOLS = lib.concatStringsSep "," (builtins.attrNames miseConfig.tools);
    MISE_AUTO_INSTALL = "false";
    MISE_EXEC_AUTO_INSTALL = "false";
    MISE_TASK_RUN_AUTO_INSTALL = "false";
    MISE_NOT_FOUND_AUTO_INSTALL = "false";
    # .release/assemble.sh trains rerere from earlier release merges.
    GIT_RERERE_TRAIN = "${pkgs.git}/share/git/contrib/rerere-train.sh";
  };

  shellHook = ''
    if root="$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null)"; then
      export MISE_TRUSTED_CONFIG_PATHS="$(dirname "$root")"
    fi
  '';
}
