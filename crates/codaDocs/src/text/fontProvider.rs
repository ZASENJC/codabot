//! 跨平台系统字体发现、索引持久化缓存与度量等价回退链。
//!
//! 遵循 `docs/codaDocsCoreDesign.md` §8.2：
//! - Windows：`%WINDIR%\Fonts`、`%LOCALAPPDATA%\Microsoft\Windows\Fonts`
//! - macOS：`/System/Library/Fonts`、`/Library/Fonts`、`~/Library/Fonts`
//! - Linux：`/usr/share/fonts`、`/usr/local/share/fonts`、`$XDG_DATA_HOME/fonts`、`~/.local/share/fonts`、`~/.fonts`、`$XDG_DATA_DIRS/*/fonts` 与 `/run/current-system/sw/share/X11/fonts`（不链接 fontconfig）
//! - 索引持久化到缓存文件，按顶级与一级子目录 `mtime` 及条目数增量失效，原子写回；
//! - 回退链：文档内嵌字体 → 精确家族匹配 → 度量等价别名与 CJK 别名表 → 按 Unicode 脚本选系统字体（全链路校验 cmap 字形覆盖）。


#[cfg(target_os = "linux")]
mod imp {
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use skrifa::{FontRef, MetadataProvider};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

/// 字体斜体风格。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontStyleKind {
    #[default]
    Normal,
    Italic,
    Oblique,
}

/// 字体匹配描述符。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontDescriptor {
    pub family: String,
    pub weight: u16,
    pub style: FontStyleKind,
    pub sampleChar: Option<char>,
}

impl Default for FontDescriptor {
    fn default() -> Self {
        Self {
            family: String::new(),
            weight: 400,
            style: FontStyleKind::Normal,
            sampleChar: None,
        }
    }
}

/// PDF 预定义 CJK CMap 字符集分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CidCollection {
    AdobeGb1,
    AdobeCns1,
    AdobeJapan1,
    AdobeKorea1,
}

/// 加载到内存中的字体字节句柄（支持 `.ttc`/`.otc` 集合内序号）。
#[derive(Debug, Clone)]
pub struct FontDataRef {
    pub fontId: u64,
    pub family: String,
    pub data: Arc<Vec<u8>>,
    pub faceIndex: u32,
    pub weight: u16,
    pub style: FontStyleKind,
}

/// 磁盘索引中的单条字体摘要（只保存元数据，不缓存字形像素或字体正文字节）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedFontEntry {
    pub path: String,
    pub faceIndex: u32,
    pub families: Vec<String>,
    pub postScriptName: String,
    pub weight: u16,
    pub style: FontStyleKind,
    pub monospaced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskFontIndexCache {
    version: u32,
    dirFingerprints: Vec<(String, u64, u64)>,
    entries: Vec<CachedFontEntry>,
}

const fontIndexCacheVersion: u32 = 2;
/// 单字体文件上限（160 MiB）：兼容 Linux 下大型 CJK 字体集合（如 NotoSerifCJK-VF.ttc ~55 MiB、完整 NotoSansCJK.ttc ~120 MiB）。
const maxSingleFontFileBytes: usize = 160 * 1024 * 1024;
/// 进程内已加载字体字节总缓存上限（192 MiB）：确保至少可常驻 1 份大型 CJK `.ttc` 且严格控制在 512 MiB worker 堆预算内。
const maxCachedFontFilesBytes: usize = 192 * 1024 * 1024;

static fontCacheTmpSeq: AtomicU64 = AtomicU64::new(0);

/// 字体提供者抽象（隔离底层扫描与平台差异，便于移动端后续替换实现）。
pub trait FontProvider: Send + Sync {
    /// 注册文档内嵌字体（优先级最高，仅在当前提供者实例生命周期有效）。
    fn registerEmbeddedFont(&self, family: &str, data: Arc<Vec<u8>>, faceIndex: u32) -> u64;

    /// 按完整回退链解析字体（内嵌 → 精确 → 度量等价别名 → Unicode 脚本兜底）。
    fn resolveFont(&self, desc: &FontDescriptor) -> Option<FontDataRef>;

    /// 按 PDF 预定义 CJK CMap 字符集解析对应系统 CJK 字体。
    fn resolveCidFallback(&self, collection: CidCollection, weight: u16) -> Option<FontDataRef>;

    /// 返回当前已索引的系统字体数量。
    fn systemFontCount(&self) -> usize;
}

struct EmbeddedFace {
    fontId: u64,
    familyLower: String,
    family: String,
    data: Arc<Vec<u8>>,
    faceIndex: u32,
}

struct LoadedFileCache {
    entries: HashMap<PathBuf, Arc<Vec<u8>>>,
    order: Vec<PathBuf>,
    totalBytes: usize,
}

impl LoadedFileCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            totalBytes: 0,
        }
    }

    fn evictUntilBudget(&mut self, incomingBytes: usize) {
        while self.totalBytes.saturating_add(incomingBytes) > maxCachedFontFilesBytes
            && !self.order.is_empty()
        {
            let oldest = self.order.remove(0);
            if let Some(removed) = self.entries.remove(&oldest) {
                self.totalBytes = self.totalBytes.saturating_sub(removed.len());
            }
        }
    }

    fn getOrLoad(&mut self, path: &Path) -> Option<Arc<Vec<u8>>> {
        if let Some(existing) = self.entries.get(path) {
            let cloned = Arc::clone(existing);
            if let Some(pos) = self.order.iter().position(|p| p == path) {
                let item = self.order.remove(pos);
                self.order.push(item);
            }
            return Some(cloned);
        }
        // 读取大字体文件前先按元数据校验上限并提前淘汰旧缓存，防止峰值突破 512 MiB worker 堆上限
        let metaLen = fs::metadata(path).ok()?.len();
        if metaLen == 0 || metaLen > maxSingleFontFileBytes as u64 {
            return None;
        }
        self.evictUntilBudget(metaLen as usize);

        let bytes = fs::read(path).ok()?;
        let len = bytes.len();
        if len == 0 || len > maxSingleFontFileBytes {
            return None;
        }
        self.evictUntilBudget(len);

        let arc = Arc::new(bytes);
        self.entries.insert(path.to_path_buf(), Arc::clone(&arc));
        self.order.push(path.to_path_buf());
        self.totalBytes = self.totalBytes.saturating_add(len);
        Some(arc)
    }
}

/// 桌面三端纯 Rust 系统字体提供者（基于 `fontdb` 仅启用 `fs` 扫描，不链接 fontconfig）。
pub struct SystemFontProvider {
    entries: Vec<CachedFontEntry>,
    familyIndex: HashMap<String, Vec<usize>>,
    postScriptIndex: HashMap<String, usize>,
    embedded: Mutex<Vec<EmbeddedFace>>,
    nextFontId: Mutex<u64>,
    fileCache: Mutex<LoadedFileCache>,
}

