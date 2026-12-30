pkgs: url: names:
let
  inherit (pkgs) lib;
  inherit (pkgs.stdenv.hostPlatform) system;
  offered = (builtins.getFlake url).legacyPackages.${system};

  settled =
    name:
    let
      set = offered.${name};
      tried = builtins.tryEval (if set ? kernel && set ? extend then set.kernel.version else null);
    in
    if tried.success then tried.value else null;
in
lib.filterAttrs (_: version: version != null) (lib.genAttrs names settled)
