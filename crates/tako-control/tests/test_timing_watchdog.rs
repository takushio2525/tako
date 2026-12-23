//! 番犬: 効果を**実時間で比べている**テストがワークスペースに無い（#1220 / #1167）
//!
//! ## なぜ止めるのか
//!
//! 「速くなっている」を `Instant::elapsed` の**比較**で固定したテストは、片方の
//! 計測窓にだけスケジューリングの待ちが入った回に落ちる。実測で 2 件踏んだ:
//!
//! - #1167: `claude_remote_link` の `追記ぶんだけ読むと定常コストが増えない`
//!   （高負荷で 4 回に 1 回）
//! - #1220: `remote_link_live` の `一覧付与のコストが桁で問題ないこと`
//!   （初回 23.8ms / 2 回目 1.7ms なので、2 回目に 22ms 止まれば反転する）
//!
//! 直し方は**測る軸を替える**こと。守りたい性質を負荷に依らない量
//! （読み出しバイト数 / 走査回数 / 呼び出し回数）で書けば、混み具合に依らず
//! 同じ性質を桁で固定できる。規約は `.agent/conventions.md`
//! 「効果を測る単体テストは実時間で比べない」。
//!
//! ## 何を違反とするか（**誤検知しない形**）
//!
//! `assert` 系マクロの**条件部**に、実時間の値が **2 つ以上**現れる形だけを落とす
//! （`assert!(warm <= cold, …)` / `assert!(t1.elapsed() < t0.elapsed())`）。
//! 実時間の値とは `.elapsed()` そのものと、`let x = ….elapsed();` で束縛された名前。
//! 名前は**束縛した関数の中の assert でだけ**数える（#2424。ファイル全体で 1 つに畳むと、
//! 別のテストが同じ名前で持つ実時間ではない値まで数える = 下の `duration_names`）。
//!
//! 拾えないのは「`let` と `.elapsed()` が別の行に分かれた束縛」だけ（そのときは
//! `.elapsed()` が assert の条件部へ直接現れる形になりやすいので、そちらで捕まる）。
//!
//! 対象外（時間で書くのが正しい形。tests 配下の実際の使い方を分類して決めた）:
//!
//! | 形 | 例 | なぜ対象外か |
//! |---|---|---|
//! | タイムアウト / 待ち | `while t0.elapsed() < limit` / `Instant::now() < deadline` | 主題が「待つこと」。assert の条件部ではない |
//! | 報告のみ | `println!("所要={elapsed:?}")`（`issue1011_agents_scan_cost_e2e`。assert は回数） | 落ちる材料にしていない |
//!
//! ## 絶対予算は「宣言したものだけ」（#962 で広げた）
//!
//! 実時間の値が **1 つ**の形（`assert!(elapsed < Duration::from_secs(2), …)`）は
//! 2 窓の比較ではないので上の規則には当たらない。以前はこれを一律で対象外に
//! していたが、その根拠（**桁で開けてあれば負荷で反転しない**）が成り立って
//! いない実例が出た:
//!
//! - #962: `remote::tests::daemon_stop_implはゾンビpidを終了済みとして扱う` は
//!   予算 **2 秒**に対し、落ちる側（`daemon_stop_impl` のタイムアウト経路）が
//!   **5 秒**。桁が開いていないうえ、正常でも観測 1 回ぶんの `/bin/ps`
//!   （fork+exec）が詰まれば実測 2.27 / 5.10 / **10.07 秒**まで伸びた
//!
//! 桁が開いているかはソースからは判らないので、**置く側に根拠を宣言させる**
//! （[`ABSOLUTE_BUDGET_ALLOWLIST`]）。#962 の直し方は測る軸を替えること
//! （機構の観測値 = どの経路で抜けたか / 何回待ったか）。
//!
//! 実時間の値は、条件部の `.elapsed()` と `elapsed` を含む名前に加えて、**束縛した名前**も数える
//! （#3167。`let waited = started.elapsed();` の `waited` を見ていなかったので、9 か所が宣言なしで
//! 素通りしていた）。どの束縛を追い、どれを追わないかは [`absolute_budgets`] に書く。
//!
//! ## 走査範囲（#962 で広げた）
//!
//! `crates/*/tests/` だけでなく **`crates/*/src/` の `mod tests` も見る**
//! （#962 の現場は `remote.rs` の `mod tests` で、tests 配下しか見ていない
//! 番犬には**最初から見えていなかった**）。A/B の旧経路アーム
//! （`// … LEGACY_ARM 開始` 〜 `終了`）は両方の規則で対象外にする。
//!
//! ## 相棒
//!
//! `remote_link_watchdog.rs` の `追記ぶんだけ読む検査を実時間で測っていない` は
//! **1 ファイルに閉じた強い規則**（`claude_remote_link.rs` のテストは `Instant`
//! そのものを禁止）。こちらはワークスペース全体を、上の 2 形だけで見る

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("リポジトリルート")
        .to_path_buf()
}

/// `crates/*/tests/` と `crates/*/src/` の `.rs` を集める（#962 で src も対象にした）
fn test_sources() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(crates) = std::fs::read_dir(repo_root().join("crates")) else {
        return out;
    };
    for entry in crates.flatten() {
        let mut stack = vec![entry.path().join("tests"), entry.path().join("src")];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let path = e.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|x| x == "rs") {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    out
}

/// コメントと文字列を潰す眺めは `call_graph` が `production_range::code_view` で作る
#[path = "common/production_range.rs"]
mod production_range;

