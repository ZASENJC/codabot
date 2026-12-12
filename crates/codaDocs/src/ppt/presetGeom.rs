//! ECMA-376 DrawingML 预设形状与自定义几何求值引擎（`CDT-D4`）。
//!
//! 数据表 `presetShapeDefinitions.dat` 由标准 ECMA-376 Part 1（Fundamentals and Markup Language Reference）
//! 电子附录 `OfficeOpenXML-DrawingMLGeometries.zip`（`presetShapeDefinitions.xml`，版权归 Ecma International 所有，
//! 经 Apache POI 以 Apache License 2.0 公开分发）解析生成，覆盖全部 187 种 DrawingML 预设几何。
//!
//! 职责：
//! - 解析并求值全部 17 种 DrawingML 引导公式（`*/`, `+-`, `+/`, `?:`, `abs`, `at2`, `cat2`, `cos`, `max`,
//!   `min`, `mod`, `pin`, `sat2`, `sin`, `sqrt`, `tan`, `val`）及全部内置形状变量；
//! - 支持预设形状（`<a:prstGeom>`）与自定义几何（`<a:custGeom>`）共用同一路径求值管线；
//! - 同时输出 `kurbo::BezPath`（供 Rust 2D 光栅化与 PDF 导出）与 SVG `d` 字符串（供前端交互式矢量层）。

use crate::{
    error::DocError,
    ooxml::opc::{localName, validateSafeXml},
    ppt::ir::{ComputedSubPath, NormalizedRectBox, PathFillMode, ShapeGeometry},
};
use kurbo::{BezPath, Point};
use quick_xml::{Reader, XmlVersion, events::Event};
use std::{
    collections::{BTreeMap, HashMap},
    f64::consts::PI,
    fmt::Write as _,
    sync::OnceLock,
};

const rawPresetData: &str = include_str!("presetShapeDefinitions.dat");

/// 单个路径求值结果（含 Rust 矢量路径与前端 SVG 路径）。
#[derive(Debug, Clone)]
pub struct EvaluatedSubPath {
    pub bezPath: BezPath,
    pub svgD: String,
    pub fillMode: PathFillMode,
    pub stroke: bool,
}

/// 几何求值完整输出（坐标系 `0..widthPx × 0..heightPx`）。
#[derive(Debug, Clone)]
pub struct EvaluatedGeometry {
    pub paths: Vec<EvaluatedSubPath>,
    pub viewBoxW: f64,
    pub viewBoxH: f64,
    pub textRect: NormalizedRectBox,
}

#[derive(Debug, Clone)]
struct GuideDef {
    name: String,
    fmla: String,
}

#[derive(Debug, Clone)]
enum PathCmdDef {
    MoveTo {
        x: String,
        y: String,
    },
    LnTo {
        x: String,
        y: String,
    },
    QuadBezTo {
        x1: String,
        y1: String,
        x2: String,
        y2: String,
    },
    CubicBezTo {
        x1: String,
        y1: String,
        x2: String,
        y2: String,
        x3: String,
        y3: String,
    },
    ArcTo {
        wR: String,
        hR: String,
        stAng: String,
        swAng: String,
    },
    Close,
}

#[derive(Debug, Clone)]
struct PathDef {
    w: Option<f64>,
    h: Option<f64>,
    fillMode: PathFillMode,
    stroke: bool,
    cmds: Vec<PathCmdDef>,
}

#[derive(Debug, Clone)]
struct GeomDef {
    avLst: Vec<GuideDef>,
    gdLst: Vec<GuideDef>,
    rect: [String; 4],
    paths: Vec<PathDef>,
}

static presetRegistry: OnceLock<HashMap<String, GeomDef>> = OnceLock::new();

fn getPresetRegistry() -> &'static HashMap<String, GeomDef> {
    presetRegistry.get_or_init(parsePresetDataTable)
}

/// 返回内置 ECMA-376 预设形状总数（应为 187）。
pub fn presetShapeCount() -> usize {
    getPresetRegistry().len()
}

