# RoomshareDailyTaskBot の開発方針

このプロジェクトの第一の目的は、利用者がテスト・内部設計・コードレビューを学び、期待結果と変更の妥当性を自分で判断できるようになること。実装・提案の際は先に具体例で「どの失敗を防ぐか」「どの観測で判断できるか」「何は分からないままか」を示し、選択肢とトレードオフを共有する。

## 1. 文書と権限の境界
- 業務ルールの正本は [仕様書](docs/specs/仕様書.md)（別冊：[UI画面設計](docs/specs/UI画面設計.md)・[コマンド設計](docs/specs/コマンド設計.md)・[用語集](docs/specs/用語集.md)）。設計資料は [ドキュメント目次](docs/README.md) から参照する。
- 文書の担当・書き方・検証は [文書の書き方と検証](docs/文書の書き方と検証.md) に従う。実装担当は正本（`docs/specs/`）を直接変更せず、必要なら PR または Issue で提案する。
- 外部の設計批評や比較資料は参考として扱い、確認した事実・未再現の仮説・改善候補を区別する。批評から直接仕様変更や全面改修に進まない。
- PR の自動マージ、本番・テスト環境へのデプロイは行わない。
- ファイルの削除・移動や仕様の削除など破壊的な変更は、Issue で明示された範囲に限る。

## 2. 設計・実装の原則
- 業務層（`crates/domain`・`crates/application`）は外部 I/O・直列化に依存しない純粋な層として維持し、[コーディング方針](docs/implementation/コーディング方針.md) に従う。
- `crates/worker` は外部との橋渡し・配線のみに限定し、業務ロジックや計算を持ち込まない。
- `util.rs` / `helper.rs` / `common.rs` のような汎用ファイルを作らない。置き場所に迷う場合は勝手に作らず相談する。
- コメントは [ADR 0003](docs/decisions/0003_コメントの書き方.md)、試験は [ADR 0004](docs/decisions/0004_試験の書き方.md) に従う。安易な lint 回避や、業務上の例外・制約をコメントだけで済ませる実装（対応する型制約や日本語テストがない状態）を禁止する。
- 単体テストはロジック検証（業務層など）、結合テストは配線・契約検証（`worker`）に棲み分け、`worker` に業務ロジックの単体テストを置かない。

## 3. 作業と検証の進め方
- 各変更では、どの仕様をどの入力・操作・期待値で確かめるかを先に示す。不具合修正は可能なら最小の再現テストから始める。
- Issue や仕様メモで指定されたスコープ外のファイル（Forbidden paths）は編集しない。同じエラーや失敗に 2 回修正を試みても解決しない場合は、状況と原因仮説を報告して停止する。
- 完了報告では「自動テストで確認した範囲」「模擬環境の前提」「実機・障害時に残る確認」を分けて記録する。テスト件数や CI 成功だけで受け入れ完了と判断しない。

## 4. 検証コマンド（変更レイヤーに応じて実行）
- Rust / Worker：`cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings && cargo clippy -p roomshare-persistence -p roomshare-worker --target wasm32-unknown-unknown --locked -- -D warnings && cargo +1.91.0 test --workspace --locked && pnpm build && pnpm test && pnpm check`
- Docs / Purity：`python scripts/check_core_purity.py && python scripts/check_guardrails.py && python scripts/check_docs.py all && python -m unittest discover -s scripts`
