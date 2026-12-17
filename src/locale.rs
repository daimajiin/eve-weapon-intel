//! Localized message adapters. English remains supported by the original
//! recognizers; the aliases below are intentionally conservative and can be
//! extended with verified client samples.

use std::sync::OnceLock;
use regex::Regex;
use crate::{Direction, EnergyAction, Perspective, WarpAction};

// Markup colors observed in the supplied, real Gamelog. Never infer direction
// from arbitrary red/green hues, since other combat events also use colors.
pub(crate) fn damage_color(color: Option<&str>) -> Option<Direction> {
    match color {
        Some("0xffcc0000") => Some(Direction::Incoming),
        Some("0xff00ffff") => Some(Direction::Outgoing),
        _ => None,
    }
}

pub(crate) fn energy_color(color: Option<&str>) -> Perspective {
    match color {
        Some("0xff7fffff") => Perspective::Outgoing,
        Some("0xffe57f7f") => Perspective::Incoming,
        _ => Perspective::Unknown,
    }
}

pub(crate) fn is_combat(category: &str) -> bool {
    matches!(category.trim().to_lowercase().as_str(),
        "combat" | "kampf" | "бой" | "боевой" | "combate" | "戦闘" | "전투" | "战斗" | "戰鬥")
}

pub fn is_self_actor(actor: &str) -> bool {
    matches!(actor.trim().to_lowercase().as_str(),
        "you" | "yourself" | "вы" | "вас" | "вам" | "ты" | "тебя" |
        "du" | "dich" | "dir" | "sie" | "vous" | "toi" | "tu" | "tú" |
        "te" | "usted" | "あなた" | "自分" | "당신" | "자신" | "你" | "您" | "自己")
}

pub(crate) fn header(line: &str) -> Option<(bool, &str)> {
    let (label, value) = line.split_once(':').or_else(|| line.split_once('：'))?;
    let key = label.trim().to_lowercase();
    let listener = match key.as_str() {
        "listener" | "слушатель" | "персонаж" | "zuhörer" | "écouteur" | "auditeur" |
        "oyente" | "リスナー" | "리스너" | "监听者" | "聆听者" => true,
        "session started" | "начало сеанса" | "сеанс начат" | "sitzungsbeginn" |
        "session démarrée" | "début de session" | "sesión iniciada" |
        "セッション開始" | "세션 시작" | "会话开始" | "工作階段開始" => false,
        _ => return None,
    };
    Some((listener, value.trim()))
}

pub fn listener_header(line: &str) -> Option<&str> {
    let (listener, value) = header(line)?;
    if listener { Some(value) } else { None }
}

pub fn session_started_header(line: &str) -> Option<&str> {
    let (listener, value) = header(line)?;
    if listener { None } else { Some(value) }
}

/// Seven turret hit qualities, ordered from a miss to a wrecking hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitQuality {
    Miss, Grazes, Glances, Hits, Penetrates, Smashes, Wrecking,
}

pub fn normalized_hit_quality(value: &str) -> Option<HitQuality> {
    use HitQuality::*;
    Some(match value.trim().trim_end_matches(&['.', '!', '。'][..]).to_lowercase().as_str() {
        "miss" | "misses" | "missed" | "промах" | "промахивается" |
        "verfehlt" | "rate" | "falla" | "ミス" | "外れ" | "빗나감" |
        "偏离" | "未命中" => Miss,
        "grazes" | "graze" | "barely scratches" | "задевает" |
        "streift" | "effleure" | "roza" | "かすめる" | "擦过" => Grazes,
        "glance" | "glances" | "glances off" | "скользящее попадание" => Glances,
        "hits" | "hit" | "попадание" | "попадает" | "попал" |
        "treffer" | "trifft" | "touche" | "impacta" | "impacto" | "golpea" |
        "命中" | "적중" | "명중" | "击中" | "擊中" => Hits,
        "penetrates" | "penetrate" | "пробивает" | "durchschlägt" |
        "transperce" | "penetra" => Penetrates,
        "smashes" | "smash" => Smashes,
        "wrecks" | "wrecking" | "wrecking hit" | "критическое попадание" |
        "volltreffer" | "détruit" | "直撃" | "暴击" => Wrecking,
        _ => return None,
    })
}

pub(crate) fn hit_quality(value: &str) -> bool {
    normalized_hit_quality(value).is_some()
}

