---
title: Rikka が書き込むオプション
description: 「設定」アプリと「パッケージ」アプリが管理する NixOS のオプション。
---

「設定」アプリと「パッケージ」アプリは、次のオプションを `rikka/` 内のモジュールに書き込みます。

:::caution
Rikka で変更する前に、自分の設定から同じオプションの定義を削除してください。定義の優先度が
同じため、競合エラーになります。
:::

| Rikka での場所         | オプション                                                                                                                                                                                                  |
| ---------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| ユーザー               | `users.users.<you>.description`                                                                                                                                                                             |
| システム               | `networking.hostName`、`boot.loader.systemd-boot.configurationLimit`、`nix.gc.*`、`nix.optimise.automatic`、`nix.settings.experimental-features`、`nixpkgs.config.allowUnfree`                              |
| 日付と時刻             | `time.timeZone`、`time.hardwareClockInLocalTime`、`services.automatic-timezoned.enable`、`services.timesyncd.enable`、`networking.timeServers`                                                              |
| 言語と地域、キーボード | `i18n.defaultLocale`、`i18n.extraLocaleSettings.LC_MESSAGES`、`services.xserver.xkb.layout`、`services.xserver.xkb.variant`、`console.useXkbConfig`、`console.earlySetup`、`i18n.inputMethod.fcitx5.addons` |
| 電源とバッテリー       | `services.logind.settings.Login.*`、`services.upower.*`                                                                                                                                                     |
| リモートデスクトップ   | `networking.firewall.allowedUDPPorts`、`networking.firewall.interfaces.tailscale0.allowedUDPPorts`                                                                                                          |
| パッケージ             | `environment.systemPackages`、インストールした `programs.*` と `services.*`、`rikka.apps.*`                                                                                                                 |

`environment.systemPackages` などのリストは、自分の定義と結合されるため競合しません。

## サードパーティーのリポジトリ

「パッケージ」アプリは、システムで使うリポジトリを `rikka/sources.nix` に保存します。
Rikka はリポジトリごとに、パッケージを `environment.systemPackages` に追加し、オンにした
NixOS モジュールを読み込んでオプションを有効にし、バイナリキャッシュを
`nix.settings.substituters` と `nix.settings.trusted-public-keys` に追加します。選んだ
カーネルは `boot.kernelPackages` を上書きします。

各リポジトリの版は、`flake.lock` ではなくこのファイルに固定されます。「パッケージ」アプリから
更新すると新しい版に変わりますが、`nix flake update` では変わりません。