/// 関数の本体の範囲は `call_graph` の 1 実装を引く（#2424。波括弧の対応で取るので、
/// テストの途中の入れ子の関数やクロージャで囲みの関数を取り違えない）
#[path = "common/call_graph.rs"]
mod call_graph;
use call_graph::{FnDef, Source};

/// A/B の旧経路アームの除去は #1252 / #1265 の番犬と共有する（前処理を 2 か所に書かない）
#[path = "common/test_source.rs"]
mod test_source;
use test_source::blank_arms;

/// A/B の旧経路アームの囲み（`TAKO_<番号>_LEGACY_ARM`。番号は見ない = 全 Issue 共通）
const ARM_BEGIN: &str = "LEGACY_ARM 開始";
const ARM_END: &str = "LEGACY_ARM 終了";

/// 走査用の眺め（アームを空行へ潰してから、コメントと文字列を潰す）と、その中の関数。
/// 行数はどちらの前処理でも保たれるので `file:line` はそのまま数えられる
fn scan_view(rel: &str, src: &str) -> Source {
    let (body, _) = blank_arms(src, ARM_BEGIN, ARM_END);
    Source::new(rel, &body)
}

/// 実時間の**絶対予算**（実時間の値 1 つと `Duration::from_*` の比較）を許す場所。
///
/// 単一の絶対予算そのものは悪ではない。**落ちる側と桁で開いていれば**負荷では
/// 反転しない。桁が開いているかはソースからは判らないので、ここに根拠を書く形で
/// 宣言させる（#962 は 2 秒の予算に対して落ちる側が 5 秒 = 開いていなかった）。
///
/// 足すときは「正常時の実測」と「回帰したときの値」を書くこと。
/// 桁が開かないなら測る軸を替える（#962 の直し方 = 機構の観測値で見る）
const ABSOLUTE_BUDGET_ALLOWLIST: &[(&str, &str, &str)] = &[
    (
        "crates/tako-core/tests/psmux_backend.rs",
        "killはイコール無しで即座に効く",
        "予算 3 秒 / 正常は数 ms・回帰は `=` 付きターゲットの 5.1 秒ブロック",
    ),
    (
        "crates/tako-control/src/mcp/tests.rs",
        "遅いdispatch中も並行リクエストがブロックされない",
        "予算 200ms（と下限 400ms）/ 正常は数 ms・直列化したら遅い側の 500ms 待ち",
    ),
    (
        // #2857 で `sleep_guard.rs` から FFI ごと境界 B9 へ移した
        "crates/tako-control/src/platform/power/iokit.rs",
        "iokit_ffi_calls_are_fast",
        "予算 1 秒 / 正常は FFI ×400 で数百 µs・回帰はサブプロセス ×400 で数十秒",
    ),
    (
        // #3098: 測る軸が子のプロセスの寿命そのもの（背景のスレッドを待たずに終わるか）で、機構の観測値が無い
        "crates/tako-control/src/remote_accept_tests.rs",
        "issue3098_背景の手放しが待っている間でもプロセスは終われる",
        "予算 30 秒 / 正常は子の起動と段取りで 2 秒前後・回帰（終わりが背景の手放しを待つ）は 32 本 × connect の \
         期限（ループバックの実測で約 8 秒）= 約 4 分",
    ),
    (
        // #3167: 上限ではなく**下限**。製品の口が本物の `sleep` を渡していることを見る唯一の所で、
        // 待つ回数と長さの和は tako-core の台本のテスト（`issue2360_*`）が時計なしで固定する
        "crates/tako-control/src/ipc.rs",
        "issue2360_誰も受けない残骸は繋ぎ直した後に残骸と読む",
        "下限 350ms / 正常は眠り 50 + 100 + 200ms の和以上（sleep は短くならず、負荷では延びるだけ）・\
         回帰（間を置かない）は判定 1 回ぶんの数十 ms まで（注入で実測 24ms）",
    ),
];

/// その位置を本体に含む**最も内側**の関数（関数の外なら `None`）。
///
/// #2424 で「直前の `fn`」から本体の範囲へ替えた。直前の `fn` で決めると、テストの途中に
/// 入れ子の関数があるとその後ろの行が入れ子の関数のものに見え、外側のテストで束縛した名前と
/// assert が別の関数に分かれる（名前を関数ごとに数える規則では違反を見逃す）
fn enclosing_fn(fns: &[FnDef], at: usize) -> Option<&FnDef> {
    // `fns` は本体の `{` の順に並ぶ。`at` より前で始まった関数を後ろから見て、
    // 最初に `at` を含むものが最も内側（手前で閉じた兄弟・入れ子は含まないので飛ぶ）
    let started = fns.partition_point(|f| f.body.0 <= at);
    fns[..started].iter().rev().find(|f| at <= f.body.1)
}

/// 条件部だけで判る**絶対予算**の形か（`.elapsed()` か `elapsed` を含む名前と `Duration::from_*`）
fn is_inline_budget(cond: &str) -> bool {
    let time_value = cond.contains(".elapsed()") || word_like_elapsed(cond);
    time_value && cond.contains("Duration::from_")
}

/// 実時間の**絶対予算**の形か。`scopes` は assert の時点で見えている束縛（#3167）。
///
/// 束縛した名前と、数へ変換した値（`.elapsed().as_millis() < 200`）は `&&` / `||` の片側ずつ見る
/// （`took >= limit && calls == 3` の `3` を予算と読まない）。変換した値は `Duration::from_*` と
/// 比べられないので、数のリテラルも予算として数える
fn is_absolute_budget(cond: &str, scopes: &Scopes) -> bool {
    is_inline_budget(cond)
        || cond
            .split("&&")
            .flat_map(|c| c.split("||"))
            .any(|c| scopes.is_real_time(c) && (c.contains("Duration::from_") || has_number(c)))
}