impl SystemFontProvider {
    /// 扫描当前平台系统字体目录；若提供 `cachePath` 且所有目录 `mtime` 未变，直接复用磁盘索引。
    pub fn new(cachePath: Option<&Path>) -> Self {
        let dirs = platformFontDirs();
        let entries = loadOrScanFontEntries(&dirs, cachePath);
        Self::fromEntries(entries)
    }

    /// 仅从指定目录构建字体提供者（便于隔离环境验证）。
    pub fn fromDirs(dirs: &[PathBuf], cachePath: Option<&Path>) -> Self {
        let entries = loadOrScanFontEntries(dirs, cachePath);
        Self::fromEntries(entries)
    }

    fn fromEntries(entries: Vec<CachedFontEntry>) -> Self {
        let mut familyIndex: HashMap<String, Vec<usize>> = HashMap::new();
        let mut postScriptIndex: HashMap<String, usize> = HashMap::new();
        for (idx, entry) in entries.iter().enumerate() {
            for fam in &entry.families {
                let key = normalizeFamilyKey(fam);
                if !key.is_empty() {
                    familyIndex.entry(key).or_default().push(idx);
                }
            }
            let psKey = normalizeFamilyKey(&entry.postScriptName);
            if !psKey.is_empty() {
                postScriptIndex.entry(psKey).or_insert(idx);
            }
        }
        Self {
            entries,
            familyIndex,
            postScriptIndex,
            embedded: Mutex::new(Vec::new()),
            nextFontId: Mutex::new(100_000),
            fileCache: Mutex::new(LoadedFileCache::new()),
        }
    }

    /// 返回当前系统中缺失的推荐度量等价字体提示（用于前端按需下载提示）。
    pub fn missingMetricEquivalentHints(&self) -> Vec<&'static str> {
        let mut hints = Vec::new();
        if self.findByFamilyKey("calibri", 400, FontStyleKind::Normal).is_none()
            && self.findByFamilyKey("carlito", 400, FontStyleKind::Normal).is_none()
        {
            hints.push("Carlito (Calibri metric equivalent, OFL-1.1)");
        }
        if self.findByFamilyKey("cambria", 400, FontStyleKind::Normal).is_none()
            && self.findByFamilyKey("caladea", 400, FontStyleKind::Normal).is_none()
        {
            hints.push("Caladea (Cambria metric equivalent, OFL-1.1)");
        }
        if self
            .resolveCidFallback(CidCollection::AdobeGb1, 400)
            .is_none()
        {
            hints.push("Noto Sans CJK SC (OFL-1.1)");
        }
        hints
    }

    fn findByFamilyKey(
        &self,
        key: &str,
        targetWeight: u16,
        targetStyle: FontStyleKind,
    ) -> Option<usize> {
        let norm = normalizeFamilyKey(key);
        if norm.is_empty() {
            return None;
        }
        if let Some(candidates) = self.familyIndex.get(&norm) {
            return pickBestFace(&self.entries, candidates, targetWeight, targetStyle);
        }
        if let Some(&idx) = self.postScriptIndex.get(&norm) {
            return Some(idx);
        }
        None
    }

    fn loadEntry(&self, idx: usize) -> Option<FontDataRef> {
        let entry = self.entries.get(idx)?;
        let path = Path::new(&entry.path);
        let data = self.fileCache.lock().getOrLoad(path)?;
        let family = entry
            .families
            .first()
            .cloned()
            .unwrap_or_else(|| entry.postScriptName.clone());
        Some(FontDataRef {
            fontId: (idx as u64) + 1,
            family,
            data,
            faceIndex: entry.faceIndex,
            weight: entry.weight,
            style: entry.style,
        })
    }

    fn resolveByAliasList(
        &self,
        aliases: &[&str],
        weight: u16,
        style: FontStyleKind,
        requiredChar: Option<char>,
        firstFallback: &mut Option<FontDataRef>,
    ) -> Option<FontDataRef> {
        for &alias in aliases {
            if let Some(idx) = self.findByFamilyKey(alias, weight, style)
                && let Some(loaded) = self.loadEntry(idx)
            {
                if requiredChar.is_none_or(|ch| fontSupportsChar(&loaded, ch)) {
                    return Some(loaded);
                }
                if firstFallback.is_none() {
                    *firstFallback = Some(loaded);
                }
            }
        }
        None
    }
}

impl FontProvider for SystemFontProvider {
    fn registerEmbeddedFont(&self, family: &str, data: Arc<Vec<u8>>, faceIndex: u32) -> u64 {
        let mut next = self.nextFontId.lock();
        let fontId = *next;
        *next = next.saturating_add(1);
        drop(next);

        self.embedded.lock().push(EmbeddedFace {
            fontId,
            familyLower: normalizeFamilyKey(family),
            family: family.to_owned(),
            data,
            faceIndex,
        });
        fontId
    }

