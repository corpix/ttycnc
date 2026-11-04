_: {
  projectRootFile = "flake.nix";

  programs.deadnix.enable = true;
  programs.deadnix.priority = 1;
  programs.deadnix.no-lambda-arg = true;

  programs.statix.enable = true;
  programs.statix.priority = 2;

  programs.nixfmt.enable = true;
  programs.nixfmt.priority = 3;

  programs.rustfmt.enable = true;
  programs.taplo.enable = true;
  programs.yamlfmt.enable = true;
  programs.shellcheck.enable = true;
}