/// 列出所有受支持的预设形状名称（按字典序）。
pub fn listPresetShapeNames() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = getPresetRegistry().keys().map(String::as_str).collect();
    names.sort_unstable();
    names
}

/// 检查指定名称是否为标准 ECMA-376 预设形状。
pub fn hasPresetShape(name: &str) -> bool {
    getPresetRegistry().contains_key(name)
}

/// 返回预设形状的默认调整参数表（用于前端属性面板滑块默认值）。
pub fn defaultAdjustValues(preset: &str) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    let Some(def) = getPresetRegistry().get(preset) else {
        return out;
    };
    for gd in &def.avLst {
        if let Some(rest) = gd.fmla.strip_prefix("val ")
            && let Ok(v) = rest.trim().parse::<i64>()
        {
            out.insert(gd.name.clone(), v);
        }
    }
    out
}

/// 对预设几何进行求值（宽度/高度单位为视图逻辑像素或 pt，坐标系 `0..width × 0..height`）。
pub fn evaluatePresetGeometry(
    preset: &str,
    adjustOverrides: &BTreeMap<String, i64>,
    width: f64,
    height: f64,
) -> EvaluatedGeometry {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let reg = getPresetRegistry();
    let def = reg
        .get(preset)
        .or_else(|| reg.get("rect"))
        .expect("preset table must contain rect");
    evaluateGeomDef(def, adjustOverrides, w, h)
}

/// 对 `<a:custGeom>` XML 片段进行求值。
pub fn evaluateCustomGeometryXml(
    custGeomXml: &str,
    width: f64,
    height: f64,
) -> Result<EvaluatedGeometry, DocError> {
    let w = width.max(1.0);
    let h = height.max(1.0);
    let def = parseCustomGeomXml(custGeomXml.as_bytes())?;
    Ok(evaluateGeomDef(&def, &BTreeMap::new(), w, h))
}

/// 填充或重算 `ShapeGeometry` 的 SVG 路径字段（供 SlideIR 序列化下发前端与渲染共用）。
pub fn buildShapeGeometry(
    preset: &str,
    adjustValues: BTreeMap<String, i64>,
    customGeomXml: Option<String>,
    widthEmu: i64,
    heightEmu: i64,
) -> ShapeGeometry {
    // 使用 pt 坐标系（1 pt = 12700 EMU），保证前端 SVG 与 Rust 光栅化精度一致
    let wPt = (widthEmu as f64 / 12_700.0).max(1.0);
    let hPt = (heightEmu as f64 / 12_700.0).max(1.0);

    let (eval, isCustom, resolvedPreset) = if let Some(ref xml) = customGeomXml {
        match evaluateCustomGeometryXml(xml, wPt, hPt) {
            Ok(ev) => (ev, true, "custom".to_owned()),
            Err(_) => (
                evaluatePresetGeometry("rect", &BTreeMap::new(), wPt, hPt),
                false,
                "rect".to_owned(),
            ),
        }
    } else {
        let p = if preset.is_empty() { "rect" } else { preset };
        (evaluatePresetGeometry(p, &adjustValues, wPt, hPt), false, p.to_owned())
    };

    let paths = eval
        .paths
        .into_iter()
        .map(|p| ComputedSubPath {
            d: p.svgD,
            fillMode: p.fillMode,
            stroke: p.stroke,
        })
        .collect();

    ShapeGeometry {
        preset: resolvedPreset,
        adjustValues,
        paths,
        viewBoxW: eval.viewBoxW as f32,
        viewBoxH: eval.viewBoxH as f32,
        textRect: eval.textRect,
        isCustom,
        customGeomXml,
    }
}

/// 根据已有 `ShapeGeometry` 求值出 `kurbo::BezPath` 列表（指定目标宽高像素/pt）。
pub fn evaluateShapeGeometryForRender(
    geometry: &ShapeGeometry,
    width: f64,
    height: f64,
) -> EvaluatedGeometry {
    if let Some(ref xml) = geometry.customGeomXml
        && let Ok(ev) = evaluateCustomGeometryXml(xml, width, height)
    {
        return ev;
    }
    evaluatePresetGeometry(&geometry.preset, &geometry.adjustValues, width, height)
}

