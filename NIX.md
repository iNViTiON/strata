# Nix development environment (fork only)

This file, `flake.nix`, `flake.lock`, `.envrc`, `nix/strata.nix`,
`nix/dev-shell.nix`, `.release/`, `.mise/tasks/release`, `.github/README.md`
(the fork's landing page) and the `sync-upstream.yml` and `assemble-release.yml`
workflows exist only on the fork's `nix-dev` branch (and `release`, built from
it). `main` mirrors `lgse/strata` exactly; never commit to it.

## Branches

| Branch | Purpose |
| --- | --- |
| `main` | Untouched mirror of upstream, fast-forwarded by the sync workflow to the latest stable release tag (or, on demand, upstream `main`'s tip) |
| `nix-dev` | `main` plus this environment; stays checked out in the main checkout |
| `release` | Generated: `nix-dev` plus the branches in `.release/branches`; never commit to it by hand |
| feature branches | Created from `main` in worktrees under `.claude/worktrees/`, using this checkout's environment |

## Using the shell

```bash
direnv allow                # once; afterwards the shell loads on cd
nix develop                 # or enter it explicitly
mise run check              # fmt, compile-features, clippy, test, deny, typos
./scripts/check.sh
./scripts/test-headless.py services::operations::tests
mise run test-platform window::   # real window tests in a private headless sway
./scripts/qa.sh --smoke     # QA scenarios in the pinned image via the shell's rootless podman
mise run dev                # or: mise run start-dev
```

The shell provides everything `mise install` would, plus what Rune needs:

- **Rust** from rust-overlay at the exact version and components in `mise.toml`
  (`tools.rust`), plus `rust-src`. After upstream bumps Rust, run
  `nix flake update rust-overlay` if the new version is not yet known.
  rust-overlay is used only here, never by the package.
- **cargo-deny, typos, cargo-watch** from the exact URLs and checksums in
  upstream's `mise.lock`, so they follow upstream bumps with no edits here.
- **mise** as the upstream static binary, because nixpkgs' version is older
  than `min_version` in `mise.toml`. Bump `version`/`hash` in
  `nix/dev-shell.nix` when upstream raises `min_version`.
- **Native libraries** read from upstream's `package.nix`, so they follow it:
  its `buildInputs` (glib, cairo, pango, poppler, fontconfig, gdk-pixbuf,
  librsvg, libxkbcommon, wayland, oniguruma, gsettings schemas) for building,
  and the run path it adds in `postFixup` (Vulkan loader, Wayland, xkbcommon,
  X11, PulseAudio, ALSA) as `LD_LIBRARY_PATH`, which the Rune window opens by
  name. The shell fails to evaluate, rather than silently dropping libraries,
  if `package.nix` stops adding that run path.
- The preview helpers (bubblewrap, ffmpeg-headless, ffmpegthumbnailer,
  ImageMagick, LibRaw, squashfs-tools, util-linux, xdg-utils,
  xdg-terminal-exec), sway, Xwayland and D-Bus (`mise run test-platform`),
  podman and Python 3.14.

The headless Rust tests (`mise run test`, `scripts/test-headless.py`) need no
display, bus or GPU. `mise run test-platform` starts sway with lavapipe, Mesa's
software Vulkan driver, which the shell selects through `STRATA_VK_ICD` (the
harness otherwise looks in `/usr/share/vulkan`). The QA scenarios and
`scripts/rune-tool.sh` run in the pinned container, as in `docs/testing.md`.

### How mise is kept off the network

mise still reads `mise.toml` for tasks, but the shell sets:

- `MISE_DISABLE_TOOLS` to every tool listed under `[tools]` in `mise.toml`
  (the `disable_tools` setting), so mise neither installs nor shims them and
  tasks use the Nix binaries on `PATH`. Prebuilt mise downloads would not run on
  NixOS anyway.
- `MISE_*_AUTO_INSTALL=false` as a second guard.
- `MISE_TRUSTED_CONFIG_PATHS` to the main checkout, which also trusts every
  worktree below it.

No mise setting is written to `mise.toml`, so upstream files stay untouched.

### The `cargo` wrapper

`scripts/test-headless.py` passes only `PATH` to its `cargo` child. The shell's
`cargo` is therefore a wrapper that:

- always sources the stdenv build environment (`PKG_CONFIG_PATH`,
  `NIX_CFLAGS_COMPILE`, `NIX_LDFLAGS`), so build scripts get identical inputs
  from every caller and nothing rebuilds when switching between scripts;
- appends the library path, the GSettings and MIME data to `LD_LIBRARY_PATH` and
  `XDG_DATA_DIRS`;
- sets `FONTCONFIG_FILE`, `STRATA_VK_ICD` and `TZDIR` when unset.

### Podman for the container scripts

`scripts/qa.sh` and `scripts/quality.sh` prefer podman, and only its
`--userns=keep-id` path keeps the bind-mounted checkout writable; rootless
Docker maps the container user to a subuid and fails with `Permission denied`
on `/workspace/target`. The shell's `podman` needs the system's setuid
`newuidmap`/`newgidmap` and a subuid range (both present), but not
`virtualisation.podman`: NixOS then has no `/etc/containers/policy.json`, and
podman reads a user policy only from `$HOME/.config/containers`. The wrapper
therefore runs podman with `HOME=~/.cache/strata-podman-home` (holding an
accept-anything policy, the NixOS default) and keeps image storage in
`~/.local/share/containers`. The scripts pull the base image pinned by their
inputs and check its input-key label; signatures are not checked.

### Hard-coded FHS paths

`sandbox::tests::staged_secrets_are_inherited_only_when_explicitly_mapped_to_stdin`
spawns `/bin/cat`, which NixOS does not provide. A per-repo `/bin` cannot be
faked without root: a private mount namespace needs an unprivileged user
namespace, which shows root-owned paths (`/`, `/nix/store`) as `nobody`, and
Strata's executable-ownership checks then fail the `portal_setup` tests. The fix
is one system-level symlink in the NixOS configuration (preferred over
`services.envfs`, which mounts FUSE over all of `/bin` and `/usr/bin`):

```nix
systemd.tmpfiles.rules = [ "L+ /bin/cat - - - - /run/current-system/sw/bin/cat" ];
```

Drop it once upstream's test resolves `cat` through `PATH`.

The package itself does not need this: it embeds store paths for `bwrap` and the
preview helpers (see [The package](#the-package)).

## Worktrees

Worktrees live in `.claude/worktrees/`, which is listed in `.git/info/exclude`
(not `.gitignore`). They check out `main`, which has no flake, so they borrow
this checkout's environment:

```bash
git worktree add .claude/worktrees/my-feature -b feat/123-my-feature main
cd .claude/worktrees/my-feature

# Either: direnv finds the parent .envrc
direnv exec . mise run check

# Or: point Nix at the main checkout explicitly
nix develop /home/hisoft/Documents/strata -c mise run check
```

Shells that do not run direnv hooks (for example Claude sessions) must use one
of the explicit forms above. Commands run in the worktree's directory, so
`cargo` builds the worktree's sources into its own `target/`.

Remove a worktree with `git worktree remove .claude/worktrees/my-feature`.

## Keeping `nix-dev` in sync

`.github/workflows/sync-upstream.yml` runs every six hours and on demand. It
fast-forwards `main` to upstream's latest stable release tag (`vX.Y.Z`; release
candidates and nightlies are ignored), rebases `nix-dev` onto it and pushes both
atomically with `--force-with-lease`. `main` never moves backwards: when it is
already at or past that tag (for example after a tip sync), the run does
nothing. On a conflict it pushes nothing and opens (or updates) an issue
labeled `sync-conflict` with resolution steps.

To follow upstream `main`'s tip instead, run the workflow manually with
`main_tip` enabled:

```bash
gh workflow run sync-upstream.yml -R iNViTiON/strata -f main_tip=true
```

Because the workflow rewrites `nix-dev`, update the local checkout after a sync:

```bash
git fetch origin
git reset --keep origin/nix-dev    # while nix-dev is checked out
git branch -f main origin/main
```

A rebase conflict confined to `flake.lock` (upstream bumped nixpkgs while the
fork pins other inputs) is resolved by the workflow: it takes upstream's lock,
copies back the nodes only the fork pins (`.release/merge-flake-lock.py`, which
keeps their revisions), runs `nix flake lock` to verify the result and continues
the rebase. Every other conflict opens the issue as before.

Keep fork-only changes in new files where possible. The upstream files touched
are `flake.nix` (the `rust-overlay` input, the `devShells` output, the fork's
package and its overlay, all delegating to `nix/`, and the cache in
`nixConfig`), `flake.lock` and one `.gitignore` line (`/.direnv/`). `package.nix` is never edited, so upstream's
packaging changes arrive without conflicts.

## Releases

`release` is what the NixOS configuration installs. It is rebuilt from scratch,
never edited: `nix-dev`, then each branch in `.release/branches` merged in
order with `--no-ff`, then a commit recording `.release/manifest` (the SHAs of
`nix-dev` and every merged branch). Every published build is tagged
`fork-release-YYYYMMDD-N`, so a revision pinned in a `flake.lock` stays
fetchable after `release` is force-pushed.

### The package

`nix build .#strata` (also `.#default`) builds `package.nix` from this tree.
`nix/strata.nix` calls upstream's `package.nix` and adjusts it, so nothing in
`package.nix` is copied or patched:

- the version is `<Cargo version>+fork.<short revision>`;
- `ffmpeg-headless` replaces the full FFmpeg in the preview helpers;
- `xdg-terminal-exec` is on the wrapper's `PATH`, which Strata's terminal
  launcher prefers;
- `rarSupport = true`; UnRAR is statically linked and unfree, and the flake
  allows unfree for `strata` only;
- the updater is disabled (`STRATA_UPDATER=disabled`): upstream's package
  reports new versions from upstream's `stable` branch, not from this fork; so
  are the runtime integration installers (`STRATA_INTEGRATIONS=package`).

It is a plain `rustPlatform` build from `Cargo.lock` (no `cargoHash`, no crane,
no separate dependency derivation), with Rune and its forks fetched as git
dependencies by Nix.

**Differences from upstream's package.** Upstream ships the portal and
FileManager1 D-Bus service files only as the separate derivations
`strata.fileChooserPortal` and `strata.fileManagerService`, so that installing
the package does not claim the `org.freedesktop.FileManager1` bus name. The
fork's package has always installed them in the package itself and does so
still: `share/xdg-desktop-portal/portals/strata.portal` and
`share/dbus-1/services/*.service`, with `Exec` pointing at the wrapper. With
`environment.systemPackages = [ strata ]` and
`xdg.portal.extraPortals = [ strata ]`, the portal works without further
options, but Strata then answers "Open file location" for everyone on the
system. Use `strata.fileManagerService` and `strata.fileChooserPortal` from
upstream's README instead if that is unwanted. The `strata-deps` output and
the cached dependency derivation are gone, and the updater marker is upstream's
(`manager = "Nix"`, `package = "strata"`).

The sandbox needs no patches any more. `STRATA_SANDBOX_PATH`, `_ROOT`,
`_PRLIMIT` and `_GDK_PIXBUF_MODULE_FILE` bind the store instead of `/usr`;
`STRATA_TRUSTED_COMMAND_PATH` makes `bwrap` resolve to the store's bubblewrap
(`crates/strata-core/src/trusted_command.rs`), so it works without
`bubblewrap` in `environment.systemPackages`; and the preview sandbox binds
`/run/opengl-driver` itself for hardware media drivers
(`bind_media_devices` in `crates/strata-preview/src/sandbox/command.rs`).

Strata 1.3 draws with Rune on Vulkan (wgpu), not GTK. On NixOS the GPU driver
comes from the system: enable `hardware.graphics.enable = true` (and the
vendor's driver), or the window opens without a usable adapter. The package
adds the loader and the Wayland, X11, xkbcommon and sound libraries to the
binary's run path, so no `LD_LIBRARY_PATH` is needed; there is no GTK or
GStreamer in the closure.

To install it from the NixOS configuration:

```nix
inputs.strata.url = "github:iNViTiON/strata/release";

# in an overlay
strata = inputs.strata.packages.${prev.stdenv.hostPlatform.system}.strata;

# the fork's binary cache
nix.settings = {
  substituters = [ "https://invition.cachix.org" ];
  trusted-public-keys = [ "invition.cachix.org-1:UBnayz18duoQrchGIMu740K49/WVsaa8dThirDR/Hd4=" ];
};

hardware.graphics.enable = true;
```

`nix flake update strata` then picks up the latest release. The VA-API bind is
already in the package; do not add it again in an overlay.

The flake provides the package and the dev shell for `x86_64-linux` and
`aarch64-linux`, but CI builds only `x86_64-linux`, so `aarch64-linux` builds
from source. CI uploads every release it publishes to the `invition` Cachix
cache (only the paths cache.nixos.org does not already serve). Cachix
evicts the least recently used paths once the cache is full, so old releases
make room for new ones. A download needs the exact derivation CI built, so do
not set `inputs.nixpkgs.follows` (or override `rust-overlay`): the fork's own
`flake.lock` must drive the build. With `follows`, the package still builds,
just from source. Releases published locally with `--publish` are not uploaded;
the next CI release is.

### Adding or removing a feature

Edit `.release/branches` on `nix-dev` (order matters: a branch that builds on
another comes after it), commit, and push `nix-dev`. Feature branches must be
pushed to `origin` before they are listed: CI merges `origin/*` and fails
rather than building a release without a listed branch. Branches built on
`base/preview-seams` are rebased with it; keep that base first in the list.
`feat/preload-neighbor-previews` is built on `feat/expanded-preview`, so it comes after
it and is rebased onto it whenever that branch is rewritten.

### Rebuilding locally

Use a dedicated worktree; the script refuses to run in the `nix-dev` or `main`
checkout because it switches branches:

```bash
git worktree add --detach .claude/worktrees/release
cd .claude/worktrees/release
direnv exec . mise run release                        # local branches, no checks
direnv exec . mise run release -- --checks local      # + fmt, compile, clippy, deny, typos, scripts, tests, nix build, QA
direnv exec . mise run release -- --source origin --checks local --publish
```

`--source local` (the default) merges local branches, which works before they
are pushed. `--publish` requires `--source origin`, tags the result and pushes
`release` and the tag with `--force-with-lease`. Set `RELEASE_MEMORY_MAX=16G`
to run the heavy local checks inside a `systemd-run` memory cap.
`.release/assemble.sh --help` lists every option and exit code.

### Conflicts

Before merging, the script enables `rerere` and trains it
(`contrib/rerere-train.sh`) from the merges of the published `release` and the
latest tags, so every conflict resolved in an earlier release is replayed. A
merge is committed automatically only when `rerere` resolved every hunk. When
it stops:

1. Resolve the listed files. If the right result depends on what a feature is
   meant to do, ask that branch's owner.
2. `git add` them and `git commit --no-edit`; `rerere` records the resolution.
3. Run the script again. It starts from `nix-dev`, discards the half-built
   branch and replays the recorded resolution.
4. Publish that rebuild. CI has no `rr-cache` of its own and learns the
   resolution only from published release merges.
5. A local publish uploads nothing to Cachix or GitHub Releases, and CI then
   sees a matching manifest and skips. Have CI rebuild it:
   `gh workflow run assemble-release.yml -R iNViTiON/strata --ref nix-dev -f force=true`.

A conflict that keeps returning belongs in the feature branch: rebase it and
drop the resolution.

### CI

`.github/workflows/assemble-release.yml` ("Assemble fork release") runs after
a successful "Sync upstream", every six hours, and on demand:

1. `assemble` merges from `origin/*` (`assemble.sh --candidate`), skipping the
   run when the published manifest already matches, and pushes the result to
   `release-candidate`. On a conflict it stops and reports the files.
2. In parallel, on that one commit: `checks` (upstream's pinned-container
   `scripts/quality.sh all` plus the `deny`, `typos` and `scripts` mise tasks),
   `nix` (the package and its integration derivations for x86_64)
   and `binaries` (the x86_64 archive).
3. `sign`, after `binaries`: signs the update manifest that the in-app updater
   and `install.sh` require (see [Signed releases](#signed-releases)).
4. `publish`, only when all of them pass: uploads the packages to Cachix
   (`CACHIX_AUTH_TOKEN`, `CACHIX_SIGNING_KEY`), attests the archives, then
   moves `release` and pushes both tags with `SYNC_PAT` (`GITHUB_TOKEN` cannot
   push commits that touch workflows), deletes the candidate and publishes the
   GitHub Release with the signed manifest beside the archives.

Nothing reaches `release`, the tags, Cachix or the Releases page from a
candidate that failed. The `nix` jobs therefore upload nothing themselves:
they export the store paths no cache serves yet as an artifact, and `publish`
imports and uploads them. `release` moves only after those uploads worked, so
a failure before that changes nothing and the next run retries; if only the
GitHub Release is missing afterwards, "Re-run failed jobs" creates it. Any
failure opens or updates an issue labeled `release-failed`.

A `push` trigger on feature branches cannot work: GitHub reads it from the
pushed branch's copy of the workflow, and feature branches come from `main`;
the schedule picks their pushes up instead.

Upstream's publishing workflows cannot fire from `release` or its tags:
`release.yml` is `workflow_dispatch` only, and `ci.yml`, `packaging.yml`,
`integrations.yml`, `rpm.yml`, `test-image.yml` and `publish-aur.yml` trigger
only on pushes to upstream's `main` and `strata-next` branches or pull
requests, `discord-triage.yml` is a schedule and `publish-copr.yml` is called by
the release. None has a tag, `create` or `release` trigger.

On top of that, every upstream workflow is disabled in the fork's Actions
settings (`gh workflow disable`; `discord-triage.yml` would otherwise run every
five minutes); only "Sync upstream" and "Assemble fork release" run. The setting is per workflow file, so a workflow upstream adds
later starts out enabled: disable it with
`gh workflow disable <file> -R iNViTiON/strata`.

### Binaries for other distributions

Every published release also gets a version tag in upstream's nightly form,
`v<next patch>-nightly.YYYYMMDD[.N]` (computed by `scripts/release_version.py`),
because the in-app updater and `install.sh` only understand that grammar. The
workflow's `binaries` jobs build it natively on Ubuntu for x86_64,
exactly like upstream's `release.yml` (same development libraries, the same
checks that the binary has no QA or Rune tooling mode, same archive names and
layout, with
`STRATA_RELEASE_TAG`, `STRATA_BUILD_KIND=nightly` and the commit baked in),
and `publish` attests the archives and creates a GitHub Release marked latest.

`fork/distribution` (from `main`, last in `.release/branches`, never
upstreamed) points the updater, its Settings links and `install.sh` at this
fork, has `install.sh` accept the nightly tags, and makes Nightly the default
update channel, since the fork publishes nothing else. Users coming from an
upstream install keep their saved channel and must choose Nightly once in
Settings. The Nix package ignores all of this: it is built without the
updater.

### Signed releases

The updater and `install.sh` refuse a release without a manifest signed by a
key in their trust store, so `sign` runs in the `release-signing` environment
(limit its deployment branches to `nix-dev`), which holds `UPDATE_SIGNING_KEY`
and, during a rotation, `UPDATE_SIGNING_KEY_NEXT`. It checks out `nix-dev`, never
the candidate, and signs the archives `binaries` built for
`iNViTiON/strata`. Upstream's signer always names `lgse/strata`, so the job
signs with a private copy whose repository is replaced (the replacement must
match exactly once, so an upstream change to the script fails the job instead
of signing the wrong identity).

`.release/update-keys.json` is the signer's trust store. It must equal the
candidate's `data/update-keys.json`, which `fork/distribution` sets together with
`RELEASE_PUBLIC_KEYS` in `install.sh`; `sign` fails when they differ. To rotate a
key, change all three on the same release (`fork/distribution` and this file),
following `docs/signed-updates.md`.

### Rolling back

Point the NixOS input at a tag instead of the branch:

```nix
inputs.strata.url = "github:iNViTiON/strata/fork-release-20261001-1";
```

or rebuild with the old revision locked:
`nix flake lock --override-input strata github:iNViTiON/strata/<tag>`. To move
`release` itself back, push the tag over it:

```bash
git push --force-with-lease origin fork-release-20261001-1^{commit}:refs/heads/release
```

The next CI run rebuilds it from the current branches unless the manifest
matches, so fix or delist the offending branch first.
