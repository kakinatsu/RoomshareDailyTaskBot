# ID発行の失敗と回復

ID 発行に失敗したときの保存前停止と、保存済みの結果を保った回復の設計。基準は[業務仕様§11](../specs/仕様書.md#11-投稿通知の信頼性)。

## ID 発行の契約

立替の `Runtime::fresh_session`・`fresh_record`、通常タスクの `Runtime::fresh_session`、精算の `SettlementRuntime::fresh_plan`、定期支払いの `BillingRuntime::fresh_session` は、`Result<_, IdUnavailable>` を返す。業務層の失敗型は外部依存を持たない。画面では `interaction.temporary_failure` の文言へ変換する。

立替の内部 ID（`RecordKey`）は確認を作成するときに発行し、確定時には発行しない。確認が既にある場合や訂正・取消では、固定した ID を使う。ID 発行が失敗したときは確認を保存せず、保存済みの下書きから再準備できる。

Worker の `crates/worker/random.mjs` が Web Crypto から 16 バイトを取得し、`crates/worker/src/random.rs` が JavaScript の例外と長さの不一致を `IdUnavailable` へ変換する。フォーム用 ID は `SessionId::from_bytes` で作る。固定 ID や空文字で代替しない。置き換え操作の決定的な要求キーは乱数とは別に扱い、`RequestKey::from(&SessionId)` で検証済みの値を渡す。

精算案の新規作成に失敗した画面では、再作成と結果再確認のボタンが同じ ID にならないよう、再作成と会計メニューへの入口を出す。

Worker でも `unwrap_used`・`expect_used` を禁止する。除外は試験とビルド時の文言検査だけで、実行時コードには除外を置かない。

## 試験の仕組みと確認の限界

試験専用の `crates/worker/tests/instrumented-entry.mjs` が乱数取得の口を差し替える。`TEST_ID_FAILURE` の `用途:回数` と一致した呼び出しだけを失敗させ、ほかの呼び出しでは通常の乱数を使う。用途は `record_session`・`record_key`・`settlement_plan`・`task_session`・`task_lock`・`task_post_attempt`。この環境変数を読む処理は本番の入口には含めない。

結合試験は `crates/worker/tests/worker.test.mjs` と `crates/worker/tests/task-worker.test.mjs` に置き、単体試験は各業務モジュールの `tests.rs` に置く。確認の限界は[試験の到達範囲](試験の到達範囲.md)による。
