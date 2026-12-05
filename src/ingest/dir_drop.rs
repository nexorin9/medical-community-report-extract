//! 目录投递取数（任务 32）——扫描 `root/<period>/<member_code>/*.pdf`。
//!
//! 证据：README「成员单位把 PDF 丢进投递目录，工具按目录名取成员编码。文件名不作权威」
//! 与「单件失败不中断同批其余件」。定性：目录名是成员编码的权威源，文件名只是线索；
//! 非 UTF-8 目录名（GBK/GB18030 投递端常见）判为歧义件，不猜编码、不静默归并；
//! 同内容文件按 sha256 幂等去重，超大件跳过并记原因，空目录报错点名路径（退出码 3）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

use super::SubmissionSource;
use crate::model::{source_kind, SubmissionRecord};

/// 单件上限：100MB（超过即跳过，进 skipped 清单）。
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

/// 被跳过的件及原因（失败不静默，逐件留痕）。
#[derive(Debug, Clone)]
pub struct SkippedFile {
    pub path: PathBuf,
    pub reason: String,
}

/// 一次目录扫描的结果：可报送清单 + 编码歧义件 + 跳过件。
#[derive(Debug, Default)]
pub struct DirDropOutcome {
    pub submissions: Vec<SubmissionRecord>,
    /// 目录名非 UTF-8（疑似 GBK/GB18030）无法可靠还原成员编码的件。
    pub ambiguous: Vec<PathBuf>,
    pub skipped: Vec<SkippedFile>,
}

/// 目录投递取数源。
#[derive(Debug, Clone)]
pub struct DirDropSource {
    pub root: PathBuf,
}

impl DirDropSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 扫描当期目录，同时给出歧义与跳过清单。
    pub fn list_with_ambiguous(&self, period: &str) -> Result<DirDropOutcome> {
        let period_dir = self.root.join(period);
        if !period_dir.is_dir() {
            bail!(
                "当期投递目录里没有报送件：{}（目录不存在或不可读）",
                period_dir.display()
            );
        }

        let mut entries: Vec<PathBuf> = std::fs::read_dir(&period_dir)
            .with_context(|| format!("读不了投递目录：{}", period_dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        entries.sort();

        let mut outcome = DirDropOutcome::default();
        let mut seen_sha256: HashSet<String> = HashSet::new();
        let mut pdf_count = 0usize;

        for member_dir in entries {
            let member_code = authoritative_member_code(&member_dir);
            if member_code.is_none() {
                // 文件名只是线索，member_code 权威源是目录名；目录名乱码就无法归属。
                // 仍计入件数，避免把「有件但归属不明」误报成「没有报送件」。
                outcome.ambiguous.push(member_dir.clone());
            }
            let mut files: Vec<PathBuf> = std::fs::read_dir(&member_dir)
                .with_context(|| format!("读不了成员目录：{}", member_dir.display()))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .map(|e| e.eq_ignore_ascii_case("pdf"))
                            .unwrap_or(false)
                })
                .collect();
            files.sort();

            for file in files {
                pdf_count += 1;
                if let Some(reason) = oversize_reason(&file) {
                    outcome.skipped.push(SkippedFile {
                        path: file,
                        reason,
                    });
                    continue;
                }
                let sha256 = file_sha256(&file)?;
                if !seen_sha256.insert(sha256.clone()) {
                    outcome.skipped.push(SkippedFile {
                        path: file,
                        reason: format!("重复件：sha256 {} 已收过", &sha256[..12.min(sha256.len())]),
                    });
                    continue;
                }
                let file_name = display_name(&file);
                let submitted_at = mtime_seconds(&file);
                let Some(member_code) = member_code.as_ref() else {
                    // 归属不明的件绝不猜成员编码：只记歧义，不进报送清单。
                    continue;
                };
                outcome.submissions.push(SubmissionRecord {
                    member_code: member_code.clone(),
                    member_name: String::new(),
                    period: period.to_string(),
                    template_version: String::new(),
                    file_name,
                    sha256,
                    source_kind: source_kind::DIR_DROP.to_string(),
                    submitted_at,
                    local_path: file.to_string_lossy().to_string(),
                });
            }
        }

        if pdf_count == 0 {
            bail!(
                "当期投递目录内没有报送件：{}",
                period_dir.display()
            );
        }
        Ok(outcome)
    }
}

impl SubmissionSource for DirDropSource {
    fn list_submissions(&self, period: &str) -> Result<Vec<SubmissionRecord>> {
        Ok(self.list_with_ambiguous(period)?.submissions)
    }
}

/// 目录名是成员编码权威源：必须是可无损解码的 UTF-8，
/// lossy 文件名（U+FFFD）说明原始字节可能是 GBK/GB18030，不能拿去猜成员编码。
pub fn authoritative_member_code(member_dir: &Path) -> Option<String> {
    let name = member_dir.file_name()?;
    let code = name.to_str()?;
    if code.is_empty() || looks_like_lossy_filename(code) {
        None
    } else {
        Some(code.to_string())
    }
}

