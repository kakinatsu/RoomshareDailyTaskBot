# Worker の構成

`crates/worker` は、Cloudflare Workers・D1・Discord と業務層を接続する。業務の判断と計算は `application`・`domain`、画面と操作識別子の解釈は `presentation`、保存は `persistence` が担当する。業務上の期待結果は[業務仕様](../specs/仕様書.md)、受付の信頼境界は[セキュリティ設計](セキュリティ設計.md)による。

## 入口と配線

| 場所（`crates/worker/src/` 以下） | 担当 |
|---|---|
| `lib.rs` | Workers の Fetch・Scheduled イベントを受け取り、それぞれ `router`・`cron` へ渡す |
| `router.rs` | パスとメソッドで振り分ける。`GET /health` は固定応答、`POST /interactions` は Discord 受付、その他は 404 |
| `wiring.rs` | `FAKE_DB` から会計・会計メンバー・タスクの D1 アダプターを作り、アプリ層の保存先 trait だけを公開する。定時処理では設定値から Guild と読み取り用の利用者コンテキストも組み立てる |
| `cron.rs` | 定期支払いの業務処理を呼び、設定・終了通知・登録依頼・自動登録した立替の順に Discord へ配送する。失敗はログと Scheduled イベントの失敗として返す |
| `clock.rs`・`random.rs`・`configuration.rs` | 実行環境の時計、乱数、設定値の読み出し |

Discord の入口・配送・定時処理はアプリ層の保存先 trait を使う。配送では立替・残高調整の配送状態、定期支払いの公開投稿と登録依頼、タスク投稿の鍵と状態を、それぞれのポートを通して読み書きする。`roomshare_persistence` を参照するのは `wiring.rs` だけ。ガードレール検査は、他の Worker ソースからの参照と、`wiring.rs` でのインポートの再公開を拒む。組み立て関数の戻り値が保存先 trait だけを公開することはレビューで確認する。

Web API、JWT・Cookie 認証、静的アセット配信は未実装。`/api/*` やアセット用のパスも現在は 404 を返す。将来の入口は `router.rs` で振り分け、Discord 固有の処理は経由させない。

## Discord の受付と配送

| 場所（`crates/worker/src/discord/` 以下） | 担当 |
|---|---|
| `signature.rs` | 署名ヘッダー・公開鍵・時刻窓と受信した本文の元のバイト列を検証する。本文とヘッダーを読めても検証に通らなければ本文を返さない |
| `interaction.rs` | 受付時刻を採取し、署名検証後に JSON・アプリ・Guild・操作者・操作元を確認する。機能別の受付へ渡し、立替・残高調整の処理も接続する。残高一覧・会計履歴・記録詳細の読み取りは [`AccountingQueries`](../../crates/application/src/record/query.rs) を呼ぶ。初期応答と本人向け画面更新の送信を担う |
| `task_http.rs`・`billing_http.rs`・`settlement_http.rs`・`member_http.rs`・`operation_http.rs` | 各機能の Discord 入力・応答と業務 API を接続する。業務層の Runtime と、フォームの制約・文言を受け持つ Frontend を接続する |
| `client.rs` | Discord API の送信先、認証ヘッダー、タイムアウトとリダイレクト方針を統一する。投稿権限の確認に必要な情報も取得する |
| `permissions.rs` | Discord のロールとチャンネル上書きから、投稿・履歴参照の権限を確認する |
| `record_delivery.rs`・`billing_delivery.rs`・`task_delivery.rs`・`settlement_delivery.rs` | 各機能の `PostDelivery` を実装する。投稿先を確認し、保存済みの結果を公開配送する。精算では手順が配送結果を保存先へ渡す。Interaction と定時処理から必要な配送を呼ぶ |

会計の公開先は画面側の依存先とは別に組み立てる。立替と定期支払いの画面側はフォームの制約・文言を扱い、共通の公開先である会計チャンネルへの投稿には関与しない。精算のアプリ層は型付きの画面結果を返すため画面側の trait を持たない。業務と配送の失敗をどうまとめるかは呼び出し側が決め、公開投稿の本文は精算の `PostDelivery` が送り手の形式で作る。投稿を作れない場合は、送信役を取る前に止めて未配送のまま残す。

## 検証する境界

| 入力・操作 | 防ぐ失敗 | 自動検証で観測すること |
|---|---|---|
| 疎通確認・別メソッド・未実装パス | 入口の移動で受付対象が広がる | `router.test.mjs` でステータスと本文全体を比較し、Discord 通信と下書き作成がないことを確認する |
| 元の本文への署名、本文改変・古い時刻・署名欠落 | 検証前に業務処理へ到達する | `worker.test.mjs` の署名試験で PONG／401 と副作用がないことを確認する |
| タスク・会計・メンバー・運用メニューの操作 | 配線変更で応答や保存先が変わる | 既存の Worker 結合テストで初期応答、画面、D1 の保存内容、Discord への送信を確認する |
| 定時処理の再送・同時実行・保存失敗・配送失敗 | 二重計上や失敗の握りつぶし | `billing-worker.test.mjs` で台帳・請求回・配送状態と Scheduled イベントの結果を確認する |

模擬環境は Miniflare、ローカル D1、テスト用 Ed25519 鍵、Discord API の応答差し替えと失敗注入を使う。実 Discord の応答期限・権限と公開投稿の見え方、実 D1 の競合・通信障害後の回復は[手で確かめること](手で確かめること.md)に従って別途確認する。[試験の到達範囲](試験の到達範囲.md)は測定時点の記録であり、本構成への変更後の行到達率を示すものではない。
