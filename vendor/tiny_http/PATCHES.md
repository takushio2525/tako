# tiny_http 0.12.0 の写し（tako が当てた差分）

> English summary: this is the crates.io release of tiny_http 0.12.0, used through
> `[patch.crates-io]` in the workspace `Cargo.toml`. The code changes are the ones in
> tiny-http/tiny-http#294 (drain unread request bodies through a fixed-size buffer),
> tiny-http/tiny-http#291 (do not reserve an idle worker twice during a burst of connections),
> and two small tako-only additions: the accept thread reports that it has ended, and waits for
> `hold_listeners_open` before it closes the listening socket (`src/lib.rs`); and the two halves of
> an accepted connection wait for `hold_connections_open` before they close their descriptors
> (`src/lib.rs`, `src/util/refined_tcp_stream.rs`).
> Remove this copy once crates.io ships a tiny_http release that contains both fixes and an
> equivalent of those additions.

## 何の写しか

crates.io の配布物 `tiny_http-0.12.0.crate`（sha256
`389915df6413a2e74fb181895f933386023c71110878cd0825588928e64cdc82` = 写す前の `Cargo.lock` の checksum と同じ）を
展開したもの。ワークスペースの `Cargo.toml` の `[patch.crates-io]` で当て、`exclude` で member から外している
（fmt / clippy / test の対象にしない）。tako の規約（日本語のコメント等）へ書き換えない。

## 当てた差分

### 1. `src/util/equal_reader.rs` の `EqualReader::drop`（上流 PR と同じ）

上流 PR: https://github.com/tiny-http/tiny-http/pull/294 （2026-12 時点で未 merge）。+/- の行はこの PR と同じ。

```diff
--- a/src/util/equal_reader.rs
+++ b/src/util/equal_reader.rs
@@ -65,11 +65,14 @@
 {
     fn drop(&mut self) {
         let mut remaining_to_read = self.size;
+        // `size` comes from the request's declared Content-Length, which the peer controls.
+        // Drain through a fixed-size buffer instead of allocating that many bytes.
+        let mut buf = [0u8; 8192];
 
         while remaining_to_read > 0 {
-            let mut buf = vec![0; remaining_to_read];
+            let want = remaining_to_read.min(buf.len());
 
-            match self.reader.read(&mut buf) {
+            match self.reader.read(&mut buf[..want]) {
                 Err(e) => {
                     self.last_read_signal.send(Err(e)).ok();
                     break;
```

**理由**（tako の Issue #3101）: 本文を読み切らずに要求を捨てると、tiny_http は残りの本文を読み捨てる前に
「残りの長さ」ぶんのバッファを 1 回で確保していた。長さは相手が宣言した Content-Length そのものなので、
仮想アドレス空間を超える値（例 2^50）の要求 1 本で確保が失敗し、`handle_alloc_error` でプロセスごと abort した
（`catch_unwind` では受け止められない）。実測では、remote daemon（Origin 不一致の 403・接続元の検証の 403・
`/api/health`）と GUI 内蔵の MCP HTTP（トークン無しの 401・Origin 不一致の 403・本文の途中で閉じる）の
どれでも、要求 1 本で SIGABRT（`memory allocation of 1125899906842624 bytes failed`）になった。
`isize::MAX` を超える値は `capacity overflow` の panic になり、応答が返らなかった。

### 2. `src/util/task_pool.rs` の `TaskPool::spawn`（上流 PR と同じ）

上流 PR: https://github.com/tiny-http/tiny-http/pull/291 （2026-12 時点で未 merge）。+/- の行はこの PR と同じ
（判定を `dispatch` へ切り出す。PR の回帰テスト `a_burst_of_blocking_jobs_does_not_reserve_an_idle_worker_twice`
もファイルの末尾にそのまま入っている。写しは member ではないので tako の CI では走らない）。

