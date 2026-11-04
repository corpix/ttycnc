{
  pkgs,
  treefmt,
  ...
}:
let
  packages = with pkgs; [
    coreutils
    findutils
    git
    jq
    just
    pkg-config

    cargo
    rustc
    clippy
    rustfmt
    rust-analyzer
    cargo-edit

    shellcheck
    treefmt
  ];
in
pkgs.mkShell {
  inherit packages;
  RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
}
