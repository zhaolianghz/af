use super::ast::{ALLOWED_FILES, MAX_PACKAGE_TOTAL_BYTES, MAX_SINGLE_FILE_BYTES, RawSkillPackage};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// Safely unpacks a `.skill` ZIP archive into memory, enforcing Gate 1 & Gate 4 path,
/// symlink, whitelist, and uncompressed size constraints before parsing contents.
pub fn import_skill_zip(bytes: &[u8]) -> Result<RawSkillPackage> {
    ensure!(bytes.len() <= MAX_PACKAGE_TOTAL_BYTES * 2, "压缩包体积过大");
    let mut archive = ZipArchive::new(Cursor::new(bytes)).context("无效的 .skill ZIP 压缩包")?;
    ensure!(archive.len() <= 32, "压缩包内文件条目过多");

    let mut raw_entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total_bytes: usize = 0;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        if file.is_dir() {
            continue;
        }
        if let Some(mode) = file.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            bail!("门禁 1 拦截: 压缩包禁止包含符号链接");
        }
        let raw_name = file
            .name()
            .context("门禁 1 拦截: 无效的文件名编码")?
            .replace('\\', "/");
        ensure!(
            !raw_name.contains("..") && !raw_name.starts_with('/'),
            "门禁 1 拦截: 检测到非法路径穿越 `{raw_name}`"
        );
        let parts: Vec<&str> = raw_name.split('/').filter(|p| !p.is_empty()).collect();
        ensure!(
            parts.len() <= 2,
            "门禁 1 拦截: `.skill` 包只允许根目录或单层文件夹，发现 `{raw_name}`"
        );
        let declared = file.size() as usize;
        ensure!(
            declared <= MAX_SINGLE_FILE_BYTES,
            "门禁 4 拦截: 单文件 `{raw_name}` 超过 256 KB 上限"
        );

        let mut buf = Vec::with_capacity(declared.min(MAX_SINGLE_FILE_BYTES));
        let mut limited = (&mut file).take((MAX_SINGLE_FILE_BYTES + 1) as u64);
        limited.read_to_end(&mut buf)?;
        ensure!(
            buf.len() <= MAX_SINGLE_FILE_BYTES,
            "门禁 4 拦截: 文件 `{raw_name}` 实际解压体积超过 256 KB 上限"
        );
        total_bytes += buf.len();
        ensure!(
            total_bytes <= MAX_PACKAGE_TOTAL_BYTES,
            "门禁 4 拦截: Skill 总包解压体积超过 1 MB 上限"
        );
        raw_entries.push((raw_name, buf));
    }

    // If all entries share a single top-level directory prefix, strip that prefix cleanly.
    let prefix = {
        let first_dirs: Vec<Option<&str>> = raw_entries
            .iter()
            .map(|(n, _)| {
                let mut split = n.split('/');
                let a = split.next();
                let b = split.next();
                b.map(|_| a.unwrap_or_default())
            })
            .collect();
        if let Some(Some(first)) = first_dirs.first()
            && first_dirs.iter().all(|d| d == &Some(*first))
        {
            Some(format!("{first}/"))
        } else {
            None
        }
    };

    let mut files = BTreeMap::new();
    let mut file_entries = Vec::new();
    for (name, bytes) in raw_entries {
        let normalized = match &prefix {
            Some(p) => name.strip_prefix(p).unwrap_or(&name).to_string(),
            None => name,
        };
        if normalized.starts_with('.') || normalized.contains('/') {
            bail!("门禁 1 拦截: 不允许的嵌套文件 `{normalized}`");
        }
        let lower = normalized.to_ascii_lowercase();
        ensure!(
            !lower.ends_with(".py")
                && !lower.ends_with(".sh")
                && !lower.ends_with(".js")
                && !lower.ends_with(".ts")
                && !lower.ends_with(".wasm"),
            "门禁 1 拦截: 禁止包含脚本文件 `{normalized}`"
        );
        ensure!(
            ALLOWED_FILES.contains(&normalized.as_str()),
            "门禁 1 拦截: 白名单之外的文件 `{normalized}`"
        );
        let text = String::from_utf8(bytes)
            .with_context(|| format!("文件 `{normalized}` 须为 UTF-8 文本"))?;
        file_entries.push((normalized.clone(), text.len()));
        files.insert(normalized, text);
    }

    let skill_md = files.remove("SKILL.md").context("缺少必填文件 SKILL.md")?;
    let rule_dsl_json = files
        .remove("rule.dsl.json")
        .context("缺少必填文件 rule.dsl.json")?;
    let params_schema_json = files
        .remove("params.schema.json")
        .context("缺少必填文件 params.schema.json")?;
    let benchmark_json = files.remove("benchmark.json");

    Ok(RawSkillPackage {
        skill_md,
        rule_dsl_json,
        params_schema_json,
        benchmark_json,
        file_entries,
    })
}

/// Packs a validated Skill package into a `.skill` ZIP archive under `<slug>/`.
pub fn export_skill_zip(slug: &str, pkg: &RawSkillPackage) -> Result<Vec<u8>> {
    let clean_slug = slug.split('/').next_back().unwrap_or("skill").replace(
        |c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_',
        "-",
    );
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let entries = [
        ("SKILL.md", Some(pkg.skill_md.as_str())),
        ("rule.dsl.json", Some(pkg.rule_dsl_json.as_str())),
        ("params.schema.json", Some(pkg.params_schema_json.as_str())),
        ("benchmark.json", pkg.benchmark_json.as_deref()),
    ];

    for (filename, content_opt) in entries {
        if let Some(content) = content_opt {
            zip.start_file(format!("{clean_slug}/{filename}"), options)?;
            zip.write_all(content.as_bytes())?;
        }
    }

    let inner = zip.finish()?;
    Ok(inner.into_inner())
}