fn parsePresetDataTable() -> HashMap<String, GeomDef> {
    let mut map = HashMap::with_capacity(200);
    let mut currentName: Option<String> = None;
    let mut currentDef: Option<GeomDef> = None;

    for rawLine in rawPresetData.lines() {
        let line = rawLine.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("S:") {
            if let (Some(prevName), Some(prevDef)) = (currentName.take(), currentDef.take()) {
                map.insert(prevName, prevDef);
            }
            currentName = Some(name.to_owned());
            currentDef = Some(GeomDef {
                avLst: Vec::new(),
                gdLst: Vec::new(),
                rect: [
                    "l".to_owned(),
                    "t".to_owned(),
                    "r".to_owned(),
                    "b".to_owned(),
                ],
                paths: Vec::new(),
            });
            continue;
        }
        let Some(def) = currentDef.as_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("A:") {
            if let Some((n, f)) = rest.split_once('=') {
                def.avLst.push(GuideDef {
                    name: n.to_owned(),
                    fmla: f.to_owned(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("G:") {
            if let Some((n, f)) = rest.split_once('=') {
                def.gdLst.push(GuideDef {
                    name: n.to_owned(),
                    fmla: f.to_owned(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("R:") {
            let parts: Vec<&str> = rest.split(',').collect();
            if parts.len() == 4 {
                def.rect = [
                    parts[0].to_owned(),
                    parts[1].to_owned(),
                    parts[2].to_owned(),
                    parts[3].to_owned(),
                ];
            }
        } else if let Some(rest) = line.strip_prefix("P:") {
            let parts: Vec<&str> = rest.split(',').collect();
            if parts.len() == 4 {
                let w = parts[0].parse::<f64>().ok().filter(|v| *v > 0.0);
                let h = parts[1].parse::<f64>().ok().filter(|v| *v > 0.0);
                let fillMode = parseFillMode(parts[2]);
                let stroke = parts[3] != "0";
                def.paths.push(PathDef {
                    w,
                    h,
                    fillMode,
                    stroke,
                    cmds: Vec::new(),
                });
            }
        } else if let Some(path) = def.paths.last_mut() {
            if let Some(rest) = line.strip_prefix("M:") {
                if let Some((x, y)) = rest.split_once(',') {
                    path.cmds.push(PathCmdDef::MoveTo {
                        x: x.to_owned(),
                        y: y.to_owned(),
                    });
                }
            } else if let Some(rest) = line.strip_prefix("L:") {
                if let Some((x, y)) = rest.split_once(',') {
                    path.cmds.push(PathCmdDef::LnTo {
                        x: x.to_owned(),
                        y: y.to_owned(),
                    });
                }
            } else if let Some(rest) = line.strip_prefix("Q:") {
                let p: Vec<&str> = rest.split(',').collect();
                if p.len() == 4 {
                    path.cmds.push(PathCmdDef::QuadBezTo {
                        x1: p[0].to_owned(),
                        y1: p[1].to_owned(),
                        x2: p[2].to_owned(),
                        y2: p[3].to_owned(),
                    });
                }
            } else if let Some(rest) = line.strip_prefix("C:") {
                let p: Vec<&str> = rest.split(',').collect();
                if p.len() == 6 {
                    path.cmds.push(PathCmdDef::CubicBezTo {
                        x1: p[0].to_owned(),
                        y1: p[1].to_owned(),
                        x2: p[2].to_owned(),
                        y2: p[3].to_owned(),
                        x3: p[4].to_owned(),
                        y3: p[5].to_owned(),
                    });
                }
            } else if let Some(rest) = line.strip_prefix("K:") {
                let p: Vec<&str> = rest.split(',').collect();
                if p.len() == 4 {
                    path.cmds.push(PathCmdDef::ArcTo {
                        wR: p[0].to_owned(),
                        hR: p[1].to_owned(),
                        stAng: p[2].to_owned(),
                        swAng: p[3].to_owned(),
                    });
                }
            } else if line == "Z" {
                path.cmds.push(PathCmdDef::Close);
            }
        }
    }

    if let (Some(prevName), Some(prevDef)) = (currentName, currentDef) {
        map.insert(prevName, prevDef);
    }
    map
}

fn parseFillMode(s: &str) -> PathFillMode {
    match s {
        "none" => PathFillMode::None,
        "lighten" => PathFillMode::Lighten,
        "lightenLess" => PathFillMode::LightenLess,
        "darken" => PathFillMode::Darken,
        "darkenLess" => PathFillMode::DarkenLess,
        _ => PathFillMode::Norm,
    }
}

fn parseCustomGeomXml(xml: &[u8]) -> Result<GeomDef, DocError> {
    validateSafeXml(xml)?;
    let mut reader = Reader::from_reader(xml);
    let mut def = GeomDef {
        avLst: Vec::new(),
        gdLst: Vec::new(),
        rect: [
            "l".to_owned(),
            "t".to_owned(),
            "r".to_owned(),
            "b".to_owned(),
        ],
        paths: Vec::new(),
    };

    let mut section = "";
    let mut activeCmd: Option<(&str, Vec<(String, String)>)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref());
                match name {
                    "avLst" => section = "avLst",
                    "gdLst" => section = "gdLst",
                    "pathLst" => section = "pathLst",
                    "path" if section == "pathLst" => {
                        let w = readAttr(e, "w")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite() && *v > 0.0);
                        let h = readAttr(e, "h")
                            .and_then(|s| s.parse::<f64>().ok())
                            .filter(|v| v.is_finite() && *v > 0.0);
                        let fillMode = readAttr(e, "fill")
                            .map(|s| parseFillMode(&s))
                            .unwrap_or(PathFillMode::Norm);
                        let stroke = readAttr(e, "stroke")
                            .map(|s| s != "0" && !s.eq_ignore_ascii_case("false"))
                            .unwrap_or(true);
                        def.paths.push(PathDef {
                            w,
                            h,
                            fillMode,
                            stroke,
                            cmds: Vec::new(),
                        });
                    }
                    "moveTo" => activeCmd = Some(("moveTo", Vec::new())),
                    "lnTo" => activeCmd = Some(("lnTo", Vec::new())),
                    "quadBezTo" => activeCmd = Some(("quadBezTo", Vec::new())),
                    "cubicBezTo" => activeCmd = Some(("cubicBezTo", Vec::new())),
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref());
                match name {
                    "gd" if section == "avLst" => {
                        if let (Some(n), Some(f)) = (readAttr(e, "name"), readAttr(e, "fmla")) {
                            def.avLst.push(GuideDef { name: n, fmla: f });
                        }
                    }
                    "gd" if section == "gdLst" => {
                        if let (Some(n), Some(f)) = (readAttr(e, "name"), readAttr(e, "fmla")) {
                            def.gdLst.push(GuideDef { name: n, fmla: f });
                        }
                    }
                    "rect" => {
                        def.rect = [
                            readAttr(e, "l").unwrap_or_else(|| "l".to_owned()),
                            readAttr(e, "t").unwrap_or_else(|| "t".to_owned()),
                            readAttr(e, "r").unwrap_or_else(|| "r".to_owned()),
                            readAttr(e, "b").unwrap_or_else(|| "b".to_owned()),
                        ];
                    }
                    "pt" => {
                        if let Some((_, ref mut pts)) = activeCmd
                            && let (Some(x), Some(y)) = (readAttr(e, "x"), readAttr(e, "y"))
                        {
                            pts.push((x, y));
                        }
                    }
                    "arcTo" => {
                        if let Some(path) = def.paths.last_mut()
                            && let (Some(wR), Some(hR), Some(stAng), Some(swAng)) = (
                                readAttr(e, "wR"),
                                readAttr(e, "hR"),
                                readAttr(e, "stAng"),
                                readAttr(e, "swAng"),
                            )
                        {
                            path.cmds.push(PathCmdDef::ArcTo {
                                wR,
                                hR,
                                stAng,
                                swAng,
                            });
                        }
                    }
                    "close" => {
                        if let Some(path) = def.paths.last_mut() {
                            path.cmds.push(PathCmdDef::Close);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(ref e)) => {
                let qn = e.name();
                let name = localName(qn.as_ref());
                match name {
                    "avLst" | "gdLst" | "pathLst" => section = "",
                    "moveTo" | "lnTo" | "quadBezTo" | "cubicBezTo" => {
                        if let (Some(path), Some((kind, pts))) =
                            (def.paths.last_mut(), activeCmd.take())
                        {
                            match kind {
                                "moveTo" if !pts.is_empty() => {
                                    path.cmds.push(PathCmdDef::MoveTo {
                                        x: pts[0].0.clone(),
                                        y: pts[0].1.clone(),
                                    });
                                }
                                "lnTo" if !pts.is_empty() => {
                                    path.cmds.push(PathCmdDef::LnTo {
                                        x: pts[0].0.clone(),
                                        y: pts[0].1.clone(),
                                    });
                                }
                                "quadBezTo" if pts.len() >= 2 => {
                                    path.cmds.push(PathCmdDef::QuadBezTo {
                                        x1: pts[0].0.clone(),
                                        y1: pts[0].1.clone(),
                                        x2: pts[1].0.clone(),
                                        y2: pts[1].1.clone(),
                                    });
                                }
                                "cubicBezTo" if pts.len() >= 3 => {
                                    path.cmds.push(PathCmdDef::CubicBezTo {
                                        x1: pts[0].0.clone(),
                                        y1: pts[0].1.clone(),
                                        x2: pts[1].0.clone(),
                                        y2: pts[1].1.clone(),
                                        x3: pts[2].0.clone(),
                                        y3: pts[2].1.clone(),
                                    });
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                return Err(DocError::bad("自定义形状 XML 解析失败"));
            }
        }
    }

    Ok(def)
}

fn readAttr(e: &quick_xml::events::BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if localName(attr.key.as_ref()) == target
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn evaluateGeomDef(
    def: &GeomDef,
    adjustOverrides: &BTreeMap<String, i64>,
    width: f64,
    height: f64,
) -> EvaluatedGeometry {
    // 按照 ECMA-376 标准：预设形状的引导公式在 21600×21600 或原始 EMU 尺度下均按比例成立；
    // 为保留长宽比敏感的短边变量 `ss` / `ls`，直接使用 `(width * 12700, height * 12700)` 作为引导求值空间，
    // 路径输出时再映射回 `0..width × 0..height` 视图坐标系。
    let evalW = width * 12_700.0;
    let evalH = height * 12_700.0;

    let mut env = initBuiltinEnv(evalW, evalH);

    // 1. 先写入 avLst 默认值，再应用形状自身覆盖值
    for gd in &def.avLst {
        let val = evalFormula(&gd.fmla, &env);
        env.insert(gd.name.clone(), val);
    }
    for (k, v) in adjustOverrides {
        env.insert(k.clone(), *v as f64);
    }

    // 2. 顺序求值 gdLst
    for gd in &def.gdLst {
        let val = evalFormula(&gd.fmla, &env);
        env.insert(gd.name.clone(), val);
    }

    // 3. 文本矩形（所有浮点经 finite 防护，杜绝 NaN/inf 触发 clamp panic）
    let safeUnit = |v: f64, lo: f64, hi: f64| -> f32 {
        if v.is_finite() {
            v.clamp(lo, hi) as f32
        } else {
            lo as f32
        }
    };
    let rl = safeUnit(resolveVal(&def.rect[0], &env) / evalW, 0.0, 1.0);
    let rt = safeUnit(resolveVal(&def.rect[1], &env) / evalH, 0.0, 1.0);
    let rr = safeUnit(resolveVal(&def.rect[2], &env) / evalW, rl as f64, 1.0);
    let rb = safeUnit(resolveVal(&def.rect[3], &env) / evalH, rt as f64, 1.0);
    let textRect = NormalizedRectBox {
        l: rl,
        t: rt,
        r: if rr > rl { rr } else { 1.0 },
        b: if rb > rt { rb } else { 1.0 },
    };

    // 4. 逐路径求值
    let mut evaluatedPaths = Vec::with_capacity(def.paths.len());
    for pDef in &def.paths {
        let sx = match pDef.w {
            Some(pw) if pw.is_finite() && pw > 0.0 => width / pw,
            _ => width / evalW,
        };
        let sy = match pDef.h {
            Some(ph) if ph.is_finite() && ph > 0.0 => height / ph,
            _ => height / evalH,
        };
        if !sx.is_finite() || !sy.is_finite() {
            continue;
        }

        let mut bez = BezPath::new();
        let mut svg = String::new();
        let mut curX = 0.0f64;
        let mut curY = 0.0f64;

        for cmd in &pDef.cmds {
            match cmd {
                PathCmdDef::MoveTo { x, y } => {
                    let px = resolveVal(x, &env) * sx;
                    let py = resolveVal(y, &env) * sy;
                    curX = px;
                    curY = py;
                    bez.move_to(Point::new(px, py));
                    let _ = write!(svg, "M{px:.2} {py:.2}");
                }
                PathCmdDef::LnTo { x, y } => {
                    let px = resolveVal(x, &env) * sx;
                    let py = resolveVal(y, &env) * sy;
                    curX = px;
                    curY = py;
                    bez.line_to(Point::new(px, py));
                    let _ = write!(svg, "L{px:.2} {py:.2}");
                }
                PathCmdDef::QuadBezTo { x1, y1, x2, y2 } => {
                    let cx1 = resolveVal(x1, &env) * sx;
                    let cy1 = resolveVal(y1, &env) * sy;
                    let ex = resolveVal(x2, &env) * sx;
                    let ey = resolveVal(y2, &env) * sy;
                    curX = ex;
                    curY = ey;
                    bez.quad_to(Point::new(cx1, cy1), Point::new(ex, ey));
                    let _ = write!(svg, "Q{cx1:.2} {cy1:.2} {ex:.2} {ey:.2}");
                }
                PathCmdDef::CubicBezTo {
                    x1,
                    y1,
                    x2,
                    y2,
                    x3,
                    y3,
                } => {
                    let cx1 = resolveVal(x1, &env) * sx;
                    let cy1 = resolveVal(y1, &env) * sy;
                    let cx2 = resolveVal(x2, &env) * sx;
                    let cy2 = resolveVal(y2, &env) * sy;
                    let ex = resolveVal(x3, &env) * sx;
                    let ey = resolveVal(y3, &env) * sy;
                    curX = ex;
                    curY = ey;
                    bez.curve_to(Point::new(cx1, cy1), Point::new(cx2, cy2), Point::new(ex, ey));
                    let _ = write!(svg, "C{cx1:.2} {cy1:.2} {cx2:.2} {cy2:.2} {ex:.2} {ey:.2}");
                }
                PathCmdDef::ArcTo {
                    wR,
                    hR,
                    stAng,
                    swAng,
                } => {
                    let rx = (resolveVal(wR, &env) * sx).abs();
                    let ry = (resolveVal(hR, &env) * sy).abs();
                    // OOXML 角度单位为 1/60000 度，顺时针方向，0 度在 3 点钟方向（屏幕坐标系 Y 向下）
                    let startRad = (resolveVal(stAng, &env) / 60_000.0).to_radians();
                    let sweepRad = (resolveVal(swAng, &env) / 60_000.0).to_radians();
                    let (nx, ny) = appendOoxmlArc(
                        &mut bez,
                        &mut svg,
                        curX,
                        curY,
                        rx,
                        ry,
                        startRad,
                        sweepRad,
                    );
                    curX = nx;
                    curY = ny;
                }
                PathCmdDef::Close => {
                    bez.close_path();
                    svg.push('Z');
                }
            }
        }

        if !svg.is_empty() {
            evaluatedPaths.push(EvaluatedSubPath {
                bezPath: bez,
                svgD: svg,
                fillMode: pDef.fillMode,
                stroke: pDef.stroke,
            });
        }
    }

    EvaluatedGeometry {
        paths: evaluatedPaths,
        viewBoxW: width,
        viewBoxH: height,
        textRect,
    }
}

/// 将 OOXML `arcTo` 按不超过 90° 的子弧拆分为三次 Bézier 曲线段（同时写入 `BezPath` 与 SVG `C` 指令）。
#[allow(clippy::too_many_arguments)]
fn appendOoxmlArc(
    bez: &mut BezPath,
    svg: &mut String,
    curX: f64,
    curY: f64,
    rx: f64,
    ry: f64,
    startRad: f64,
    sweepRad: f64,
) -> (f64, f64) {
    if rx < 1e-6 || ry < 1e-6 || sweepRad.abs() < 1e-9 {
        return (curX, curY);
    }
    // 椭圆参数化：从当前点与起始角反推圆心（ECMA-376 §20.1.9.1）
    // 注意 OOXML 起始角与扫角对非圆椭圆需按离心角换算：atan2(sin(a)/ry, cos(a)/rx)
    let toParamAngle = |a: f64| -> f64 {
        let s = a.sin();
        let c = a.cos();
        // 保持象限与多圈连续性
        let base = (s / ry).atan2(c / rx);
        let turns = ((a - base) / (2.0 * PI)).round();
        base + turns * 2.0 * PI
    };

    let tStart = toParamAngle(startRad);
    let tEnd = toParamAngle(startRad + sweepRad);
    let mut delta = tEnd - tStart;
    if sweepRad.abs() >= 2.0 * PI - 1e-6 {
        delta = if sweepRad >= 0.0 { 2.0 * PI } else { -2.0 * PI };
    }

    let cx = curX - rx * tStart.cos();
    let cy = curY - ry * tStart.sin();

    let segs = ((delta.abs() / (PI / 2.0)).ceil() as usize).clamp(1, 16);
    let step = delta / (segs as f64);
    let mut lastX = curX;
    let mut lastY = curY;

    for i in 0..segs {
        let a0 = tStart + step * (i as f64);
        let a1 = a0 + step;
        let alpha = (4.0 / 3.0) * ((a1 - a0) / 4.0).tan();

        let cos0 = a0.cos();
        let sin0 = a0.sin();
        let cos1 = a1.cos();
        let sin1 = a1.sin();

        let p0x = cx + rx * cos0;
        let p0y = cy + ry * sin0;
        let p3x = cx + rx * cos1;
        let p3y = cy + ry * sin1;

        let c1x = p0x - alpha * rx * sin0;
        let c1y = p0y + alpha * ry * cos0;
        let c2x = p3x + alpha * rx * sin1;
        let c2y = p3y - alpha * ry * cos1;

        bez.curve_to(
            Point::new(c1x, c1y),
            Point::new(c2x, c2y),
            Point::new(p3x, p3y),
        );
        let _ = write!(
            svg,
            "C{c1x:.2} {c1y:.2} {c2x:.2} {c2y:.2} {p3x:.2} {p3y:.2}"
        );
        lastX = p3x;
        lastY = p3y;
    }

    (lastX, lastY)
}

fn initBuiltinEnv(w: f64, h: f64) -> HashMap<String, f64> {
    let ss = w.min(h);
    let ls = w.max(h);
    let mut m = HashMap::with_capacity(64);
    m.insert("l".to_owned(), 0.0);
    m.insert("t".to_owned(), 0.0);
    m.insert("r".to_owned(), w);
    m.insert("b".to_owned(), h);
    m.insert("w".to_owned(), w);
    m.insert("h".to_owned(), h);
    m.insert("hc".to_owned(), w / 2.0);
    m.insert("vc".to_owned(), h / 2.0);
    m.insert("ss".to_owned(), ss);
    m.insert("ls".to_owned(), ls);

    m.insert("wd2".to_owned(), w / 2.0);
    m.insert("wd3".to_owned(), w / 3.0);
    m.insert("wd4".to_owned(), w / 4.0);
    m.insert("wd5".to_owned(), w / 5.0);
    m.insert("wd6".to_owned(), w / 6.0);
    m.insert("wd8".to_owned(), w / 8.0);
    m.insert("wd10".to_owned(), w / 10.0);
    m.insert("wd12".to_owned(), w / 12.0);
    m.insert("wd32".to_owned(), w / 32.0);

    m.insert("hd2".to_owned(), h / 2.0);
    m.insert("hd3".to_owned(), h / 3.0);
    m.insert("hd4".to_owned(), h / 4.0);
    m.insert("hd5".to_owned(), h / 5.0);
    m.insert("hd6".to_owned(), h / 6.0);
    m.insert("hd8".to_owned(), h / 8.0);
    m.insert("hd10".to_owned(), h / 10.0);
    m.insert("hd12".to_owned(), h / 12.0);
    m.insert("hd32".to_owned(), h / 32.0);

    m.insert("ssd2".to_owned(), ss / 2.0);
    m.insert("ssd4".to_owned(), ss / 4.0);
    m.insert("ssd6".to_owned(), ss / 6.0);
    m.insert("ssd8".to_owned(), ss / 8.0);
    m.insert("ssd16".to_owned(), ss / 16.0);
    m.insert("ssd32".to_owned(), ss / 32.0);

    // 角度常量（ECMA-376：1° = 60,000，整圆 = 21,600,000）
    m.insert("cd2".to_owned(), 10_800_000.0); // 180°
    m.insert("cd4".to_owned(), 5_400_000.0); // 90°
    m.insert("cd8".to_owned(), 2_700_000.0); // 45°
    m.insert("3cd4".to_owned(), 16_200_000.0); // 270°
    m.insert("3cd8".to_owned(), 8_100_000.0); // 135°
    m.insert("5cd8".to_owned(), 13_500_000.0); // 225°
    m.insert("7cd8".to_owned(), 18_900_000.0); // 315°
    m
}

fn resolveVal(token: &str, env: &HashMap<String, f64>) -> f64 {
    if let Some(&v) = env.get(token) {
        return if v.is_finite() { v } else { 0.0 };
    }
    token
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

/// 按 ECMA-376 §20.1.9.11 求值全部 17 种 DrawingML 引导公式。
fn evalFormula(fmla: &str, env: &HashMap<String, f64>) -> f64 {
    let mut parts = fmla.split_whitespace();
    let Some(op) = parts.next() else {
        return 0.0;
    };
    let x = parts.next().map(|s| resolveVal(s, env)).unwrap_or(0.0);
    let y = parts.next().map(|s| resolveVal(s, env)).unwrap_or(0.0);
    let z = parts.next().map(|s| resolveVal(s, env)).unwrap_or(0.0);

    let res = match op {
        "val" => x,
        "*/" => {
            if z.abs() < 1e-12 {
                0.0
            } else {
                (x * y) / z
            }
        }
        "+-" => x + y - z,
        "+/" => {
            if z.abs() < 1e-12 {
                0.0
            } else {
                (x + y) / z
            }
        }
        "?:" => {
            if x > 0.0 {
                y
            } else {
                z
            }
        }
        "abs" => x.abs(),
        "at2" => y.atan2(x).to_degrees() * 60_000.0,
        "cat2" => x * z.atan2(y).cos(),
        "cos" => x * (y / 60_000.0).to_radians().cos(),
        "max" => x.max(y),
        "min" => x.min(y),
        "mod" => (x * x + y * y + z * z).sqrt(),
        "pin" => {
            if y < x {
                x
            } else if y > z {
                z
            } else {
                y
            }
        }
        "sat2" => x * z.atan2(y).sin(),
        "sin" => x * (y / 60_000.0).to_radians().sin(),
        "sqrt" => x.max(0.0).sqrt(),
        "tan" => x * (y / 60_000.0).to_radians().tan(),
        _ => 0.0,
    };

    if res.is_finite() { res } else { 0.0 }
}
