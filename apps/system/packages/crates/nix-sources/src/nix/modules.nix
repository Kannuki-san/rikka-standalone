pkgs: url: names:
let
  inherit (pkgs) lib;
  flake = builtins.getFlake url;
  nixos = "${pkgs.path}/nixos";

  evaluated =
    name:
    lib.evalModules {
      specialArgs = {
        inherit pkgs;
        modulesPath = "${nixos}/modules";
        utils = import "${nixos}/lib/utils.nix" {
          inherit lib pkgs;
          config = { };
        };
      };
      modules = [
        flake.nixosModules.${name}
        { _module.check = false; }
      ];
    };

  isForeign =
    option: !(lib.any (file: lib.hasPrefix (toString pkgs.path) (toString file)) option.declarations);

  within =
    option:
    if option.type.name or "" == "submodule" then
      [ option ] ++ lib.collect lib.isOption (option.type.getSubOptions option.loc)
    else
      [ option ];

  isSwitch =
    option:
    lib.last option.loc == "enable"
    && option.type.name or "" == "bool"
    && !(option.internal or false)
    && option.visible or true != false;

  about =
    option:
    let
      description = option.description or "";
    in
    if builtins.isString description then description else description.text or "";

  switches =
    name:
    map
      (option: {
        option = lib.concatStringsSep "." option.loc;
        about = about option;
      })
      (
        lib.filter isSwitch (
          lib.concatMap within (
            lib.filter isForeign (lib.collect lib.isOption (removeAttrs (evaluated name).options [ "_module" ]))
          )
        )
      );

  settled =
    name:
    let
      tried = builtins.tryEval (
        let
          found = switches name;
        in
        builtins.deepSeq found found
      );
    in
    if tried.success then tried.value else null;
in
lib.filterAttrs (_: found: found != null) (lib.genAttrs names settled)