```diff
--- a/src/util/task_pool.rs
+++ b/src/util/task_pool.rs
@@ -69,7 +69,17 @@ impl TaskPool {
     pub fn spawn(&self, code: Box<dyn FnMut() + Send>) {
         let mut queue = self.sharing.todo.lock().unwrap();
 
-        if self.sharing.waiting_tasks.load(Ordering::Acquire) == 0 {
+        self.dispatch(&mut queue, code);
+    }
+
+    fn dispatch(
+        &self,
+        queue: &mut VecDeque<Box<dyn FnMut() + Send>>,
+        code: Box<dyn FnMut() + Send>,
+    ) {
+        // Queued jobs already reserve idle workers, even before those workers
+        // wake and decrement waiting_tasks. Do not reserve them twice.
+        if self.sharing.waiting_tasks.load(Ordering::Acquire) <= queue.len() {
             self.add_thread(Some(code));
         } else {
             queue.push_back(code);
```

**理由**（tako の Issue #3125）: 接続ごとのスレッドの溜まり（`TaskPool`）は、待っているスレッドの数
（`waiting_tasks`）が 0 でなければ仕事を列へ積んでスレッドを 1 本起こすだけだった。待っている数が減るのは、
起こされたスレッドが列の錠を取り直した後なので、受け入れのスレッドが接続を続けて受け入れると、同じ待ち手を
2 回以上あてにして、取り手の居ない仕事が列に残る。先に取られた仕事が読み終わらない接続（keep-alive で次の要求を
待つ・何も送らない）だと、残った仕事（= 後ろの接続の要求）は、別の接続の仕事が終わってスレッドが空くまで
誰も読まない。待ち行列に溜まった接続を一度に受け入れる場面（受け入れのスレッドを立て直した直後。tako の
#3060 / #3067 / #3079）で起き、GUI 内蔵の MCP HTTP では、待ち受けを諦めている間に来た要求に、立て直した後も
20 秒答えなかった（CI の macOS で間欠的に落ちたテスト
`mcp::http::tests::accept_error::issue3079_諦めた後もfd表が空けば同じポートでinitializeに答える`）。
実測（素の tiny_http。何も送らない接続 4 本 + 要求を書いた接続 1 本を待ち行列に溜めてから受け入れを始める）:
修正前の判定（`== 0`）は 20 回中 17 回、要求に 3 秒答えなかった。PR の回帰テスト（列の錠を持ったまま続けて
渡す = 壊れる順序を決定的に作る）は、修正前の判定で 10 回中 10 回落ち（6 本中 4 本しか始まらない）、修正後は
10 回中 10 回通る。列に積むのは「待っている数 > 列に残っている仕事の数」のときだけになり、残りはスレッドを
足して走らせる（待っている数の増減は列の錠の内側だけで起きるので、列に積んだ仕事には必ず取り手が居る）。

### 3. `src/lib.rs` の受け入れのスレッドの印と、閉じるのを待たせる札（tako だけの差分）

上流の PR は無い。足した公開の口は 3 つ（`Server::accept_thread` → `AcceptThread::has_ended`・`hold_listeners_open` →
`ListenersOpen`）で、既存の口の形と振る舞いは変えていない。受け入れのスレッドは待ち受けを素の `Listener` でなく
`AcceptListener` で持ち、drop（ループを抜けた・panic で巻き戻った・スレッドを立てられなかった）で印を立ててから、
札の錠を取って閉じる。

```diff
--- a/src/lib.rs
+++ b/src/lib.rs
@@ from_listener
         let inside_close_trigger = close_trigger.clone();
         let inside_messages = messages.clone();
+        let accept = AcceptThread::default();
+        let server = AcceptListener {
+            listener: Some(server),
+            accept: accept.clone(),
+        };
         thread::spawn(move || {
@@ AcceptListener（足した型）
+impl Drop for AcceptListener {
+    fn drop(&mut self) {
+        self.accept
+            .ended
+            .store(true, std::sync::atomic::Ordering::Release);
+        let _closing = hold_listeners_open();
+        self.listener = None;
+    }
+}
```

**理由**（tako の Issue #3147）: macOS（XNU）の close は、閉じる fd の上で別のスレッドが syscall の途中だと、
ソケット本体を排出中（`SS_DRAINING`）にして二度と戻さない。以後そのソケットで眠った accept は、最初の相手で
ECONNABORTED を返して抜ける。tako の監督（`remote_accept`）は待ち受けの複製を持ち、受け入れのスレッドが抜けたら
同じソケットで張り直すので、抜ける瞬間に見張りや fd の走査の `getsockname` が重なると、張り直しが効かなくなる。
受け入れのスレッドが抜けたことを fd に触れずに知る口と、走査の間は閉じるのを待たせる口は、待ち受けを持っている
tiny_http の中にしか作れない（`Server` は待ち受けを外から見せず、閉じるのは受け入れのスレッド）。

