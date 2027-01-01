# Rikka NT → Arch/CachyOS: 移植計画とビルド試作

長期目標はディストリビューション非依存の Rikka NT。Arch/CachyOS は初期検証対象で、PKGBUILD は配布手段の一つです。現段階では上流のランタイムソースは変更せず、検証環境の準備とビルド試作だけを保存します。将来的に XnuLinux / ApkLayer と疎結合で統合します。

調査日: 2027-01-01 JST
基準: https://github.com/project-rikka/rikka/tree/493cfef80ef90607ce63737c1224afacf973d353

**未ビルドの実験用成果物です。** PKGBUILDは初回の問題切り分け用。現用OSにインストールする前に、ソースとビルドログを確認してください。現在の調査環境はDebian 13でRust・makepkg・実GPU/Wayland環境がなく、GitHubへの直接git通信も証明書エラーで失敗。GitHub公開APIを用いてソースと依存を静的調査しました。

## Stage 0: ホスト確認
通常ユーザーのテストアカウントで `bash check-host.sh`。Linux 6.14以降のntsync、Waylandセッション、Mesa/Vulkanを確認。/dev/ntsyncが未存在ならカーネル設定とモジュールを確認し、必要な場合だけ管理者がmodprobe ntsync。アクセス権は既存のudev/グループポリシーに従い、全員書き込み可能にしない。/dev/kvmはring0機能のため別途確認。WindowsアプリはLinuxユーザーと同じ権限で動き得るため、信頼できる自作プログラムだけで開始する。

## Stage 1: ビルド
PKGBUILDは保守的な依存候補集合を宣言。Archのパッケージ更新に伴う名称・バージョン差も確認する。
```sh
rustup toolchain install nightly-2026-12-14 --profile minimal --component rustfmt,clippy,rustc-codegen-cranelift-preview
makepkg -s --log
```
makepkgはユーザー権限で実行。まだ -i を付けない。PKGBUILDがGit取得とCargo fetchを行う。GPUやWindows資産は使わない。

直接Cargoで調査する場合:
```sh
git clone https://github.com/project-rikka/rikka.git
cd rikka
git checkout --detach 493cfef80ef90607ce63737c1224afacf973d353
export RIKKA_SLANGC="$(command -v slangc)"
cargo +nightly-2026-12-14 metadata --locked --format-version 1 > metadata.json
cargo +nightly-2026-12-14 tree --locked --target x86_64-unknown-linux-gnu -e normal,build -p rikka-nt
cargo +nightly-2026-12-14 build --locked --release -p rikka-nt-ring0
cargo +nightly-2026-12-14 check --locked -p rikka-nt-kernel --lib
cargo +nightly-2026-12-14 build --locked --release -p rikka-nt
```
上流RIKKA.mdは独自のcargo rikkaを前提とするため直接Cargoは未保証。失敗したbuild.rsを特定して、必要な生成処理だけ代替する。Cargo.lockを維持し、ワークスペースを先に削らない。Cargo metadata/treeで依存再確定する。

## Stage 2: ビルド差分の解消
- rust-toolchain.tomlと.cargo/config.tomlのnightly/不安定機能を維持。ring0の独自リンクオプションを変更しない。
- RIKKA_SLANGCを指定。シェーダーコンパイル失敗時は上流のLinux側Slangバージョン・設定を特定して一致させる。
- PipeWire: nix/packages/pipewire-bindings.nixの生成処理と通常のbindgenを比較。pkg-config・clangで解決できなければ生成設定をArch側へ移植。
- FFmpeg: nix/packages/ffmpeg.nixとrikka-ffmpegの動的ロード対象SONAME、シンボル、構造体レイアウトを比較。未対応ABIへ無理なsymlinkを作らない。
- readelf -dWでDT_NEEDED、RUNPATH、RPATHを確認。動的ロードは実行テストも必要。
- /usr/bin/rikka-nt と /usr/lib/rikka/nt/rikka-nt-ring0 を配置。開発時は RIKKA_NT_RING0_PATH をディレクトリに指定。Nix storeへの硬直した参照を残さない。

