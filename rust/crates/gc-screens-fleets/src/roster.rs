//! Pure ports of the roster helpers in `functions/starjumpFleet.js` that the
//! JS Fleet screen runs client-side (`filterSortShips`, `consolidateShips`,
//! `listOwners`) and of the export checks the import button needs before
//! it sends a file to the sidecar (`isStarjumpExport`, `sanitizeExport`,
//! `ownerFromSourceFile`, `extractShips` without the catalog lookup).
//!
//! The sidecar stays the authority: it parses and stores the fleet
//! (`POST P/fleets`), resolving slugs against its ship catalog. These ports
//! only decide what the screen shows and reject a file that is plainly not
//! an export before it is sent.
//!
//! String order: the JS uses `localeCompare` (ICU). Here "base" sensitivity
//! is a case-insensitive compare, and the default compare breaks ties with
//! lowercase first, which matches ICU for ASCII names (inferred for other
//! scripts).

use regex::Regex;
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

/// JS `OWNER_MAX`.
pub const OWNER_MAX: usize = 64;
/// JS clamps every count to this.
pub const COUNT_MAX: i64 = 9999;
/// Owner filter value for lines with no owner (JS `'__none__'`).
pub const OWNER_NONE: &str = "__none__";

/// One owner's share of a consolidated row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerCount {
    pub owner: Option<String>,
    pub count: i64,
}

/// One roster line (`{slug, name, variant, owner, manufacturer, type,
/// size, count}`), or a consolidated row when `consolidated` is set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShipLine {
    pub slug: String,
    pub name: Option<String>,
    pub variant: Option<String>,
    pub owner: Option<String>,
    pub manufacturer: Option<String>,
    pub kind: Option<String>,
    pub size: Option<String>,
    /// As stored; 0 when missing. Use [`ShipLine::qty`] for the JS
    /// `(s.count || 1)`.
    pub count: i64,
    /// `"hull"` or `"type"` on consolidated rows.
    pub consolidated: Option<String>,
    pub owners: Vec<OwnerCount>,
    pub owner_count: usize,
    pub owner_summary: Option<String>,
    pub unique_hulls: Option<usize>,
}

/// A string field: strings as they are, numbers as text, anything else
/// (and empty strings) as `None`, like the JS `x || null`.
fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// `Math.floor(Number(x))`, `None` when not a finite number.
fn num(v: Option<&Value>) -> Option<i64> {
    let f = match v? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Bool(b) => f64::from(u8::from(*b)),
        _ => return None,
    };
    f.is_finite().then(|| f.floor() as i64)
}

impl ShipLine {
    /// Lenient read of one roster entry (missing fields are `None`).
    pub fn from_value(v: &Value) -> Option<ShipLine> {
        if !v.is_object() {
            return None;
        }
        let owners = v
            .get("owners")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|o| OwnerCount {
                        owner: text(o, "owner"),
                        count: num(o.get("count")).unwrap_or(1),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(ShipLine {
            slug: text(v, "slug").unwrap_or_default(),
            name: text(v, "name"),
            variant: text(v, "variant"),
            owner: text(v, "owner"),
            manufacturer: text(v, "manufacturer"),
            kind: text(v, "type"),
            size: text(v, "size"),
            count: num(v.get("count")).unwrap_or(0),
            consolidated: text(v, "consolidated"),
            owners,
            owner_count: num(v.get("ownerCount")).unwrap_or(0).max(0) as usize,
            owner_summary: text(v, "ownerSummary"),
            unique_hulls: num(v.get("uniqueHulls")).map(|n| n.max(0) as usize),
        })
    }

    /// Every line of a `ships` array.
    pub fn list(v: &Value) -> Vec<ShipLine> {
        v.as_array()
            .map(|a| a.iter().filter_map(ShipLine::from_value).collect())
            .unwrap_or_default()
    }

    /// JS `(s.count || 1)`.
    pub fn qty(&self) -> i64 {
        if self.count == 0 {
            1
        } else {
            self.count
        }
    }

    /// `name || slug`.
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.slug)
    }

    /// Row key the JS uses for React (`consolidated|line`, slug, variant,
    /// owner, type).
    pub fn key(&self) -> String {
        format!(
            "{}\0{}\0{}\0{}\0{}",
            self.consolidated.as_deref().unwrap_or("line"),
            self.slug,
            self.variant.as_deref().unwrap_or(""),
            self.owner.as_deref().unwrap_or(""),
            self.kind.as_deref().unwrap_or("")
        )
    }
}

