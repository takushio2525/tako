// ペインページ — chat/term デュアルビュー（Issue #284 / カンプ 1a + 1d）
//
// ヘッダ: agent アイコン・タイトル・メタ情報・chat/term トグル
// chat: transcript API からの会話表示 + コンポーザー
// term: 既存リーダービュー資産（WS ストリーム + ANSI レンダ + quick keys）
import { useState, useEffect, useLayoutEffect, useRef, useCallback } from 'preact/hooks';
import { createClient } from '../api';
import { parseAnsiLine, defaultSgrState, colorToCss } from '../ansi';
import { AgentIcon, agentColor } from '../components/agent-icon';
import { ChatView } from '../components/chat-view';
import { SshSheet, SshConnectBar } from '../components/ssh';
import { RemoteLinkRow } from '../components/remote-link';
import { CommandCards } from '../components/command-cards';
import { usePasteGuard } from '../components/paste-guard';
import { roleAtLeast } from '../components/permission-request';
import { SendError, describeSendFailure, isForbidden, restoreInput } from '../components/send-error';
import { tr } from '../i18n';

const QUICK_KEYS = [
  { label: 'esc',    seq: 'Escape' },
  { label: 'tab',    seq: 'Tab' },
  { label: 'ctrl',   seq: null, toggle: true },
  { label: '^C',     seq: 'C-c', accent: true },
  { label: '↑', seq: 'Up' },
  { label: '↓', seq: 'Down' },
  { label: '|',      literal: '|' },
];

// 履歴の行の上限。端末のモデルは常にこれで切る。DOM は最下段を追っている間だけ切る（#3075）
const MAX_HISTORY_DOM = 6000;
const AT_BOTTOM_PX = 60;
const FONT_MIN = 9;
const FONT_MAX = 22;
const FONT_KEY = 'tako-remote-fs';

// #3121: WS のつなぎ直しの間隔。続けて切れるほど伸ばし（最後の値で頭打ち）、init が届けば最初へ戻す
// （修正前は理由を見ずに 3 秒ごとに撃ち続けた = 電池と回線）
const RECONNECT_DELAYS_MS = [3000, 6000, 12000, 30000];
// #3121: 一覧にこのペインが無い状態がこの時間以上続いたら「閉じられました」とする
// （1 回の取りこぼし・PC の画面の組み替えの途中では閉じない。一覧は 5 秒ごとなので 2 回以上続けて無い）
const GONE_CONFIRM_MS = 4000;

/**
 * 一覧の 1 件がこのペインか。GUI が居ない間に開いたペイン（ID = tmux のターゲット文字列）は、
 * GUI が戻った一覧（ID = 数値）でも tmux のターゲットで当てる
 */
function isThisPane(p, paneId) {
  const id = String(paneId);
  return String(p.id) === id || (!!p.tmux_target && p.tmux_target === id);
}

// --- 行 DOM 組み立て（Preact 外） ---

function charWidth(cp) {
  return (cp >= 0x1100 && cp <= 0x115f) || cp === 0x2329 || cp === 0x232a ||
    (cp >= 0x2e80 && cp <= 0xa4cf && cp !== 0x303f) ||
    (cp >= 0xac00 && cp <= 0xd7a3) || (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xfe30 && cp <= 0xfe6f) || (cp >= 0xff00 && cp <= 0xff60) ||
    (cp >= 0xffe0 && cp <= 0xffe6) || (cp >= 0x1f300 && cp <= 0x1faff) ||
    (cp >= 0x20000 && cp <= 0x3fffd)
    ? 2 : 1;
}

function makeNode(text, style) {
  if (!style) return document.createTextNode(text);
  const span = document.createElement('span');
  span.textContent = text;
  let fg = colorToCss(style.fg);
  let bg = colorToCss(style.bg);
  if (style.reverse) {
    const f = fg || 'var(--t-fg)';
    const b = bg || 'var(--t-bg)';
    fg = b; bg = f;
  }
  if (fg) span.style.color = fg;
  if (bg) span.style.backgroundColor = bg;
  let cls = '';
  if (style.bold) cls += ' b';
  if (style.dim) cls += ' d';
  if (style.italic) cls += ' i';
  if (style.underline) cls += ' u';
  if (style.strike) cls += ' x';
  if (cls) span.className = cls.trim();
  return span;
}

