{
  inputs = {
    omnixiah.url = "tarball+https://git.tatikoma.dev/omnixiah/omnixiah/archive/master.tar.gz";

    overlay.url = "tarball+https://git.tatikoma.dev/infra/overlay/archive/master.tar.gz";
    overlay.inputs.omnixiah.follows = "omnixiah";
  };

  outputs =
    {
      self,
      omnixiah,
      overlay,
      ...
    }:
    let
      inherit (omnixiah.inputs) flake-utils treefmt-nix;
      inherit (flake-utils.lib)
        eachSystem
        allSystems
        ;

      overlays = {
        default = import ./nix/overlays/default.nix self;
      };

      mkSystems = eachSystem allSystems;
      mkArch =
        arch:
        let
          inherit (omnixiah.lib) composeManyExtensions;

          pkgs = omnixiah.pkgs.${arch}.extend (composeManyExtensions [
            overlays.default
            overlay.overlays.default
          ]);

          treefmtEval = treefmt-nix.lib.evalModule pkgs ./nix/treefmt.nix;
        in
        {
          packages = {
            default = pkgs.ttycnc;
            inherit (pkgs) ttycnc;
            ttycnc-armv7l = pkgs.pkgsCross.armv7l-hf-multiplatform.ttycnc;
          };

          formatter = treefmtEval.config.build.wrapper;

          checks = {
            formatting = treefmtEval.config.build.check self;
          };

          devShells.default = import ./nix/devshells/default.nix {
            inherit pkgs;
            treefmt = treefmtEval.config.build.wrapper;
          };
        };
    in
    (mkSystems mkArch)
    // {
      inherit overlays;
    };
}
