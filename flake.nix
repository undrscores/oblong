{
  description = "oblong: a desktop shell for the uwc Wayland compositor, made of rectangles";

  inputs.uwc.url = "github:undrscores/uwc"; # only the test uses it
  inputs.nixpkgs.follows = "uwc/nixpkgs";
  inputs.teken.url = "github:undrscores/teken"; # draws on screenshots: the NixOS module brings it
  inputs.teken.inputs.uwc.follows = "uwc";
  inputs.teken.inputs.nixpkgs.follows = "nixpkgs";

  outputs =
    {
      self,
      nixpkgs,
      uwc,
      teken,
    }:
    let
      each = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
      test =
        file: more: system:
        nixpkgs.legacyPackages.${system}.callPackage file (
          {
            modules = [
              uwc.nixosModules.default
              self.nixosModules.default
            ];
          }
          // more
        );
      commit = self.shortRev or self.dirtyShortRev or null;
    in
    {
      packages = each (system: {
        default = nixpkgs.legacyPackages.${system}.callPackage ./nix/package.nix { inherit commit; };
      });
      nixosModules.default = import ./nix/module.nix self teken;
      checks = each (system: {
        session = test ./nix/test.nix { share = "${uwc}/nix/share.py"; } system;
        devices = test ./nix/devices.nix { } system;
        greeter = test ./nix/greeter.nix { } system;
      });
    };
}