/// `localeCompare(..., {sensitivity: 'base'})`: case-insensitive.
pub fn cmp_base(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

/// Default `localeCompare`: case-insensitive first, then lowercase before
/// uppercase.
pub fn cmp_locale(a: &str, b: &str) -> Ordering {
    cmp_base(a, b).then_with(|| {
        let flip = |s: &str| {
            s.chars()
                .map(|c| {
                    if c.is_uppercase() {
                        c.to_lowercase().collect::<String>() + "\u{1}"
                    } else {
                        c.to_string() + "\0"
                    }
                })
                .collect::<String>()
        };
        flip(a).cmp(&flip(b))
    })
}

/// Control characters to one space, trim, collapse spaces, cut at `max`
/// characters (JS `sanitizeOwner` / `sanitizeName`).
fn sanitize(value: &str, max: usize) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut in_ctrl = false;
    for c in value.chars() {
        if c.is_control() && (c as u32) < 0x80 {
            if !in_ctrl {
                out.push(' ');
            }
            in_ctrl = true;
        } else {
            out.push(c);
            in_ctrl = false;
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    // JS `.slice(0, n)` counts UTF-16 units; characters are close enough
    // for handles (inferred: no handle is cut mid-pair in practice).
    let cut: String = collapsed.chars().take(max).collect();
    (!cut.is_empty()).then_some(cut)
}

/// JS `sanitizeOwner`.
pub fn sanitize_owner(value: Option<&str>) -> Option<String> {
    sanitize(value?, OWNER_MAX)
}

/// JS `shipCatalog.slugify`.
pub fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in value.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    out
}

fn aggregate_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(starjump-)?(permafleet-)?(all|full|merged)(-|$)|permafleet-(all|full)|starjump-all|starjump-merged",
        )
        .expect("aggregate pattern")
    })
}

/// JS `ownerFromSourceFile`: the pilot handle in a Starjump / FleetViewer
/// file name (`starjump-<handle>.json`), `None` for aggregate dumps.
pub fn owner_from_source_file(source_file: Option<&str>) -> Option<String> {
    let file = source_file?;
    if file.is_empty() {
        return None;
    }
    let base_name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    static RES: OnceLock<[Regex; 9]> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            Regex::new(r"(?i)\.json$").unwrap(),
            Regex::new(r"\s*\(\d+\)\s*$").unwrap(),
            Regex::new(r"(?i)^STARJUMP_FleetViewer[-_]?").unwrap(),
            Regex::new(r"(?i)^fleetviewer[-_]?").unwrap(),
            Regex::new(r"(?i)^fleetview[-_]?").unwrap(),
            Regex::new(r"(?i)^starjump[-_]?").unwrap(),
            Regex::new(r"(?i)\s+Fleet$").unwrap(),
            Regex::new(r"(?i)[-_]?only$").unwrap(),
            Regex::new(r"(?i)^FleetViewer$").unwrap(),
        ]
    });
    let base = res[0].replace(base_name, "");
    let base = res[1].replace(&base, "");
    let base = base.trim();
    if base.is_empty() || aggregate_re().is_match(base) {
        return None;
    }
    let mut handle = base.to_string();
    // Same order as the JS chain (the last `^STARJUMP[-_]?` is covered by
    // the case-insensitive `^starjump` before it).
    for re in &res[2..8] {
        handle = re.replace(&handle, "").into_owned();
    }
    let handle = handle.trim();
    if handle.is_empty() || res[8].is_match(handle) || aggregate_re().is_match(handle) {
        return None;
    }
    sanitize_owner(Some(handle))
}

/// JS `uniqueHullCount`: distinct slug + variant.
pub fn unique_hull_count(ships: &[ShipLine]) -> usize {
    ships
        .iter()
        .filter(|s| !s.slug.is_empty())
        .map(|s| (s.slug.clone(), s.variant.clone().unwrap_or_default()))
        .collect::<BTreeSet<_>>()
        .len()
}

/// JS `listOwners`: distinct handles, sorted case-insensitively.
pub fn list_owners(ships: &[ShipLine]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for s in ships {
        if let Some(o) = sanitize_owner(s.owner.as_deref()) {
            if seen.insert(o.clone()) {
                out.push(o);
            }
        }
    }
    out.sort_by(|a, b| cmp_base(a, b));
    out
}

