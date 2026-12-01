# RoomshareDailyTaskBot

ルームシェアの家事タスクと立替の会計を、Discord の中で管理する Bot です。2人を中心とする同居人が、買い物や家事の合間にスマホから短時間で登録し、月末に精算できることを目指しています。

**開発中です。** 作者の家で毎日使いながら、機能を足しています。仕様書には、まだ実装していない機能も書いてあります。下の「既知の制限」を読んでから使ってください。

## 特徴

- **金額を厳密に扱います。** 1000円を3人で割ると、各人の負担は 333⅓ 円のまま帳簿に残ります。円未満も有理数で持ち、浮動小数点を使いません。精算のときに、整数円の送金案へまとめます。
- **帳簿は追記だけです。** 訂正と取消も新しい記録として足し、前の記録を書き換えません。誰がいつ何を変えたかを、履歴からたどれます。
- **同じ操作を二重に記録しません。** 確認ボタンの押し直しや応答の再送があっても、立替は1件だけ記録されます。
- **代理で登録できます。** 同居人なら、他の人の立替や家事も登録・訂正できます。承認の手間はありません。
- **定期支払いを自動で記録します。** 家賃のように毎月同じ額なら自動で登録し、電気代のように額が変わるものは支払う人に登録を頼みます。

## 既知の制限

- **投稿に失敗したときの救済がありません。** 記録は保存されても、Discord への投稿が失敗すると、それを利用者が確かめたり投稿し直したりする手段がまだありません（`/result` は未実装）。
- **脱退の機能が十分ではありません。** 残高を残したまま参加をやめる通常脱退だけがあります。残高を0円にしてから抜ける操作や、Discord アカウントの差し替えはありません。
- **会計メンバーは10人までです。** 11人以上のときの振る舞いは未定義です。
- **ないもの：** レシート画像からの登録、定期タスクと通知、立替登録タスク、定期支払いの設定の変更・一時停止、`/help`・`/config` などの管理コマンド。
- **D1 の名前に試験版の名残があります。** 保存先のバインディング名は `FAKE_DB` ですが、中身は本物の帳簿です。

作る順番は[ロードマップ](docs/ロードマップ.md)にあります。

## 使い方

自分の Discord サーバーに入れる手順は[導入手順](docs/導入手順.md)にあります。Bot・Cloudflare Workers・D1 は、自分で用意します。

普段の操作は、`#操作` にピン留めされた共通メニューか、`/menu`・`/task`・`/pay` から、ボタンとフォームで進めます。会計メンバーの登録は `/member-join`、一覧は `/member` です。画面の中身は[UI画面設計](docs/specs/UI画面設計.md)、コマンドの一覧は[コマンド設計](docs/specs/コマンド設計.md)にあります。

## 作り

Cloudflare Workers 上の単一の Rust Worker（WASM）と、保存先の Cloudflare D1 で動きます。Discord とは Interactions（HTTP）だけでつながり、定期支払いは Cron で処理します。

業務のルールを、Discord・D1・serde に依存しない純粋な crate に置き、入出力はその外側のアダプタに閉じ込めています。型でミスをコンパイルエラーにすることを重んじています（[コーディング方針](docs/implementation/コーディング方針.md)、[ADR](docs/decisions/README.md)）。

| 場所 | 内容 |
|---|---|
| [`crates/domain/`](crates/domain/) | ドメイン層。メンバー、タスク、台帳、立替、残高調整、精算、定期支払い、金額の計算。 |
| [`crates/application/`](crates/application/) | アプリケーション層。下書きから確認・確定までの手順と、アプリ層の誤り。保存先は trait で受けます。 |
| [`crates/persistence/`](crates/persistence/) | 永続化層。D1 での実装と、マイグレーション（[`migrations/`](crates/persistence/migrations/)）。 |
| [`crates/presentation/`](crates/presentation/) | プレゼンテーション層。Discord の画面とフォームの読み取り、日本語の文言（[`locales/ja.json`](crates/presentation/locales/ja.json)）。 |
| [`crates/worker/`](crates/worker/) | Workers の入口。署名の検査、Discord の API の呼び出し、各層の組み立て。結合試験（`tests/*.test.mjs`）もここにあります。 |
| [`scripts/`](scripts/) | 文書の検査と、業務層の依存の検査。 |

