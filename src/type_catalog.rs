//! Offline type-name lookup. GitHub builds generate this from CCP's SDE;
//! source-only builds still have the built-in terminology fallback.

use std::{collections::{HashMap, HashSet}, sync::OnceLock};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Catalog {
    aliases: HashMap<String, String>,
    ships: HashSet<String>,
    turrets: HashSet<String>,
    npc_names: HashSet<String>,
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

/// Match bare NPC type names against the localized Entity category. Do not
/// infer NPC status from missing ship metadata or from a faction prefix.
pub fn is_npc_name(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    !is_ship_name(&name) && (catalog().npc_names.contains(&name) || matches!(name.as_str(),
        "angel tribunus" | "angel seizer" | "angel trasher" | "angel primus" |
        "angel defacer" | "angel defiler" | "angel haunter" | "angel shatterer" |
        "gistii thug" | "arch gistii thug" | "gistior trasher"))
}

/// The generated SDE catalog identifies even named/meta turrets without
/// descriptive English names. Source-only builds keep a conservative fallback.
pub fn is_turret_name(name: &str) -> bool {
    let key = name.trim().to_lowercase();
    if catalog().turrets.contains(&key) { return true; }
    let canonical = canonical_type_name(name).unwrap_or(name).to_lowercase();
    if ["missile", "launcher", "drone", "fighter", "torpedo", "rocket"]
        .iter().any(|term| canonical.contains(*term)) {
        return false;
    }
    if ["autocannon", "repeating cannon", "artillery", "howitzer",
        "pulse laser", "beam laser", "energy beam", "energy pulse",
        "blaster", "railgun", "entropic disintegrator"]
        .iter().any(|term| canonical.contains(*term)) {
        return true;
    }
    crate::locale::localized_weapon_family(name).is_some_and(|(family, _)|
        matches!(family, "Autocannon" | "Artillery" | "Pulse laser" |
            "Beam laser" | "Blaster" | "Railgun" | "Entropic disintegrator"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn npc_names_are_exact_and_case_insensitive() {
        for name in ["Angel Tribunus", " ANGEL SEIZER ", "Angel Trasher", "Angel Primus", "Arch Gistii Thug"] {
            assert!(is_npc_name(name), "{name}");
        }
        for name in ["Angel Player Example", "Typhoon", "Unknown Capsuleer Example", ""] {
            assert!(!is_npc_name(name), "{name}");
        }
    }

    #[test]
    fn recognized_turret_families_exclude_drones_and_missiles() {
        for name in ["Mega Pulse Laser II", "800mm Repeating Cannon II",
            "1400mm Howitzer Artillery II", "Heavy Neutron Blaster II",
            "425mm Railgun II", "Heavy Entropic Disintegrator",
            "800-мм автопушка II", "パルスレーザー II"] {
            assert!(is_turret_name(name), "{name}");
        }
        for name in ["Nova Light Missile", "Rapid Heavy Missile Launcher II",
            "Ogre II", "Infiltrator II", "Energy Neutralizer II", "Unknown weapon"] {
            assert!(!is_turret_name(name), "{name}");
        }
    }
}