### 4. `src/util/refined_tcp_stream.rs` の接続の fd の閉じ方と、待たせる札（tako だけの差分）

上流の PR は無い。足した公開の口は 1 つ（`src/lib.rs` の `hold_connections_open` → `ConnectionsOpen`）で、既存の口の形と
振る舞いは変えていない。`RefinedTcpStream` は `Stream` を `Option` で持ち（`None` になるのは drop の中だけ）、`shutdown` は
今までどおりその場で行い、fd を閉じるところだけ札の錠を取る。

```diff
--- a/src/util/refined_tcp_stream.rs
+++ b/src/util/refined_tcp_stream.rs
@@ pub struct RefinedTcpStream
-    stream: Stream,
+    // `None` only while being dropped
+    stream: Option<Stream>,
@@ impl Drop for RefinedTcpStream
         if self.close_write {
-            self.stream.shutdown(Shutdown::Write).ok();
+            self.stream().shutdown(Shutdown::Write).ok();
         }
+
+        // the other half may still be in use, see `hold_connections_open`
+        let _closing = crate::hold_connections_open();
+        self.stream = None;
     }
```

（ほかの行は `self.stream` を `self.stream()` で引く形への置き換えだけ）

**理由**（tako の Issue #3171）: tiny_http は受け入れた接続 1 本に fd を 2 本持つ（accept の fd = 書き側、その
`try_clone` = 読み側）。次の要求がもう来ないと分かると（`Connection: close`・相手の片側閉じ・受信の期限切れ）、応答を
書いている途中でも読み側を閉じる。macOS では、その瞬間に別のスレッドの `getpeername` 等が同じ番号に当たっていると、
差分 3 と同じ仕組みでソケット本体が排出中になり、書き側の待つ書きが EBADF で返って大きな応答が途中で切れた。本文を
読まずに断ったときは逆に書き側が先に閉じ、残りの本文の読み捨てが打ち切られて、送っている相手へ RST が返った。
どちらの半分も `RefinedTcpStream` の drop でしか閉じないので、待たせる所はここ 1 つで足りる。

### 5. `Cargo.toml` の末尾に `[lints.rust] warnings = "allow"`

registry の依存は cargo が `--cap-lints allow` で警告を黙らせるが、path の写しは local の扱いになり、
上流のコードの警告（未使用の import・使われない trait の 2 件）が毎回のビルドに出て、警告ゲート
（`scripts/warning-gate.sh`。Windows の CI）を落とす。registry の依存だった頃と同じ扱いに戻すための 2 行で、
コードには触れていない。

## 写さなかったファイル

- `examples/ssl-key.pem` / `examples/ssl-cert.pem`: 上流の TLS の例（`examples/ssl.rs`）が読む秘密鍵と証明書。
  tako は SSL の feature を使わず、例は依存としては組まれない。鍵・証明書をリポジトリへ入れない規約（秘密鍵を
  コミットしない・ルートの `.gitignore` の `*.key` / `*.pem`）に従って写していない

## 足したファイル

- `PATCHES.md`（このファイル）

## 外す条件

crates.io の tiny_http が、この確保（差分 1）と仕事の積み残し（差分 2）の両方を直し、受け入れのスレッドの終わりを
fd に触れずに知って閉じるのを待たせる口（差分 3）と、接続の fd を閉じるのを待たせる口（差分 4）にあたるものを持った版を
出したら外す。
一部だけなら、残りの差分を当てたまま版を上げる（写しを作り直し、表を新しい配布物の値にする）。
0.12.x の版なら、ワークスペースの `Cargo.toml` の `[patch.crates-io]` と `exclude` の `vendor`、
この `vendor/tiny_http/` を消し、番犬（`crates/tako-control/tests/issue3101_tiny_http_drain_watchdog.rs`・
`crates/tako-control/tests/issue3125_tiny_http_task_pool_watchdog.rs`・
`crates/tako-control/tests/issue3147_listener_fd_watchdog.rs`）の写しの検査を外して
`cargo update -p tiny_http` する（`THIRD-PARTY-LICENSES.md` は `bash scripts/third-party-licenses.sh` で
作り直す）。0.13 以上でしか直らないなら、破壊的変更を確かめてから上げる。
差分の振る舞いのテスト（巨大な Content-Length の要求の後も答える・待ち行列に溜まった接続を一度に受け入れても
要求を積み残さない）は、写しを外した後も残す。