/// lossy 文件名识别：出现替换字符 U+FFFD 即说明原名含非 UTF-8 字节。
pub fn looks_like_lossy_filename(name: &str) -> bool {
    name.contains('\u{FFFD}')
}

/// 空目录 / 不存在目录的错误文案（纯函数，便于断言点名路径）。
pub fn empty_dir_message(path: &Path) -> String {
    format!("当期投递目录内没有报送件：{}", path.display())
}

/// 纯函数：单件超过 100MB 时给出跳过原因，否则 None。
pub fn oversize_check(len: u64) -> Option<String> {
    if len > MAX_FILE_BYTES {
        Some(format!("单件超过 100MB 上限（{} 字节），跳过", len))
    } else {
        None
    }
}

fn oversize_reason(path: &Path) -> Option<String> {
    let len = std::fs::metadata(path).ok()?.len();
    oversize_check(len)
}

fn file_sha256(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("读不了报送件：{}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

fn mtime_seconds(path: &Path) -> String {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    fn temp_root() -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("medcom-dir-drop-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn put(root: &Path, period: &str, member: &str, name: &str, bytes: &[u8]) -> PathBuf {
        let dir = root.join(period).join(member);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn 目录内无件报错且点名路径() {
        let root = temp_root();
        let src = DirDropSource::new(&root);
        let err = src.list_with_ambiguous("2026-01").unwrap_err().to_string();
        assert!(err.contains(&root.join("2026-01").display().to_string()));
        assert!(err.contains("没有报送件"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn 重复内容按sha256去重并记原因() {
        let root = temp_root();
        put(&root, "2026-01", "MEMBER_A", "a.pdf", b"same bytes");
        put(&root, "2026-01", "MEMBER_B", "b.pdf", b"same bytes");
        let outcome = DirDropSource::new(&root)
            .list_with_ambiguous("2026-01")
            .unwrap();
        assert_eq!(outcome.submissions.len(), 1);
        assert_eq!(outcome.skipped.len(), 1);
        assert!(outcome.skipped[0].reason.contains("重复件"));
        assert!(outcome.skipped[0].reason.contains("sha256"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn 超过100mb的件跳过并记原因() {
        let root = temp_root();
        let dir = root.join("2026-01").join("MEMBER_A");
        std::fs::create_dir_all(&dir).unwrap();
        let huge = dir.join("huge.pdf");
        let f = std::fs::File::create(&huge).unwrap();
        f.set_len(MAX_FILE_BYTES + 1).unwrap(); // 稀疏文件，不真写 100MB
        drop(f);
        let outcome = DirDropSource::new(&root)
            .list_with_ambiguous("2026-01")
            .unwrap();
        assert!(outcome.submissions.is_empty());
        assert_eq!(outcome.skipped.len(), 1);
        assert!(outcome.skipped[0].reason.contains("100MB"));
        assert!(
            oversize_check(MAX_FILE_BYTES + 1).is_some(),
            "上限边界判定必须是纯函数可测的"
        );
        assert!(oversize_check(MAX_FILE_BYTES).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn lossy文件名不能当成员编码() {
        assert!(looks_like_lossy_filename("MEMBER_\u{FFFD}"));
        assert!(!looks_like_lossy_filename("MEMBER_A"));
        assert_eq!(
            empty_dir_message(Path::new("/tmp/inbox/2026-01")),
            "当期投递目录内没有报送件：/tmp/inbox/2026-01"
        );
    }

    #[cfg(unix)]
    #[test]
    fn 非utf8目录名进歧义清单() {
        use std::os::unix::ffi::OsStringExt;

        // macOS 的 APFS 不允许直接创建非 UTF-8 文件名，这里只测判定逻辑：
        // 目录名带 GBK 原始字节就必须判为歧义，不拿 lossy 串猜成员编码。
        let raw = std::ffi::OsString::from_vec(vec![0xD6, 0xD0, 0xD2, 0xBB]);
        let dir = PathBuf::from(raw);
        assert!(authoritative_member_code(&dir).is_none());
        assert_eq!(
            authoritative_member_code(Path::new("MEMBER_A")).as_deref(),
            Some("MEMBER_A")
        );
        assert!(authoritative_member_code(Path::new("")).is_none());
    }

    #[test]
    fn 文件名为线索而目录名权威() {
        let root = temp_root();
        let path = put(&root, "2026-01", "MEMBER_A", "随便起的名字.pdf", b"x");
        let outcome = DirDropSource::new(&root)
            .list_with_ambiguous("2026-01")
            .unwrap();
        assert_eq!(outcome.submissions[0].member_code, "MEMBER_A");
        assert_eq!(outcome.submissions[0].file_name, "随便起的名字.pdf");
        assert_eq!(path.extension().unwrap(), "pdf");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