function appendWithCursor(el, segments, cursorX) {
  let col = 0;
  let placed = false;
  for (const seg of segments) {
    if (placed) { el.appendChild(makeNode(seg.text, seg.style)); continue; }
    let before = '', curCh = '', after = '';
    for (const ch of seg.text) {
      const w = charWidth(ch.codePointAt(0));
      if (!placed && col + w > cursorX) { curCh = ch; placed = true; }
      else if (!placed) before += ch;
      else after += ch;
      col += w;
    }
    if (before) el.appendChild(makeNode(before, seg.style));
    if (curCh) {
      const cur = document.createElement('span');
      cur.className = 'cur';
      cur.textContent = curCh;
      el.appendChild(cur);
    }
    if (after) el.appendChild(makeNode(after, seg.style));
  }
  if (!placed) {
    if (cursorX > col) el.appendChild(document.createTextNode(' '.repeat(cursorX - col)));
    const cur = document.createElement('span');
    cur.className = 'cur';
    cur.textContent = ' ';
    el.appendChild(cur);
  }
}

function buildLine(line, state, cursorX = -1) {
  const { segments, state: endState } = parseAnsiLine(line, state);
  const el = document.createElement('div');
  el.className = 'tl';
  if (cursorX >= 0) appendWithCursor(el, segments, cursorX);
  else for (const seg of segments) el.appendChild(makeNode(seg.text, seg.style));
  return { el, state: endState };
}

// 履歴の行の列を `state`（先頭の行の行頭の SGR）から組む。行末の SGR を返す（次の行の始まり）
function buildHistory(lines, state) {
  const frag = document.createDocumentFragment();
  for (const line of lines) {
    const built = buildLine(line, state);
    state = built.state;
    frag.appendChild(built.el);
  }
  return { frag, state };
}

function buildScreen(screenLines, cursor) {
  const frag = document.createDocumentFragment();
  let state = defaultSgrState();
  screenLines.forEach((line, y) => {
    const cx = cursor && cursor.y === y ? cursor.x : -1;
    const { el, state: st } = buildLine(line, state, cx);
    state = st;
    frag.appendChild(el);
  });
  return frag;
}

// --- 端末の状態のモデル（#3075） ---
//
// ターミナルの DOM は term を見ている間しか無い（chat の間は外れる）が、WS の init / update は
// 表示に関係なく届く。だから init / update は**いつもこのモデルへ当て**、DOM はモデルの写しにする:
// term を描いたらモデルから作り直し、描いている間はモデルへ当てたのと同じ差分を DOM へも当てる。
// 修正前は DOM の無い間の update を捨て、保留 init も 1 回目の term で使い切っていたので、
// chat → term → chat → term の 2 回目の term が空になった。履歴はモデルの側で
// MAX_HISTORY_DOM 行に切る（chat の間に上限なく積んで、初めての term で全行を DOM へ積まない）。

function emptyTermModel() {
  return {
    history: [],                // 履歴の生の行（ANSI 込み・最大 MAX_HISTORY_DOM 行）
    headSgr: defaultSgrState(), // history[0] の行頭の SGR（前を切った行の色を持ち越す）
    tailSgr: defaultSgrState(), // history の末尾の行末の SGR（次に足す行の始まり）
    screen: [],
    cursor: null,
  };
}

// DOM を作らずに SGR の状態だけを行の列のぶん進める
function advanceSgr(lines, from, to, state) {
  for (let i = from; i < to; i++) state = parseAnsiLine(lines[i], state).state;
  return state;
}

// 履歴の末尾へ行を足し、上限を超えたぶんを前から切る。`tailSgr` は足した行の行末の SGR
// （描いている間は DOM を組んだ側が求めたもの・描いていない間は advanceSgr で求めたもの）
function pushModelHistory(model, lines, tailSgr) {
  const all = model.history.length ? model.history.concat(lines) : lines.slice();
  const over = all.length - MAX_HISTORY_DOM;
  if (over > 0) {
    model.headSgr = advanceSgr(all, 0, over, model.headSgr);
    model.history = all.slice(over);
  } else {
    model.history = all;
  }
  model.tailSgr = tailSgr;
}

// --- 遡って読んでいる位置（#3122） ---
//
// init（つなぎ直し・購読の溢れ = #3047・動いているペインへの購読 = #3074）は履歴の DOM を作り直す。
// 遡って読んでいる間は、作り直しの前に窓の上端に見えている履歴の行を控え、作り直しの後にその行を
// 同じ位置へ戻す（update の経路と同じ約束 = 読んでいる位置を捨てない）。行は文字列で当てる
// （init の履歴は daemon の窓 = 最新 2000 行なので、DOM の何行目かは前後で変わる）

// 控える行数。同じ文字の行（空行・区切り線）が多くても、続く数行の並びで当たりを絞る
const READ_ANCHOR_KEY_LINES = 8;

/**
 * 窓の上端に見えている履歴の行を控える。履歴がすべて窓より上（画面 = screen の側を読んでいる）なら null
 */
