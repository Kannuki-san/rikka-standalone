---
title: Options Rikka writes
description: NixOS options managed by Rikka's Settings and Packages apps.
---

The Settings and Packages apps write these options to the modules in `rikka/`.

:::caution
Before you change an option in Rikka, remove your own definition of it. The
definitions have the same priority, so NixOS reports a conflict.
:::

| Where in Rikka              | Options                                                                                                                                                                                                     |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Users                       | `users.users.<you>.description`                                                                                                                                                                             |
| System                      | `networking.hostName`, `boot.loader.systemd-boot.configurationLimit`, `nix.gc.*`, `nix.optimise.automatic`, `nix.settings.experimental-features`, `nixpkgs.config.allowUnfree`                              |
| Date & time                 | `time.timeZone`, `time.hardwareClockInLocalTime`, `services.automatic-timezoned.enable`, `services.timesyncd.enable`, `networking.timeServers`                                                              |
| Language & region, Keyboard | `i18n.defaultLocale`, `i18n.extraLocaleSettings.LC_MESSAGES`, `services.xserver.xkb.layout`, `services.xserver.xkb.variant`, `console.useXkbConfig`, `console.earlySetup`, `i18n.inputMethod.fcitx5.addons` |
| Power & battery             | `services.logind.settings.Login.*`, `services.upower.*`                                                                                                                                                     |
| Remote desktop              | `networking.firewall.allowedUDPPorts`, `networking.firewall.interfaces.tailscale0.allowedUDPPorts`                                                                                                          |
| Packages                    | `environment.systemPackages`, the `programs.*` and `services.*` you install, `rikka.apps.*`                                                                                                                 |

Lists such as `environment.systemPackages` are merged with your own and do not
conflict.

## Third-party repositories

Packages keeps the repositories your system uses in `rikka/sources.nix`. For each one,
Rikka adds its packages to `environment.systemPackages`, imports the NixOS modules you
switch on and enables their options, and adds its binary caches to
`nix.settings.substituters` and `nix.settings.trusted-public-keys`. A kernel you choose
there overrides `boot.kernelPackages`.

Each repository is pinned to one revision in that file, not in `flake.lock`. Updating
from the Packages app moves the pins; `nix flake update` does not.
