# Worker の構成

`crates/worker` は、Cloudflare Workers・D1・Discord と業務層を接続する。業務の判断と計算は `application`・`domain`、Discord の下書きと確認の手順は `dialogue`、Discord の画面と操作識別子の解釈は `presentation`、ブラウザーからの要求の判断は `web`、保存は `persistence` が担当する。業務上の期待結果は[業務仕様](../specs/仕様書.md)、受付の信頼境界は[セキュリティ設計](セキュリティ設計.md)による。

## 入口と配線

| 場所（`crates/worker/src/` 以下） | 担当 |
|---|---|
| `lib.rs` | Workers の Fetch・Scheduled イベントを受け取り、それぞれ `router`・`cron` へ渡す |
| `router.rs` | パスとメソッドで振り分ける。`GET /health` は固定応答、`POST /interactions` は Discord 受付、`/api/` 以下は WebUI を開いている環境でだけ `web.rs` へ渡す。その他は 404 |
| `web.rs` | Workers の要求と応答を、crate `web` の型につなぐ。本文は16KBまで受け取る |
| `wiring.rs` | `DB` から会計・会計メンバー・タスク・WebUI のログインの D1 アダプターを作り、アプリ層の保存先 trait だけを公開する。定時処理では設定値から Guild と読み取り用の利用者コンテキストも組み立てる |
| `cron.rs` | 1 時間ごとに動く。JST 18 時台には定期支払いの業務処理を呼ぶ。続けて、設定・終了通知・登録依頼と、送れていない立替・残高調整・精算を Discord へ配送する。失敗はログと Scheduled イベントの失敗として返す |
| `clock.rs`・`random.rs`・`configuration.rs` | 実行環境の時計、乱数、設定値の読み出し |

Discord の入口・配送・定時処理はアプリ層の保存先 trait を使う。配送では立替・残高調整の配送状態、定期支払いの公開投稿と登録依頼、タスク投稿の鍵と状態を、それぞれのポートを通して読み書きする。`roomshare_persistence` を参照するのは `wiring.rs` だけ。ガードレール検査は、他の Worker ソースからの参照と、`wiring.rs` でのインポートの再公開と型別名の公開を拒む。組み立て関数の戻り値が保存先 trait だけを公開することはレビューで確認する。

## WebUI の入口

責務の分け方は [ADR 0007](../decisions/0007_WebUIの責務の分け方.md) による。今あるのは、ログインと、台帳・定期支払い・タスクを見る画面だけ。記録を書く操作は未実装。

WebUI は、設定値 `WEB_UI` が `open` の環境でだけ使える。閉じている環境では `/api/` 以下が 404 になり、［Web で開く］も出ない。画面のファイルも載せない。

画面のファイル（`web/dist`）は、Workers の静的アセットとして、Rust を通さずに配る。画面のコードは誰でも取得できるので、秘密の値や利用者のデータは入れない。`/api/`・`/interactions`・`/health` だけが Rust に届く。

| 要求 | 応答 |
|---|---|
| `POST /api/login`（本文はリンクの鍵） | ログインできれば 204 と Cookie。使えないリンクなら 401 |
| `GET /api/session` | ログイン中なら 204、していなければ 401 |
| `GET /api/ledger`（`title`・`kind`・`payer`・`from`・`to` で絞れる） | 今の貸し借りと、月ごとの一覧。絞ったときは件数と合計も返す。読めない条件なら 400 |
| `GET /api/record?id=…`・`GET /api/settlement?id=…` | 1件の中身。なければ 404 |
| `GET /api/recurring?month=…` | 定期支払いの表。`month` の4か月前から次の月まで。省くと今月、読めない月なら 400 |
| `GET /api/recurring/occurrence?rule=…&month=…`・`GET /api/recurring/rule?rule=…` | 1回分の状態と、設定の中身。なければ 404 |
| `GET /api/menu` | メニューに出す、未完了のタスクの件数 |
| `GET /api/tasks`・`GET /api/tasks/finished` | 未完了のすべてと最近終わった5件・終わったもののすべて |
| `GET /api/task?id=…` | 1件の中身と、操作の記録。なければ 404 |
| ほかのサイトから届いた、GET 以外の要求 | 403 |
| ログインしていない人の、ほかの要求 | 401。操作があるかどうかも教えない |
| 保存先の失敗 | 503 |

一覧の並べ方・検索・合計・精算の状態は、アプリ層の [`overview.rs`](../../crates/application/src/record/overview.rs) が、定期支払いの回の状態・合計・金額待ちは [`table.rs`](../../crates/application/src/billing/table.rs) が決める。要求のたびに台帳を全部読むので、1つの応答の中で残高と一覧が食い違うことはない。

タスクは [`board.rs`](../../crates/application/src/task/board.rs) の口から読む。会計メンバーがいなくても見られる。

画面に出る人が会計メンバーでなければ、要求のたびに `MemberDirectory` で今の Discord の名前を取る。取れなくても、その人の名前が「不明な人」になるだけで、応答は返す。

額は、符号・整数の部分・端数の分子と分母に分けた文字で渡す。画面はそれを並べるだけで、数としては扱わない。画面が使う型（`web/src/api-types.ts`）は `crates/web` の型から作り、ずれていれば試験が失敗する。