/// `elapsed` を含む識別子が現れるか（`fast_elapsed` / `elapsed` / `slow_elapsed`）
fn word_like_elapsed(cond: &str) -> bool {
    cond.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|t| t.contains("elapsed"))
}

/// 識別子と数のリテラル（`(byte offset, 語)`。`5_000u128` は 1 語）
fn tokens(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        let word = c.is_alphanumeric() || c == '_';
        match (start, word) {
            (None, true) => start = Some(at),
            (Some(from), false) => {
                out.push((from, &text[from..at]));
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// フィールド・メソッド・タプルの添字（`x.waited` / `x.0`）か。範囲の `..` は当てない
fn after_dot(text: &str, at: usize) -> bool {
    let before = text[..at].trim_end();
    before.ends_with('.') && !before.ends_with("..")
}

/// 数のリテラルがあるか
fn has_number(text: &str) -> bool {
    tokens(text)
        .iter()
        .any(|(at, t)| t.starts_with(|c: char| c.is_ascii_digit()) && !after_dot(text, *at))
}

/// `from` から見て、入れ子の外で最初に `stops` のどれかが現れる位置。
/// 先に囲みが閉じたらその閉じ括弧、どちらも無ければ末尾
fn find_top_level(code: &str, from: usize, stops: &[u8]) -> usize {
    let mut depth = 0usize;
    for (rel, b) in code.as_bytes()[from..].iter().enumerate() {
        if depth == 0 && stops.contains(b) {
            return from + rel;
        }
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return from + rel,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
    }
    code.len()
}

/// タプル（`(a, b)`）の要素。タプルでなければ `None`
fn tuple_items(text: &str) -> Option<Vec<&str>> {
    let text = text.trim();
    // `(a, b).0` や `(f)(x)` は全体がタプルではない
    if !text.starts_with('(') || find_top_level(text, 1, b"") + 1 != text.len() {
        return None;
    }
    let inner = &text[1..text.len() - 1];
    let mut items = Vec::new();
    let mut from = 0;
    while from < inner.len() {
        let end = find_top_level(inner, from, b",");
        items.push(inner[from..end].trim());
        from = end + 1;
    }
    items.retain(|i| !i.is_empty());
    Some(items)
}

/// パターンが束ねる名前（`mut x` / `(a, _)` / `Some(x)`。型と列挙子は大文字始まりなので落ちる）
fn pattern_names(pattern: &str) -> Vec<String> {
    tokens(pattern)
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| !matches!(*t, "mut" | "ref" | "_"))
        .filter(|t| !t.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

/// 今いる位置で見えている束縛（内側のブロックほど後ろ）。値は**実時間の値か**
#[derive(Default)]
struct Scopes(Vec<Vec<(String, bool)>>);

impl Scopes {
    /// 式の中に実時間の値があるか（`.elapsed()` か、実時間を束ねた名前）
    fn is_real_time(&self, expr: &str) -> bool {
        expr.contains(".elapsed()")
            || tokens(expr).into_iter().any(|(at, name)| {
                !after_dot(expr, at)
                    && self
                        .0
                        .iter()
                        .rev()
                        .flat_map(|block| block.iter().rev())
                        .find(|(n, _)| n == name)
                        .is_some_and(|(_, real_time)| *real_time)
            })
    }

    /// `let <pattern> = <value>` を今のブロックへ足す（同じ名前は後から足したほうが効く）。
    /// 両側が同じ長さのタプルなら要素ごと、そうでなければ値の全体で決める
    fn bind(&mut self, pattern: &str, value: &str) {
        let pairs = match (tuple_items(pattern), tuple_items(value)) {
            (Some(p), Some(v)) if p.len() == v.len() => p.into_iter().zip(v).collect(),
            _ => vec![(pattern, value)],
        };
        let bound: Vec<(String, bool)> = pairs
            .into_iter()
            .flat_map(|(p, v)| {
                // 文にした値（`format!("{waited:?}")`）は実時間の値ではない
                let real_time = !v.starts_with("format!") && self.is_real_time(v);
                pattern_names(p).into_iter().map(move |n| (n, real_time))
            })
            .collect();
        if let Some(block) = self.0.last_mut() {
            block.extend(bound);
        }
    }

    /// `<name> = <value>;`。実時間を入れたら以後は実時間の値（別の値を入れても戻さない =
    /// ループの中の入れ直しで見逃さない）
    fn assign(&mut self, name: &str, value: &str) {
        if !self.is_real_time(value) {
            return;
        }
        let slot = self
            .0
            .iter_mut()
            .rev()
            .flat_map(|block| block.iter_mut().rev())
            .find(|(n, _)| n == name);
        if let Some((_, real_time)) = slot {
            *real_time = true;
        }
    }
}

/// `let` の位置から読んだ束縛（パターン・値の範囲・名前が見え始める位置）
struct Let<'a> {
    pattern: &'a str,
    value: &'a str,
    from: usize,
}

/// `at` は `let` の位置。`if let` / `while let` の名前は続くブロックの中で見え、
/// ただの `let` は文の終わりの `;` の後から見える
fn read_let(code: &str, at: usize) -> Let<'_> {
    let head = at + "let".len();
    let eq = find_top_level(code, head, b"=;");
    // 型注釈（`: Duration`）を落とす。`::` は型注釈ではない
    let whole = &code[head..eq];
    let colon = (0..whole.len()).find(|i| {
        let b = whole.as_bytes();
        b[*i] == b':'
            && b.get(i + 1) != Some(&b':')
            && (*i == 0 || b[i - 1] != b':')
            && whole[..*i].matches(['(', '{']).count() == whole[..*i].matches([')', '}']).count()
    });
    let pattern = whole[..colon.unwrap_or(whole.len())].trim();
    if !code[eq..].starts_with('=') {
        // `let waited;`（値は後の代入で入る）
        return Let {
            pattern,
            value: "",
            from: eq,
        };
    }
    let before = code[..at].trim_end();
    let in_condition = ["if", "while", "&&"].iter().any(|k| before.ends_with(k));
    let from = find_top_level(code, eq + 1, if in_condition { b"{" } else { b";" });
    Let {
        pattern,
        value: code[eq + 1..from].trim(),
        from,
    }
}

/// 文の頭の `name = 値;` / `name += 値;` の値
fn assigned_value<'a>(code: &'a str, at: usize, name: &str) -> Option<&'a str> {
    if !code[..at].trim_end().ends_with([';', '{', '}']) {
        return None;
    }
    let rest = code[at + name.len()..].trim_start();
    let value = rest.strip_prefix("+=").or_else(|| {
        rest.strip_prefix('=')
            .filter(|r| !r.starts_with(['=', '>']))
    })?;
    Some(&value[..find_top_level(value, 0, b";")])
}

