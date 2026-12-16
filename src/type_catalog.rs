//! Offline type-name lookup. GitHub builds generate this from CCP's SDE;
//! source-only builds still have the built-in terminology fallback.

use std::{collections::{HashMap, HashSet}, sync::OnceLock};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Catalog {
    aliases: HashMap<String, String>,
    ships: HashSet<String>,
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();

fn catalog() -> &'static Catalog {
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("../data/type_catalog.json")).unwrap_or_default())
}

pub fn canonical_type_name(name: &str) -> Option<&'static str> {
    catalog().aliases.get(&name.trim().to_lowercase()).map(String::as_str)
}

pub fn is_ship_name(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    catalog().ships.contains(&name) || matches!(name.as_str(),
        "vargur" | "nightmare" | "ishtar" | "machariel" | "paladin" | "golem" |
        "kronos" | "raven" | "raven navy issue" | "typhoon" | "tempest" | "maelstrom" |
        "abaddon" | "apocalypse" | "megathron" | "dominix" |
        "rifter" | "merlin" | "punisher" | "incursus" | "caracal" |
        "cerberus" | "sacrilege" | "muninn" | "zealot" | "eagle" | "deimos" |
        "vexor" | "osprey" | "hurricane" | "cyclone" | "drake" | "harbinger" |
        "brutix" | "myrmidon" | "loki" | "tengu" | "legion" | "proteus" |
        "orthrus" | "gila" | "cynabal" | "vigilant" | "phantasm" | "stratios" |
        "sabre" | "heretic" | "flycatcher" | "eris" | "venture")
}
