pkgs: url: fromNur: attribute:
let
  inherit (pkgs) lib;
  inherit (pkgs.stdenv.hostPlatform) system;
  flake = builtins.getFlake url;
  permissive = import pkgs.path {
    inherit system;
    config.allowUnfree = true;
  };
  repos =
    (import flake {
      pkgs = permissive;
      nurpkgs = permissive;
    }).repos;
  offered = flake.legacyPackages.${system} or { } // flake.packages.${system} or { };
in
(
  if fromNur then lib.getAttrFromPath (lib.splitString "." attribute) repos else offered.${attribute}
).drvPath