/// How to roll lines up (JS `consolidate` option).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Consolidate {
    /// One line per hull and owner (no roll-up).
    #[default]
    None,
    /// One row per hull (slug + variant).
    Hull,
    /// One row per catalog class (`type`).
    Type,
}

impl Consolidate {
    pub const ALL: [Consolidate; 3] = [Consolidate::None, Consolidate::Hull, Consolidate::Type];
    pub fn label(self) -> &'static str {
        match self {
            Consolidate::None => "By owner (detail)",
            Consolidate::Hull => "By ship (consolidate)",
            Consolidate::Type => "By class / type",
        }
    }
}

/// JS `consolidateShips`: roll lines up by hull or by class, keeping an
/// `owners` breakdown on each row.
pub fn consolidate_ships(ships: &[ShipLine], mode: Consolidate) -> Vec<ShipLine> {
    if mode == Consolidate::None {
        return ships.to_vec();
    }
    let by_type = mode == Consolidate::Type;
    let mut order: Vec<String> = Vec::new();
    let mut rows: HashMap<String, (ShipLine, BTreeSet<String>)> = HashMap::new();
    for raw in ships {
        if raw.slug.is_empty() {
            continue;
        }
        let variant = raw.variant.clone();
        let key = if by_type {
            raw.kind.clone().unwrap_or_else(|| "\0unknown".into())
        } else {
            format!("{}\0{}", raw.slug, variant.as_deref().unwrap_or(""))
        };
        let count = if raw.count >= 1 { raw.count } else { 1 };
        let owner = sanitize_owner(raw.owner.as_deref());
        let (row, hulls) = rows.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            let row = ShipLine {
                slug: if by_type {
                    raw.kind
                        .as_deref()
                        .map(slugify)
                        .unwrap_or_else(|| "unknown".into())
                } else {
                    raw.slug.clone()
                },
                name: Some(if by_type {
                    raw.kind.clone().unwrap_or_else(|| "Unclassified".into())
                } else {
                    raw.name.clone().unwrap_or_else(|| raw.slug.clone())
                }),
                variant: if by_type { None } else { variant.clone() },
                owner: None,
                manufacturer: raw.manufacturer.clone(),
                kind: raw.kind.clone(),
                size: raw.size.clone(),
                count: 0,
                consolidated: Some(if by_type { "type" } else { "hull" }.into()),
                ..ShipLine::default()
            };
            (row, BTreeSet::new())
        });
        row.count = (row.count + count).min(COUNT_MAX);
        if let Some(n) = raw.name.as_deref() {
            let cur = row.name.as_deref().unwrap_or("");
            if !by_type && n.chars().count() >= cur.chars().count() {
                row.name = Some(n.to_string());
            }
        }
        if row.manufacturer.is_none() {
            row.manufacturer = raw.manufacturer.clone();
        }
        if row.kind.is_none() {
            row.kind = raw.kind.clone();
        }
        if row.size.is_none() {
            row.size = raw.size.clone();
        }
        if by_type {
            hulls.insert(format!(
                "{}\0{}",
                raw.slug,
                variant.as_deref().unwrap_or("")
            ));
        }
        match row.owners.iter_mut().find(|o| o.owner == owner) {
            Some(prev) => prev.count = (prev.count + count).min(COUNT_MAX),
            None => row.owners.push(OwnerCount { owner, count }),
        }
    }
    let mut out = Vec::with_capacity(order.len());
    for key in order {
        let Some((mut row, hulls)) = rows.remove(&key) else {
            continue;
        };
        if by_type {
            row.unique_hulls = Some(hulls.len());
        }
        row.owners.sort_by(|a, b| {
            cmp_base(
                a.owner.as_deref().unwrap_or("\u{ffff}"),
                b.owner.as_deref().unwrap_or("\u{ffff}"),
            )
        });
        let named: Vec<&str> = row
            .owners
            .iter()
            .filter_map(|o| o.owner.as_deref())
            .collect();
        row.owner_count = named.len();
        row.owner_summary = match named.len() {
            0 => None,
            1..=3 => Some(named.join(", ")),
            n => Some(format!("{} +{}", named[..2].join(", "), n - 2)),
        };
        out.push(row);
    }
    out
}

