// 送信の失敗を黙らない（#3120）。ターミナル画面とチャット画面の送信（文字・キー・承認の応答）が使う 1 実装。
//
// ## 失敗を 2 つに分ける
//
// - **届いていない**: daemon が状態で断った（4xx・500・503）。daemon は送る前に断っているので、
//   入力欄へ戻した文字をそのまま送り直してよい
// - **届いたか分からない**: 応答の前に切れた（`TypeError` / `AbortError` / `TimeoutError` = 回線の切り替え・
//   10 秒の打ち切り）か、daemon と PC の tako の間で切れた（502。`dispatch_send` は GUI へ要求を書いた後の
//   失敗も 502 で返す）・中継の打ち切り（504）。daemon が既に送っていれば二重になるので
//   **自動で再送しない**し、「確かめてから送り直して」と出す
//
// どちらも入力欄の文字（チャットは添付も）は呼び手が戻す。403 は権限が変わった（降格・削除）ので、
// 呼び手が `/api/me` を取り直す（observe なら入力欄が押せなくなり、削除ならペアリング画面へ移る）。
import { tr } from '../i18n';

/** 失敗の種類: `not_sent`（届いていない）/ `unknown`（届いたか分からない） */
export function failureKind(e) {
  const status = e && typeof e.status === 'number' ? e.status : 0;
  if (!status || status === 502 || status === 504) return 'unknown';
  return 'not_sent';
}

/** 権限が変わった失敗か（呼び手が `/api/me` を取り直す） */
export function isForbidden(e) {
  return !!e && e.status === 403;
}

/**
 * 失敗を人に見せる文にする。`kept` = 入力欄へ文字を戻した（「入力は残してあります」を付ける）
 */
export function describeSendFailure(me, e, { kept = true } = {}) {
  const status = e && typeof e.status === 'number' ? e.status : 0;
  // daemon の断りの文（daemon の表示言語）。本文が JSON でない中継の答えは `HTTP 502` になる
  const reason = status ? (e.message || `HTTP ${status}`) : '';
  if (failureKind(e) === 'unknown') {
    const why = reason || tr(me, '応答の前に接続が切れました', 'the connection dropped before a reply');
    return tr(
      me,
      `届いたか分かりません（${why}）。PC の画面で届いたか確かめてから送り直してください`,
      `Not sure it arrived (${why}). Check the PC screen before sending again.`,
    ) + (kept ? tr(me, '（入力は残してあります）', ' Your input is kept.') : '');
  }
  return tr(me, `送れませんでした（${reason}）`, `Not sent (${reason}).`)
    + (kept ? tr(me, '。入力は残してあります', ' Your input is kept.') : '');
}

/**
 * 送れなかった文字を入力欄へ戻す。送っている間に打ち足した文字があれば、その前に置く
 * （打ち足した文字を消さない）
 */
export function restoreInput(failed, current) {
  if (!failed) return current;
  if (!current) return failed;
  return `${failed}\n${current}`;
}

/** 失敗の帯（画面の上。押すと消える） */
export function SendError({ text, onClose }) {
  if (!text) return null;
  return (
    <div class="send-error" data-testid="send-error" role="alert" onClick={onClose}>
      {text}
    </div>
  );
}