function captureReadAnchor(reader, hist) {
  const rows = hist.children;
  if (!rows.length) return null;
  const top = reader.getBoundingClientRect().top;
  // 下端が窓の上端より下にある最初の行（行は上から順に並ぶので二分探索）
  let lo = 0;
  let hi = rows.length - 1;
  let idx = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (rows[mid].getBoundingClientRect().bottom > top) { idx = mid; hi = mid - 1; } else lo = mid + 1;
  }
  if (idx < 0) return null;
  const key = [];
  const end = Math.min(rows.length, idx + READ_ANCHOR_KEY_LINES);
  for (let i = idx; i < end; i++) key.push(rows[i].textContent);
  return { idx, total: rows.length, key, offset: rows[idx].getBoundingClientRect().top - top };
}

/**
 * 作り直した履歴の中で控えた行を探す（見つからなければ -1）。
 *
 * init の履歴は前の履歴から「前を何行か落とし（daemon の窓から押し出された）、後ろへ何行か足した」
 * 形なので、読んでいた行は 前と同じ何行目 以下、かつ 末尾からの距離が前と同じ位置 以下にある。
 * 並びが何か所かで当たれば（同じ文字の行が繰り返す出力）、その上限以下で最も後ろのもの。
 * 上限以下に無ければ（画面の消去などで形が崩れた）、上限に最も近いもの
 */
function findReadAnchor(rows, anchor) {
  const n = rows.length;
  const k = anchor.key.length;
  if (!k || n < k) return -1;
  const texts = Array.from(rows, r => r.textContent);
  const bound = Math.min(anchor.idx, n - (anchor.total - anchor.idx));
  let below = -1;
  let above = -1;
  for (let i = 0; i + k <= n; i++) {
    let hit = true;
    for (let j = 0; j < k; j++) {
      if (texts[i + j] !== anchor.key[j]) { hit = false; break; }
    }
    if (!hit) continue;
    if (i <= bound) below = i;
    else if (above < 0) above = i;
  }
  return below >= 0 ? below : above;
}

