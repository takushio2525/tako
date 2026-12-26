#!/usr/bin/env bash
# 使い捨て（#3214 の注入の確認。merge しない）
set -uo pipefail
arm="$1"
bad=0
T=ipc::windows_tests::
TARGET=インスタンスを作れない間を挟んでも受け口が戻る

repeat() { # 注入なしで 10 回。落ちた回があれば赤
  local ok=0 i
  for i in 1 2 3 4 5 6 7 8 9 10; do
    if "$@" >run.log 2>&1; then ok=$((ok + 1)); else cat run.log; fi
    echo "[$i 回目] $(grep '^test result' run.log | grep -v ' 0 passed' | tr '\n' ' ')"
  done
  echo "RESULT 注入なし: $ok/10"
  [ "$ok" -eq 10 ] || bad=1
}

expect() { # expect <名> <ok|FAILED> <落ちたときの文言> <env=値>
  local name="$1" want="$2" message="$3" setting="$4" got
  env "$setting" cargo test -p tako-control --lib -- "$T" >run.log 2>&1
  echo "== $name（$setting）"
  grep -E '^test |^test result|panicked|^[^ ].*(戻|届)' run.log
  got=$(grep "^test .*$TARGET" run.log | sed 's/.* \.\.\. //')
  if [ "$got" = "$want" ] && { [ "$want" = ok ] || grep -q "$message" run.log; }; then
    echo "RESULT $name: 見込みどおり（$got）"
  else
    echo "RESULT $name: 見込みと違う（$got・見込みは $want）"
    cat run.log
    bad=1
  fi
}

if [ "$arm" = others ]; then
  cargo test -p tako-core -p tako-cli --lib --bins --no-run || exit 1
  repeat cargo test -p tako-core -p tako-cli --lib --bins -- issue2361
  exit "$bad"
fi
cargo test -p tako-control --lib --no-run || exit 1
repeat cargo test -p tako-control --lib -- "$T"
if [ "$arm" = before ]; then
  expect 接続のハンドルを放すのを遅らせる FAILED "2 本目が届く.*NotFound" TMP3214_HOLD_MS=2200
else
  expect 接続のハンドルを放すのを遅らせる ok "" TMP3214_HOLD_MS=2200
fi
expect ずっと作れないまま戻らない FAILED "作れるようになっても待ち受けが戻らない" TMP3214_NO_RETURN=1
if [ "$arm" = after ]; then
  expect 戻りの記録だけ残して待ち受けは無い FAILED "2 本目が届く" TMP3214_RECORD_ONLY=1
fi
exit "$bad"
