//! Read-only views of the sidecar's fleet and ship payloads (shapes from
//! `functions/starjumpFleet.js` `summarizeFleet` and
//! `functions/shipCatalog.js`). Every read is lenient: a missing field is
//! empty, never an error.

use crate::roster::ShipLine;
use crate::util::s;
use serde_json::Value;

/// Who sees a fleet (JS `VISIBILITIES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    #[default]
    Private,
    Peers,
    Groups,
    Public,
}

impl Visibility {
    pub const ALL: [Visibility; 4] = [
        Visibility::Private,
        Visibility::Peers,
        Visibility::Groups,
        Visibility::Public,
    ];
    /// JS `sanitizeVisibility`.
    pub fn parse(v: Option<&str>) -> Visibility {
        match v.unwrap_or("private").to_lowercase().as_str() {
            "peers" => Visibility::Peers,
            "groups" => Visibility::Groups,
            "public" => Visibility::Public,
            _ => Visibility::Private,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Visibility::Private => "private",
            Visibility::Peers => "peers",
            Visibility::Groups => "groups",
            Visibility::Public => "public",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Visibility::Private => "Private (local only)",
            Visibility::Peers => "Peers (Fabric mesh)",
            Visibility::Groups => "Groups",
            Visibility::Public => "Public (mesh + optional groups)",
        }
    }
}

/// A fleet as `GET P/fleets` lists it and `GET P/fleets/:id` returns it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fleet {
    pub id: String,
    pub name: String,
    pub owner_pubkey: Option<String>,
    /// `"starjump"` or `"custom"`.
    pub source: String,
    pub source_file: Option<String>,
    pub visibility: Visibility,
    pub group_ids: Vec<String>,
    pub ships: Vec<ShipLine>,
    pub ship_count: i64,
    pub unique_ships: i64,
    pub owner_count: i64,
    /// Arrived from a peer (read-only here).
    pub remote: bool,
}

fn int(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_f64).map(|f| f.floor() as i64)
}

impl Fleet {
    pub fn from_value(v: &Value) -> Option<Fleet> {
        let id = s(v, "id")?.to_string();
        let ships = ShipLine::list(&v["ships"]);
        Some(Fleet {
            name: s(v, "name").unwrap_or(&id).to_string(),
            owner_pubkey: s(v, "ownerPubkey").map(str::to_string),
            source: s(v, "source").unwrap_or("starjump").to_string(),
            source_file: s(v, "sourceFile").map(str::to_string),
            visibility: Visibility::parse(s(v, "visibility")),
            group_ids: v["groupIds"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .filter(|g| !g.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            ship_count: int(v, "shipCount").unwrap_or(ships.len() as i64),
            unique_ships: int(v, "uniqueShips").unwrap_or(ships.len() as i64),
            owner_count: int(v, "ownerCount").unwrap_or(0),
            remote: v["remote"].as_bool() == Some(true),
            ships,
            id,
        })
    }

    /// Every fleet in a `Collection` answer (already unwrapped).
    pub fn list(v: &Value) -> Vec<Fleet> {
        v.as_array()
            .map(|a| a.iter().filter_map(Fleet::from_value).collect())
            .unwrap_or_default()
    }

    pub fn is_custom(&self) -> bool {
        self.source == "custom"
    }
}

/// A ship catalog row (`GET P/ships`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogShip {
    pub slug: String,
    pub name: String,
    pub manufacturer: Option<String>,
    pub kind: Option<String>,
    pub size: Option<String>,
}

impl CatalogShip {
    pub fn from_value(v: &Value) -> Option<CatalogShip> {
        let slug = s(v, "slug")?.to_string();
        Some(CatalogShip {
            name: s(v, "name").unwrap_or(&slug).to_string(),
            manufacturer: s(v, "manufacturer").map(str::to_string),
            kind: s(v, "type").map(str::to_string),
            size: s(v, "size").map(str::to_string),
            slug,
        })
    }

    /// Every row of a `ShipCatalog` answer (already unwrapped).
    pub fn list(v: &Value) -> Vec<CatalogShip> {
        v.as_array()
            .map(|a| a.iter().filter_map(CatalogShip::from_value).collect())
            .unwrap_or_default()
    }

    /// `slug · size · manufacturer`.
    pub fn meta(&self) -> String {
        [
            Some(self.slug.as_str()),
            self.size.as_deref(),
            self.manufacturer.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

/// A bundled sample export (`GET P/fleets/samples`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub name: String,
    pub ship_count: i64,
    pub unique_ships: i64,
}

impl Sample {
    pub fn list(v: &Value) -> Vec<Sample> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        Some(Sample {
                            name: s(r, "name")?.to_string(),
                            ship_count: int(r, "shipCount").unwrap_or(0),
                            unique_ships: int(r, "uniqueShips").unwrap_or(0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The chip label (file name without `.json`).
    pub fn label(&self) -> &str {
        let n = self.name.as_str();
        match n
            .len()
            .checked_sub(5)
            .and_then(|i| Some((n.get(..i)?, n.get(i..)?)))
        {
            Some((stem, ext)) if ext.eq_ignore_ascii_case(".json") => stem,
            _ => n,
        }
    }
}

/// JS Fleet `shortKey`: first 8 characters and an ellipsis.
pub fn short_key(pk: &str) -> String {
    if pk.is_empty() {
        return "—".into();
    }
    if pk.chars().count() > 12 {
        format!("{}…", pk.chars().take(8).collect::<String>())
    } else {
        pk.to_string()
    }
}
