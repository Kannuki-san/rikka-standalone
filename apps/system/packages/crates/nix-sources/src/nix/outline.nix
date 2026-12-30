pkgs: url:
let
  inherit (pkgs) lib;
  inherit (pkgs.stdenv.hostPlatform) system;
  flake = builtins.getFlake url;
  config = (import "${flake}/flake.nix").nixConfig or { };

  own = flake.packages.${system} or { };
  legacy = flake.legacyPackages.${system} or { };
  holdsNixpkgs = legacy ? stdenv && legacy ? callPackage;
  beside = if holdsNixpkgs then { } else legacy;

  listed = name: lib.concatMap (lib.splitString " ") (lib.toList (config.${name} or [ ]));
in
{
  packages = lib.attrNames (if own == { } then beside else own);
  kernels = lib.filter (lib.hasPrefix "linuxPackages") (lib.attrNames beside);
  modules = lib.attrNames (flake.nixosModules or { });
  caches = listed "substituters" ++ listed "extra-substituters";
  keys = listed "trusted-public-keys" ++ listed "extra-trusted-public-keys";
}