/// Roster sort order (JS `sort` option).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Name,
    CountDesc,
    CountAsc,
    Owner,
    OwnerDesc,
    Type,
}

impl SortBy {
    pub const ALL: [SortBy; 6] = [
        SortBy::Name,
        SortBy::CountDesc,
        SortBy::CountAsc,
        SortBy::Owner,
        SortBy::OwnerDesc,
        SortBy::Type,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SortBy::Name => "Name",
            SortBy::CountDesc => "Quantity (high → low)",
            SortBy::CountAsc => "Quantity (low → high)",
            SortBy::Owner => "Owner (A → Z)",
            SortBy::OwnerDesc => "Owner (Z → A)",
            SortBy::Type => "Class / type",
        }
    }
}

/// Options for [`filter_sort_ships`] (JS `filterSortShips` opts).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RosterFilter {
    /// Free text over name, slug, variant, owner(s), manufacturer, type,
    /// size.
    pub q: String,
    /// Exact owner (case-insensitive); [`OWNER_NONE`] for unowned lines.
    pub owner: Option<String>,
    pub min_count: Option<i64>,
    pub max_count: Option<i64>,
    pub sort: SortBy,
    pub consolidate: Consolidate,
}

/// JS `filterSortShips`: owner filter, then roll-up, then text and
/// quantity filters, then a stable sort with name and owner tie-breaks.
pub fn filter_sort_ships(ships: &[ShipLine], f: &RosterFilter) -> Vec<ShipLine> {
    let mut rows: Vec<ShipLine> = ships.to_vec();
    match f.owner.as_deref().filter(|o| !o.is_empty()) {
        Some(OWNER_NONE) => rows.retain(|s| sanitize_owner(s.owner.as_deref()).is_none()),
        Some(want) => {
            let want = want.to_lowercase();
            rows.retain(|s| s.owner.as_deref().unwrap_or("").to_lowercase() == want);
        }
        None => {}
    }
    if f.consolidate != Consolidate::None {
        rows = consolidate_ships(&rows, f.consolidate);
    }
    let q = f.q.trim().to_lowercase();
    if !q.is_empty() {
        rows.retain(|s| {
            let owner_bits = s
                .owners
                .iter()
                .filter_map(|o| o.owner.as_deref())
                .collect::<Vec<_>>()
                .join(" ");
            let hay = [
                s.name.as_deref(),
                Some(s.slug.as_str()),
                s.variant.as_deref(),
                s.owner.as_deref(),
                s.owner_summary.as_deref(),
                s.manufacturer.as_deref(),
                s.kind.as_deref(),
                s.size.as_deref(),
                Some(owner_bits.as_str()),
            ]
            .into_iter()
            .flatten()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
            hay.contains(&q)
        });
    }
    if let Some(min) = f.min_count {
        rows.retain(|s| s.qty() >= min);
    }
    if let Some(max) = f.max_count {
        rows.retain(|s| s.qty() <= max);
    }
    let owner_key = |s: &ShipLine, missing: &'static str| -> String {
        s.owner_summary
            .clone()
            .or_else(|| s.owner.clone())
            .unwrap_or_else(|| missing.to_string())
    };
    rows.sort_by(|a, b| {
        let first = match f.sort {
            SortBy::CountDesc => b.qty().cmp(&a.qty()),
            SortBy::CountAsc => a.qty().cmp(&b.qty()),
            SortBy::Owner => cmp_base(&owner_key(a, "\u{ffff}"), &owner_key(b, "\u{ffff}")),
            SortBy::OwnerDesc => cmp_base(&owner_key(b, ""), &owner_key(a, "")),
            SortBy::Type => cmp_base(
                a.kind.as_deref().unwrap_or("\u{ffff}"),
                b.kind.as_deref().unwrap_or("\u{ffff}"),
            ),
            SortBy::Name => Ordering::Equal,
        };
        first
            .then_with(|| cmp_base(a.label(), b.label()))
            .then_with(|| {
                cmp_base(
                    a.owner.as_deref().unwrap_or(""),
                    b.owner.as_deref().unwrap_or(""),
                )
            })
    });
    rows
}

