pkgs: url: kernel: driver:
let
  inherit (pkgs) lib;
  inherit (pkgs.stdenv.hostPlatform) system;
  set = (builtins.getFlake url).legacyPackages.${system}.${kernel};
in
[ set.kernel.drvPath ]
++ map (path: (lib.getAttrFromPath (lib.splitString "." path) set).drvPath) driver