## 番犬が見ること

`crates/tako-control/tests/issue3101_tiny_http_drain_watchdog.rs` が次を検査する。

- 写しの各ファイルが、下の表の配布物の sha256 と一致する（差分を当てた 5 ファイルとこのファイルを除く）。
  表に無いファイルが増えていない・写さなかったファイルが戻っていない
- `EqualReader::drop` が残りの長さで確保しない（固定の大きさのバッファで読み捨てる）
- `Cargo.toml` の `[patch.crates-io]` と `exclude`、`Cargo.lock` の tiny_http が registry ではなく写しを指す
- 巨大な Content-Length の要求を捨てた後も、tiny_http のサーバー・GUI 内蔵の MCP HTTP が生きていて次の要求に答える

`crates/tako-control/tests/issue3125_tiny_http_task_pool_watchdog.rs` が次を検査する。

- `TaskPool::spawn` が列に残っている仕事の数と待っているスレッドの数を比べて積むか足すかを決める
  （`waiting_tasks == 0` の判定へ戻っていない）
- 何も送らない接続と要求を書いた接続を待ち行列に溜めてから受け入れを始めても、要求に答える

`crates/tako-control/tests/issue3147_listener_fd_watchdog.rs` が次を検査する。

- 受け入れのスレッドが待ち受けを `AcceptListener` で持ち、印を立ててから札の内側で閉じる
- 札を持つ間は待ち受けが閉じず、受け入れのスレッドが抜けたことは閉じる前に分かる
- `RefinedTcpStream` が `shutdown` の後に札の内側で接続の fd を閉じる。札を持つ間は 2 本とも閉じず、応答の終わりは
  先に相手へ届く

## 配布物の各ファイルの sha256

`tiny_http-0.12.0.crate` を展開した直後の値（`shasum -a 256`）。`examples/ssl-key.pem` と `examples/ssl-cert.pem` は写していない。

