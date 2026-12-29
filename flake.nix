{
  description = "oblong: a desktop shell for the uwc Wayland compositor, made of rectangles";

  inputs.uwc.url = "github:undrscores/uwc"; # only the test uses it
  inputs.nixpkgs.follows = "uwc/nixpkgs";

  outputs =
    {
      self,
      nixpkgs,
      uwc,
    }:
    let
      each = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
      commit = self.shortRev or self.dirtyShortRev or null;
    in
    {
      packages = each (system: {
        default = nixpkgs.legacyPackages.${system}.callPackage ./nix/package.nix { inherit commit; };
      });
      nixosModules.default = import ./nix/module.nix self;
      checks = each (system: {
        session = nixpkgs.legacyPackages.${system}.callPackage ./nix/test.nix {
          modules = [
            uwc.nixosModules.default
            self.nixosModules.default
          ];
        };
      });
    };
}
