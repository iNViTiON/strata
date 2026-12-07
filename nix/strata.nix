{
  lib,
  callPackage,
  ffmpeg-headless,
  xdg-terminal-exec,
  revision,
  shortRevision,
}:
(callPackage ../package.nix {
  ffmpeg = ffmpeg-headless;
  rarSupport = true;
  buildCommit = revision;
}).overrideAttrs
  (
    final: prev: {
      version = "${prev.version}+fork.${shortRevision}";
      __intentionallyOverridingVersion = true;

      # Its update notice follows upstream's `stable` branch, not this fork.
      STRATA_UPDATER = "disabled";

      # The portal and FileManager1 services belong to the package here, so
      # xdg.portal.extraPortals and environment.systemPackages are enough.
      postInstall = prev.postInstall + ''
        install -Dm644 data/io.github.lgse.Strata.FileManager1.service \
          "$out/share/dbus-1/services/io.github.lgse.Strata.FileManager1.service"
        substituteInPlace "$out/share/dbus-1/services/io.github.lgse.Strata.FileManager1.service" \
          --replace-fail /usr/bin/strata "$out/bin/strata"
        install -Dm644 data/portal/strata.portal \
          "$out/share/xdg-desktop-portal/portals/strata.portal"
        install -Dm644 data/portal/org.freedesktop.impl.portal.desktop.strata.service.in \
          "$out/share/dbus-1/services/org.freedesktop.impl.portal.desktop.strata.service"
        substituteInPlace "$out/share/dbus-1/services/org.freedesktop.impl.portal.desktop.strata.service" \
          --replace-fail @STRATA_EXECUTABLE@ "$out/bin/strata"
      '';

      # "Open terminal here" prefers xdg-terminal-exec from PATH.
      preFixup = (prev.preFixup or "") + ''
        gappsWrapperArgs+=(--prefix PATH : "${lib.makeBinPath [ xdg-terminal-exec ]}")
      '';

      meta = prev.meta // {
        description = "${prev.meta.description} (iNViTiON fork release)";
        homepage = "https://github.com/iNViTiON/strata";
      };
    }
  )