    fn resolveFont(&self, desc: &FontDescriptor) -> Option<FontDataRef> {
        let targetKey = normalizeFamilyKey(&desc.family);
        let checkChar = desc.sampleChar.filter(|&c| shouldVerifySampleChar(c));
        let mut firstFallback: Option<FontDataRef> = None;

        // 1. 文档内嵌字体优先（若提供样例字符，校验 cmap 覆盖）
        if !targetKey.is_empty() {
            let embedded = self.embedded.lock();
            if let Some(face) = embedded.iter().find(|f| f.familyLower == targetKey) {
                let candidate = FontDataRef {
                    fontId: face.fontId,
                    family: face.family.clone(),
                    data: Arc::clone(&face.data),
                    faceIndex: face.faceIndex,
                    weight: desc.weight,
                    style: desc.style,
                };
                if checkChar.is_none_or(|ch| fontSupportsChar(&candidate, ch)) {
                    return Some(candidate);
                }
                firstFallback = Some(candidate);
            }
        }

        // 2. 精确家族 / PostScript 名匹配（需满足样例字符 cmap 覆盖，避免纯拉丁字体截断中文渲染）
        if !targetKey.is_empty()
            && let Some(idx) = self.findByFamilyKey(&targetKey, desc.weight, desc.style)
            && let Some(loaded) = self.loadEntry(idx)
        {
            if checkChar.is_none_or(|ch| fontSupportsChar(&loaded, ch)) {
                return Some(loaded);
            }
            if firstFallback.is_none() {
                firstFallback = Some(loaded);
            }
        }

        // 3. 度量等价与 CJK 别名表（同样校验 cmap 覆盖，如 Carlito/Liberation Sans 缺汉字时自动继续回退）
        if !targetKey.is_empty() {
            let aliases = resolveMetricAliases(&targetKey);
            if !aliases.is_empty()
                && let Some(loaded) = self.resolveByAliasList(
                    aliases,
                    desc.weight,
                    desc.style,
                    checkChar,
                    &mut firstFallback,
                )
            {
                return Some(loaded);
            }
        }

        // 4. 按 Unicode 脚本选择系统字体
        if let Some(ch) = checkChar {
            let scriptAliases = scriptFallbackFamilies(ch);
            if let Some(loaded) = self.resolveByAliasList(
                scriptAliases,
                desc.weight,
                desc.style,
                checkChar,
                &mut firstFallback,
            ) {
                return Some(loaded);
            }
        }

        // 5. 通用无衬线兜底：CJK 字符或未指定样例字符时 CJK 字体优先于纯拉丁字体
        const genericCjkFirst: &[&str] = &[
            "PingFang SC",
            "Microsoft YaHei",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "Noto Serif CJK SC",
            "Source Han Serif CN",
            "Source Han Serif SC",
            "Noto Sans Mono CJK SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "Helvetica Neue",
            "Segoe UI",
            "Liberation Sans",
            "DejaVu Sans",
            "Noto Sans",
            "Arial",
        ];
        const genericLatinFirst: &[&str] = &[
            "PingFang SC",
            "Helvetica Neue",
            "Segoe UI",
            "Microsoft YaHei",
            "Liberation Sans",
            "DejaVu Sans",
            "Noto Sans",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "Arial",
        ];
        let generic = if checkChar.is_none() || checkChar.is_some_and(isCjkChar) {
            genericCjkFirst
        } else {
            genericLatinFirst
        };
        if let Some(loaded) = self.resolveByAliasList(
            generic,
            desc.weight,
            desc.style,
            checkChar,
            &mut firstFallback,
        ) {
            return Some(loaded);
        }

        // 6. 所有候选均未覆盖该稀有字符时退回首个已匹配的合理字体，最后任取首个可读系统字体
        if let Some(fallback) = firstFallback {
            return Some(fallback);
        }
        if checkChar.is_some() {
            let mut unused = None;
            if let Some(loaded) =
                self.resolveByAliasList(generic, desc.weight, desc.style, None, &mut unused)
            {
                return Some(loaded);
            }
        }
        for idx in 0..self.entries.len().min(16) {
            if let Some(loaded) = self.loadEntry(idx) {
                return Some(loaded);
            }
        }
        None
    }

    fn resolveCidFallback(&self, collection: CidCollection, weight: u16) -> Option<FontDataRef> {
        let (candidates, sampleChar): (&[&str], char) = match collection {
            CidCollection::AdobeGb1 => (
                &[
                    "PingFang SC",
                    "Songti SC",
                    "STSong",
                    "Hiragino Sans GB",
                    "Microsoft YaHei",
                    "SimSun",
                    "Noto Sans CJK SC",
                    "Source Han Sans CN",
                    "Source Han Sans SC",
                    "Noto Serif CJK SC",
                    "Source Han Serif CN",
                    "Source Han Serif SC",
                    "Noto Sans Mono CJK SC",
                    "WenQuanYi Zen Hei",
                    "WenQuanYi Micro Hei",
                    "Droid Sans Fallback",
                    "Arial Unicode MS",
                ],
                '中',
            ),
            CidCollection::AdobeCns1 => (
                &[
                    "PingFang TC",
                    "Songti TC",
                    "Microsoft JhengHei",
                    "PMingLiU",
                    "Noto Sans CJK TC",
                    "Noto Serif CJK TC",
                    "Source Han Sans TC",
                    "Source Han Sans TW",
                    "Source Han Serif TC",
                    "Noto Sans CJK HK",
                    "PingFang SC",
                    "Noto Sans CJK SC",
                    "Source Han Sans CN",
                    "Source Han Sans SC",
                    "Noto Serif CJK SC",
                    "Source Han Serif CN",
                    "WenQuanYi Zen Hei",
                    "WenQuanYi Micro Hei",
                    "Droid Sans Fallback",
                    "Arial Unicode MS",
                ],
                '繁',
            ),
            CidCollection::AdobeJapan1 => (
                &[
                    "Hiragino Sans",
                    "Hiragino Kaku Gothic ProN",
                    "Yu Gothic",
                    "MS Gothic",
                    "Noto Sans CJK JP",
                    "Noto Serif CJK JP",
                    "Source Han Sans JP",
                    "Source Han Serif JP",
                    "IPAGothic",
                    "PingFang SC",
                    "Noto Sans CJK SC",
                    "Source Han Sans CN",
                    "Source Han Sans SC",
                    "WenQuanYi Zen Hei",
                    "WenQuanYi Micro Hei",
                    "Droid Sans Fallback",
                    "Arial Unicode MS",
                ],
                'あ',
            ),
            CidCollection::AdobeKorea1 => (
                &[
                    "Apple SD Gothic Neo",
                    "Malgun Gothic",
                    "Batang",
                    "Noto Sans CJK KR",
                    "Noto Serif CJK KR",
                    "Source Han Sans K",
                    "Source Han Sans KR",
                    "UnDotum",
                    "PingFang SC",
                    "Noto Sans CJK SC",
                    "Source Han Sans CN",
                    "WenQuanYi Zen Hei",
                    "WenQuanYi Micro Hei",
                    "Droid Sans Fallback",
                    "Arial Unicode MS",
                ],
                '한',
            ),
        };
        let mut fallback = None;
        self.resolveByAliasList(
            candidates,
            weight,
            FontStyleKind::Normal,
            Some(sampleChar),
            &mut fallback,
        )
        .or(fallback)
    }

    fn systemFontCount(&self) -> usize {
        self.entries.len()
    }
}

/// 空白与控制字符不做 cmap 覆盖过滤，避免空格等字符干扰字体选择。
pub(crate) fn shouldVerifySampleChar(ch: char) -> bool {
    !ch.is_whitespace() && !ch.is_control()
}

/// 校验字体 cmap 表是否包含指定字符的非 `.notdef` 字形。
pub(crate) fn fontSupportsChar(font: &FontDataRef, ch: char) -> bool {
    if !shouldVerifySampleChar(ch) {
        return true;
    }
    let Ok(fontRef) = FontRef::from_index(&font.data, font.faceIndex) else {
        return false;
    };
    fontRef
        .charmap()
        .map(ch)
        .is_some_and(|gid| gid.to_u32() != 0)
}

/// 快速检查字体是否覆盖整段文本的全部可见字符（单次解析 `FontRef`）。
pub(crate) fn fontSupportsAllChars(font: &FontDataRef, text: &str) -> bool {
    let Ok(fontRef) = FontRef::from_index(&font.data, font.faceIndex) else {
        return false;
    };
    let charmap = fontRef.charmap();
    text.chars().all(|ch| {
        !shouldVerifySampleChar(ch) || charmap.map(ch).is_some_and(|gid| gid.to_u32() != 0)
    })
}

