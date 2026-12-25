# Builds this checkout. No hash here follows a release: Cargo.lock and
# Ghostty's own build.zig.zon.nix carry those of the dependencies.
{
  lib,
  rustPlatform,
  callPackage,
  zig_0_16,
  versionCheckHook,
  src,
  ghostty,
}:
let
  zigDeps = callPackage "${ghostty}/build.zig.zon.nix" { };
in
rustPlatform.buildRustPackage {
  pname = "hc-tui";
  version = (lib.importTOML "${src}/Cargo.toml").workspace.package.version;
  inherit src;
  cargoLock.lockFile = "${src}/Cargo.lock";

  env.ZIG = lib.getExe zig_0_16;
  postPatch = ''
    rm -rf vendor/ghostty
    cp -r ${ghostty} vendor/ghostty
    chmod -R u+w vendor/ghostty
    cp -r ${zigDeps} vendor/ghostty/zig-pkg
    chmod -R u+w vendor/ghostty/zig-pkg
  '';
  preBuild = "export ZIG_GLOBAL_CACHE_DIR=$(mktemp -d)";

  cargoBuildFlags = [
    "-p"
    "hc-tui"
  ];
  # ci.yml runs the tests; some need a terminal and /usr/bin.
  doCheck = false;
  doInstallCheck = true;
  nativeInstallCheckInputs = [ versionCheckHook ];
  postInstall = "install -Dm644 LICENSE NOTICE -t $out/share/licenses/hc-tui";

  meta = {
    description = "Terminal UI for herdr-core";
    homepage = "https://github.com/followcat/hc-tui";
    license = lib.licenses.asl20;
    mainProgram = "hc-tui";
    platforms = lib.platforms.linux;
  };
}
