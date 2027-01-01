# 0008 Discord の対話を別の crate に分ける

- 決めた日：2027-01-01
- 状態：採用

## 決まり

1. 入力欄の段・下書き・確認を経て会計の記録や定期支払いを1件ずつ進める手順は、crate `dialogue` に置きます。
2. `dialogue` が依存してよいのは `domain` と `application` だけです。`domain`・`application` と同じく、直列化・通信・保存の crate に依存しません。
3. `dialogue` に依存してよいのは `persistence`・`presentation`・`worker` です。`application` と `web` からは依存しません。
4. 会計の計算、訂正と取消の規則、記録の形は `application` と `domain` に残し、どの入口からも同じものを使います。
5. ほかの crate の分け方は [ADR 0002](0002_crateの分け方.md) と [ADR 0007](0007_WebUIの責務の分け方.md) のままです。

## 理由

下書きと確認は、Discord のフォームの欄の数と応答の期限に合わせて、入力を何回かに分けるためのものです。WebUI は1つの画面で入力を終えるので、どちらも使いません。

業務の手順と同じ crate に置くと、WebUI のコードが Discord の下書きに触れても、コンパイルは通ります。その結果、ブラウザーでの操作が、Discord で書きかけた内容を消してしまうおそれがあります。crate を分ければ、そのようなコードはコンパイルできません。