fn isCjkChar(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x11FF
            | 0x2E80..=0x2FDF
            | 0x3000..=0x31FF
            | 0x3200..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x3FFFF
    )
}

fn normalizeFamilyKey(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !ch.is_ascii() && !ch.is_whitespace() {
            out.push(ch);
        }
    }
    out
}

fn pickBestFace(
    entries: &[CachedFontEntry],
    candidates: &[usize],
    targetWeight: u16,
    targetStyle: FontStyleKind,
) -> Option<usize> {
    candidates.iter().copied().min_by_key(|&idx| {
        let entry = &entries[idx];
        let stylePenalty: u32 = if entry.style == targetStyle {
            0
        } else if (entry.style == FontStyleKind::Italic && targetStyle == FontStyleKind::Oblique)
            || (entry.style == FontStyleKind::Oblique && targetStyle == FontStyleKind::Italic)
        {
            20
        } else {
            200
        };
        let weightDiff = (entry.weight as i32 - targetWeight as i32).unsigned_abs();
        stylePenalty * 1000 + weightDiff
    })
}

fn resolveMetricAliases(normKey: &str) -> &'static [&'static str] {
    let direct = metricEquivalentAliases(normKey);
    if !direct.is_empty() {
        return direct;
    }
    // 剥离 PDF/PostScript 常见字重与形态后缀（如 STSong-Light、ArialMT、TimesNewRomanPSMT）
    const suffixes: &[&str] = &[
        "bolditalic",
        "boldoblique",
        "semibold",
        "demibold",
        "extrabold",
        "extralight",
        "ultralight",
        "regular",
        "oblique",
        "italic",
        "medium",
        "light",
        "heavy",
        "black",
        "bold",
        "thin",
        "roman",
        "psmt",
        "std",
        "pro",
        "mt",
        "ps",
    ];
    let mut cur = normKey;
    for _ in 0..3 {
        let mut stripped = None;
        for &suf in suffixes {
            if let Some(rest) = cur.strip_suffix(suf)
                && rest.len() >= 2
            {
                stripped = Some(rest);
                break;
            }
        }
        let Some(next) = stripped else {
            break;
        };
        let found = metricEquivalentAliases(next);
        if !found.is_empty() {
            return found;
        }
        cur = next;
    }
    &[]
}

fn metricEquivalentAliases(normKey: &str) -> &'static [&'static str] {
    match normKey {
        "calibri" | "carlito" => &[
            "Carlito",
            "Calibri",
            "Liberation Sans",
            "Helvetica Neue",
            "PingFang SC",
            "Arial",
            "DejaVu Sans",
        ],
        "cambria" | "caladea" => &[
            "Caladea",
            "Cambria",
            "Liberation Serif",
            "Georgia",
            "Times New Roman",
            "DejaVu Serif",
        ],
        "arial" | "helvetica" | "helveticaneue" | "liberationsans" | "sansserif" | "sans" => &[
            "Liberation Sans",
            "Helvetica Neue",
            "Helvetica",
            "Arial",
            "Noto Sans",
            "DejaVu Sans",
            "PingFang SC",
        ],
        "timesnewroman" | "times" | "liberationserif" | "serif" => &[
            "Liberation Serif",
            "Times New Roman",
            "Times",
            "Songti SC",
            "Noto Serif",
            "DejaVu Serif",
        ],
        "couriernew" | "courier" | "consolas" | "liberationmono" | "monospace" | "mono" => &[
            "Liberation Mono",
            "Courier New",
            "Menlo",
            "Consolas",
            "DejaVu Sans Mono",
            "Courier",
            "Noto Sans Mono CJK SC",
            "WenQuanYi Zen Hei Mono",
            "WenQuanYi Micro Hei Mono",
        ],
        "宋体" | "simsun" | "nsimsun" | "stsong" | "songtisc" | "stsongti" | "notoserifcjksc"
        | "sourcehanserifcn" | "sourcehanserifsc" | "思源宋体" | "思源宋体cn" => &[
            "SimSun",
            "Songti SC",
            "STSong",
            "Noto Serif CJK SC",
            "Source Han Serif CN",
            "Source Han Serif SC",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "PingFang SC",
        ],
        "黑体" | "simhei" | "heitisc" | "stheiti" | "dengxian" | "等线" | "notosanscjksc"
        | "sourcehansanscn" | "sourcehansanssc" | "思源黑体" | "思源黑体cn" => &[
            "SimHei",
            "Heiti SC",
            "STHeiti",
            "PingFang SC",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "Noto Sans Mono CJK SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
        ],
        "微软雅黑" | "microsoftyahei" | "msyh" | "pingfangsc" => &[
            "Microsoft YaHei",
            "PingFang SC",
            "Hiragino Sans GB",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
        ],
        "楷体" | "kaiti" | "stkaiti" | "kaitisc" | "kaiti_gb2312" | "kaitigb2312" => &[
            "KaiTi",
            "Kaiti SC",
            "STKaiti",
            "AR PL UKai CN",
            "Songti SC",
            "Noto Serif CJK SC",
            "Source Han Serif CN",
            "Source Han Serif SC",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "PingFang SC",
        ],
        "仿宋" | "fangsong" | "stfangsong" | "fangsong_gb2312" | "fangsonggb2312" => &[
            "FangSong",
            "STFangsong",
            "Songti SC",
            "Noto Serif CJK SC",
            "Source Han Serif CN",
            "Source Han Serif SC",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "PingFang SC",
        ],
        _ => &[],
    }
}

