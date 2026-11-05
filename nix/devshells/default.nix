{
  pkgs,
  treefmt,
  ...
}:
let
  runtimeLibraries = with pkgs; [
    libglvnd
    libxkbcommon
    libx11
    libxcursor
    libxi
    libxrandr
  ];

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
    xorg-server
    xdotool
    imagemagick
    treefmt
  ];
in
pkgs.mkShell {
  inherit packages;
  RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibraries;
}