/// JS `isStarjumpExport`.
pub fn is_starjump_export(v: &Value) -> bool {
    let Some(obj) = v.as_object() else {
        return false;
    };
    let t = match obj.get("type") {
        Some(Value::String(s)) => s.to_lowercase(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    };
    if t == "starjumpfleetviewer" || t == "fleetviewer" || t == "starjump" {
        return true;
    }
    obj.get("canvasItems").is_some_and(Value::is_array)
}

/// JS `sanitizeExport`: drop the background image and cap huge canvases
/// to SHIP and TEXTGROUP items.
pub fn sanitize_export(v: &Value) -> Value {
    let mut out: Map<String, Value> = v.as_object().cloned().unwrap_or_default();
    if out
        .get("backgroundImageBase64")
        .is_some_and(|b| !matches!(b, Value::Null | Value::Bool(false)) && b != "")
    {
        out.insert("backgroundImageBase64".into(), Value::String(String::new()));
    }
    let mut items = match out.remove("canvasItems") {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    };
    if items.len() > 5000 {
        items.retain(|i| {
            matches!(
                i.get("itemType").and_then(Value::as_str),
                Some("SHIP") | Some("TEXTGROUP")
            )
        });
        items.truncate(5000);
    }
    out.insert("canvasItems".into(), Value::Array(items));
    Value::Object(out)
}

/// JS `extractShips` without the catalog lookup (the sidecar resolves
/// names and classes when it stores the fleet): one line per slug +
/// variant + owner, counted, sorted by name then owner.
pub fn extract_ships(export: &Value, owner: Option<&str>) -> Vec<ShipLine> {
    let owner = sanitize_owner(owner);
    let items = export
        .get("canvasItems")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, ShipLine> = HashMap::new();
    for item in items {
        if item.get("itemType").and_then(Value::as_str) != Some("SHIP") {
            continue;
        }
        let slug = text(item, "shipSlug")
            .unwrap_or_default()
            .trim()
            .to_string();
        if slug.is_empty() {
            continue;
        }
        let variant = text(item, "variantSlug")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let raw_name = text(item, "defaultText").unwrap_or_else(|| slug.clone());
        let name = raw_name
            .trim()
            .split('\n')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let name = if name.is_empty() { slug.clone() } else { name };
        let key = format!(
            "{slug}\0{}\0{}",
            variant.as_deref().unwrap_or(""),
            owner.as_deref().unwrap_or("")
        );
        match by_key.get_mut(&key) {
            Some(prev) => prev.count += 1,
            None => {
                order.push(key.clone());
                by_key.insert(
                    key,
                    ShipLine {
                        slug,
                        name: Some(name),
                        variant,
                        owner: owner.clone(),
                        count: 1,
                        ..ShipLine::default()
                    },
                );
            }
        }
    }
    let mut out: Vec<ShipLine> = order
        .into_iter()
        .filter_map(|k| by_key.remove(&k))
        .collect();
    out.sort_by(|a, b| {
        cmp_locale(a.label(), b.label()).then_with(|| {
            cmp_locale(
                a.owner.as_deref().unwrap_or(""),
                b.owner.as_deref().unwrap_or(""),
            )
        })
    });
    out
}

/// What a picked file would import, checked before it is sent.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportPreview {
    /// The export with heavy fields removed (what gets sent).
    pub json: Value,
    /// The file's base name (the sidecar's `sourceFile`).
    pub source_file: String,
    /// Pilot handle taken from the file name, if any.
    pub owner: Option<String>,
    /// Ship lines and total ships the export holds.
    pub lines: usize,
    pub ships: i64,
}

/// Check a picked file's text the way `parseStarjumpExport` would, without
/// the catalog: valid JSON, an export, at least one SHIP item. Error texts
/// match the JS.
pub fn preview_import(text: &str, file_name: &str) -> Result<ImportPreview, String> {
    let doc: Value = serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {e}"))?;
    if !is_starjump_export(&doc) {
        return Err(
            "not a Starjump / FleetViewer export (expected type starjumpFleetviewer + canvasItems)"
                .into(),
        );
    }
    let json = sanitize_export(&doc);
    let owner = owner_from_source_file(Some(file_name));
    let lines = extract_ships(&json, owner.as_deref());
    if lines.is_empty() {
        return Err("export contains no SHIP items".into());
    }
    Ok(ImportPreview {
        ships: lines.iter().map(ShipLine::qty).sum(),
        lines: lines.len(),
        json,
        source_file: file_name.to_string(),
        owner,
    })
}
