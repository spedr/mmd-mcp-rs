<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/spedr/mmd-mcp-rs/main/docs/assets/logo-dark.svg">
    <img src="https://raw.githubusercontent.com/spedr/mmd-mcp-rs/main/docs/assets/logo-light.svg" alt="mmd-mcp-rs" width="440">
  </picture>
</h1>

[English](https://github.com/spedr/mmd-mcp-rs/blob/main/README.md) | 日本語

**AI エージェントから MikuMikuDance を高速かつ手軽に操作できる MCP サーバーです。**

モデルやモーションの読み込み、キーフレームの登録、画像の撮影、動画の出力に対応しています。MMD の内部で動作します。

- **高速**: モデルの読み込みは約 0.5 秒、1,000 個のキーフレームの登録は約 0.15 秒です。
- **手軽**: 必要なのは 2 つのファイルだけです。ダイアログの操作は不要で、エージェントの作業中も MMD を使えます。

## インストール

64 ビット版 Windows と [MikuMikuDance](https://sites.google.com/view/vpvp/) **9.32 x64** が必要です。ほかのバージョンでは動作しません。

1. [最新リリース](https://github.com/spedr/mmd-mcp-rs/releases/latest)の zip を展開します。2 つのファイルは同じフォルダーに置いてください。
2. MCP クライアントにサーバーを登録します。パスは環境に合わせて変更してください。

```json
{
  "mcpServers": {
    "mmd": {
      "command": "C:\\mmd-mcp-rs\\mmd-mcp-rs.exe",
      "args": ["C:\\MikuMikuDance_v932x64\\MikuMikuDance.exe"]
    }
  }
}
```

Claude Code の場合:

```powershell
claude mcp add --scope user mmd "C:\mmd-mcp-rs\mmd-mcp-rs.exe" "C:\MikuMikuDance_v932x64\MikuMikuDance.exe"
```

あとはエージェントに頼むだけです。例:「UserFile\Model のミクを読み込んで、2 回うなずかせて、画像を見せて」。MMD がすでに開いている場合は、そのウィンドウで作業します。

## ツール

- **確認**: `get_scene`、`get_model`、`get_pose`、`read_keys`、`capture`
- **アニメーション**: `write_model_keys`、`write_scene_keys`、`edit_keys`
- **ファイル**: `load`、`save`、`export_video`
- **MMD の操作**: `launch`、`set_timeline`、`change_settings`、`edit_model`、`edit_accessory`、`run_command`

MikuMikuEffect との併用は未確認です。

## 注意点

- 作業の前に保存してください。MMD で元に戻せるのは、ボーンのキーフレームだけです。
- エージェントが明示的に指定しない限り、ファイルの上書きや未保存の変更の破棄は行いません。
- MMD を管理者として実行している場合は、MCP クライアントも管理者として実行してください。
- サーバーは `mmd_bridge.dll` を MMD に読み込ませます。ファイルに署名はないため、セキュリティソフトが警告することがあります。

## ビルド

`cargo build --release` を実行すると、`target\release` に 2 つのファイルができます。詳しくは[仕組み](https://github.com/spedr/mmd-mcp-rs/blob/main/docs/design.md)と[開発者向け情報](https://github.com/spedr/mmd-mcp-rs/blob/main/AGENTS.md)(いずれも英語)をご覧ください。

## クレジット

[BeamManP/mmd-mcp](https://github.com/BeamManP/mmd-mcp) に着想を得ました。MikuMikuEffect の設定編集にも対応した、Python 製の MMD 用 MCP サーバーです。

[MIT ライセンス](https://github.com/spedr/mmd-mcp-rs/blob/main/LICENSE)。非公式のツールです。MMD 本体は含まれていません。
