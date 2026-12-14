//! 本地文件读写：只操作 exe 同目录的 authenticator.txt。
//! 文件为 UTF-8 文本，每行一个 otpauth:// 链接；# 开头为注释，空行忽略。

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use crate::otp::OtpEntry;

pub const FILE_NAME: &str = "authenticator.txt";

/// exe 所在目录（单文件绿色软件的数据目录）。
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// authenticator.txt 的完整路径。
/// 优先用「当前工作目录」（用户要求读取当前目录的文件）；若当前目录没有该文件，
/// 回退到 exe 所在目录（双击运行时两者通常相同），保证绿色软件行为一致。
pub fn data_path() -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_default();
    let cwd_file = cwd.join(FILE_NAME);
    if cwd_file.exists() {
        return cwd_file;
    }
    exe_dir().join(FILE_NAME)
}

#[derive(Debug, Clone)]
pub struct LoadReport {
    pub entries: Vec<OtpEntry>,
    pub bad_lines: Vec<(usize, String, String)>, // (行号, 原始内容, 错误)
    pub file_exists: bool,
}
/// 从文件加载全部条目；文件不存在时返回空列表（不自动创建，避免首次运行污染目录）。
pub fn load() -> LoadReport {
    let path = data_path();
    if !path.exists() {
        return LoadReport {
            entries: Vec::new(),
            bad_lines: Vec::new(),
            file_exists: false,
        };
    }
    let text = fs::read_to_string(&path).unwrap_or_default();
    parse_text(&text, true)
}

/// 解析文本内容（用于手动导入窗口预览）。
pub fn parse_text(text: &str, file_exists: bool) -> LoadReport {
    let mut entries = Vec::new();
    let mut bad_lines = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match OtpEntry::from_url(line) {
            Ok(e) => entries.push(e),
            Err(err) => bad_lines.push((idx + 1, line.to_string(), err.to_string())),
        }
    }
    LoadReport {
        entries,
        bad_lines,
        file_exists,
    }
}

/// 将条目列表写回文件（保留原始 URL，附加时间戳注释）。
pub fn save(entries: &[OtpEntry]) -> std::io::Result<()> {
    let path = data_path();
    let mut text = String::from("# AuthKey 2FA 数据文件 - 每行一个 otpauth:// 链接\n");
    for e in entries {
        text.push_str(e.raw_url.trim());
        text.push('\n');
    }
    // 原子写入：先写临时文件再重命名，避免中途崩溃损坏数据
    let tmp = path.with_extension("txt.tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(tmp, path)
}

/// 从原始 URL 列表写回文件（用于 UI 删除等操作，不重新序列化 entry）。
pub fn save_from_urls(urls: &[String]) -> std::io::Result<()> {
    let mut text = String::from("# AuthKey 2FA 数据文件 - 每行一个 otpauth:// 链接\n");
    for u in urls {
        text.push_str(u.trim());
        text.push('\n');
    }
    let path = data_path();
    let tmp = path.with_extension("txt.tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(tmp, path)
}

/// 追加新链接（去重：完全相同 URL 不重复写入）。
pub fn add_links(links: &[String]) -> Result<usize, String> {
    let mut report = load();
    let mut added = 0usize;
    for link in links {
        let link = link.trim();
        if link.is_empty() {
            continue;
        }
        if let Err(err) = OtpEntry::from_url(link) {
            return Err(format!("无效链接: {link}\n{err}"));
        }
        if report.entries.iter().any(|e| e.raw_url == link) {
            continue;
        }
        match OtpEntry::from_url(link) {
            Ok(e) => {
                report.entries.push(e);
                added += 1;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    if added > 0 {
        save(&report.entries).map_err(|e| e.to_string())?;
    }
    Ok(added)
}

/// 返回文件的修改时间，用于检测外部变更自动重载。
pub fn modified_time() -> Option<std::time::SystemTime> {
    fs::metadata(data_path()).ok()?.modified().ok()
}

/// 把任意文本规范化成可写入的多行（每行一个 otpauth:// 链接）。
pub fn normalize_links(input: &str) -> Vec<String> {
    input
        .lines()
        .map(str::trim)
        .filter(|l| l.to_ascii_lowercase().starts_with("otpauth://"))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_text_skips_comments_and_bad_lines() {
        let text = "# comment\n\notpauth://totp/A:b?secret=JBSWY3DPEHPK3PXP\nbadline\n";
        let r = parse_text(text, true);
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.bad_lines.len(), 1);
        assert_eq!(r.bad_lines[0].0, 4);
    }

    #[test]
    fn normalize_links_trims_and_skips_blanks() {
        let s = "# note\n\n otpauth://totp/X:Y?secret=JBSWY3DPEHPK3PXP \n\n";
        let links = normalize_links(s);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0], "otpauth://totp/X:Y?secret=JBSWY3DPEHPK3PXP");
    }
}
