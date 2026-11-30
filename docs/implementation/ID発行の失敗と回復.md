# Issue #129 ID発行の失敗と回復

基準はIssue #129の受け入れ条件と[業務仕様§11](../specs/仕様書.md#11-投稿通知の信頼性)。保存前の失敗と、保存済みの結果を保った回復を別々に検証する。

## ID発行の契約

立替の `Runtime::fresh_session`・`fresh_record`、通常タスクの `Runtime::fresh_session`、精算の `SettlementRuntime::fresh_plan` は、`Result<_, IdUnavailable>` を返す。業務層の失敗型は外部依存を持たない。画面では `interaction.temporary_failure` の文言へ変換する。

Worker の `random.mjs` が Web Crypto から16バイトを取得し、`src/random.rs` が JavaScript の例外と長さの不一致を失敗へ変換する。フォーム用IDは `SessionId::from_bytes` で作る。固定IDや空文字で代替しない。置き換え操作の決定的な要求キーは乱数とは別に扱い、`RequestKey::from(&SessionId)` で検証済みの値を渡す。

試験専用の `tests/instrumented-entry.mjs` が乱数取得の口を差し替える。`TEST_ID_FAILURE` の `用途:回数` と一致した呼び出しだけを失敗させ、ほかの呼び出しでは通常の乱数を使う。用途は `record_session`・`record_key`・`settlement_plan`・`task_session`・`task_lock`・`task_post_attempt`。この環境変数を読む処理は本番の入口には含めない。

Worker も `unwrap_used`・`expect_used` を禁止する。除外は試験とビルド時の文言検査だけで、実行時コードには除外を置かない。

## 入力・失敗位置と観測

署名付きInteraction、移行済みの手元のD1、模擬Discordを使う。保存前は行数だけでなく、対象の行の内容を操作前後で比較する。公開APIの変更はチャンネルへのPOST・PATCH・DELETEを数え、本人向けWebhook応答は別に観測する。

| 入力・操作 | 失敗させる位置 | 確かめる結果 | 試験の場所 |
|---|---|---|---|
| 新しい立替を準備 | `record_session:1` | 保存状態が同じ、公開変更0件、本人向け失敗、再準備成功 | `worker.test.mjs` |
| 保存済み下書きの確認を作成 | `record_key:1` | 入力を保持し、確認・台帳・公開投稿を作らない。同じ送信で再準備し、確認で固定した内部IDでイベントと投稿が各1件 | `worker.test.mjs` |
| 1201円の立替を登録して精算案を作成 | `settlement_plan:1` | 保存状態が同じ、公開変更0件、本人向け失敗、再作成成功 | `worker.test.mjs` |
| 立替の基本フォームを送信 | `record_session:2` / `:3` | 下書きと確認が残る。開けないフォームのボタンを出さない。再開時のフォームに保存済み件名が入り、同じ送信の再確認でも入力・確認を変えない | `worker.test.mjs` |
| 新しい通常タスクを準備 | `task_session:1` / `:2` | 根のIDと表示用IDのどちらで失敗しても保存状態が同じ、公開変更0件、本人向け失敗、再準備成功 | `task-worker.test.mjs` |
| 通常タスクの追加フォームを送信 | `task_lock:1` / `task_post_attempt:1` | タスク・履歴・操作が各1件、整理待ち、公開変更0件。同じ送信の再確認で業務データを変えず投稿1件へ回復。さらに再送しても増えない | `task-worker.test.mjs` |

Rustの単体試験でも、立替の保存前・確認作成時・下書き保存後、精算案の保存前、通常タスクの2か所の準備失敗を確かめる。失敗の結果全体と期待するエラー・再準備画面を比較する。

精算案の新規作成に失敗した画面では、再作成と結果再確認のボタンが同じIDにならないよう、再作成と会計メニューへの入口を出す。正常時の画面は既存試験で検証する。

## 実行手順と確認の限界

```powershell
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p roomshare-persistence -p roomshare-worker --target wasm32-unknown-unknown --locked -- -D warnings
node crates/worker/build.mjs
pnpm test
```

実行結果は対応するPRに残す。[会計保存の列設計と検証](会計保存の列設計と検証.md)では、確認時に固定した内部IDと、保存済み下書きからの回復を検証する。

WindowsのローカルD1は、サンドボックス内では初期化が内部エラーになるため、Worker試験だけ制限外で実行した。文書検査自身の試験では、一時リポジトリへ引き継がれるGit設定の環境変数を外して実行した。

これらは、模擬した乱数取得の例外から、Wasmの失敗変換・D1の保存・最終応答・公開APIの呼び出しまでを確かめる。実環境の乱数障害の頻度、実Discordの本人向け応答の到達、遠隔D1の障害は確認できない。実機の受け入れ完了とは扱わず、デプロイは行わない。

立替の内部IDは確認を作成するときに発行し、確定時には発行しない。確認が既にある場合や訂正・取消では、固定したIDを使う。ID発行が失敗したときは確認を保存せず、保存済みの下書きから再準備できる。