/// ファイル 1 つの「実時間の絶対予算を置いた assert」（行番号・囲む関数・条件部）。
///
/// 束縛した名前（#3167）は、囲む関数の本体を頭から 1 回たどり、ブロックごとに積んで assert の
/// 時点で見えているものだけを引く。追うのは次の形:
///
/// - `let` / `let mut` / 型注釈つき / 行の折れた `let` / `if let` / `while let` / `let … else`
/// - 変換（`.elapsed().as_millis()`）と、実時間を束ねた名前から作った値（`let ms = waited.as_millis();`）
/// - タプル。両側がタプルなら要素ごと。値が `.elapsed()` を含むブロックなら**全部の名前**を実時間と
///   みなす（どの要素かは字面で決まらないので、当てる側へ倒す）
/// - 後からの代入（`waited = started.elapsed();`）と、実時間を返すクロージャの名前
/// - 束縛し直し。最後に見えている束縛で決めるので、別の値で隠した名前は当てない
///   （実時間を渡した呼び出しの結果は、変換と区別できないので実時間とみなす。文にする `format!` だけ除く）
///
/// 追わない形と理由:
///
/// - **関数の引数・戻り値・フィールド・コレクション越しの値**: 呼び出しと型を辿らないと決まらない。
///   名前だけで繋ぐと同名の無関係な値に当たる（#2424 と同じ誤検知）
/// - **比較の結果を束ねた名前**（`let fast = waited < …; assert!(fast)`）: この番犬は比較が assert の
///   条件部にある形だけを見る（2 窓の比較の検査と同じ範囲）
/// - **予算の側が名前**（`waited < limit` / `started.elapsed() < LIMIT`）: 実時間の側をどう書いても
///   当たらない別の穴で、名前の値はソースの別の場所にある
/// - クロージャの引数・`for` / `match` のパターンが同じ名前を隠す形: 隠れたことを見ないので当てる側へ倒れる
fn absolute_budgets(rel: &str, src: &str) -> Vec<(usize, String, String)> {
    let source = scan_view(rel, src);
    let (code, fns) = (&source.code, source.fns());
    // 囲む関数ごとの assert。本体に `.elapsed()` が無い関数は束縛をたどるまでもない
    let mut by_fn: BTreeMap<usize, BTreeMap<usize, String>> = BTreeMap::new();
    let mut out = Vec::new();
    for (at, cond) in assert_conditions(code) {
        let owner = enclosing_fn(fns, at);
        match owner {
            Some(f) if code[f.body.0..f.body.1].contains(".elapsed()") => {
                by_fn.entry(f.body.0).or_default().insert(at, cond);
            }
            _ if is_inline_budget(&cond) => {
                out.push((at, owner.map_or("", |f| f.name.as_str()), cond));
            }
            _ => {}
        }
    }
    for f in fns {
        let Some(asserts) = by_fn.get(&f.body.0) else {
            continue;
        };
        let mut scopes = Scopes::default();
        // 名前がまだ見えていない `let`（値の中の入れ子の `let` ほど後ろ）
        let mut waiting: Vec<Let> = Vec::new();
        let mut at = f.body.0;
        while at < f.body.1 {
            let here = code.as_bytes()[at];
            // 入れ子の関数もただのブロックとして通る（中の束縛は抜けると消え、中の assert は自分の番で見る）
            if here == b'{' {
                scopes.0.push(Vec::new());
            }
            while waiting.last().is_some_and(|l| l.from <= at) {
                let l = waiting.pop().expect("直前に見た");
                scopes.bind(l.pattern, l.value);
            }
            if here == b'}' {
                scopes.0.pop();
            }
            if let Some(cond) = asserts.get(&at) {
                if is_absolute_budget(cond, &scopes) {
                    out.push((at, f.name.as_str(), cond.clone()));
                }
            }
            let rest = &code[at..];
            let word = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            match &rest[..word] {
                // 語の外は 1 文字進む（文字リテラルの多バイト文字は潰されずに残る）
                "" => at += rest.chars().next().map_or(1, char::len_utf8),
                "let" => waiting.push(read_let(code, at)),
                name => {
                    if let Some(value) = assigned_value(code, at, name) {
                        scopes.assign(name, value);
                    }
                }
            }
            at += word;
        }
    }
    out.sort();
    out.into_iter()
        .map(|(at, owner, cond)| (source.line_of(at), owner.to_string(), cond))
        .collect()
}