pub(crate) fn localized_numeric(message: &str) -> Option<(f64, Direction, &str)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let regex = RE.get_or_init(|| Regex::new(
        r"(?i)^([+]?\d[\d .,]*)\s*(?:HP\s+|урона\s+|Schaden\s+|dégâts\s+|daño\s+)?(?P<dir>from|to|от|по|von|an|gegen|de|du|à|a|del|al|から|へ|에게서|에게|来自|來自|对|對)\s+(?P<actor>.+)$"
    ).expect("numeric alias regex"));
    let c = regex.captures(message)?;
    let amount = crate::parse_number(c.get(1)?.as_str())?;
    let direction = match c.name("dir")?.as_str().to_lowercase().as_str() {
        "from" | "от" | "von" | "de" | "du" | "del" | "から" | "에게서" | "来自" | "來自" => Direction::Incoming,
        "to" | "по" | "an" | "gegen" | "à" | "a" | "al" | "へ" | "에게" | "对" | "對" => Direction::Outgoing,
        _ => return None,
    };
    Some((amount, direction, c.name("actor")?.as_str()))
}

pub(crate) fn incoming_miss(message: &str) -> Option<(&str, &str)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let regex = RE.get_or_init(|| Regex::new(
        r"(?i)^(?P<actor>.+?)(?:\s+misses you completely|\s+полностью промахивается по вам|\s+промахивается по вам|\s+не попадает по вам|\s+verfehlt (?:dich|sie) (?:vollständig|komplett)|\s+vous manque complètement|\s+vous rate complètement|\s+te falla por completo|\s+falla completamente al dispararte|\s*があなたに命中しなかった|\s*があなたを完全に外した|\s*당신을 완전히 빗맞혔습니다|\s*完全未命中你|\s*未能击中你)[.!。]?(?P<suffix>\s+-\s+.*)?$"
    ).expect("miss alias regex"));
    let c = regex.captures(message)?;
    Some((c.name("actor")?.as_str().trim(), c.name("suffix").map(|m| m.as_str()).unwrap_or("")))
}

pub(crate) fn drone_owner(value: &str) -> Option<(&str, &str)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let regex = RE.get_or_init(|| Regex::new(
        r"(?i)^(.+?)\s+(?:belonging to|принадлежащ(?:ий|ая|ее|ие)\s+|von|appartenant à|perteneciente a)\s*(.+)$"
    ).expect("drone ownership alias regex"));
    let c = regex.captures(value)?;
    let drone = c.get(1)?.as_str().trim();
    // In the less specific 'von' form, require a known drone name.
    if !crate::looks_like_weapon(drone) { return None; }
    Some((drone, c.get(2)?.as_str().trim()))
}

pub(crate) fn warp_action(phrase: &str) -> Option<WarpAction> {
    let p = phrase.trim().to_lowercase();
    if ["warp scramble", "попытка глушения варп", "варп-скрамбл", "warpscrambler", "brouillage de distorsion", "inhibición de warp", "ワープスクランブル", "워프 스크램블", "跃迁扰频"].iter().any(|a| p.contains(*a)) {
        Some(WarpAction::ScrambleAttempt)
    } else if ["warp disruption", "попытка подавления варп", "варп-дизрапт", "warpunterbrechung", "perturbation de distorsion", "disrupción de warp", "ワープ妨害", "워프 방해", "跃迁扰断"].iter().any(|a| p.contains(*a)) {
        Some(WarpAction::DisruptionAttempt)
    } else { None }
}

pub(crate) fn warp_parties(message: &str) -> Option<(WarpAction, &str, &str)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(
        r"(?i)^(?P<action>.+?)\s+(?:from|от|von|de|del|来自|來自)\s+(?P<source>.+?)\s+(?:to|на|к|по|an|gegen|vers|à|a|al|对|對)\s+(?P<target>.+)$"
    ).expect("warp alias regex"));
    let c = re.captures(message)?;
    Some((warp_action(c.name("action")?.as_str())?, c.name("source")?.as_str(), c.name("target")?.as_str()))
}

pub(crate) fn energy_action(phrase: &str) -> Option<EnergyAction> {
    let p = phrase.to_lowercase();
    if ["energy neutralized", "energy neutralised", "нейтрализ", "neutralis", "neutraliz", "無力化", "중화", "中和"].iter().any(|a| p.contains(*a)) {
        Some(EnergyAction::EnergyNeutralized)
    } else if ["energy drained", "nosferatu", "энергии поглощ", "энергия поглощ", "energie entzogen", "énergie drain", "energía dren", "エネルギー吸収", "에너지 흡수", "能量吸取"].iter().any(|a| p.contains(*a)) {
        Some(EnergyAction::EnergyDrained)
    } else { None }
}

