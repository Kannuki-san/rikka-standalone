---
title: Rikka 写入的选项
description: 由 Rikka 的“设置”和“软件包”应用管理的 NixOS 选项。
---

“设置”和“软件包”应用会将以下选项写入 `rikka/` 中的模块。

:::caution
在 Rikka 中更改某个选项之前，请先删除你自己的定义。两处定义的优先级相同，NixOS 会报告冲突。
:::

| Rikka 中的位置   | 选项                                                                                                                                                                                                        |
| ---------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 用户             | `users.users.<you>.description`                                                                                                                                                                             |
| 系统             | `networking.hostName`、`boot.loader.systemd-boot.configurationLimit`、`nix.gc.*`、`nix.optimise.automatic`、`nix.settings.experimental-features`、`nixpkgs.config.allowUnfree`                              |
| 日期和时间       | `time.timeZone`、`time.hardwareClockInLocalTime`、`services.automatic-timezoned.enable`、`services.timesyncd.enable`、`networking.timeServers`                                                              |
| 语言与地区、键盘 | `i18n.defaultLocale`、`i18n.extraLocaleSettings.LC_MESSAGES`、`services.xserver.xkb.layout`、`services.xserver.xkb.variant`、`console.useXkbConfig`、`console.earlySetup`、`i18n.inputMethod.fcitx5.addons` |
| 电源和电池       | `services.logind.settings.Login.*`、`services.upower.*`                                                                                                                                                     |
| 远程桌面         | `networking.firewall.allowedUDPPorts`、`networking.firewall.interfaces.tailscale0.allowedUDPPorts`                                                                                                          |
| 软件包           | `environment.systemPackages`、你安装的 `programs.*` 和 `services.*`、`rikka.apps.*`                                                                                                                         |

`environment.systemPackages` 这类列表会与你自己的定义合并，因此不会冲突。

## 第三方软件源

“软件包”应用会将系统使用的软件源保存到 `rikka/sources.nix`。对于每个软件源，Rikka 会将其
软件包添加到 `environment.systemPackages`，导入你打开的 NixOS 模块并启用相应选项，并将其二进制缓存
添加到 `nix.settings.substituters` 和 `nix.settings.trusted-public-keys`。你选择的内核会覆盖
`boot.kernelPackages`。

每个软件源的版本固定在此文件中，而不是 `flake.lock` 中。从“软件包”应用更新时会更新这些版本，
`nix flake update` 则不会。