/// `let x = ….elapsed()…;` で束縛された名前（= 実時間の値）と、束縛した関数
/// （本体の `{` の位置。関数の外なら `None`）。
///
/// **名前が効くのは束縛した関数の中だけ**（#2424）。以前はファイル全体で 1 つに畳んでいたので、
/// `dispatch.rs`（約 5.6 万行）の 1 か所の `let at = resumed.elapsed();` で、別のテストの補助関数
/// `at(…)` を使う assert 3 か所まで実時間の比較に数えていた（PR #2421 は改名で通した）。
/// クロージャの中の束縛は囲む関数のものとして数える（同じ関数の assert から捕まえて比べられる）。
///
/// 同じ関数の中の同じ名前は 1 つに畳む（#962 で src を走査して踏んだ: `main.rs` は
/// `let waited = started.elapsed();` を 3 か所で束縛していて、別スコープの
/// `let waited = format!(…)` を使う assert が「実時間の値 3 つ」に見えていた）
fn duration_names(code: &str, fns: &[FnDef]) -> Vec<(Option<usize>, String)> {
    let mut names = Vec::new();
    let mut offset = 0;
    for line in code.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let t = line.trim_start();
        let Some(rest) = t.strip_prefix("let ") else {
            continue;
        };
        if !line.contains(".elapsed()") {
            continue;
        }
        let name: String = rest
            .trim_start_matches("mut ")
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let scope = enclosing_fn(fns, start + (line.len() - t.len())).map(|f| f.body.0);
        let named = (scope, name);
        if !named.1.is_empty() && !names.contains(&named) {
            names.push(named);
        }
    }
    names
}

/// 名前が**識別子として**現れる回数（`elapsed` が `elapsed_ms` に当たらないように）
fn word_count(haystack: &str, word: &str) -> usize {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let b = haystack.as_bytes();
    haystack
        .match_indices(word)
        .filter(|(at, _)| {
            let before_ok =
                *at == 0 || !(b[at - 1] as char).is_ascii() || !ident(b[at - 1] as char);
            let after = at + word.len();
            let after_ok = after >= b.len() || !ident(b[after] as char);
            before_ok && after_ok
        })
        .count()
}

/// assert 系マクロの**条件部**を返す（`(byte offset, 条件のテキスト)`）。
///
/// `assert!` は第 1 引数、`assert_eq!` / `assert_ne!` は第 1〜2 引数。
/// **メッセージ部は見ない**（`assert!(a.scans <= n, "…{cold:?}/{warm:?}…")` を
/// 違反にしないため。文字列は潰してあるが、フォーマット引数は素の名前で並ぶ）
fn assert_conditions(code: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (name, args) in [("assert!(", 1), ("assert_eq!(", 2), ("assert_ne!(", 2)] {
        for (at, _) in code.match_indices(name) {
            let open = at + name.len();
            let mut depth = 1i32;
            let mut cuts: Vec<usize> = Vec::new();
            let mut end = code.len();
            for (rel, c) in code[open..].char_indices() {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = open + rel;
                            break;
                        }
                    }
                    ',' if depth == 1 => cuts.push(open + rel),
                    _ => {}
                }
            }
            let cut = cuts.get(args - 1).copied().unwrap_or(end).min(end);
            out.push((
                at,
                code[open..cut]
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            ));
        }
    }
    out
}

/// ファイル 1 つの「実時間の値を 2 つ以上比べる assert」（行番号と条件部）。
/// 名前は assert を囲む関数で束縛したものだけ数える（#2424）
fn compared_real_times(rel: &str, src: &str) -> Vec<(usize, String)> {
    let source = scan_view(rel, src);
    let code = &source.code;
    let names = duration_names(code, source.fns());
    let mut out = Vec::new();
    for (at, cond) in assert_conditions(code) {
        let scope = enclosing_fn(source.fns(), at).map(|f| f.body.0);
        let inline = cond.matches(".elapsed()").count();
        let named: usize = names
            .iter()
            .filter(|(s, _)| *s == scope)
            .map(|(_, n)| word_count(&cond, n))
            .sum();
        if inline + named >= 2 {
            out.push((code[..at].lines().count(), cond));
        }
    }
    out
}

#[test]
fn 効果を実時間で比べているテストが無い() {
    let root = repo_root();
    let mut violations: Vec<String> = Vec::new();
    for path in test_sources() {
        let Ok(src) = std::fs::read_to_string(&path) else {
            continue;
        };
        let shown = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .display()
            .to_string();
        for (line, cond) in compared_real_times(&shown, &src) {
            violations.push(format!("  {shown}:{line}: assert(… {cond} …)"));
        }
    }
    assert!(
        violations.is_empty(),
        "実時間（`Instant::elapsed`）同士を assert の条件部で比べているテストがある\n\
         （片方の計測窓にだけ待ちが入った回に落ちる。#1167 は 4 回に 1 回・#1220 は\n\
         他 worker のビルドと同時で 1 回 FAILED）。守りたい性質を負荷に依らない量\n\
         （読み出しバイト数 / 走査回数 / 呼び出し回数）で書き直す:\n{}\n\n\
         直し方の実例: `remote_link_live` の `一覧付与のコストが桁で問題ないこと`\n\
         （`claude_remote_link::scan_counters` で回数とバイト数を数える）。\n\
         規約は `.agent/conventions.md`「効果を測る単体テストは実時間で比べない」",
        violations.join("\n")
    );
}