// Localized item-name terminology for source-only/offline builds. The exact SDE
// lookup is attempted first by the classifier.
pub fn localized_weapon_family(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    let s = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(*w));
    let launcher = has(&["пусков", "ракетниц", "werfer", "lanceur", "lanzador", "発射", "ランチャー", "발사기", "发射器", "發射器"]);
    let rapid = has(&["скорострель", "быстр", "schnell", "rapide", "rápid", "rapid", "高速", "連射", "연사", "급속", "快速"]);
    let heavy = has(&["тяжёл", "тяжел", "schwer", "lourd", "pesad", "ヘビー", "重", "헤비", "중형"]);
    let light = has(&["лёгк", "легк", "leicht", "léger", "légèr", "liger", "ライト", "軽", "轻", "輕", "라이트", "경량"]);
    let cruise = has(&["крылат", "marschflug", "croisière", "crucero", "クルーズ", "크루즈", "巡航"]);
    let missile = has(&["ракет", "raket", "missile", "misil", "ミサイル", "미사일", "导弹", "導彈"]);
    if launcher && missile && heavy && rapid { return Some(("Rapid Heavy launcher", None)); }
    if launcher && missile && light && rapid { return Some(("Rapid Light launcher", None)); }
    if launcher && cruise { return Some(("Cruise launcher", None)); }
    if launcher && missile && heavy { return Some(("Heavy launcher", None)); }
    if has(&["автопуш", "автоматическ", "autokanone", "maschinenkanone", "autocanon", "canon automatique", "autocañón", "オートキャノン", "オートカノン", "오토캐논", "自动加农炮", "自動加農砲"]) { return Some(("Autocannon", None)); }
    if has(&["артиллер", "гаубиц", "artillerie", "haubitz", "artillería", "obusier", "アーティレリ", "아틸러리", "火炮", "榴弹炮"]) { return Some(("Artillery", None)); }
    if has(&["импульсн", "pulslaser", "laser à impulsions", "láser de pulsos", "パルスレーザー", "펄스 레이저", "脉冲激光", "脈衝雷射"]) { return Some(("Pulse laser", None)); }
    if has(&["лучев", "strahllaser", "laser à faisceau", "láser de haz", "ビームレーザー", "빔 레이저", "集束激光", "光束雷射"]) { return Some(("Beam laser", None)); }
    if has(&["бластер", "blaster", "bláster", "ブラスター", "블라스터", "疾速炮"]) { return Some(("Blaster", None)); }
    if has(&["рельсотрон", "рельсов", "schienengeschütz", "canon à rails", "cañón de riel", "レールガン", "레일건", "磁轨炮", "磁軌砲"]) { return Some(("Railgun", None)); }
    if has(&["торпед", "torped", "torpille", "魚雷", "어뢰", "鱼雷"]) { return Some(if launcher { ("Torpedo launcher", None) } else { ("Torpedo ammunition", Some("The launcher model is not shown in this combat line.")) }); }
    if missile && cruise { return Some(("Cruise missile ammunition", Some("The launcher model is not shown in this combat line."))); }
    if missile && heavy { return Some(("Heavy missile ammunition", Some("This line cannot distinguish Rapid Heavy from a standard Heavy launcher."))); }
    if missile && light { return Some(("Light missile ammunition", Some("The launcher model is not shown in this combat line."))); }
    None
}

pub fn localized_module_family(name: &str) -> Option<&'static str> {
    let s = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(*w));
    if has(&["нейтрализатор", "neutralisator", "neutraliseur", "neutralizador", "ニュートラライザ", "뉴트럴라이저", "能量中和"]) { Some("Energy neutralizer") }
    else if has(&["ноcферату", "носферату", "nosferatu", "ノスフェラトゥ", "노스페라투", "能量吸取"]) { Some("Energy nosferatu") }
    else if has(&["скрамбл", "варп-глуш", "warpscrambler", "brouilleur", "inhibidor", "スクランブラ", "스크램블러", "跃迁扰频"]) { Some("Warp scrambler") }
    else if has(&["дизрапт", "варп-подав", "warpdisruptor", "perturbateur", "disruptor", "ワープ妨害", "워프 디스럽터", "跃迁扰断"]) { Some("Warp disruptor") }
    else { None }
}