文書の一覧は[ドキュメント目次](docs/README.md)にあります。仕様の正本は[業務仕様](docs/specs/仕様書.md)です。

## 開発の進め方

作者の柿栖なつが仕様と期待結果を決め、Claude と Codex（AI）が文書・コード・試験を書いています。作者はコードを読まず、仕様の例・試験名・型でレビューします。進め方は[開発方針](AGENTS.md)と[文書の書き方と検証](docs/文書の書き方と検証.md)にあります。

開発の履歴（Issue・PR・コミット）は、非公開のリポジトリにあります。このリポジトリは、公開のために写したものです。文書の中の Issue・PR の番号は、非公開のリポジトリのものです。

## 開発とローカル検証

リポジトリのルートで実行します。ツールの版は [Rust toolchain](rust-toolchain.toml)・[Worker CI](.github/workflows/worker.yml)・[文書 CI](.github/workflows/docs.yml)に基づきます。

| ツール | 版・使う場面 |
|---|---|
| Rust | 1.91.0。`rustfmt`・`clippy`・`wasm32-unknown-unknown` を使います。 |
| Node.js / pnpm | Node.js 24系・pnpm 10系。Worker のビルド・結合試験に使います。 |
| wasm-bindgen-cli | 0.2.130。Rust の WASM から Worker 用の出力を作ります。 |
| Python / Git | 文書検査は Python 3.12 と Git を使います。業務層の依存検査にも Python と Cargo が必要です。Python スクリプトは標準ライブラリだけを使い、追加の Python パッケージは不要です。 |

Python は文書検査・業務層の依存検査・その検査器の試験で使います。Bot の実行、`pnpm run build`、`pnpm test`、`cargo test` は Python を呼び出しません。文書 CI は Python 3.12 を指定していますが、Worker CI の依存検査は Ubuntu 上の `python3` を使い、版を固定していません。

### 準備とコードの試験

以下は PowerShell の例です。各コマンドが成功したことを確かめてから次へ進みます。

```powershell
rustup toolchain install 1.91.0 --component rustfmt --component clippy --target wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
pnpm install --frozen-lockfile
python scripts/check_core_purity.py
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p roomshare-persistence -p roomshare-worker --target wasm32-unknown-unknown --locked -- -D warnings
pnpm run build
pnpm test
```

`cargo test --workspace --locked` は各 crate の試験を実行します。`pnpm test` はビルド済みの Worker をローカルの workerd・D1 と模擬 Discord API で試験します。Discord や Cloudflare への登録・投稿は行いません。これらの成功から、実Discordの応答期限・権限や実D1の障害時の動作まで確認したとは判断できません。確認済みの範囲と残る確認は[試験の到達範囲](docs/implementation/試験の到達範囲.md)を参照してください。

業務層だけを検査・試験する場合は `pnpm run test:core` を使えます。Python の依存検査に成功した後、`domain`・`application` の Rust 試験を実行します（[package.json](package.json)）。

### 文書と検査器の検証

`python` で Python 3.12 を実行できるように PATH を用意します。文書だけを検査する場合、Rust・Node.js・pnpm の準備は不要です。

```powershell
python scripts/check_docs.py all
python scripts/check_docs.py all --base origin/main
```

1つ目は作業ツリーの追跡済み文書のリンク・廃止語を検査し、`pnpm run test:docs` と同じです。2つ目はコミット済みの `HEAD` と `origin/main` の共通祖先からの差分について、正本の追記型表現とPR本文の移動表も検査します。PR本文を検査する場合は `DOCS_PR_BODY` に本文を設定します。詳しくは[文書の書き方と検証](docs/文書の書き方と検証.md)と[検査スクリプト](scripts/check_docs.py)を参照してください。

検査器そのものの単体試験は次のとおりです。文書 CI は前者、Worker CI は後者を実行します。

```powershell
python -m unittest discover -s scripts -p 'test_check_docs.py'
python -m unittest discover -s scripts -p 'test_check_core_purity.py'
```

## ライセンス

[MIT License](LICENSE)