fn scriptFallbackFamilies(ch: char) -> &'static [&'static str] {
    let cp = ch as u32;
    if (0x3040..=0x30FF).contains(&cp) || (0x31F0..=0x31FF).contains(&cp) {
        return &[
            "Hiragino Sans",
            "Yu Gothic",
            "Noto Sans CJK JP",
            "Noto Serif CJK JP",
            "Source Han Sans JP",
            "Source Han Serif JP",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "Noto Serif CJK SC",
            "Source Han Serif CN",
            "Source Han Serif SC",
            "Noto Sans Mono CJK SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "PingFang SC",
        ];
    }
    if (0xAC00..=0xD7AF).contains(&cp)
        || (0x1100..=0x11FF).contains(&cp)
        || (0x3130..=0x318F).contains(&cp)
    {
        return &[
            "Apple SD Gothic Neo",
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "Noto Serif CJK KR",
            "Source Han Sans K",
            "Source Han Sans KR",
            "UnDotum",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "Noto Serif CJK SC",
            "Source Han Serif CN",
            "Source Han Serif SC",
            "Noto Sans Mono CJK SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "PingFang SC",
        ];
    }
    if isCjkChar(ch) {
        return &[
            "PingFang SC",
            "Hiragino Sans GB",
            "Microsoft YaHei",
            "Songti SC",
            "SimSun",
            "Noto Sans CJK SC",
            "Source Han Sans CN",
            "Source Han Sans SC",
            "Noto Serif CJK SC",
            "Source Han Serif CN",
            "Source Han Serif SC",
            "Noto Sans Mono CJK SC",
            "WenQuanYi Zen Hei",
            "WenQuanYi Micro Hei",
            "Droid Sans Fallback",
            "Arial Unicode MS",
        ];
    }
    if (0x0600..=0x06FF).contains(&cp) || (0x0750..=0x077F).contains(&cp) {
        return &["Geeza Pro", "Segoe UI", "Noto Naskh Arabic", "DejaVu Sans"];
    }
    if (0x0590..=0x05FF).contains(&cp) {
        return &["Arial Hebrew", "Segoe UI", "Noto Sans Hebrew", "DejaVu Sans"];
    }
    &[
        "Helvetica Neue",
        "Segoe UI",
        "Liberation Sans",
        "DejaVu Sans",
        "Noto Sans",
        "Arial",
    ]
}

/// 返回当前平台的系统字体目录清单（Linux 不链接 fontconfig）。
pub fn platformFontDirs() -> Vec<PathBuf> {
    let mut dirs = Vec::<PathBuf>::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(winDir) = std::env::var_os("WINDIR") {
            dirs.push(PathBuf::from(winDir).join("Fonts"));
        } else {
            dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        }
        if let Some(localAppData) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(localAppData)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        let mut pushUnique = |dir: PathBuf| {
            if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        };
        pushUnique(PathBuf::from("/usr/share/fonts"));
        pushUnique(PathBuf::from("/usr/local/share/fonts"));
        if let Some(xdgDataHome) = std::env::var_os("XDG_DATA_HOME") {
            let p = PathBuf::from(xdgDataHome);
            if p.is_absolute() {
                pushUnique(p.join("fonts"));
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let homePath = PathBuf::from(home);
            pushUnique(homePath.join(".local").join("share").join("fonts"));
            pushUnique(homePath.join(".fonts"));
        }
        if let Some(xdgDataDirs) = std::env::var_os("XDG_DATA_DIRS") {
            for entry in std::env::split_paths(&xdgDataDirs) {
                if entry.is_absolute() {
                    pushUnique(entry.join("fonts"));
                }
            }
        }
        pushUnique(PathBuf::from("/run/current-system/sw/share/X11/fonts"));
    }
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

fn dirMtimeSecs(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 采集顶级字体目录及一级子目录（如 `/usr/share/fonts/google-noto-*`）的 `mtime` 与条目数指纹，
/// 确保用户新装或更新系统字体包后磁盘索引自动失效重扫。
fn computeDirFingerprint(dirs: &[PathBuf]) -> Vec<(String, u64, u64)> {
    let mut out = Vec::with_capacity(dirs.len() * 4);
    for dir in dirs {
        let topMtime = dirMtimeSecs(dir);
        let mut topCount = 0u64;
        if let Ok(readDir) = fs::read_dir(dir) {
            for entry in readDir.flatten() {
                topCount = topCount.saturating_add(1);
                let childPath = entry.path();
                if childPath.is_dir() {
                    let childMtime = dirMtimeSecs(&childPath);
                    let childCount = fs::read_dir(&childPath)
                        .map(|it| it.count() as u64)
                        .unwrap_or(0);
                    out.push((
                        childPath.to_string_lossy().into_owned(),
                        childMtime,
                        childCount,
                    ));
                }
            }
        }
        out.push((dir.to_string_lossy().into_owned(), topMtime, topCount));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// 使用带进程 PID 与递增/纳秒后缀的唯一临时文件原子落盘字体索引，避免多文档子进程并发写坏缓存。
fn saveFontIndexCache(path: &Path, cache: &DiskFontIndexCache) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(jsonBytes) = serde_json::to_vec(cache) else {
        return;
    };
    let pid = std::process::id();
    let seq = fontCacheTmpSeq.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let baseName = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("fontIndex.json");
    let tmpPath = path.with_file_name(format!("{baseName}.{pid}.{seq}.{nanos}.tmp"));
    if fs::write(&tmpPath, jsonBytes).is_err() || fs::rename(&tmpPath, path).is_err() {
        let _ = fs::remove_file(&tmpPath);
    }
}

fn loadOrScanFontEntries(dirs: &[PathBuf], cachePath: Option<&Path>) -> Vec<CachedFontEntry> {
    let fingerprint = computeDirFingerprint(dirs);
    if let Some(path) = cachePath
        && let Ok(bytes) = fs::read(path)
        && let Ok(cached) = serde_json::from_slice::<DiskFontIndexCache>(&bytes)
        && cached.version == fontIndexCacheVersion
        && cached.dirFingerprints == fingerprint
        && !cached.entries.is_empty()
    {
        return cached.entries;
    }

    let mut db = fontdb::Database::new();
    for dir in dirs {
        db.load_fonts_dir(dir);
    }

    let mut entries = Vec::new();
    for face in db.faces() {
        let pathStr = match &face.source {
            fontdb::Source::File(p) => p.to_string_lossy().into_owned(),
            _ => continue,
        };
        let families: Vec<String> = face.families.iter().map(|(name, _)| name.clone()).collect();
        let style = match face.style {
            fontdb::Style::Normal => FontStyleKind::Normal,
            fontdb::Style::Italic => FontStyleKind::Italic,
            fontdb::Style::Oblique => FontStyleKind::Oblique,
        };
        entries.push(CachedFontEntry {
            path: pathStr,
            faceIndex: face.index,
            families,
            postScriptName: face.post_script_name.clone(),
            weight: face.weight.0,
            style,
            monospaced: face.monospaced,
        });
    }

    if let Some(path) = cachePath {
        let cache = DiskFontIndexCache {
            version: fontIndexCacheVersion,
            dirFingerprints: fingerprint,
            entries: entries.clone(),
        };
        saveFontIndexCache(path, &cache);
    }

    entries
}
}

#[cfg(not(target_os = "linux"))]
mod imp {
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

/// 字体斜体风格。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontStyleKind {
    #[default]
    Normal,
    Italic,
    Oblique,
}

/// 字体匹配描述符。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontDescriptor {
    pub family: String,
    pub weight: u16,
    pub style: FontStyleKind,
    pub sampleChar: Option<char>,
}

impl Default for FontDescriptor {
    fn default() -> Self {
        Self {
            family: String::new(),
            weight: 400,
            style: FontStyleKind::Normal,
            sampleChar: None,
        }
    }
}

/// PDF 预定义 CJK CMap 字符集分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CidCollection {
    AdobeGb1,
    AdobeCns1,
    AdobeJapan1,
    AdobeKorea1,
}

