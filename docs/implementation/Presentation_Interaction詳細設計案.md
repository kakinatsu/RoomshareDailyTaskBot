# Presentation P1 Discord Interaction 詳細設計案

Issue #20 のレビュー用提案。対象は Rust 単一 Cloudflare Worker の HTTP 受付から、型付きルーティング、初期応答、本人向け画面の更新・回復まで。画面の内容・業務上の期待結果は既存仕様を参照する。画面固有の ViewModel は[P2共通設計](Presentation_共通設計案.md)に接続する。Application の公開 API、D1 スキーマ、コマンド登録・実環境検証は後続の作業とする。

正本は [UI画面設計 §1・§2.4・§3・§8〜10](../specs/UI画面設計.md)、[コマンド設計](../specs/コマンド設計.md)、[業務仕様 §10.3〜11](../specs/仕様書.md)、[下書き管理と確認の原子性（PR #19）](下書き管理と確認の原子性.md)。

## 1. 最初に確かめる失敗

| 入力・操作 | 防ぐ失敗 | 観測する期待値と限界 |
| --- | --- | --- |
| 公開 F01 の［会計］を A が押す | 共通投稿が A の画面に置き換わる | Callback 4＋EPHEMERAL で A00。公開 Message ID 宛ての更新は0件。A・Bの端末での見え方は実Discordで確認する。 |
| 準備の最初のD1を3秒保留する。別ケースでは準備済みSessionの起動読込を2秒ちょうどで完了させる | 文脈表示が遅れる、またはModalと案内を両方返す | 準備はDB前に文脈付き初期応答。起動は2秒で4の案内1件、後着9は0件。模擬時計ではDiscordへの到達時間までは分からない。 |
| P01 で負担者全員を外して提出する。別ケースでは `values` 自体を削る | 全員が勝手に再選択される、または壊れた入力で下書きを上書きする | 前者は空配列として入力検証へ進み、後者は構造エラーで下書き書込0件。Discord実機が空配列を送ることは別途確認する。 |
| A の旧画面と B の他人用ボタンから書込を試す。同じ確定を連打する | 新しい入力の上書き、越境、二重計上 | 対象版と所有者の照合、保存後のレシート、DB行数で判断する。ローカル D1 の結果でリモートのエラー分類は確定しない。 |

## 2. HTTP受付と信頼境界

1. Fetch エントリの先頭で受信時刻を採取する。Interaction 専用パス・POST を要求し、その他は 404／405。64 KiB は本文サイズの暫定運用上限とし、対応する正規 Interaction の fixture と実測に基づいて見直す。長さを申告した本文もストリームで上限を適用し、超過は413。未完の HTTP 本文を待つ打ち切りも暫定で受信から2秒（408）とする。これらは受付側の制限。準備済みフォームを開く §7.2 の2秒予算とは判定を分け、本文受信にかかった時間も起動の予算には含める。
2. 設定済み Discord Application 公開鍵で、ヘッダー `X-Signature-Timestamp` の元のバイト列と生HTTP本文を連結し、`X-Signature-Ed25519` を `ed25519-dalek::VerifyingKey::verify_strict` で検証する。JSON再シリアライズ、空白除去、デコード後の文字列化を挟まない。ヘッダー欠落・多重／不正形式・署名不正・時刻窓外は401。タイムスタンプは UNIX 秒のASCII十進整数、受信時刻との差が前後300秒以内を暫定値とする。時刻窓は PoC に合わせたローカル方針。公開鍵設定不備は500として運用へ通知する。
3. JSON を Serde でエンベロープと種別別データにデコードする。既知フィールドの欠落、型不一致、重複、矛盾は400。Discord が追加した無関係な属性は読み飛ばす。署名検証済み PING（Interaction 1）は Guild／業務依存を引かず 200＋PONG（Callback 1）。Application ID が含まれるときは設定値と照合する。
4. その他は設定済み `application_id`、Interaction ID、`guild_id`、`member.user.id`、`channel.id` または `channel_id`、応答用 token を要求する。併存する Guild／Channel ID は一致必須。明示された `context` が GUILD 以外、または Guild がない DM は、応答可能な既知種別なら本人向けにサーバー内での利用を案内する。Guild があるのに `member.user.id` が欠ける場合は400。トップレベル `user` や `authorizing_integration_owners` を操作者の代用にしない。数値IDは十進文字列を lossless に検証して別々の newtype にする。
5. Component は `message.id` とチャンネル、関連する Guild・アプリ／投稿者情報があれば整合を確認する。Modal Submit の `message` は任意。メッセージコマンドの対象は `data.target_id` と `data.resolved.messages[target_id]` の照合で抽出する。元の Bot 画面とレシート対象は別の型にする。受信者・source はここで確認した Discord の事実であり、現在の対象・画面所有権は次節で照合する。

署名後のタイムスタンプ窓は新しさの制限。窓内の同じ要求は再送され得る。正規の Discord ID、現在の Guild 所属、会計 `MemberId`、用途上の権限を別々に扱う。仕様上、操作者の `#会計` 閲覧権限や独自管理ロールの条件は追加しない。レシート操作のチャンネル・人間の画像投稿・Bot の投稿権限、タスク担当に選ばれたユーザーの所属、アカウント差し替え等の条件は用途ごとに確認する。レシートからの回復では投稿メタデータを照会し、画像本体を取得しない。

署名・認証ヘッダー、本文、Discord token を含む URL、全 `custom_id`、選択値、自由入力、添付 URL、`resolved`、生の外部例外をログに入れない。許可リストにあるルート名・種別・エラー分類・応答方式・HTTP/Discordステータス分類・待ち時間と、専用鍵で仮名化した相関IDを記録する。本人向け応答は既定で `allowed_mentions.parse=[]`。公開通知の宛先は既存仕様で明示された場合に配送側で設定する。

[Discord のエンドポイント・署名要件](https://docs.discord.com/developers/interactions/overview) · [Interaction と context の構造](https://docs.discord.com/developers/interactions/receiving-and-responding)

## 3. Rust 内部の責務とルート

| モジュール案 | 所有する責務 |
| --- | --- |
| `discord::adapter` | HTTP、時計起点、署名、wire DTO、`VerifiedEvent` の生成。署名前に業務依存を呼ばない。 |
| `presentation::router` | 種別と識別子から型付きルートを選択。未知コード、入力種別違いを拒否。画面描画・業務条件・SQLは持たない。 |
| `presentation::{menu,task,accounting,member,config,recovery}` | ルートを受け、画面／入口の照合結果から用途を選び、必要な Application を呼ぶ。準備の開始・読込を要求し応答意図を返す。 |
| `presentation::{custom_id,modal_input,preparation}` | 各形式の厳密な変換、フォーム定義との照合、入口の復元、短期フォームセッションの契約。 |
| `discord::response_policy` | 検証済み操作元と応答意図から合法なCallbackと編集先を選ぶ。 |
| `discord::renderer` | Screen／Formを純粋変換しJSONと部品制限を検査する。Discord APIは呼ばない。編集の送出は許可済み宛先を持つクライアントが行う。 |
| `interaction_http` | HTTP要求ごとの初期応答の唯一の所有者。必要な操作でタイマーと処理 Future を待ち合わせ、Callback JSON を HTTP 200 で返す。後続更新クライアントには初期Callback送信機能を渡さない。 |

現在の実装では、通常タスクの `TaskRoute` に加え、定期支払いの [`BillingRoute`](../../crates/presentation/src/billing/route.rs)、精算の [`SettlementRoute`](../../crates/presentation/src/settlement/route.rs)、会計の [`RecordRoute`・`BrowseRoute`](../../crates/presentation/src/record/route.rs) が表示層で識別子を解析する。[`history::selection`](../../crates/presentation/src/history.rs) はメニューごとに許された閲覧先だけを受け付け、履歴の請求なし識別子を現在の請求回への経路に正規化する。Worker は署名・操作元・応答期限を扱い、解析済みの操作から Application と保存・配送へ接続する。残高一覧・会計履歴・記録詳細は [`AccountingQueries`](../../crates/application/src/record/query.rs) で取得し、表示層は型付きの結果から画面を組み立てる。定期支払い・精算の失敗画面と会計操作の再確認ボタンも表示層が組み立てる。

[`discord_routes.rs`](../../crates/presentation/tests/discord_routes.rs) は対象・版・ページ・入力種別の解析、選択値による書込み操作への迂回拒否、失敗画面全体を通常の Rust テストで確認する。定期フォームの壊れた起動IDは遅延応答へ切り替えず即時拒否する。精算の未知操作は案の状態を照合した後に拒否する。これらの HTTP 接続は Worker の結合テストで確かめる。Miniflare のローカル D1 と模擬 Discord 応答を前提とし、Discord 実機の描画・到達時間やリモート D1 の障害分類は確認できない。

内部型の例。永続化 DTO や Application の公開 API は別途決める。

```rust
enum VerifiedEvent {
    Ping,
    Guild { ctx: GuildContext, input: GuildInput },
}

struct GuildContext {
    guild: GuildId,
    actor: DiscordUserId,
    interaction: InteractionId,
    channel: ChannelId,
}

enum GuildInput {
    Slash(SlashInput),
    MessageCommand(ReceiptMessageRef),
    Component { source: SourceMessage, input: ComponentInput },
    ModalSubmit { source: Option<SourceMessage>, input: ModalWireInput },
}

enum ComponentInput {
    Button(CustomId),
    StringSelect { id: CustomId, values: Vec<String> },
    UserSelect { id: CustomId, users: Vec<DiscordUserId> },
}

enum ViewOrigin {
    NoEditableSource,
    Public(SourceMessageId),
    OwnedEphemeral(VerifiedOwnedMessage),
}

enum ResponseIntent {
    ShowPrivate(Screen),
    ContinueOwned(Screen),
    PrepareForm(FormRequest),
    OpenPreparedForm(FormSessionId),
    RunThenShow(WorkPlan),
}
```

`ApplicationId` と Discord token は HTTP 応答・後続更新用の別コンテキストで管理し、Router や Application への引数に含めない。`VerifiedOwnedMessage` は画面の所有者、Guild、チャンネル、Message ID、本人向けフラグと当該アプリの投稿であることを照合した後にだけ生成する。静的画面では署名済み操作メタデータを使い、保存済み画面参照やMessage ID登録を一律には要求しない（P2 §4.1）。

外側 Interaction 2 を `data.type=1`（slash）と `3`（message）で分け、正本の名前・引数仕様と一致させる。登録 ID が構成にある場合は名前と整合させる。登録の `data.guild_id` を受信 Guild の代用にしない。引数は名前と Discord の型で読み、必要／任意・重複・未知引数を照合する。結合条件や対象の状態は Handler／Application が扱う。

| 入力 | Handler と行き先 |
| --- | --- |
| `/menu` | Menu → 本人向け F01 |
| `/task` | Task → T00 |
| `/pay` | Accounting → A00 |
| `/help`、`/result` | Menu → 正式コマンドの案内、Recovery → 本人の操作・配送結果 |
| `/member` | Member → 参加・停止の一覧 |
| `/member-join`、`/member-leave`、`/member-rename` | Member → 即時処理（操作追跡を保存してから変更） |
| `/member-relink` | Member → M03 の明示確認 |
| `/config` | Config → 現在の設定 |
| `/config-set` | Config → 即時処理（操作追跡を保存してから変更・配送予約） |
| `/config-repair` | Config → 共通メニューの修復・本人向け結果通知。操作追跡・配送予約は作らない（[ADR 0005](../decisions/0005_操作チャンネルの常設メニュー.md)）。 |
| ［会計に登録］ | Accounting → 同一Guildの `#会計` の人間による画像投稿から P01／P00。対象IDで入口を保持。 |
| Interaction 3 の Button／String Select／User Select | `custom_id` の種類とアクションを Handler に割り当てる。Select 値は専用型に読み、保存済み候補と照合する。 |
| Interaction 5 の Modal Submit | フォームセッションが示す Handler へ。§5 の解析と照合を通した値だけを渡す。 |

Select の型付きデコードは、Message Component（Interaction 3）では `data.component_type`（String Select は3、User Select は5）と `data.values`、Modal Submit（Interaction 5）では §5 の Label 内の `data.components[].component.type` と `data.components[].component.values` を読み、それぞれの必須キーをエンベロープ種別ごとに検証する。[Discord Interaction のデータ構造](https://docs.discord.com/developers/interactions/receiving-and-responding) · [Select の応答構造](https://docs.discord.com/developers/components/reference)

Button・Select・Modal の組み合わせは `match (input_kind, action)` を機能ごとに明示する。既知だが廃止済みのコマンド・バージョン、由来不明のID、有効期限切れは本人向けの再入口を案内する。ただし、続きの入力のSession期限切れは[P2 §6.2](Presentation_共通設計案.md#62-起動時の排他的な応答)に従い、同じ入力段階からの再準備へ案内する。型付き envelope と token が有効でも未対応の Interaction 種別（Autocomplete 等）は HTTP 400（対応ルート・候補の登録がない）。構造エラーの HTTP 400 と、応答可能な既知種別での安全な拒否（Callback 4）を分ける。失敗時に対象の有無や所有者を他人へ返さない。

## 4. custom_id と操作元

用途ごとの識別子を使い、静的な移動を永続画面セッションへ統一しない。符号化と操作元の照合は[P2 §4](Presentation_共通設計案.md#4-操作識別子と本人向け更新)を契約とする。

| 種類 | 形式案 | 押下時の照合 |
| --- | --- | --- |
| 公開F01 | `/menu` と同じ `v1:t:menu`・`v1:n:account`・`v1:r:resume`（[ADR 0005](../decisions/0005_操作チャンネルの常設メニュー.md)）。 | 署名済みInteractionのGuild・チャンネル・Bot投稿者・ボタンを照合し、本人向けに新規表示。正規投稿IDの保存・照合は要求しない。 |
| 本人向け静的移動 | F01は公開F01と同じ3識別子。他の移動は `v1:n:account` 等。ページは範囲検査した値。 | 当該アプリの本人向け元と所有者を署名済み情報で照合できれば更新。不明なら新規本人向け画面。他人と明確なら拒否。画面保存・世代更新は不要。 |
| 公開対象操作 | `v1:p:<action>:<ref>`。16バイトの不透明参照。 | Guildから正規投稿・対象を解決し、Message ID・channel・Bot投稿者・許可アクションを照合。対象は現在状態を読む。 |
| 本人向け変更・確認 | `v1:u:<action>:<ref>`。必要なDraft／Confirmation等の保存状態への参照。 | Guild・actor・用途・期限・対象を照合し、必要なDraftId／Revision・提示版をApplicationへ渡す。単なる表示世代で業務版を代用しない。 |
| 起動／Modal | `v1:o:<ref>`／`v1:m:<ref>`。短期Form Sessionへの参照。 | 起動はSession自体の所有者・期限・定義と入口整合。Submitは現在のDraft版・候補・対象も検証。 |
| 再確認 | `v1:r:<entry>`。DB前に生成できる操作種別・開始元・対象の短い表現。 | 署名済みGuild・actorと本人向け操作元を確認し、対象をサーバー側で再検証。永続準備ジョブを再開しない。 |

ASCII・1〜100文字、版・フィールド数・閉じたアクションを厳密に検証する。不透明参照は16バイトの正規base64url（22文字）。自由入力・名称・tokenを識別子へ入れない。Rendererは重複も拒否する。公開対象参照は投稿の寿命に合わせて解決できるようにし、退役済みは案内へ寄せる。

公開F01は4 EPHEMERALで新しい本人向け画面へ、本人向け元は照合できるときだけ7で更新する。`/menu`に画面参照の保存・初回押下でのID登録・`GET @original`を要求しない。単純メニューの並行クリック・表示順の前後は許容し、D1排他・Operationを導入しない。変更操作では必要な所有者・版を原子的保存でも検査する。公開投稿の変更は保存結果に基づく配送へ任せる。

## 5. Modal Submit の解析と入力保持

1. `data.custom_id` を解決し、保存済みフォームセッションの定義版、Guild、actor、元画面・文脈を照合する。新規の処理では期限と期待Revisionを検査する。同じInteractionの再送では、所有者と不変のフォーム定義で照合した入力から保存済み結果が特定できれば、その結果を現在のDraft版・期限より先に復元する。古い／解決不能なフォームを現在の定義で解釈し直さない。
2. `data.components` の各要素はトップレベルの Label（`type:18`）。内側に単一オブジェクト `component` を必須とする。子の `custom_id` をキーに期待フィールドを引き、子の `type` と値の形を照合する。表示ラベル、配列順、Discord の数値 `id` はキーに使わない。Label以外（旧 Action Row を含む）、Label子の多重・欠落、期待フィールドの重複・欠落・未知、異なる型、`null`、非文字列要素は構造エラー。必須 wire キーには `serde(default)` を付けない。数値IDなど無関係なメタデータは読み飛ばす。
3. 解析結果はフィールド ID と `Text(String)`、`StringChoices(Vec<String>)`、`CheckboxChoices(Vec<String>)`、`Users(Vec<DiscordUserId>)` の組。Text Input（4）は `value`、String Select（3）・Checkbox Group（22）・User Select（5）は `values` を要求する。User Select の文字列を Discord ID として変換し、String Select の値はフォーム定義に従って候補を解決する。追加型は明示的に追加する。`data.resolved` は任意の参考情報。欠落でエラーにせず、候補・Guild所属・会計IDへの関連付けの根拠にしない。
4. 構造が正しければ、候補スナップショットとの照合、重複選択・数・値・現在の対象状態を検証する。値が許可候補外、版競合、文脈不一致なら、権限や候補を再読込し、未検証の値では Draft を更新しない。所有者・候補・版の照合済みで件数や金額に誤りがある場合は、項目と理由、編集へ戻る導線を表示し、値を再入力に利用できるよう保持する。耐久保存済みの表示は成功確認後に限り、保持・更新は Application の期待Revision付き契約に従う。
5. `values: []` は0件。初期値は表示時だけ使う。P01 なら「1人以上を選んでください」を表示し、0件を保持する。必要なら Discord側で空選択を受け取れる `required:false, min_values:0` を使い、業務必須条件はサーバーで検証する。後続入力は P06 等の本人向け要約と［入力フォームを開く］等のボタンで誘導する。Modal Submit への Callback 9 は生成しない。

P01 の契約テスト用のフィールド案。画面の定義が選んだ負担者の実際の部品型をフォームセッションで固定する。

| 日本語項目 | 子 `custom_id` の例 | 期待する型と fixture の値 |
| --- | --- | --- |
| 件名 | `title` | 4、`value:"日用品"` |
| 金額（円） | `amount` | 4、`value:"1200"` |
| 支払った人 | `payer` | 3、`values:["M-1"]` |
| 負担する人 | `participants` | 22（10人までの全候補を1つの Checkbox Group に並べる）。2人の例は `values:["M-1","M-2"]`。 |
| 分け方 | `split` | 3、`values:["equal"]` |

P01 のトップレベルは5 Label。請求回の対象月等の入口文脈はセッションで維持し、提出値で変更しない。会計メンバーは10人までとし、11人以上の振る舞いは定めない（仕様書§1）。対象月は準備完了画面と既存Labelの説明欄に表示し、編集項目を追加しない。候補スナップショットはP2 §6・§8の契約に従い、個別fixtureはP3で決める。[Discord の Modal Submit とモーダル上限](https://docs.discord.com/developers/interactions/receiving-and-responding) · [Label・Select・Checkbox Group の型と上限](https://docs.discord.com/developers/components/reference)

## 6. 初期応答方式

| Interaction・確認済みの操作元 | 選択する初期Callback | 後続 |
| --- | --- | --- |
| PING | 1 | なし |
| Slash・Message Command | 本人向け4、非フォーム長処理は5 EPHEMERAL。フォーム準備は文脈付き4。 | 5の後は本人向け `PATCH @original`。最初の入力開始から9へ直行しない。 |
| 公開Button／Select | 本人向け4、非フォーム長処理は5 EPHEMERAL。フォーム準備は4。 | 公開元への6／7禁止。公開変更は配送経由。 |
| 照合済み本人Button／Select | 同じ画面は7、非フォーム長処理は6。新規本人表示は4／5。準備画面が必要な入力の続きは7。 | 6の後は照合済み本人元のみ編集。不明な操作元は4／5で新規本人表示。保存済みSessionの起動は次行。 |
| 準備済みSessionを開くButton | 2秒未満で描画・直列化まで完了なら9。不整合または予算切れは本人向け4。 | 遅れて9を追加しない。5／6は使わない。 |
| Modal Submit＋照合済み本人元 | 同じ画面は7、長処理は6。元を利用できないなら4／5。 | 元消失を確認したら新規本人向けfollow-upを1回試行。 |
| Modal Submit＋元なし／公開元 | 本人向け4／5 | 追加入力は要約と新Button。Submitへの9は禁止。 |

Callback 6／7はComponentまたは元メッセージを持つModal Submit専用で、更新先は検証済みの本人画面に限定する。別Guild・他人・公開元・消失した元画面には適用しない。送信中の元消失は実機確認に残す。初期応答の受理不明では次操作から回復し、別ルートから初期応答を送らない。

非フォーム長処理も受信起点の内部2秒予算で5／6を選び、後続へ引き継ぐ。フォーム準備はDB待ちより前に文脈を表示するため、このdefer分岐に入れない。tokenは初期応答が期限内なら後続呼出しで最長15分。外部入力で更新宛先を組み立てず、受付で分けたtokenと許可済み更新先を結ぶ。[DiscordのCallback・期限・編集仕様](https://docs.discord.com/developers/interactions/receiving-and-responding)

## 7. 2段階フォーム起動と初期応答の所有

### 7.1 準備中の表示を先に返す

新規入力・訂正、共通メニュー／P00からの下書き再開は、[P2 §5](Presentation_共通設計案.md#5-フォームの準備)の範囲で準備画面を挟む。DB前に判明する操作名・開始元・対象参照と［再確認］［準備をやめる］を描画し、文脈付き本人向け初期応答を返す。新規入口は4 EPHEMERAL、同じ入力の続きで準備画面が必要なら照合済み本人元に7。標準deferスピナーだけで済ませない。

P06の各入力・［次の人］、確認画面の［戻って修正］等は、直前の要約・確認画面を表示する前に読込・検証・Session保存を済ませる。その画面を準備完了として使い、ボタンから§7.2の1回取得・9で直接開く。Session保存失敗・成否不明では起動ボタンを出さず、同じDraft版・入力段階を保持した［再確認］付き準備画面へ移る。既に成功したDraft保存・確認生成をやり直す理由にはしない。以下の擬似コードは準備画面を挟む経路を示す。

```text
receive_prepare:
    t0 = clock.now()                         # HTTP入口、署名前
    event = verify_and_decode(request)
    entry = route_form_entry(event)          # DBに依存しない
    progress = render_context_and_retry(entry)
    response, update_target = policy.preparing(event, progress)
    context.wait_until(prepare_save_and_edit(entry, update_target, t0))
    return response                          # 初期応答の所有者はここだけ
```

後続処理は現在の入口・候補・Draftを読む。新規入口で既存Draftを見つけたらP00へ、明示再開・追加入力なら指定Draftの元文脈へ進む。必要な短期Form Sessionを保存し、保存成功後だけ［入力フォームを開く］を表示する。通常の準備で新Draftの有効化や業務確定を行わない。新しい再確認は入口から再検証し、新しい本人向け画面でよい。実行中Futureの存続・永続再開を保証しない。

### 7.2 準備済みSessionを開く2秒予算

`t0`はそのButtonのHTTP受信時。署名・デコード・Session1回取得・認可・描画・直列化込みで `now < t0+2s` の場合だけ9を返す。期限と完了が同時なら期限優先。現在DraftとのJOIN・候補の再取得・外部APIは通常経路に含めない。期限切れ等の確定不整合の案内は[P2 §6.2](Presentation_共通設計案.md#62-起動時の排他的な応答)に従い、続きの入力のSession期限切れは同じDraft版・入力段階・方式・ページから再準備する。読込タイムアウトは本人向け4と［もう一度開く］を返す。期限後の取得結果には初期応答機能を渡さず、遅れたModalを追加送信しない。

この2秒は内部予算で、Discord初期応答3秒とは別である。入口前・送信経路・同期CPU処理はタイマーだけで保証できない。Workersの時計とタイマーの挙動、冷間・遠隔D1の時間は統合／実機で確認する。古いDraft版のModal表示は許容し、Submitと原子的保存で上書きを防ぐ。

### 7.3 中断・離脱と編集先

［再確認］はP2のFormEntryに保持した操作種別・対象・開始元から再準備する。初回D1応答を必要とせず、同じ請求月・レシート・訂正対象を維持する。署名済みGuild・actor・本人向け操作元と現在の対象を再検証する。準備ID・MAC capsule・実行世代・リース・取消マーカーは持たない。

［準備をやめる］の行き先と編集先は[P2 §5.3](Presentation_共通設計案.md#53-中断離脱期限)に従い、本人向け共通メニューF01へ移るだけとする。旧準備が遅れて旧画面を更新することも、再確認と合わせて準備画面が複数残ることも許容する。Draft破棄や業務取消に読み替えない。安全性はSubmitのSession認可・期限・用途・候補・現在Draft版と、Applicationの原子的保存で守る。

後続編集は初期応答で作成／更新した本人メッセージのみに限定する。初期応答がまだ反映されていなければ残予算内の待機を許すが、公開元や別Interactionへ編集先を切り替えない。初期受理の不明と編集失敗を区別し、404・token失効・編集成否不明は次の新しい操作から回復する。429再試行は残予算内だけ。利用者の次操作なしで表示が必ず修復される保証はしない。

準備試行の時間上限・Session利用期限はP2 §5.3を参照する。送出済みDB処理やPATCHの取消は保証しない。時間上限を実現するために永続的な終端状態を作らない。ログには段階別の時間・応答方式・読込回数・受理／編集の観測結果を残し、token・入力・全識別子は記録しない。

[Workers時計の制約](https://developers.cloudflare.com/workers/runtime-apis/performance/) · [waitUntilの寿命](https://developers.cloudflare.com/workers/runtime-apis/context/)

## 8. 再送と Application の保存契約

| 場面 | 同一性・保証 |
| --- | --- |
| 1 HTTP 受付内 | §6・§7で初期応答を1つ決定する。 |
| 同じInteraction IDで別のHTTPが届く | 署名を毎回検証。UI書込は Guild・actor・Interaction ID・ルートと正規化した入力を用いて再識別し、同じ結果へ復元する。同じIDで内容が違えば拒否する。準備の再実行・表示重複は許容するが、Draft保存を重複成立させない。初期応答は各HTTPのinlineのみで、別HTTP間の Discord 受理回数を Worker 単体では保証しない。後続編集は実際に存在した当該準備画面に限定する。 |
| 異なるInteraction IDで同じ確認ボタンを連打 | 同じ Confirmation／Operation の保存済み Receipt へ収束する。Application は所有者・同一性確認後、保存済み結果を Draft の現在版・期限より先に返す。未確定の実行だけ、確認・対象版・必要な DraftId／Revision を原子的に照合する。 |
| 別IDで即時操作を二重押下 | 同じ表示上の操作を示す参照と対象の期待版を渡す。対象変更・再実行を許すかは用途と保存契約で判定する。たとえば完了済みタスクに旧［完了］で新規完了履歴を追加しない。独立したコマンド再入力や同じ画像からの別の立替を対象IDだけでまとめない。 |
| 変更結果の応答喪失 | `/result` と同じ OperationId から照会。書込送出後の結果不明で、未発見を未実行とみなさない。公開通知が未配送なら保存結果と配送待ちを表示し、再登録を促さない。 |

静的な画面状態は原則保存しない。短期Form Sessionは所有者・定義・候補・入口・期限・期待Draft条件を持つ。Draftは提出入力、Confirmationは提示した業務候補、Operationは業務書込と配送結果の正本にする。確認ボタンの有効化前と即時業務操作前の追跡保存は維持する。`/result`の範囲は業務仕様§10.3で決定済みで、準備・Session・Draftの途中入力を列挙しない。UI保存の成否不明は同じ要求・Draft版から照会する（P2 §7）。

Draftの件数・期限と破棄／差し替えは[PR #19の横断契約](下書き管理と確認の原子性.md)に従う。新規入口で既存Draftを見つけたらP00、明示再開では一覧やP00を再び挟まず、§7.1の準備画面を経て元の1件へ戻る。破棄先行なら旧確定0件、確定先行なら元の1件を復元する。破棄で失効したConfirmationのOperationも理由付きで追跡する。Draft非由来の精算等は用途で固定された確認・業務前提を使う。Session利用期限・確認期限・Draft期限・結果の保持は別に扱う。

## 9. 代表処理シーケンス

| 入口 | 順序と観測する出力 |
| --- | --- |
| PING | Discord → HTTP署名検証 → Adapter が Ping → HTTP 200・Callback 1。D1呼出し0件。 |
| `/menu` → F01 | Adapter→Menu→4 EPHEMERALのF01。チャンネル別分岐なし、画面保存0件。 |
| 本人向けF01 → T00／A00 | 静的Button→署名済み本人元を照合できれば7。不明なら4で新規本人表示、明確な他人は拒否。 |
| 公開F01 → A00 | `v1:n:account` の Button → 署名済みInteractionの公開元を照合（§4）→ Menu → Callback 4＋EPHEMERAL のA00。元投稿への更新0件。 |
| P01の新規・訂正開始／再開 | 文脈付き準備中→対象・Draft・候補読込→Session保存成功→準備完了。同じ本人メッセージだけ編集。新規入口で既存Draftを見つけたらP00。P02等からの修正は直前画面の保存済みSessionを使う。 |
| P01を開く | 新Button→Session1読込・認可・期限・描画→2秒未満なら9、それ以外は4の再試行案内。現在Draft版はSubmit時に照合。 |
| Modal Submit | Adapter → フォーム定義・所有者・入口・版を照合 → Label解析 → 値を検証し期待版付きで保持 → 次の入力／修正用Session保存成功 → P02／P05／P06／編集案内。起動ボタンはそのSessionを直接開く。保存失敗・成否不明なら再確認付き準備画面。照合済み本人元画面があれば更新、公開元や元画面なしなら本人向け新規応答。 |
| 古いButton | 公開L04は Task の現在状態を取得。先に完了済みなら現在結果。本人用の古い編集画面は Revision 不一致で書込0件、新しい画面への導線。 |
| 再送・連打 | 同じ Interaction の再送は同じ入力を再識別。別 Interaction の確定連打は同じ OperationId。最初の保存直後にHTTP応答を喪失させてもレシート・業務記録・必要な配送予約は各1件。 |

## 10. 契約・統合テスト計画

テストは契約から小さく追加する。最初は署名境界、準備済みSession起動の応答選択、Modal解析を推奨する。P2固有の期待値は[P2 §10](Presentation_共通設計案.md#10-テスト方針と既存の証拠)に対応づける。次に状態と保存の競合を確認し、最後に別途承認された場で実Discordの到着と見え方を確認する。

| ID・層 | 操作・障害注入 | 判定する期待値 |
| --- | --- | --- |
| T01 Adapter | 生本文の空白を1バイト変更、署名のみ欠落／不正、古い・未来・非数値timestamp、署名付き壊れたJSON、正規PING | 不正署名／時刻401、正規署名＋不正JSON 400、PING 200＋1。いずれも業務・D1呼出し0。 |
| T02 Adapter／Router | 13 slash＋1 message のパラメータ化 fixture、Button・Message Componentの2種類のSelect・Modal Submitを別JSON fixtureで検証（表の後の例）、旧 `/home`、同名で誤った command type、DM、Guild A の対象を B から指定 | 有効な組だけ所定 Handler へ。Select の型キーを2形式間で入れ替えた fixture は構造エラー。未知・退役ルートは案内。DM・越境は拒否し変更0件。レシート対象の ID／チャンネル・投稿者・画像条件も確認。 |
| T03 ID・認可 | 無効Base64・上限超過・未知版・他Guild／他人／別channel、偽装した元Message ID、古いDraft版、旧公開Button | 改変・所有者不一致を拒否。最新Draftや別メッセージ編集0件。静的移動に表示世代を要求しない。 |
| T04 Modal | P01全5 Label（§5）、順番入替と Discord 数値ID変更、0人、Text・String Select・Checkbox Group・User Select（`resolved` 有／無） | 同じ `custom_id` に同じ値が対応。空配列は利用者入力のエラーへ。会計候補と Discord ユーザーの解決関数が分かれる。 |
| T05 Modal拒否 | Label／値のキー欠落、`null`、重複、未知ID、型不一致、旧 Action Row、古いフォームID、別人・候補外・古いDraft版 | 構造・認可・版それぞれの拒否。未検証の値の保存0件。合法な再編集は入力済み値を維持。Callback 9 は0件。 |
| T06 模擬時計 | 準備済みSession起動で署名等800msを含め合計1.9／2.0／2.1秒、同tickでpoll順を変更、最初のD1を3秒保留 | 1.9秒で描画済みなら9、他は2秒で4。初期応答1件、D1取得1回、後着9と別経路の初期API送信0件。 |
| T07 ローカル保存・Worker | Session期限境界、旧Draft版・旧候補のSubmit、別Sessionの同時初提出、採用済みSession再送、A確定後の未採用Bの提出 | 旧版はSubmitで拒否、Session採用と保存の片側確定0。同時提出の後の方はP00。同じ採用済みSessionからの新Draft作成0、別の有効な未採用Bは有効Draftなしなら保存可。 |
| T08 ローカル障害注入 | 初回DB応答前／Session保存前後でWorker停止、PATCH失敗・遅延・成否不明、再確認B完了後にAが旧画面更新、準備離脱後完了 | DB前から同じ入口・対象月で再準備可。表示重複は許容し不正保存0件。公開PATCH0件、初期の別経路送信0件。 |
| T09 ローカル統合 | 公開F01と任意channelの本人F01→T00／A00、公開未設置、他人・メタデータ欠落、ページ送り、再開、P06各入力・次の人・確認からの修正、Session保存失敗／成否不明、元画面消失、遅延5／6 | 公開4 EPHEMERAL、照合済み本人7、不明は新規本人表示。静的画面保存0・公開編集0。再開は準備画面、続きは要約／確認表示前のSession保存後、そのボタンから追加Modal。保存未確認なら起動ボタン0、再確認付き準備画面へ。 |
| T10 ローカルD1／契約 | 同一HTTPの論理再送と別IDの重複押下、内容違いの同一ID、破棄↔確定の競合、確定後に応答を破棄 | 所有者照合、確定後のReceipt、対象のRevision、業務記録数とOutbox数をSQLで比較。破棄先行0件、確定先行1件。届かなかったHTTP応答だけでは保存失敗と判定しない。 |
| T11 実Discord／リモート | 公式のエンドポイント検証、サーバー2利用者・スマホ／デスクトップ、冷間とD1遅延、P01の5 Labelと選択解除、閉じた元画面の提出、後続編集・準備離脱・Draft破棄、リモートDB通信断 | サーバー側ログとDiscordの実際の表示・応答時刻を相関。3秒内の受理、準備表示から Buttons の回復、実payloadの空配列、UIの編集先・送信順、原子的保存と成否不明照会を観測。 |
| T12 本文上限・受信期限 | 有効署名付きで、想定最大のModal（5 Label・上限長のUTF-8入力）、最大選択数のSelect、`resolved` のユーザー・メンバーや画像投稿のメッセージ情報を含む正規のfixture。採用した上限の直下／同値／超過と、本文の受信完了が2秒の前後になるHTTPケースも別に試す。 | 通常の受信速度で送った正規fixtureが413や408で拒否されずデコードに進むことを確認。暫定値を超える有効fixtureがあれば制限を見直す。超過を長さ申告の有無によらず413とし、期限までに読み切れないときは408。実Discordでは本文のバイト数・受信時間を計測し、本文そのものはログに残さない。 |

T02 のデコード用 JSON 例。共通の署名済みエンベロープと、対応する画面／フォームの参照を fixture 側で補う。

**Message Component（Interaction 3）**

```json
{"type":3,"data":{"custom_id":"v1:u:pick-member:AAAAAAAAAAAAAAAAAAAAAA","component_type":3,"values":["M-1"]}}
```

```json
{"type":3,"data":{"custom_id":"v1:u:pick-user:AAAAAAAAAAAAAAAAAAAAAA","component_type":5,"values":["111111111111111111"]}}
```

**Modal Submit（Interaction 5）**

```json
{
  "type": 5,
  "data": {
    "custom_id": "v1:m:AAAAAAAAAAAAAAAAAAAAAA",
    "components": [
      {"type":18,"id":1,"component":{"type":3,"id":2,"custom_id":"member","values":["M-1"]}},
      {"type":18,"id":3,"component":{"type":5,"id":4,"custom_id":"assignee","values":["111111111111111111"]}}
    ]
  }
}
```

PR #18 の既存証拠は、署名付き PING・本文改変などの拒否、本人向け message と Label 付き型9のJSON、Miniflare/WorkerdでのD1原子性・レシート復元、配送モック・模擬scheduled。Modal はローカル初回10.04ms・50回でp95 2.12ms。PoC実装 では Modal Submit・文脈認可・実D1読込を含む2秒競合を扱っていない。Discord実トラフィックとクライアント、冷間Worker・遠隔D1の応答時間と障害分類、Cloudflare Cron配信と配送照合は未検証。本提案では T01〜T12 の実行を伴わない。

## 11. 依存とレビュー論点

| 接続先 | 必要な契約 | 後続の判断 |
| --- | --- | --- |
| P2 UI共通 | 静的移動・操作元照合、FormEntry、Session、RendererとHandler | [P2共通設計](Presentation_共通設計案.md)で具体化。個別DTO・符号表はP3。 |
| Application | 現在の候補・対象・入口検証、Draft版付き保存、確認・即時業務操作の追跡、結果・配送照会 | 公開API、UI保存の冪等キーと照会、保持期間、確定と破棄の原子性。`/result`の対象範囲は決定済み。 |
| Repository | Sessionの1回取得、初提出採用とDraft更新の原子性、版付き変更、結果復元 | D1物理設計・時刻基準・未解決要求の保持とリモート照会。準備リースや取消記録は要求しない。 |
| Discord／Worker | Callback、Label、編集先、期限、waitUntilとTimer | 実payload・元画面消失・冷間・遠隔D1、本文上限と時刻窓。実Discord受理は未検証。 |

本書は設計の整合修正であり、T01〜T12の実行結果ではない。仕様に判断を追加する必要があれば、正本を変更せずPR本文へ提案する。