## Stage 3: Windows環境の準備
本体だけではWindowsベースを自動準備しない。既存 rikka windows prepare --language ja-JP のコードを切り出す。最初はユーザー向けProvision + Launcherの依存ランタイム準備を再利用する専用CLIを新設（仮名 rikka-ntctl）。
- ユーザーベース: ~/.local/share/rikka/windows、共有ベース: /var/lib/rikka/windows、キャッシュ: ~/.cache/rikka/nt（XDGで変動）。
- RIKKA_NT_ROOTは準備済みWindowsツリー用。適当なDLL群を入れるだけでは不十分。
- Launcher::startやデスクトップファイル等の `rikka windows run` 呼び出しを専用CLIに切り替える。既存のrikkaバイナリを上書きしない。
- 上流の共有用WindowsSetup1 D-Bus・systemd・polkit・sysusers定義は後日オプションパッケージとして移植。初期段階では不要。
- Windowsのベースや再配布条件の異なるDLL等はパッケージに含めない。ユーザー自身が利用権限を確保して準備。
- 初回取得の推定規模: ベース約2.65GB、展開約6.65GB。追加ランタイム約430MB、展開約1.5GB（上流ソースの見積り）。

## Stage 4: 実機検証の順序
1. 自作PEコンソール（exit code、ファイルI/O、スレッド、待機、子プロセス）。
2. 自作Win32 GUI（ウィンドウ・フォーカス・リサイズ・IME・クリップボード・DnD）。
3. GNOME Wayland、次にHyprlandとKDEで同一プログラムを比較。wayland-infoでプロトコル一覧。
4. AMD RX 7900 XTXの場合はMesa RADV/vulkan-radeonでVulkan、自作D3Dテスト、音声・動画。既存Mesaは置き換えない。
5. ライセンス上問題ないフリーソフトでインストーラ、起動、終了、再起動、アンインストールを確認。
6. ring0/KVMは最後に別テスト。カーネルドライバー対応とユーザーモードのVM不要性は区別する。アンチチートの動作は未保証。

## Stage 5: 配布と拡張
- 上流リポジトリはGPL-3.0表記。ファイル単位の例外・only/or-later・第三者クレートを別途精査。配布するGPL対象バイナリには対応ソースと変更内容、ライセンス等の条件を満たす。
- パッケージを最終的に rikka-nt（実行）、rikka-nt-provision（準備）、rikka-nt-setup-service（任意共有）に分ける。初期は単一pkgb。
- XnuLinux/ApkLayerは実装を混ぜず、個別のパッケージとABIランチャーにする。共通起動サービスは実行形式識別、XDG、デスクトップ登録、ファイル選択、ログ、更新のみ担当。LinuxホストのWayland、PipeWire、Vulkan、VFSを共有し、互換レイヤー内のファイル名前空間・権限は別にする。APKのインストールだけでは実行基盤の互換性は保証されない。Mach-OのARM64/x86_64も別問題。

## 主要根拠
- system/rikka-nt/{Cargo.toml,src/main.rs,src/place.rs}
- system/rikka-nt-ring0/build.rs
- crates/nt/rikka-nt-launch/src/host.rs
- crates/nt/rikka-nt-provision/src/lib.rs
- system/rikka-cli/src/commands/windows/mod.rs
- crates/foundation/{rikka-wayland,rikka-wayland-client}/Cargo.toml
- crates/nt/rikka-nt-win32k/src/display/
- crates/graphics/rikka-shader-build/src/package.rs
- nix/dist/runtime.nix, nix/packages/pipewire-bindings.nix, nix/packages/ffmpeg.nix
- rust-toolchain.toml, .cargo/config.toml, RIKKA.md, LICENSE

静的依存集計: lock上の全条件込み閉包はrikka-nt 435パッケージ（ローカル122）。Linux向け通常・ビルド依存のローカルクレートは約106（manifest解析の概算、Cargo自身の解決結果ではない）。RikkaコンポジタはWaylandクレートのdev-dependenciesに確認され、通常ビルドで必須とは見えない。