/// 加载到内存中的字体字节句柄（支持 `.ttc`/`.otc` 集合内序号）。
#[derive(Debug, Clone)]
pub struct FontDataRef {
    pub fontId: u64,
    pub family: String,
    pub data: Arc<Vec<u8>>,
    pub faceIndex: u32,
    pub weight: u16,
    pub style: FontStyleKind,
}

/// 磁盘索引中的单条字体摘要（只保存元数据，不缓存字形像素或字体正文字节）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedFontEntry {
    pub path: String,
    pub faceIndex: u32,
    pub families: Vec<String>,
    pub postScriptName: String,
    pub weight: u16,
    pub style: FontStyleKind,
    pub monospaced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskFontIndexCache {
    version: u32,
    dirMtimes: Vec<(String, u64)>,
    entries: Vec<CachedFontEntry>,
}

const fontIndexCacheVersion: u32 = 1;
const maxCachedFontFilesBytes: usize = 48 * 1024 * 1024;

/// 字体提供者抽象（隔离底层扫描与平台差异，便于移动端后续替换实现）。
pub trait FontProvider: Send + Sync {
    /// 注册文档内嵌字体（优先级最高，仅在当前提供者实例生命周期有效）。
    fn registerEmbeddedFont(&self, family: &str, data: Arc<Vec<u8>>, faceIndex: u32) -> u64;

    /// 按完整回退链解析字体（内嵌 → 精确 → 度量等价别名 → Unicode 脚本兜底）。
    fn resolveFont(&self, desc: &FontDescriptor) -> Option<FontDataRef>;

    /// 按 PDF 预定义 CJK CMap 字符集解析对应系统 CJK 字体。
    fn resolveCidFallback(&self, collection: CidCollection, weight: u16) -> Option<FontDataRef>;

    /// 返回当前已索引的系统字体数量。
    fn systemFontCount(&self) -> usize;
}

struct EmbeddedFace {
    fontId: u64,
    familyLower: String,
    family: String,
    data: Arc<Vec<u8>>,
    faceIndex: u32,
}

struct LoadedFileCache {
    entries: HashMap<PathBuf, Arc<Vec<u8>>>,
    order: Vec<PathBuf>,
    totalBytes: usize,
}

impl LoadedFileCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            totalBytes: 0,
        }
    }

    fn getOrLoad(&mut self, path: &Path) -> Option<Arc<Vec<u8>>> {
        if let Some(existing) = self.entries.get(path) {
            return Some(Arc::clone(existing));
        }
        let bytes = fs::read(path).ok()?;
        let len = bytes.len();
        if len == 0 || len > maxCachedFontFilesBytes {
            return None;
        }
        while self.totalBytes + len > maxCachedFontFilesBytes && !self.order.is_empty() {
            let oldest = self.order.remove(0);
            if let Some(removed) = self.entries.remove(&oldest) {
                self.totalBytes = self.totalBytes.saturating_sub(removed.len());
            }
        }
        let arc = Arc::new(bytes);
        self.entries.insert(path.to_path_buf(), Arc::clone(&arc));
        self.order.push(path.to_path_buf());
        self.totalBytes += len;
        Some(arc)
    }
}

/// 桌面三端纯 Rust 系统字体提供者（基于 `fontdb` 仅启用 `fs` 扫描，不链接 fontconfig）。
pub struct SystemFontProvider {
    entries: Vec<CachedFontEntry>,
    familyIndex: HashMap<String, Vec<usize>>,
    postScriptIndex: HashMap<String, usize>,
    embedded: Mutex<Vec<EmbeddedFace>>,
    nextFontId: Mutex<u64>,
    fileCache: Mutex<LoadedFileCache>,
}

impl SystemFontProvider {
    /// 扫描当前平台系统字体目录；若提供 `cachePath` 且所有目录 `mtime` 未变，直接复用磁盘索引。
    pub fn new(cachePath: Option<&Path>) -> Self {
        let dirs = platformFontDirs();
        let entries = loadOrScanFontEntries(&dirs, cachePath);
        Self::fromEntries(entries)
    }

    /// 仅从指定目录构建字体提供者（便于隔离环境验证）。
    pub fn fromDirs(dirs: &[PathBuf], cachePath: Option<&Path>) -> Self {
        let entries = loadOrScanFontEntries(dirs, cachePath);
        Self::fromEntries(entries)
    }

    fn fromEntries(entries: Vec<CachedFontEntry>) -> Self {
        let mut familyIndex: HashMap<String, Vec<usize>> = HashMap::new();
        let mut postScriptIndex: HashMap<String, usize> = HashMap::new();
        for (idx, entry) in entries.iter().enumerate() {
            for fam in &entry.families {
                let key = normalizeFamilyKey(fam);
                if !key.is_empty() {
                    familyIndex.entry(key).or_default().push(idx);
                }
            }
            let psKey = normalizeFamilyKey(&entry.postScriptName);
            if !psKey.is_empty() {
                postScriptIndex.entry(psKey).or_insert(idx);
            }
        }
        Self {
            entries,
            familyIndex,
            postScriptIndex,
            embedded: Mutex::new(Vec::new()),
            nextFontId: Mutex::new(100_000),
            fileCache: Mutex::new(LoadedFileCache::new()),
        }
    }

    /// 返回当前系统中缺失的推荐度量等价字体提示（用于前端按需下载提示）。
    pub fn missingMetricEquivalentHints(&self) -> Vec<&'static str> {
        let mut hints = Vec::new();
        if self.findByFamilyKey("calibri", 400, FontStyleKind::Normal).is_none()
            && self.findByFamilyKey("carlito", 400, FontStyleKind::Normal).is_none()
        {
            hints.push("Carlito (Calibri metric equivalent, OFL-1.1)");
        }
        if self.findByFamilyKey("cambria", 400, FontStyleKind::Normal).is_none()
            && self.findByFamilyKey("caladea", 400, FontStyleKind::Normal).is_none()
        {
            hints.push("Caladea (Cambria metric equivalent, OFL-1.1)");
        }
        if self
            .resolveCidFallback(CidCollection::AdobeGb1, 400)
            .is_none()
        {
            hints.push("Noto Sans CJK SC (OFL-1.1)");
        }
        hints
    }

    fn findByFamilyKey(
        &self,
        key: &str,
        targetWeight: u16,
        targetStyle: FontStyleKind,
    ) -> Option<usize> {
        let norm = normalizeFamilyKey(key);
        if norm.is_empty() {
            return None;
        }
        if let Some(candidates) = self.familyIndex.get(&norm) {
            return pickBestFace(&self.entries, candidates, targetWeight, targetStyle);
        }
        if let Some(&idx) = self.postScriptIndex.get(&norm) {
            return Some(idx);
        }
        None
    }

    fn loadEntry(&self, idx: usize) -> Option<FontDataRef> {
        let entry = self.entries.get(idx)?;
        let path = Path::new(&entry.path);
        let data = self.fileCache.lock().getOrLoad(path)?;
        let family = entry
            .families
            .first()
            .cloned()
            .unwrap_or_else(|| entry.postScriptName.clone());
        Some(FontDataRef {
            fontId: (idx as u64) + 1,
            family,
            data,
            faceIndex: entry.faceIndex,
            weight: entry.weight,
            style: entry.style,
        })
    }

    fn resolveByAliasList(
        &self,
        aliases: &[&str],
        weight: u16,
        style: FontStyleKind,
    ) -> Option<FontDataRef> {
        for &alias in aliases {
            if let Some(idx) = self.findByFamilyKey(alias, weight, style)
                && let Some(loaded) = self.loadEntry(idx)
            {
                return Some(loaded);
            }
        }
        None
    }
}