```text
d2a5c2966bca9bcb96f1fb22d7839be5e6dc329dd4e3237696b5c0682720faef  .cargo_vcs_info.json
dcc4e04a9952ff446b9d78c624d80379b0f20f5817a89b9b2b1ab8b55b82fd52  .gitattributes
862b496fc6c3802d87dc5472252d5ca0c3622ac8d511938e23d0b99b0b3421a7  .github/workflows/ci.yaml
ae721fd622577df42b792ff6f37834da5bfddcf4ae9647af71e7a53470ad3283  .gitignore
f502b2cccd3ea9e63111b8cecd540a07ed4fedf00c46c6361607d8fbdfabc2ee  CHANGELOG.md
7cb7bf8e1832e3a4d1be881a334fbe26cb63d8d1d215c9024da2a2a7defb0f3c  Cargo.lock
03c7dfc1df0bbf4274890d33e256baddd4c77e0f9eaee1035ef07a250d229db8  Cargo.toml
43a7c801ff2acd0fd3af6c26bbdd8824bc0cf188fb19e479cd3c58cdc8d56ea6  Cargo.toml.orig
a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2  LICENSE-APACHE
e69bb98ae371fc43e5ef9cb1fc648762faf92edd93a8afd71411fac419b1b550  LICENSE-MIT
3f8d7fb0101454ba4a3704d7bd4e29b81a142014b66640f3a0cce936214d95c8  README.md
803e8ac58aadee8bf3c037d622e04473b597c4c3399dfe0951065943599254ab  benches/bench.rs
cc095046b2e9ae44dc095032185db2d478e6e556159614e93917f64c60ba3430  examples/hello-world.rs
72b51bbf38c4b60638ea635752fe071c4f329dcf8a615badaf8228078d63030f  examples/php-cgi-example.php
f2650e84a807f11cec6568a9893169bea17dd2eb0013302d7dda38b5da249a55  examples/php-cgi.rs
5b93dd6584c3bea80896391842ceca5f2f350435b2470c7c0a5dd33fb4a46d92  examples/readme-example.rs
05d84565ef1e38f5782296ae8bc014b621f4e0b9e7827274b5468efbc1aa3921  examples/serve-root.rs
8a171360b51c9bf4fc9b108e263cfe90c689891c56674cea38e4c29e98c9b836  examples/ssl-cert.pem
e345c5c79dba8fd849f31fb06ee871a32d1f1bf1ef4c15b510e70a2524009626  examples/ssl-key.pem
1595c78153214ffc5e5724aba903164e61f33fca1083c727f1d5c417aeee85b5  examples/ssl.rs
69c96aa370a0378f072dab65fa3ab935309032fe2ddf537c523abce6e9662a0f  examples/websockets.rs
8fcc6344c2259e91677c267cd9e022a316463a1b03bb805c0a2ec692ef94c898  src/client.rs
5cae33d9517acdf3f559488acbd4fd727b565ac5e10234b060d37f6398ef2c7b  src/common.rs
67dbb92f1d7b3edc8b9fb85b6d770bd50250fb08cde0fdc9e75ceacb68125ac0  src/connection.rs
5545e94107ab9b4474ad8253d6367f0a20a696ad3f647c97136e21c2824b4a90  src/lib.rs
ef8fcf8d36706a0e1a146f3262917b4631ecf8db925408d4b6959a0d7423695a  src/request.rs
946c4aa551b7a16cc2ea5f86f8ae2ce9b9bda3faecb2f9d1057d5bc17cb2dbdc  src/response.rs
dd38964c51c5d9fe6dbafd383e172f89d0f62f8d52042e94247cc1d67e07c29e  src/ssl.rs
7a7317d2d6d5e75b7e57caa282180a21ec0639e71813e5498a75dcba0dab7e7d  src/ssl/openssl.rs
d39f329d74f611ec992c0a559a8ea32280b66981380f78683142102a0b758268  src/ssl/rustls.rs
b6a2a4848acb46fbacc7593629cf6d2fac745e852ead9bf57e014e32623ca1b4  src/test.rs
a6921b2eb16600070647c41a339c57eb2f616f24116b8b7135cf9a26b2e5ceec  src/util/custom_stream.rs
7d7916b42316d745c12185509fa5719dd9a032fef1c19fe8057b154f48e8db55  src/util/equal_reader.rs
2c92bf51a069ec7d6aa647fb44709bbb013131c43cd1667a4a0d1784a57eab6b  src/util/fused_reader.rs
ac283569e0e24d4f5ff7515a4c74ea08a2cc8439152a17dd1121030429ebcb4f  src/util/messages_queue.rs
107ceae83c9a10672be797a1805e13772f9c25e68b74e02bef6f45af85018293  src/util/mod.rs
f1ee3a06ded63843209120d2d9bf94ae113bc781be91daedce7f5ce9e537a6a1  src/util/refined_tcp_stream.rs
5ad84c87bd412edec8b289639d6d21486201e84f25a7edc1be4284be59c5570c  src/util/sequential.rs
08e3cc8139d1512bb751f828e9838579d8848607e7172ae41b4033d8ecc46fdb  src/util/task_pool.rs
591757acb069d74c6f3a36acee1d931ddb13fe9bc06fe8527d23527071c36e35  tests/input-tests.rs
ccb382c4c2205caa6025ad8c53c8c101f4fb7f2288c6891c6e04ddb6b31882d3  tests/network.rs
66548e609ce52e8b20e557c3cebab465ed276af5246ea60921a3c344507a0a94  tests/non-chunked-buffering.rs
1a59a54cde25b90d737f1285a5173b560f962bb8ca9e0a6c74477a5b366b431d  tests/promptness.rs
0bf6f66c281fb0ac1b59228c6933cfe49ba8423b7c4fb211b72fa0d800153250  tests/simple-test.rs
2aed60864d0edb33157bfb3da9fe5d373001cf411a2e6b6fcb065dc972cc8887  tests/support/mod.rs
f4a474b808bc0832cf6b1c0e1db754d81a2ae2ea6cf1f539838ac23051e5f8f7  tests/unblock-test.rs
9b104a35858ef9b11d8c7e8803c2399d01b01b2faaf75a10d66dc110356f7dca  tests/unix-test.rs
```
