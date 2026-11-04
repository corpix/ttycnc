self: _final: prev:
let
  inherit (builtins)
    fromTOML
    path
    readFile
    ;

  manifest = fromTOML (readFile "${self}/Cargo.toml");
in
{
  ttycnc = prev.rustPlatform.buildRustPackage {
    pname = "ttycnc";
    version = "${manifest.package.version}-${self.shortRev or (self.dirtyShortRev or "unknown")}";
    src = path {
      path = "${self}";
      name = "ttycnc-src";
      filter = prev.nix-gitignore.gitignoreFilter (
        readFile "${self}/.gitignore"
        + ''
          /nix
          /flake.nix
          /flake.lock
        ''
      ) "${self}";
    };
    cargoLock.lockFile = "${self}/Cargo.lock";

    postFixup = ''
      patchelf --add-rpath ${
        prev.lib.makeLibraryPath (
          with prev;
          [
            libglvnd
            libxkbcommon
            libx11
            libxcursor
            libxi
            libxrandr
          ]
        )
      } $out/bin/ttycnc
    '';

    meta = {
      description = "CNC controller for Grbl on small screens";
      mainProgram = "ttycnc";
    };
  };
}