impl FontProvider for SystemFontProvider {
    fn registerEmbeddedFont(&self, family: &str, data: Arc<Vec<u8>>, faceIndex: u32) -> u64 {
        let mut next = self.nextFontId.lock();
        let fontId = *next;
        *next = next.saturating_add(1);
        drop(next);

        self.embedded.lock().push(EmbeddedFace {
            fontId,
            familyLower: normalizeFamilyKey(family),
            family: family.to_owned(),
            data,
            faceIndex,
        });
        fontId
    }

    fn resolveFont(&self, desc: &FontDescriptor) -> Option<FontDataRef> {
        let targetKey = normalizeFamilyKey(&desc.family);

        // 1. 文档内嵌字体优先
        if !targetKey.is_empty() {
            let embedded = self.embedded.lock();
            if let Some(face) = embedded.iter().find(|f| f.familyLower == targetKey) {
                return Some(FontDataRef {
                    fontId: face.fontId,
                    family: face.family.clone(),
                    data: Arc::clone(&face.data),
                    faceIndex: face.faceIndex,
                    weight: desc.weight,
                    style: desc.style,
                });
            }
        }

        // 2. 精确家族 / PostScript 名匹配
        if !targetKey.is_empty()
            && let Some(idx) = self.findByFamilyKey(&targetKey, desc.weight, desc.style)
            && let Some(loaded) = self.loadEntry(idx)
        {
            return Some(loaded);
        }

        // 3. 度量等价与 CJK 别名表
        if !targetKey.is_empty() {
            let aliases = metricEquivalentAliases(&targetKey);
            if !aliases.is_empty()
                && let Some(loaded) = self.resolveByAliasList(aliases, desc.weight, desc.style)
            {
                return Some(loaded);
            }
        }

        // 4. 按 Unicode 脚本选择系统字体
        if let Some(ch) = desc.sampleChar {
            let scriptAliases = scriptFallbackFamilies(ch);
            if let Some(loaded) = self.resolveByAliasList(scriptAliases, desc.weight, desc.style) {
                return Some(loaded);
            }
        }

        // 5. 通用无衬线兜底
        let generic = [
            "PingFang SC",
            "Helvetica Neue",
            "Segoe UI",
            "Microsoft YaHei",
            "Liberation Sans",
            "DejaVu Sans",
            "Noto Sans CJK SC",
            "Noto Sans",
            "Arial",
        ];
        if let Some(loaded) = self.resolveByAliasList(&generic, desc.weight, desc.style) {
            return Some(loaded);
        }

        // 6. 任取首个可读系统字体
        if !self.entries.is_empty() {
            return self.loadEntry(0);
        }
        None
    }

    fn resolveCidFallback(&self, collection: CidCollection, weight: u16) -> Option<FontDataRef> {
        let candidates: &[&str] = match collection {
            CidCollection::AdobeGb1 => &[
                "PingFang SC",
                "Songti SC",
                "STSong",
                "Hiragino Sans GB",
                "Microsoft YaHei",
                "SimSun",
                "Noto Sans CJK SC",
                "Noto Serif CJK SC",
                "Source Han Sans SC",
                "WenQuanYi Micro Hei",
                "Arial Unicode MS",
            ],
            CidCollection::AdobeCns1 => &[
                "PingFang TC",
                "Songti TC",
                "Microsoft JhengHei",
                "PMingLiU",
                "Noto Sans CJK TC",
                "Noto Serif CJK TC",
                "Source Han Sans TC",
                "PingFang SC",
                "Arial Unicode MS",
            ],
            CidCollection::AdobeJapan1 => &[
                "Hiragino Sans",
                "Hiragino Kaku Gothic ProN",
                "Yu Gothic",
                "MS Gothic",
                "Noto Sans CJK JP",
                "Noto Serif CJK JP",
                "IPAGothic",
                "PingFang SC",
                "Arial Unicode MS",
            ],
            CidCollection::AdobeKorea1 => &[
                "Apple SD Gothic Neo",
                "Malgun Gothic",
                "Batang",
                "Noto Sans CJK KR",
                "UnDotum",
                "PingFang SC",
                "Arial Unicode MS",
            ],
        };
        self.resolveByAliasList(candidates, weight, FontStyleKind::Normal)
    }

    fn systemFontCount(&self) -> usize {
        self.entries.len()
    }
}

fn normalizeFamilyKey(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !ch.is_ascii() && !ch.is_whitespace() {
            out.push(ch);
        }
    }
    out
}

fn pickBestFace(
    entries: &[CachedFontEntry],
    candidates: &[usize],
    targetWeight: u16,
    targetStyle: FontStyleKind,
) -> Option<usize> {
    candidates.iter().copied().min_by_key(|&idx| {
        let entry = &entries[idx];
        let stylePenalty: u32 = if entry.style == targetStyle {
            0
        } else if (entry.style == FontStyleKind::Italic && targetStyle == FontStyleKind::Oblique)
            || (entry.style == FontStyleKind::Oblique && targetStyle == FontStyleKind::Italic)
        {
            20
        } else {
            200
        };
        let weightDiff = (entry.weight as i32 - targetWeight as i32).unsigned_abs();
        stylePenalty * 1000 + weightDiff
    })
}