export function TerminalPage({ paneId, me, onMeRefresh }) {
  // #2050: 鍵らしき文字の確認（判定は PC 側。409 なら確認シート）
  const pasteGuard = usePasteGuard();
  const [view, setView] = useState('chat');
  const [loading, setLoading] = useState(true);
  const [info, setInfo] = useState(null);
  const [allPanes, setAllPanes] = useState([]);
  const [connected, setConnected] = useState(false);
  const [input, setInput] = useState('');
  const [ctrlMode, setCtrlMode] = useState(false);
  // #1080: SSH の切り替え / 新規接続シート
  const [sshOpen, setSshOpen] = useState(false);
  const [hasNew, setHasNew] = useState(false);
  // #3120: 送信の失敗（文字・キー・チャットの送信）。画面の上に出し、押すか次の送信で消える
  const [sendError, setSendError] = useState(null);
  // #3121: PC でこのペインが閉じられた（一覧から消えた）。WS とつなぎ直しを畳み、一覧へ戻る導線を出す
  const [gone, setGone] = useState(false);
  const [fontSize, setFontSize] = useState(() => {
    const saved = parseInt(localStorage.getItem(FONT_KEY) || '', 10);
    return Number.isFinite(saved) && saved >= FONT_MIN && saved <= FONT_MAX ? saved : 13;
  });

  const readerRef = useRef(null);
  const historyRef = useRef(null);
  const screenRef = useRef(null);
  const inputRef = useRef(null);
  const clientRef = useRef(null);
  const wsRef = useRef(null);
  const touchRef = useRef({ x: 0, y: 0 });
  const reconnectTimerRef = useRef(null);
  const paneListTimerRef = useRef(null);
  // #3121: WS の callback（古い閉包）から読む値は ref に置く
  const goneRef = useRef(false);
  const reconnectAttemptRef = useRef(0);
  const missSinceRef = useRef(null);
  const paneIdRef = useRef(paneId);
  paneIdRef.current = paneId;
  const refreshPanesRef = useRef(null);
  // App は描くたびに新しい onMeRefresh を渡すので、一覧の問い合わせの依存に入れず ref で読む
  // （依存に入れると描くたびに WS を張り直す）
  const onMeRefreshRef = useRef(onMeRefresh);
  onMeRefreshRef.current = onMeRefresh;
  const atBottomRef = useRef(true);
  // 端末の状態（#3075）。init / update は表示に関係なくここへ当て、term の DOM はここから作る
  // （#426 / #428 の保留 init もこれに含まれる: chat の間に届いた init もモデルへ入る）
  const modelRef = useRef(null);
  if (!modelRef.current) modelRef.current = emptyTermModel();

  if (!clientRef.current) clientRef.current = createClient();

  const agentType = info?.agent_type || 'plain';
  const color = agentColor(agentType);
  const hasChatSupport = !!info?.session_id && (agentType === 'claude' || agentType === 'codex' || agentType === 'agy');
  const hasTerminal = info ? !!info.tmux_target : true;
  // #3120: 入力は interact 以上（daemon の `required_role` と同じ線）。observe の端末は入力欄とキーを押せなくする
  // （修正前は権限を見ずに出していて、打った文字がすべて 403 で黙って消えた）
  const canInteract = roleAtLeast((me && me.role) || 'observe', 'interact');

  // ユーザーがトグルで明示選択したか（選択後は自動切替しない。ペイン移動でリセット）
  const userPinnedViewRef = useRef(false);

  // chat が使えなければ term へ、使えるようになったら chat へ自動追従する。
  // 旧実装は chat→term の片方向のみで、最初のポーリングで一時的に session_id が
  // 欠けると以後チャットに戻れなかった（#439 の頑健化）
  useEffect(() => {
    if (!info || userPinnedViewRef.current) return;
    if (view === 'chat' && !hasChatSupport) {
      setView('term');
    } else if (view === 'term' && hasChatSupport) {
      setView('chat');
    }
  }, [info, hasChatSupport, view]);

  // term の DOM が在るか（chat の間・terminal-less のペインでは無い）
  const termMounted = () => !!(readerRef.current && historyRef.current && screenRef.current);

  const replaceScreen = (screenLines, cursor) => {
    const scr = screenRef.current;
    if (!scr) return;
    scr.textContent = '';
    scr.appendChild(buildScreen(screenLines, cursor));
  };

  // モデルから term の DOM を作り直す（位置は呼び手が決める）
  const rebuildDom = () => {
    const model = modelRef.current;
    const hist = historyRef.current;
    hist.textContent = '';
    if (model.history.length) hist.appendChild(buildHistory(model.history, model.headSgr).frag);
    replaceScreen(model.screen, model.cursor);
  };

  // モデルから term の DOM を作り直し、最下段を見せる（term を描いた直後と、最下段を追っている間の init）
  const renderModel = () => {
    if (!termMounted()) return;
    rebuildDom();
    setHasNew(false);
    atBottomRef.current = true;
    readerRef.current.scrollTop = readerRef.current.scrollHeight;
  };

  // #3122: 遡って読んでいる間の init。作り直しの前に窓の上端の行を控え、作り直しの後に同じ位置へ戻して
  // 「新着」を出す。読んでいた行が新しい履歴から押し出されていれば、残っている最も古い行へ。
  // 履歴がすべて窓より上（画面の側を読んでいる）なら、最下段からの距離を保つ
  const renderModelKeepingPosition = () => {
    const reader = readerRef.current;
    const anchor = captureReadAnchor(reader, historyRef.current);
    const fromBottom = reader.scrollHeight - reader.scrollTop;
    rebuildDom();
    if (anchor) {
      const rows = historyRef.current.children;
      const at = findReadAnchor(rows, anchor);
      if (at < 0) {
        reader.scrollTop = 0;
      } else {
        reader.scrollTop += rows[at].getBoundingClientRect().top
          - reader.getBoundingClientRect().top - anchor.offset;
      }
    } else {
      reader.scrollTop = reader.scrollHeight - fromBottom;
    }
    const atBottom = reader.scrollHeight - reader.scrollTop - reader.clientHeight < AT_BOTTOM_PX;
    atBottomRef.current = atBottom;
    setHasNew(!atBottom);
  };

  const applyInit = (data) => {
    const model = emptyTermModel();
    const lines = data.history || [];
    model.screen = data.screen || [];
    model.cursor = data.cursor;
    pushModelHistory(model, lines, advanceSgr(lines, 0, lines.length, defaultSgrState()));
    modelRef.current = model;
    setLoading(false);
    // 最下段を追っている時だけ最下段へ（renderModel は term を描いた直後にも使うので、分岐はここに持つ）
    if (termMounted() && !atBottomRef.current) renderModelKeepingPosition();
    else renderModel();
  };

  const applyUpdate = (data) => {
    const model = modelRef.current;
    const mounted = termMounted();
    const pushed = data.pushed || [];
    let frag = null;
    if (pushed.length) {
      // 描いている間は DOM を組む側で行末の SGR が求まる（同じ行を 2 度読まない）
      let tail;
      if (mounted) ({ frag, state: tail } = buildHistory(pushed, model.tailSgr));
      else tail = advanceSgr(pushed, 0, pushed.length, model.tailSgr);
      pushModelHistory(model, pushed, tail);
    }
    model.screen = data.screen || [];
    model.cursor = data.cursor;
    if (!mounted) return;

    const reader = readerRef.current;
    const follow = atBottomRef.current;
    if (frag) {
      const hist = historyRef.current;
      hist.appendChild(frag);
      // 遡って読んでいる間は DOM の行を切らない（読んでいる位置がずれる）。モデルは常に切る
      if (follow) {
        let over = hist.childElementCount - MAX_HISTORY_DOM;
        while (over-- > 0) hist.firstElementChild?.remove();
      }
    }
    replaceScreen(model.screen, model.cursor);
    if (follow) reader.scrollTop = reader.scrollHeight;
    else if (frag) setHasNew(true);
  };

  // 開いている WS と、積んであるつなぎ直しを畳む（ref だけを触る = どの閉包から呼んでもよい）
  const closeWs = () => {
    clearTimeout(reconnectTimerRef.current);
    reconnectTimerRef.current = null;
    if (wsRef.current) {
      wsRef.current.onclose = null;
      wsRef.current.onerror = null;
      wsRef.current.onmessage = null;
      wsRef.current.close();
      wsRef.current = null;
    }
  };

  const connectWs = useCallback(() => {
    if (!clientRef.current || !paneId || goneRef.current) return;
    closeWs();
    const ws = new WebSocket(clientRef.current.wsUrl(paneId), clientRef.current.wsProtocols());
    ws.onopen = () => setConnected(true);
    ws.onmessage = (ev) => {
      let data;
      try { data = JSON.parse(ev.data); } catch { return; }
      // 表示（chat / term）に関係なくモデルへ当てる。term を描いていれば DOM へも当てる（#3075）
      if (data.type === 'init') {
        // #3121: init が届いた = 繋がった。次に切れたときは最初の間隔から
        reconnectAttemptRef.current = 0;
        applyInit(data);
      } else if (data.type === 'update') applyUpdate(data);
    };
    ws.onclose = () => {
      setConnected(false);
      wsRef.current = null;
      if (goneRef.current) return;
      // #3121: 続けて切れるほど間隔を伸ばす
      const n = reconnectAttemptRef.current;
      reconnectAttemptRef.current = n + 1;
      const delay = RECONNECT_DELAYS_MS[Math.min(n, RECONNECT_DELAYS_MS.length - 1)];
      reconnectTimerRef.current = setTimeout(connectWs, delay);
      // 切れた理由（ペインの閉鎖 = 404・端末の削除 = 403）は WS からは読めない（upgrade の答えは
      // ブラウザが見せない）ので、一覧を引いて確かめる
      if (refreshPanesRef.current) refreshPanesRef.current();
    };
    ws.onerror = () => ws.close();
    wsRef.current = ws;
  }, [paneId]);

  // terminal-less ペインでは WS を接続しない。info 確定後に判定
  useEffect(() => {
    // #3121: 前のペインの info のまま新しいペインへ繋がない（ペインを替えた直後の 1 回）。
    // 閉じられたペインへも繋がない
    if (!info || gone || !isThisPane(info, paneId)) return;
    if (info.tmux_target) {
      connectWs();
    } else {
      // #3121: 端末の無いペインへ替わったら、開いている WS とつなぎ直しを畳む
      closeWs();
      setLoading(false);
    }
  }, [info?.id, info?.tmux_target, gone, connectWs]);

  // term の DOM を描いたら、モデルから作り直す（1 回目は #426 / #428 の保留 init、2 回目以降は
  // chat の間に届いた update も含む = #3075）。描画の直後・ペイントの前に当てて空の一瞬を出さない
  const termShown = view === 'term' && hasTerminal && !gone;
  useLayoutEffect(() => {
    if (termShown) renderModel();
  }, [termShown]);

  const refreshPanes = useCallback(async () => {
    if (!clientRef.current) return;
    const asked = paneId;
    let result;
    try {
      result = await clientRef.current.panes();
    } catch (e) {
      // #3121: 403 = この端末が削除された（または権限が変わった）。一覧画面と同じく /api/me を
      // 取り直す（削除ならペアリング画面へ移り、この画面ごと外れる = WS と timer も畳まれる）
      if (e && e.status === 403 && onMeRefreshRef.current) onMeRefreshRef.current();
      return;
    }
    // 別のペインへ移った後に届いた答えは捨てる
    if (asked !== paneIdRef.current) return;
    const list = result.panes || [];
    setAllPanes(list);
    const found = list.find(p => isThisPane(p, paneId));
    if (found) {
      missSinceRef.current = null;
      setInfo(found);
      if (goneRef.current) {
        // 一覧へ戻った（GUI の再起動で同じペインが戻った等）。画面を戻してつなぎ直す（上の effect）
        goneRef.current = false;
        reconnectAttemptRef.current = 0;
        setLoading(true);
        setGone(false);
      }
      return;
    }
    // #3121: 見つからなくても、直前の info は消さない（1 回の取りこぼしでチャットが消えない）。
    // GUI と繋がっていない一覧（daemon が tmux を直に読んだ = ID が tmux のターゲット）では、
    // 無いことを閉じた証拠にしない
    if (result.app_connected !== true) {
      missSinceRef.current = null;
      return;
    }
    const now = Date.now();
    if (missSinceRef.current == null) missSinceRef.current = now;
    if (!goneRef.current && now - missSinceRef.current >= GONE_CONFIRM_MS) {
      goneRef.current = true;
      closeWs();
      setConnected(false);
      setLoading(false);
      setGone(true);
    }
  }, [paneId]);
  refreshPanesRef.current = refreshPanes;

  useEffect(() => {
    clientRef.current = createClient();
    setLoading(true);
    setConnected(false);
    setHasNew(false);
    // #3121: 前のペインの info・閉じた印・つなぎ直しの回数を持ち越さない
    setInfo(null);
    setGone(false);
    goneRef.current = false;
    missSinceRef.current = null;
    reconnectAttemptRef.current = 0;
    atBottomRef.current = true;
    modelRef.current = emptyTermModel();
    userPinnedViewRef.current = false;
    if (historyRef.current) historyRef.current.textContent = '';
    if (screenRef.current) screenRef.current.textContent = '';
    refreshPanes();
    // WS 接続は info 取得後に hasTerminal で判定する（上の effect で開始）
    paneListTimerRef.current = setInterval(refreshPanes, 5000);
    return () => {
      clearInterval(paneListTimerRef.current);
      closeWs();
    };
  }, [paneId, connectWs, refreshPanes]);

  function onReaderScroll() {
    const el = readerRef.current;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < AT_BOTTOM_PX;
    atBottomRef.current = atBottom;
    if (atBottom) setHasNew(false);
  }

  function jumpToLatest() {
    const el = readerRef.current;
    if (!el) return;
    atBottomRef.current = true;
    setHasNew(false);
    el.scrollTop = el.scrollHeight;
  }

  function adjustFont(d) {
    setFontSize(f => {
      const next = Math.max(FONT_MIN, Math.min(FONT_MAX, f + d));
      localStorage.setItem(FONT_KEY, String(next));
      return next;
    });
  }

  function autoResizeTextarea(el) {
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = el.scrollHeight + 'px';
  }

  // #3120: 送信の失敗を出す（握りつぶさない）。`kept` = 入力欄へ文字を戻した。
  // 403 は権限が変わった（降格・削除）ので /api/me を取り直す（observe なら入力欄が押せなくなり、
  // 削除ならペアリング画面へ移る）。チャット画面の送信もここへ寄せる（帯は 1 つ）
  function reportSendFailure(e, opts) {
    setSendError(describeSendFailure(me, e, opts));
    if (isForbidden(e) && onMeRefresh) onMeRefresh();
  }

  async function termSend() {
    if (!clientRef.current || !canInteract) return;
    const text = input;
    setInput('');
    setSendError(null);
    if (inputRef.current) inputRef.current.style.height = 'auto';
    if (navigator.vibrate) navigator.vibrate(10);
    let sent = true;
    try {
      sent = await pasteGuard.sendText(clientRef.current, paneId, text, true);
    } catch (e) {
      // #3120: 失敗したら文字を戻して理由を出す。届いたか分からない（応答の前に切れた）ときも
      // **自動で再送しない**（daemon が既に送っていれば二重になる）
      sent = false;
      reportSendFailure(e, { kept: !!text });
    }
    // 鍵らしき文字の確認でやめた（#2050）/ 送れなかった（#3120）なら、直せるように入力欄へ戻す。
    // 送っている間に打ち足した文字は消さない
    if (!sent) {
      setInput(cur => restoreInput(text, cur));
      requestAnimationFrame(() => autoResizeTextarea(inputRef.current));
    }
    inputRef.current?.focus();
  }

  async function sendKey(k) {
    if (!clientRef.current || !canInteract) return;
    if (navigator.vibrate) navigator.vibrate(10);
    setSendError(null);
    try {
      if (k.literal) {
        await clientRef.current.input(paneId, k.literal, false);
      } else if (k.seq) {
        let seq = k.seq;
        if (ctrlMode && seq.length === 1) {
          seq = `C-${seq}`;
          setCtrlMode(false);
        }
        await clientRef.current.sendKeys(paneId, seq);
      }
    } catch (e) {
      reportSendFailure(e, { kept: false });
    }
  }

  async function sendStop() {
    if (!clientRef.current) return;
    if (navigator.vibrate) navigator.vibrate(10);
    setSendError(null);
    try {
      await clientRef.current.sendKeys(paneId, 'Escape');
    } catch (e) {
      reportSendFailure(e, { kept: false });
    }
  }

  function onTouchStart(e) {
    touchRef.current = { x: e.touches[0].clientX, y: e.touches[0].clientY };
  }
  function onTouchEnd(e) {
    const dx = e.changedTouches[0].clientX - touchRef.current.x;
    const dy = e.changedTouches[0].clientY - touchRef.current.y;
    if (Math.abs(dx) < 80 || Math.abs(dx) < Math.abs(dy) * 1.5) return;
    goPane(dx > 0 ? -1 : +1);
  }

  const idx = allPanes.findIndex(p => String(p.id) === String(paneId));
  function goPane(dir) {
    if (idx < 0) return;
    const next = allPanes[idx + dir];
    if (next) window.location.hash = `#/panes/${next.id}`;
  }

  function onTermKeyDown(e) {
    if (e.isComposing) return;
    if (ctrlMode && e.key.length === 1 && !e.metaKey && !e.altKey) {
      e.preventDefault();
      setCtrlMode(false);
      if (navigator.vibrate) navigator.vibrate(10);
      setSendError(null);
      clientRef.current?.sendKeys(paneId, `C-${e.key}`).catch(err => reportSendFailure(err, { kept: false }));
      return;
    }
    // 送信は cmd/ctrl+Enter か送信ボタンのみ。素の Enter は改行として入力する
    // （#429: モバイルキーボードの改行キーで送信されてしまい改行が打てなかった）
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      termSend();
    }
  }

  // ヘッダ情報の組み立て
  const title = info
    ? `${agentType !== 'plain' ? agentType + ' · ' : ''}${info.title || `Pane ${paneId}`}`
    : `Pane ${paneId}`;
  const position = info?.position || '';
  const host = (me && me.host) || 'tako';
  const modelName = info?.model || '';
  const subtitle = [host, position, modelName].filter(Boolean).join(' · ');
  const termSubtitle = [host, position, `A− A＋`].filter(Boolean).join(' · ');

  return (
    <div class="page terminal-page">
      {/* ヘッダ — カンプ 1a/1d 共通 */}
      <div class="pane-header">
        <div class="pane-header-left">
          <button class="pane-header-back" onClick={() => { window.location.hash = '#/'; }}>
            {'‹'}
          </button>
          <AgentIcon type={agentType} />
          <div class="pane-header-info">
            <span class="pane-header-title">{title}</span>
            <span class="pane-header-subtitle">
              {view === 'term' ? (
                <>
                  {host}{position ? ` · ${position}` : ''}{' · '}
                  <span
                    style="cursor:pointer"
                    onClick={(e) => { e.stopPropagation(); adjustFont(-1); }}
                  >A−</span>
                  {' '}
                  <span
                    style="cursor:pointer"
                    onClick={(e) => { e.stopPropagation(); adjustFont(+1); }}
                  >A＋</span>
                </>
              ) : subtitle}
            </span>
          </div>
        </div>
        {/* #1080: SSH の切り替え / 新規接続。端末を見ている状態からだけ辿れる */}
        {termShown && (
          <button
            class="pane-header-ssh"
            data-testid="ssh-open-btn"
            onClick={() => setSshOpen(true)}
          >ssh</button>
        )}
        {/* chat/term トグル */}
        {hasChatSupport ? (
          <div class="view-toggle">
            <button
              class={`view-toggle-btn${view === 'chat' ? ' active chat-active' : ''}`}
              style={view === 'chat' ? `color:${color}` : ''}
              onClick={() => { userPinnedViewRef.current = true; setView('chat'); }}
            >chat</button>
            <button
              class={`view-toggle-btn${view === 'term' ? ' active term-active' : ''}`}
              onClick={() => { userPinnedViewRef.current = true; setView('term'); }}
            >term</button>
          </div>
        ) : null}
      </div>

      {/* #1077: Claude 公式へ送り出す 1 行。繋がっていれば「Claude で開く」、
          繋がっていなければ理由をたたんで出す（自前チャットはフォールバックとして残す） */}
      <RemoteLinkRow link={info?.remote_link} />

      {/* #1724: AI が PC のこのペインに出したコマンドカード。chat / term のどちらでも出す
          （カードは会話の外 = PC でもターミナル領域の下の帯に出ている） */}
      {!gone && (
        <CommandCards
          client={clientRef.current}
          paneId={paneId}
          me={me}
          onMeRefresh={onMeRefresh}
        />
      )}

      {/* chat ビュー */}
      {view === 'chat' && hasChatSupport && !gone && (
        <ChatView
          paneId={paneId}
          info={info}
          agentType={agentType}
          onStop={sendStop}
          me={me}
          onSendStart={() => setSendError(null)}
          onSendFailure={reportSendFailure}
        />
      )}

      {/* term ビュー */}
      {termShown && (
        <>
          {/* #1080: 接続待ち / 失敗 / 再接続中（#1010 / #1040）。成功したら消える */}
          <SshConnectBar state={info?.ssh_connect} />
          <div class="reader-wrap">
            <div
              class="reader"
              ref={readerRef}
              style={`--term-fs:${fontSize}px`}
              onScroll={onReaderScroll}
              onTouchStart={onTouchStart}
              onTouchEnd={onTouchEnd}
            >
              <div class="reader-history" ref={historyRef} />
              <div class="reader-screen" ref={screenRef} />
            </div>
            {loading && <div class="reader-loading"><div class="spinner" /></div>}
            {hasNew && !loading && (
              <button class="jump-latest" onClick={jumpToLatest}>
                {'↓'} {tr(me, '新着', 'latest')}
              </button>
            )}
            {!connected && !loading && (
              <div class="reconnect-bar">
                {tr(me, '切断されました。つなぎ直しています…', 'Disconnected — reconnecting...')}
              </div>
            )}
          </div>

          <div class="quick-keys">
            {QUICK_KEYS.map(k => (
              <button
                key={k.label}
                class={`quick-key${k.accent ? ' key-accent' : ''}${k.toggle && ctrlMode ? ' key-active' : ''}`}
                disabled={!canInteract}
                onClick={() => {
                  if (k.toggle) setCtrlMode(!ctrlMode);
                  else sendKey(k);
                }}
              >{k.label}</button>
            ))}
          </div>

          <div class="term-input-bar">
            <textarea
              ref={inputRef}
              class="term-input-field"
              value={input}
              onInput={e => { setInput(e.target.value); autoResizeTextarea(e.target); }}
              onKeyDown={onTermKeyDown}
              placeholder={canInteract
                ? '$ command...'
                : tr(me, '見るだけの端末のため入力できません', 'View-only device: input is off')}
              disabled={!canInteract}
              autocomplete="off"
              autocorrect="off"
              autocapitalize="off"
              spellcheck={false}
              enterkeyhint="enter"
              rows={1}
            />
            <button class="term-send-btn" onClick={termSend} disabled={!canInteract}>
              {'↵'}
            </button>
          </div>
        </>
      )}

      {/* #3120: 送信の失敗（ターミナル・チャットの両方）。押すと消える */}
      <SendError text={sendError} onClose={() => setSendError(null)} />

      {/* #1080: ホスト選択 → 接続。開き先は #1006 の語彙をそのまま送る */}
      {sshOpen && (
        <SshSheet
          client={clientRef.current}
          paneId={paneId}
          canSsh={info?.can_ssh}
          onClose={() => setSshOpen(false)}
          onOpened={(result, target) => {
            setSshOpen(false);
            // split / tab は新しいペインができるのでそちらへ移る。
            // pane はいま見ているペインがそのまま SSH になるので動かない
            if (target !== 'pane' && result && result.pane != null &&
                String(result.pane) !== String(paneId)) {
              window.location.hash = `#/panes/${result.pane}`;
            } else {
              refreshPanes();
            }
          }}
        />
      )}

      {/* terminal-less ペイン（プレビュー等） */}
      {view === 'term' && !hasTerminal && !loading && !gone && (
        <div class="no-terminal-view">
          <svg width="48" height="48" viewBox="0 0 48 48" fill="none">
            <rect x="4" y="10" width="40" height="28" rx="4" stroke="var(--fg3)" stroke-width="2" />
            <path d="M13 20L20 27L13 34" stroke="var(--fg3)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />
            <line x1="24" y1="34" x2="35" y2="34" stroke="var(--fg3)" stroke-width="2" stroke-linecap="round" />
            <line x1="2" y1="46" x2="46" y2="2" stroke="var(--fg3)" stroke-width="2" stroke-linecap="round" />
          </svg>
          <p class="no-terminal-title">No terminal session</p>
          <p class="no-terminal-detail">This pane does not have a terminal (e.g. preview, web view)</p>
        </div>
      )}

      {/* #3121: PC でこのペインが閉じられた。WS とつなぎ直しは畳んである（一覧は引き続き見て、
          戻れば画面を戻す） */}
      {gone && (
        <div class="no-terminal-view pane-gone" data-testid="pane-gone" role="status">
          <p class="no-terminal-title">{tr(me, 'このペインは閉じられました', 'This pane was closed')}</p>
          <p class="no-terminal-detail">
            {tr(
              me,
              'PC でこのペインが閉じられたため、画面の更新を止めました。',
              'It was closed on the PC, so this screen stopped updating.',
            )}
          </p>
          <button
            class="btn btn-primary"
            data-testid="pane-gone-back"
            onClick={() => { window.location.hash = '#/'; }}
          >{tr(me, '一覧へ戻る', 'Back to the list')}</button>
        </div>
      )}

      {/* #2050: 鍵らしき文字の確認シートと、警告だけの段の通知 */}
      {pasteGuard.sheet}
      {pasteGuard.notice}
    </div>
  );
}
