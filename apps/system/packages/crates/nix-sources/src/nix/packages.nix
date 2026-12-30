pkgs: url: omitted: names:
let
  inherit (pkgs) lib;
  inherit (pkgs.stdenv.hostPlatform) system;
  flake = builtins.getFlake url;
  offered = flake.legacyPackages.${system} or { } // flake.packages.${system} or { };

  text = value: if builtins.isString value then value else null;
  texts = value: lib.filter builtins.isString (lib.toList value);
  sets = value: lib.filter builtins.isAttrs (lib.toList value);
  fields = names: value: lib.genAttrs names (name: text (value.${name} or null));
  relative =
    file: lib.removePrefix "${flake}/" (lib.removePrefix "${toString pkgs.path}/" (toString file));

  read =
    package:
    let
      meta = package.meta or { };
    in
    {
      pname = text (package.pname or (lib.getName package));
      version = text (package.version or (lib.getVersion package));
      outputs = lib.genAttrs (package.outputs or [ ]) (_: null);
      meta = removeAttrs {
        description = text (meta.description or null);
        mainProgram = text (meta.mainProgram or null);
        homepage = texts (meta.homepage or [ ]);
        position = relative (text (meta.position or null));
        longDescription = text (meta.longDescription or null);
        unfree = meta.unfree or false == true;
        license = map (fields [
          "fullName"
          "shortName"
          "spdxId"
          "url"
        ]) (sets (meta.license or [ ]));
        maintainers = map (fields [
          "name"
          "github"
          "email"
        ]) (sets (meta.maintainers or [ ]));
        platforms = texts (meta.platforms or [ ]);
      } omitted;
    };

  isProgram = value: lib.isDerivation value && !(value ? modDirVersion);

  settled =
    name:
    let
      package = offered.${name};
      found = if isProgram package then read package else null;
      tried = builtins.tryEval (builtins.deepSeq found found);
    in
    if tried.success then tried.value else null;
in
lib.filterAttrs (_: package: package != null) (lib.genAttrs names settled)