fn metricEquivalentAliases(normKey: &str) -> &'static [&'static str] {
    match normKey {
        "calibri" | "carlito" => &[
            "Carlito",
            "Calibri",
            "Liberation Sans",
            "Helvetica Neue",
            "PingFang SC",
            "Arial",
            "DejaVu Sans",
        ],
        "cambria" | "caladea" => &[
            "Caladea",
            "Cambria",
            "Liberation Serif",
            "Georgia",
            "Times New Roman",
            "DejaVu Serif",
        ],
        "arial" | "helvetica" | "helveticaneue" | "liberationsans" | "sansserif" | "sans" => &[
            "Liberation Sans",
            "Helvetica Neue",
            "Helvetica",
            "Arial",
            "Noto Sans",
            "DejaVu Sans",
            "PingFang SC",
        ],
        "timesnewroman" | "times" | "liberationserif" | "serif" => &[
            "Liberation Serif",
            "Times New Roman",
            "Times",
            "Songti SC",
            "Noto Serif",
            "DejaVu Serif",
        ],
        "couriernew" | "courier" | "consolas" | "liberationmono" | "monospace" | "mono" => &[
            "Liberation Mono",
            "Courier New",
            "Menlo",
            "Consolas",
            "DejaVu Sans Mono",
            "Courier",
        ],
        "宋体" | "simsun" | "nsimsun" | "stsong" | "songtisc" | "stsongti" => &[
            "SimSun",
            "Songti SC",
            "STSong",
            "Noto Serif CJK SC",
            "Source Han Serif SC",
            "PingFang SC",
        ],
        "黑体" | "simhei" | "heitisc" | "stheiti" => &[
            "SimHei",
            "Heiti SC",
            "STHeiti",
            "PingFang SC",
            "Noto Sans CJK SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
        ],
        "微软雅黑" | "microsoftyahei" | "msyh" | "pingfangsc" => &[
            "Microsoft YaHei",
            "PingFang SC",
            "Hiragino Sans GB",
            "Noto Sans CJK SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
        ],
        "楷体" | "kaiti" | "stkaiti" | "kaitisc" | "kaiti_gb2312" | "kaitigb2312" => &[
            "KaiTi",
            "Kaiti SC",
            "STKaiti",
            "AR PL UKai CN",
            "Songti SC",
            "PingFang SC",
        ],
        "仿宋" | "fangsong" | "stfangsong" | "fangsong_gb2312" | "fangsonggb2312" => &[
            "FangSong",
            "STFangsong",
            "Songti SC",
            "Noto Serif CJK SC",
            "PingFang SC",
        ],
        _ => &[],
    }
}

fn scriptFallbackFamilies(ch: char) -> &'static [&'static str] {
    let cp = ch as u32;
    if (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3000..=0x303F).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
    {
        return &[
            "PingFang SC",
            "Hiragino Sans GB",
            "Microsoft YaHei",
            "Songti SC",
            "SimSun",
            "Noto Sans CJK SC",
            "WenQuanYi Micro Hei",
            "Arial Unicode MS",
        ];
    }
    if (0x3040..=0x30FF).contains(&cp) {
        return &[
            "Hiragino Sans",
            "Yu Gothic",
            "Noto Sans CJK JP",
            "PingFang SC",
        ];
    }
    if (0xAC00..=0xD7AF).contains(&cp) || (0x1100..=0x11FF).contains(&cp) {
        return &[
            "Apple SD Gothic Neo",
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "PingFang SC",
        ];
    }
    if (0x0600..=0x06FF).contains(&cp) || (0x0750..=0x077F).contains(&cp) {
        return &["Geeza Pro", "Segoe UI", "Noto Naskh Arabic", "DejaVu Sans"];
    }
    if (0x0590..=0x05FF).contains(&cp) {
        return &["Arial Hebrew", "Segoe UI", "Noto Sans Hebrew", "DejaVu Sans"];
    }
    &[
        "Helvetica Neue",
        "Segoe UI",
        "Liberation Sans",
        "DejaVu Sans",
        "Arial",
    ]
}

/// 返回当前平台的系统字体目录清单（Linux 不链接 fontconfig）。
pub fn platformFontDirs() -> Vec<PathBuf> {
    let mut dirs = Vec::<PathBuf>::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(winDir) = std::env::var_os("WINDIR") {
            dirs.push(PathBuf::from(winDir).join("Fonts"));
        } else {
            dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        }
        if let Some(localAppData) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(localAppData)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            let homePath = PathBuf::from(home);
            dirs.push(homePath.join(".local/share/fonts"));
            dirs.push(homePath.join(".fonts"));
        }
    }
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

fn dirMtimesSnapshot(dirs: &[PathBuf]) -> Vec<(String, u64)> {
    let mut out = Vec::with_capacity(dirs.len());
    for dir in dirs {
        let mtime = fs::metadata(dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push((dir.to_string_lossy().into_owned(), mtime));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn loadOrScanFontEntries(dirs: &[PathBuf], cachePath: Option<&Path>) -> Vec<CachedFontEntry> {
    let snapshot = dirMtimesSnapshot(dirs);
    if let Some(path) = cachePath
        && let Ok(bytes) = fs::read(path)
        && let Ok(cached) = serde_json::from_slice::<DiskFontIndexCache>(&bytes)
        && cached.version == fontIndexCacheVersion
        && cached.dirMtimes == snapshot
        && !cached.entries.is_empty()
    {
        return cached.entries;
    }

    let mut db = fontdb::Database::new();
    for dir in dirs {
        db.load_fonts_dir(dir);
    }

    let mut entries = Vec::new();
    for face in db.faces() {
        let pathStr = match &face.source {
            fontdb::Source::File(p) => p.to_string_lossy().into_owned(),
            _ => continue,
        };
        let families: Vec<String> = face.families.iter().map(|(name, _)| name.clone()).collect();
        let style = match face.style {
            fontdb::Style::Normal => FontStyleKind::Normal,
            fontdb::Style::Italic => FontStyleKind::Italic,
            fontdb::Style::Oblique => FontStyleKind::Oblique,
        };
        entries.push(CachedFontEntry {
            path: pathStr,
            faceIndex: face.index,
            families,
            postScriptName: face.post_script_name.clone(),
            weight: face.weight.0,
            style,
            monospaced: face.monospaced,
        });
    }

    if let Some(path) = cachePath {
        let cache = DiskFontIndexCache {
            version: fontIndexCacheVersion,
            dirMtimes: snapshot,
            entries: entries.clone(),
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(jsonBytes) = serde_json::to_vec(&cache) {
            let tmpPath = path.with_extension("json.tmp");
            if fs::write(&tmpPath, jsonBytes).is_ok() {
                let _ = fs::rename(&tmpPath, path);
            }
        }
    }

    entries
}
}

pub use imp::{
    CachedFontEntry, CidCollection, FontDataRef, FontDescriptor, FontProvider, FontStyleKind,
    SystemFontProvider, platformFontDirs,
};
#[cfg(target_os = "linux")]
pub(crate) use imp::{fontSupportsAllChars, fontSupportsChar, shouldVerifySampleChar};
