//! プレビューのライブリロード設定（Issue #233）。
//!
//! GPUI や OS のファイル監視 API へ依存せず、GUI・dispatch・CLI・MCP が同じ
//! ON/OFF セマンティクスを使うためのドメイン状態を提供する。
//! 監視を張れなかったプレビューの理由の種類と状態（#3016）もここに置く。

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewReloadState {
    enabled: bool,
}

impl PreviewReloadState {
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    pub fn enabled(self) -> bool {
        self.enabled
    }

    /// 有効状態を更新し、実際に変化したかを返す。
    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        true
    }
}

impl Default for PreviewReloadState {
    fn default() -> Self {
        Self::new(true)
    }
}

/// プレビューのファイル監視（親ディレクトリの非再帰監視）を張れなかった理由の種類（#3016）。
///
/// **パスは持たない**。persist.log へはこの種類のタグ（[`Self::tag`]）だけを書き、どのファイルかは
/// `tako preview-reload` / MCP `tako_preview_reload` の応答（[`PreviewWatchStatus`]）で返す
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PreviewWatchFailure {
    /// 親ディレクトリが無い（消した一時 dir・畳んだ worktree の中のファイルを開いたまま）
    PathNotFound,
    /// 親ディレクトリを読む権限が無い
    PermissionDenied,
    /// OS の監視数の上限（Linux の inotify）
    LimitReached,
    /// それ以外（OS の監視 API が断った）
    Other,
}

impl PreviewWatchFailure {
    /// persist.log の `理由=` と応答の `reason` に出すタグ（パスを含まない）
    pub fn tag(self) -> &'static str {
        match self {
            Self::PathNotFound => "path_not_found",
            Self::PermissionDenied => "permission_denied",
            Self::LimitReached => "limit_reached",
            Self::Other => "other",
        }
    }

    /// 張れなかった dir を、次の同期（プレビューの開閉・BG 退避と復帰・`tako preview-reload on`）で
    /// もう一度試すか。
    ///
    /// 試すのは**無かった親が戻ったときだけ**（`dir_exists` は stat 1 回の結果）。それ以外は
    /// そのプレビューを閉じて開き直すまで試さない = 同期のたびに OS の監視 API を叩いて、
    /// 同じ失敗を persist.log へ積まない
    pub fn retry_on_sync(self, dir_exists: bool) -> bool {
        matches!(self, Self::PathNotFound) && dir_exists
    }
}

/// ライブリロードの監視の状態（#3016。`tako preview-reload` / MCP `tako_preview_reload` の応答の
/// `watched` / `unwatched`）。数えるのは表示中かつライブリロード対象のファイル（同じファイルを
/// 2 枚で開いていれば 1 つ）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviewWatchStatus {
    /// 監視が効いているファイルの数
    pub watched: usize,
    /// 監視できていないファイルと理由（パスの昇順）
    pub unwatched: Vec<(PathBuf, PreviewWatchFailure)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 監視の失敗の再試行は無かった親が戻ったときだけ() {
        assert!(PreviewWatchFailure::PathNotFound.retry_on_sync(true));
        assert!(!PreviewWatchFailure::PathNotFound.retry_on_sync(false));
        for failure in [
            PreviewWatchFailure::PermissionDenied,
            PreviewWatchFailure::LimitReached,
            PreviewWatchFailure::Other,
        ] {
            assert!(!failure.retry_on_sync(true), "{failure:?}");
            assert!(!failure.retry_on_sync(false), "{failure:?}");
        }
        // 診断ログへ書くタグにパスの区切りが混ざらない
        for failure in [
            PreviewWatchFailure::PathNotFound,
            PreviewWatchFailure::PermissionDenied,
            PreviewWatchFailure::LimitReached,
            PreviewWatchFailure::Other,
        ] {
            assert!(failure
                .tag()
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '_'));
        }
    }

    #[test]
    fn 既定は有効で変更有無を返す() {
        let mut state = PreviewReloadState::default();
        assert!(state.enabled());
        assert!(!state.set_enabled(true));
        assert!(state.set_enabled(false));
        assert!(!state.enabled());
    }
}
