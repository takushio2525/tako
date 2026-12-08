// PWA が自分で組む文言の表示言語（#3120 / #3121 / #3122。#2365 の系）。
//
// 表示言語の解決は daemon で終わらせる（tako の設定 = #435。`components/remote-link.jsx` と同じ線）。
// daemon は `/api/me` の `lang`（`ja` / `en`）で自分の表示言語を返し、PWA はそれを読むだけ。
// `navigator.language` は見ない（スマホの言語と PC の tako の設定が食い違う）。
// daemon の断り（`error`）は daemon がこの言語で文にして返すので、PWA が組むのは
// 「応答が無かった」「閉じられた」のように daemon の文が無い場面の文だけ。
// `lang` を返さない daemon（#3120 より前）は日本語（PWA の既定の文言）。

/** `/api/me` の応答が英語表示か */
export function isEn(me) {
  return !!me && me.lang === 'en';
}

/** 表示言語の方の文を選ぶ */
export function tr(me, ja, en) {
  return isEn(me) ? en : ja;
}