#[test]
fn 実時間の絶対予算は宣言したものだけ() {
    let root = repo_root();
    let mut violations: Vec<String> = Vec::new();
    let mut unused: Vec<&(&str, &str, &str)> = ABSOLUTE_BUDGET_ALLOWLIST.iter().collect();
    for path in test_sources() {
        let Ok(src) = std::fs::read_to_string(&path) else {
            continue;
        };
        let shown = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .display()
            .to_string()
            .replace('\\', "/");
        for (line, owner, cond) in absolute_budgets(&shown, &src) {
            let here = |(f, n, _): &(&str, &str, &str)| shown == *f && owner == *n;
            if ABSOLUTE_BUDGET_ALLOWLIST.iter().any(here) {
                unused.retain(|entry| !here(entry));
                continue;
            }
            violations.push(format!("  {shown}:{line}（{owner}）: assert(… {cond} …)"));
        }
    }
    assert!(
        violations.is_empty(),
        "実時間の**絶対予算**を assert の条件部に置いているテストがある。\n\
         負荷で反転しないのは「落ちる側と桁で開いている」ときだけで、#962 は\n\
         予算 2 秒に対して落ちる側（タイムアウト経路）が 5 秒・正常でも `/bin/ps`\n\
         が詰まれば実測 10.07 秒だった:\n{}\n\n\
         直し方は測る軸を替えること（機構の観測値 = どの経路で抜けたか / 何回待ったか。\n\
         実例: `remote::TerminationWait` と `last_termination_wait()`）。\n\
         桁が開いている確信があるなら `ABSOLUTE_BUDGET_ALLOWLIST` へ根拠つきで足す。\n\
         規約は `.agent/conventions.md`「効果を測る単体テストは実時間で比べない」",
        violations.join("\n")
    );
    // 当たる assert が無くなった宣言を残さない（残すと、その関数に後から足した予算が素通りする）。
    // 束縛した名前でしか当たらない宣言があるので、名前を追う経路が空振りしていないことも見ている
    assert!(
        unused.is_empty(),
        "`ABSOLUTE_BUDGET_ALLOWLIST` の宣言に、当たる assert がもう無い（一覧から外す）: {unused:?}"
    );
}

/// 走査範囲とアーム除去を取り違えて**何も見ていない番犬**になっていないこと
#[test]
fn 番犬が走査対象とアームを見つけている() {
    let root = repo_root();
    let sources = test_sources();
    // src / tests の両方を拾えていること（#962 の現場は src 側）
    let rel = |p: &PathBuf| {
        p.strip_prefix(&root)
            .unwrap_or(p)
            .display()
            .to_string()
            .replace('\\', "/")
    };
    assert!(
        sources
            .iter()
            .any(|p| rel(p) == "crates/tako-control/src/remote.rs"),
        "src 配下（#962 の現場 remote.rs）を走査していない"
    );
    assert!(
        sources
            .iter()
            .any(|p| rel(p) == "crates/tako-core/tests/psmux_backend.rs"),
        "tests 配下を走査していない"
    );
    // 許可リストの宣言先が実在すること（テスト名が変わったら気づける）
    for (file, name, reason) in ABSOLUTE_BUDGET_ALLOWLIST {
        let src = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|e| panic!("{file} を読めない: {e}"));
        assert!(
            src.contains(&format!("fn {name}(")),
            "許可リストの宣言先が居ない: {file} の {name}"
        );
        assert!(!reason.is_empty(), "{file} の {name} に根拠が無い");
    }
    // #962 の A/B 旧経路アームが在り、除去が効いていること（マーカーの綴り違いで
    // **何も落とさない番犬**になっていたら、旧経路を本体扱いで誤検知する）
    let target = root.join("crates/tako-control/src/remote.rs");
    let src = std::fs::read_to_string(&target).expect("remote.rs を読める");
    let (blanked, dropped) = blank_arms(&src, ARM_BEGIN, ARM_END);
    assert_eq!(
        dropped, 1,
        "remote.rs の A/B 旧経路アーム（{ARM_BEGIN}）が 1 つでない。\
         マーカーを消したなら番犬の前提が崩れているので、番犬側も直すこと"
    );
    assert!(
        src.contains("TAKO_962_LEGACY"),
        "#962 の A/B アーム（TAKO_962_LEGACY）が消えている"
    );
    assert!(
        !blanked.contains("TAKO_962_LEGACY"),
        "アーム除去が効いていない（旧アサートが本体扱いで残る）"
    );
    assert_eq!(
        src.lines().count(),
        blanked.lines().count(),
        "アーム除去で行数が変わると file:line がずれる"
    );
}

