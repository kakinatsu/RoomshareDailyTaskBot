# 0002 crate の分け方

- 決めた日：2026-11-25
- 状態：採用

## 決まり

1. コードは `crates/` の下の5つの crate に分けます。

   | crate | 置くもの | 依存してよい crate |
   |---|---|---|
   | `domain` | 業務の規則と値、会計の計算 | なし |
   | `application` | 業務の手順と、手順が使う保存・外部サービスの trait | `domain` |
   | `persistence` | D1 への保存と、保存の形（JSON・行）との変換 | `domain`・`application` |
   | `presentation` | Discord の入力の読み取りと、画面・文言 | `domain`・`application` |
   | `worker` | Cloudflare Workers の入口。上の4つを組み合わせる | 4つすべて |

2. `crates/` の下のフォルダは、層の一般的な名前（domain・application・persistence・presentation）にし、版の番号（v10 など）を使いません。
3. Workers の都合（`cdylib` としてのビルド、`wrangler.toml`、JavaScript の試験）は `worker` だけに置きます。
4. D1 のマイグレーションは、保存の形を持つ `persistence` に置きます（`crates/persistence/migrations/`）。

## 理由

層を crate に分けると、依存の向きを Cargo が強制します。たとえば `domain` から `persistence` の型を使うコードは、書いてもコンパイルできません。

版の番号をフォルダ名にすると、次の版のたびにフォルダを作り直すことになり、どれが今の版かも名前から分からなくなります。そこで、役割の名前にしました。

Workers 用のビルドは、ほかの crate の試験やビルドに要りません。`worker` だけに閉じ込めると、ほかの4つは普通の `cargo test` で試験できます。`persistence` の D1 への読み書き（`d1` モジュール）だけは Workers の crate を使うので、wasm32 のときだけ作ります。