[`web/src/entrance.ts`](../../web/src/entrance.ts) は、リンクの鍵が断られても `GET /api/session` でログインの有無を確かめ、ログイン中ならそのまま使う。通信の失敗は「ログインしていない」と区別して案内する。

## Discord の受付と配送

| 場所（`crates/worker/src/discord/` 以下） | 担当 |
|---|---|
| `signature.rs` | 署名ヘッダー・公開鍵・時刻窓と受信した本文の元のバイト列を検証する。本文とヘッダーを読めても検証に通らなければ本文を返さない |
| `interaction.rs` | 受付時刻を採取し、署名検証後に JSON・アプリ・Guild・操作者・操作元を確認して、機能別の受付へ振り分ける。初期応答の形と、本人向け画面の更新の送信もここに置く |
| `record_http.rs` | 立替・残高調整の入力から確定までを業務 API に接続する。残高一覧・会計履歴・記録詳細は [`AccountingQueries`](../../crates/application/src/record/query.rs) で読む |
| `task_http.rs`・`billing_http.rs`・`settlement_http.rs`・`member_http.rs`・`operation_http.rs`・`login_http.rs` | 各機能の Discord 入力・応答と業務 API を接続する。業務層の Runtime と、フォームの制約・文言を受け持つ Frontend を接続する |
| `client.rs` | Discord API の送信先、認証ヘッダー、タイムアウトとリダイレクト方針を統一する。投稿権限の確認に必要な情報も取得する |
| `permissions.rs` | Discord のロールとチャンネル上書きから、投稿・履歴参照の権限を確認する |
| `accounting_channel.rs` | 会計の公開先を設定値から作る。新しい投稿と更新を送り、返信先があるかを確かめて返信の指定を付ける |
| `record_delivery.rs`・`billing_delivery.rs`・`task_delivery.rs`・`settlement_delivery.rs` | `RecordPublisher`・`BillingPublisher`・`TaskPostReconciler`・`SettlementPublisher` をそれぞれ実装する。投稿先を確認し、保存済みの結果を公開配送する。精算では、手順が投稿の中身と送り先をそろえてから送る役を取り、配送結果を保存先へ渡す。Interaction と定時処理から必要な配送を呼ぶ |

会計の公開先は画面側の依存先とは別に組み立てる。立替と定期支払いの画面側はフォームの制約・文言を扱い、共通の公開先である会計チャンネルへの投稿には関与しない。精算のアプリ層は型付きの画面結果を返すため画面側の trait を持たない。業務と配送の失敗をどうまとめるかは呼び出し側が決め、公開投稿の本文は精算の `SettlementPublisher` が送り手の形式で作る。投稿を作れない場合は、送信役を取る前に止めて未配送のまま残す。

## 応答の期限

Discord は、操作から3秒以内の応答を求める。時間のかかる処理は、先に応答だけを返し、後から本人向けの画面を書き換える。立替・残高調整の期限は次のとおりで、どれも受付時刻から数える。

| 場面 | 期限 | 過ぎたとき |
|---|---|---|
| 準備済みのフォームを開く | 2秒 | フォームは開かず、［もう一度開く］を出す。遅れて届いた結果は使わない |
| フォームの準備、下書きの破棄・差し替えの処理 | 8.5秒 | 処理の結果を待たず、確かめ直すボタンの画面に書き換える |
| 上の処理の後の画面の書き換え | 10秒 | 書き換えを始めない。元の画面が残る |

閲覧・フォームの送信・確定の処理には、期限を設けていない。Discord への通信は、1回ごとに1.5秒で打ち切る。立替・残高調整のフォームは、準備から最長10分で使えなくなる。開いても延びない。

## 検証する境界

| 入力・操作 | 防ぐ失敗 | 自動検証で観測すること |
|---|---|---|
| 疎通確認・別メソッド・未実装パス | 入口の移動で受付対象が広がる | `router.test.mjs` でステータスと本文全体を比較し、Discord 通信と下書き作成がないことを確認する |
| 元の本文への署名、本文改変・古い時刻・署名欠落 | 検証前に業務処理へ到達する | `worker.test.mjs` の署名試験で PONG／401 と副作用がないことを確認する |
| リンクの発行、ログイン、使用済み・期限切れのリンク、全員の無効化、ほかのサイトからの要求 | ログインの確認の抜け、閉じている環境での公開 | `web-login.test.mjs` で応答、Cookie、D1 に残る値を確認する |
| 台帳の一覧・検索・1件の中身・精算 | Discord で登録した記録と違う内容が見える | `web-ledger.test.mjs` で、Discord の操作で作った記録と応答の全体を比べる |
| タスク・会計・メンバー・運用メニューの操作 | 配線変更で応答や保存先が変わる | 既存の Worker 結合テストで初期応答、画面、D1 の保存内容、Discord への送信を確認する |
| 定時処理の再送・同時実行・保存失敗・配送失敗 | 二重計上や失敗の握りつぶし | `billing-worker.test.mjs` で台帳・請求回・配送状態と Scheduled イベントの結果を確認する |

模擬環境は Miniflare、ローカル D1、テスト用 Ed25519 鍵、Discord API の応答差し替えと失敗注入を使う。実 Discord の応答期限・権限と公開投稿の見え方、実 D1 の競合・通信障害後の回復は[手で確かめること](手で確かめること.md)に従って別途確認する。自動試験の全体は[試験の到達範囲](試験の到達範囲.md)にある。