/// 名前の効く範囲（#2424）を合成したソースで確かめる。実時間の名前は**束縛した関数の中だけ**で
/// 数え、関数の境目は本体の範囲（波括弧の対応）で決める。ファイル全体で 1 つに畳む形（修正前）は
/// 「別のテストの補助関数」と「入れ子の関数の中の束縛」を名指しし、「直前の `fn`」で囲みを決める形は
/// 入れ子の関数の後ろの行を入れ子の関数のものと読んで、「入れ子の関数の中の束縛」を名指しし
/// 「入れ子の関数を挟んだ違反」を見逃す。関数名を ASCII でしか読まない形は、日本語名のテスト
/// （1 件目）をどれも関数の外として 1 つに束ね、修正前と同じく補助関数を名指しする
#[test]
fn 実時間の名前は束縛した関数の中だけで数える() {
    // (場面, ソース, 名指しされるべき assert の条件部)
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "別のテストが同じ名前の補助関数を持つ（PR #2421 で踏んだ形）",
            r#"
fn 復元の時差を測る() {
    let resumed = Instant::now();
    let at = resumed.elapsed();
    launched.push(at);
}
fn カーソルが動く() {
    let at = |v: &Value| (v["line"].as_u64(), v["col"].as_u64());
    assert_eq!(at(&first), at(&second));
}
"#,
            &[],
        ),
        (
            "同じ関数の中で実時間の値 2 つを比べる（本物の違反）。別の関数の同じ名前は数えない",
            r#"
fn warm_is_faster() {
    let at = t0.elapsed();
    let base = t1.elapsed();
    assert!(at <= base, "{at:?}/{base:?}");
}
fn cursor_moves() {
    assert_eq!(at(&first), at(&second));
}
"#,
            &["at <= base"],
        ),
        (
            "入れ子の関数の中の束縛は外側の assert に効かない",
            r#"
fn outer() {
    fn measure() -> Duration {
        let spent = t0.elapsed();
        spent
    }
    let spent = fake_clock.now();
    assert!(spent >= floor_of(spent));
}
"#,
            &[],
        ),
        (
            "入れ子の関数を挟んでも外側のテストの違反は見逃さない",
            r#"
fn warm_after_helper() {
    let cold = t0.elapsed();
    fn helper() -> u32 {
        1
    }
    let warm = t1.elapsed();
    assert!(warm <= cold);
}
"#,
            &["warm <= cold"],
        ),
        (
            "クロージャの中の束縛と、クロージャが捕まえた束縛",
            r#"
fn in_closure() {
    let check = || {
        let cold = t0.elapsed();
        let warm = t1.elapsed();
        assert!(warm <= cold);
    };
    let first = t2.elapsed();
    let second = t3.elapsed();
    let compare = || assert!(second <= first);
    check();
    compare();
}
"#,
            &["warm <= cold", "second <= first"],
        ),
    ];
    // 場面ごとの食い違いを全部並べてから落ちる（どの読み違いかを 1 回で判る）
    let mut wrong = Vec::new();
    for (scene, src, want) in cases {
        let got: Vec<String> = compared_real_times("synthetic.rs", src)
            .into_iter()
            .map(|(_, cond)| cond)
            .collect();
        if got != *want {
            wrong.push(format!("  {scene}: 名指し {got:?} / 期待 {want:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "実時間の名前の範囲を読み違えた:\n{}",
        wrong.join("\n")
    );
}

/// 絶対予算の検査が追う束縛の形（#3167）を合成したソースで確かめる。名指しされるべき条件部は
/// どれも、条件部だけを見る判定（修正前 = `is_inline_budget`）では素通りする
#[test]
fn 絶対予算は束縛した名前の実時間も数える() {
    // (場面, ソース, 名指しされるべき assert の条件部)
    let cases: &[(&str, &str, &[&str])] = &[
        // ---- 当たるべき形
        (
            "別の名前へ束ねた所要時間（#3158 で消した形）",
            r#"
fn 上限で返る() {
    let waited = started.elapsed();
    assert!(waited < Duration::from_secs(5), "{waited:?}");
}
"#,
            &["waited < Duration::from_secs(5)"],
        ),
        (
            "`let mut`・型注釈つき・行の折れた `let`",
            r#"
fn shapes() {
    let mut took = started.elapsed();
    let spent: std::time::Duration = started.elapsed();
    let total =
        started
            .elapsed();
    let folded: Duration =
        started.elapsed();
    assert!(took < Duration::from_secs(1));
    assert!(spent < Duration::from_secs(2));
    assert!(folded < Duration::from_secs(3));
    assert!(total < Duration::from_secs(4));
}
"#,
            &[
                "took < Duration::from_secs(1)",
                "spent < Duration::from_secs(2)",
                "folded < Duration::from_secs(3)",
                "total < Duration::from_secs(4)",
            ],
        ),
        (
            "数へ変換してから比べる（束ねる前・束ねた後・束ねない）",
            r#"
fn converted() {
    let ms = started.elapsed().as_millis();
    let waited = started.elapsed();
    let secs = waited.as_secs_f64();
    assert!(ms < 5_000);
    assert!(secs < 5.0);
    assert!((0..200).contains(&ms));
    assert!(started.elapsed().as_millis() < 300);
    assert_eq!(waited.as_secs(), 0);
}
"#,
            &[
                "ms < 5_000",
                "secs < 5.0",
                "(0..200).contains(&ms)",
                "started.elapsed().as_millis() < 300",
                "waited.as_secs(), 0",
            ],
        ),
        (
            "タプルは要素ごと（型注釈つきでも）。実時間でない側は当てない",
            r#"
fn pair() {
    let (calls, waited): (usize, Duration) = (log.lines().count(), started.elapsed());
    assert!(calls < 3);
    assert!(waited < Duration::from_secs(5));
}
"#,
            &["waited < Duration::from_secs(5)"],
        ),
        (
            "ブロックから受けるタプルは、どの要素か決まらないので全部を実時間とみなす",
            r#"
fn pair_from_block() {
    let (out, waited) = {
        let t0 = Instant::now();
        let out = run();
        (out, t0.elapsed())
    };
    assert!(waited < Duration::from_secs(5));
}
"#,
            &["waited < Duration::from_secs(5)"],
        ),
        (
            "同じ名前へ束縛し直しても実時間のまま",
            r#"
fn rebound_to_time() {
    let waited = started.elapsed();
    let waited = waited.as_millis();
    assert!(waited < 5_000);
}
"#,
            &["waited < 5_000"],
        ),
        (
            "後からの代入",
            r#"
fn assigned() {
    let first;
    let mut worst = Duration::ZERO;
    first = t0.elapsed();
    for _ in 0..3 {
        worst = worst.max(t1.elapsed());
    }
    assert!(first < Duration::from_secs(1));
    assert!(worst < Duration::from_secs(2));
}
"#,
            &[
                "first < Duration::from_secs(1)",
                "worst < Duration::from_secs(2)",
            ],
        ),
        (
            "`if let` / `let … else` と、実時間を返すクロージャ",
            r#"
fn patterns() {
    if let Some(waited) = seen.map(|t| t.elapsed()) {
        assert!(waited < Duration::from_secs(1));
    }
    let Some(took) = seen.map(|t| t.elapsed()) else {
        return;
    };
    assert!(took < Duration::from_secs(2));
    let measure = || {
        let t0 = Instant::now();
        run();
        t0.elapsed()
    };
    assert!(measure() < Duration::from_secs(3));
}
"#,
            &[
                "waited < Duration::from_secs(1)",
                "took < Duration::from_secs(2)",
                "measure() < Duration::from_secs(3)",
            ],
        ),
        (
            "他の条件と組んだ形・入れ子のブロックとクロージャの中",
            r#"
fn combined() {
    let waited = started.elapsed();
    assert!(calls == 1 && waited < Duration::from_secs(5));
    if verbose {
        assert!(waited < Duration::from_secs(6));
    }
    let check = |calls: usize| assert!(waited < Duration::from_secs(7));
}
"#,
            &[
                "calls == 1 && waited < Duration::from_secs(5)",
                "waited < Duration::from_secs(6)",
                "waited < Duration::from_secs(7)",
            ],
        ),
        // ---- 当たってはいけない形
        (
            "別の値へ束縛し直した名前",
            r#"
fn rebound_to_other() {
    let waited = started.elapsed();
    let waited = format!("{:?}", waited);
    assert!(waited.len() < 40);
    let took = started.elapsed();
    let took = probe.polls;
    assert!(took < 5);
}
"#,
            &[],
        ),
        (
            "内側のブロックだけの束縛は外の同名の値に効かない",
            r#"
fn inner_block() {
    let waited = probe.polls;
    {
        let waited = started.elapsed();
        note(waited);
    }
    assert!(waited < 5);
    let took = probe.polls;
    if let Some(took) = seen.map(|t| t.elapsed()) {
        note(took);
    }
    assert!(took < 5);
}
"#,
            &[],
        ),
        (
            "別の関数・入れ子の関数の同名の変数",
            r#"
fn measures() {
    let waited = started.elapsed();
    note(waited);
}
fn counts() {
    let waited = launched.elapsed_polls();
    note(t0.elapsed());
    assert!(waited < 5);
}
fn outer() {
    let waited = probe.polls;
    fn helper() {
        let waited = t0.elapsed();
        note(waited);
    }
    assert!(waited < 5);
}
"#,
            &[],
        ),
        (
            "同名のフィールド・メッセージ部・同じ assert の別の条件の数",
            r#"
fn lookalikes() {
    let waited = started.elapsed();
    assert!(report.waited < 5);
    assert!(calls <= 1, "{:?} / {}", waited, 5);
    assert!(waited >= limit && calls == 3);
    assert_eq!(pair.0, waited);
}
"#,
            &[],
        ),
        // ---- 追わないと決めた形（理由は `absolute_budgets` の説明）
        (
            "引数・戻り値・フィールド・コレクション越し",
            r#"
fn through_values(given: Duration) {
    let returned = run_child();
    let mut all = Vec::new();
    all.push(started.elapsed());
    assert!(given < Duration::from_secs(5));
    assert!(returned < Duration::from_secs(5));
    assert!(report.took < Duration::from_secs(5));
    assert!(all[0] < Duration::from_secs(5));
}
"#,
            &[],
        ),
        (
            "比較の結果を束ねた名前・予算の側が名前",
            r#"
fn outside_the_condition() {
    let waited = started.elapsed();
    let fast = waited < Duration::from_secs(5);
    assert!(fast);
    assert!(waited < LIMIT);
}
"#,
            &[],
        ),
    ];
    let mut wrong = Vec::new();
    for (scene, src, want) in cases {
        let got: Vec<String> = absolute_budgets("synthetic.rs", src)
            .into_iter()
            .map(|(_, _, cond)| cond)
            .collect();
        if got != *want {
            wrong.push(format!("  {scene}: 名指し {got:?} / 期待 {want:?}"));
        }
        for cond in want.iter().filter(|c| is_inline_budget(c)) {
            wrong.push(format!("  {scene}: 修正前の判定でも当たる: {cond}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "束縛した実時間の名前を読み違えた:\n{}",
        wrong.join("\n")
    );
}

/// 束縛を見なくても当たる形（#962）は、囲む関数に `.elapsed()` があってもなくても当たり、
/// 行番号と関数名で名指しされる。A/B の旧経路アームは対象外のまま
#[test]
fn 条件部だけで判る絶対予算は前と同じに当たる() {
    let src = r#"
fn inline() {
    assert!(t0.elapsed() < Duration::from_secs(1));
}
fn named(slow_elapsed: Duration) {
    assert!(slow_elapsed >= Duration::from_millis(400));
    assert!(slow_elapsed >= floor);
}
fn legacy() {
    // TAKO_0000_LEGACY_ARM 開始
    let waited = t0.elapsed();
    assert!(waited < Duration::from_secs(2));
    // TAKO_0000_LEGACY_ARM 終了
}
"#;
    let got = absolute_budgets("synthetic.rs", src);
    let want = [
        (3, "inline", "t0.elapsed() < Duration::from_secs(1)"),
        (6, "named", "slow_elapsed >= Duration::from_millis(400)"),
    ]
    .map(|(line, owner, cond)| (line, owner.to_string(), cond.to_string()));
    assert_eq!(got, want);
}
