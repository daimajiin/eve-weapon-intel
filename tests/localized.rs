use eve_log_parser::{parse_log_line, parse_reader, Direction, EnergyAction, ParsedEvent, Perspective, WarpAction};

fn damage(line: &str, expected: Direction, actor: &str, weapon: Option<&str>, amount: Option<f64>) {
    match parse_log_line(line).expect("damage should be recognized") {
        ParsedEvent::Damage { direction, counterparty, weapon: actual, amount: value, .. } => {
            assert_eq!(direction, expected);
            assert_eq!(counterparty, actor);
            assert_eq!(actual.as_deref(), weapon);
            assert_eq!(value, amount);
        }
        other => panic!("expected damage, got {other:?}"),
    }
}

// These are synthetic translations/format permutations, not captured client logs.
#[test]
fn unknown_language_can_use_rich_text_roles() {
    damage(
        r##"[ 2026.12.16 12:00:00 ] (戦闘) <color="#cc0000"><b>315</b><font>未知の接続詞</font><b>Alpha[TST](Vargur)</b> — 1400mm Howitzer Artillery II — 未知"##,
        Direction::Incoming, "Alpha[TST](Vargur)", Some("1400mm Howitzer Artillery II"), Some(315.0)
    );
    damage(
        "[2026.12.16 12:00:00] (combat) <color=0xffcc0000>42<color=0x77ffffff>unknown <color=0xffffffff>Alpha<color=0x77ffffff> - 800mm Repeating Cannon II - Unknown",
        Direction::Incoming, "Alpha", Some("800mm Repeating Cannon II"), Some(42.0)
    );
    damage(
        "[2026-12-16T12:00:00] (combat) <color=0xff00ffff><b>90</b> неизвестная связь <b>Beta</b> - 不明武器 - 不明品質",
        Direction::Outgoing, "Beta", Some("不明武器"), Some(90.0)
    );
    damage(
        "[2026.12.16 12:00:00] (combat) <color=0xffcc0000><b>Beta</b> 未知 <b>14</b> - Pulse Laser II - Hits",
        Direction::Incoming, "Beta", Some("Pulse Laser II"), Some(14.0)
    );
}

#[test]
fn numeric_plain_text_in_multiple_languages() {
    let lines = [
        ("[2026.12.16 12:00:00] (бой) 1 234 от Alpha - 800-мм автопушка II - Попадание", "800-мм автопушка II"),
        ("[2026.12.16 12:00:00] (Kampf) 1.234 von Alpha - 800mm Maschinenkanone II - Treffer", "800mm Maschinenkanone II"),
        ("[2026.12.16 12:00:00] (combat) 1 234 de Alpha - Laser à impulsions II - Touche", "Laser à impulsions II"),
        ("[2026.12.16 12:00:00] (combate) 1.234 de Alpha - Autocañón II - Impacto", "Autocañón II"),
        ("[2026.12.16 12:00:00] (戦闘) 1234 から Alpha - パルスレーザー II - 命中", "パルスレーザー II"),
        ("[2026.12.16 12:00:00] (전투) 1234 에게서 Alpha - 펄스 레이저 II - 적중", "펄스 레이저 II"),
        ("[2026.12.16 12:00:00] (战斗) 1234 来自 Alpha - 自动加农炮 II - 命中", "自动加农炮 II"),
    ];
    for (line, weapon) in lines {
        damage(line, Direction::Incoming, "Alpha", Some(weapon), Some(1234.0));
    }
}

#[test]
fn optional_fields_and_adversarial_direction() {
    damage("[2026.12.16 12:00:00] (combat) 42 from Alpha - Hits", Direction::Incoming, "Alpha", None, Some(42.0));
    damage("[2026.12.16 12:00:00] (combat) <color=0xffcc0000><b>42</b> xyz <b>Alpha</b>", Direction::Incoming, "Alpha", None, Some(42.0));
    damage("[2026.12.16 12:00:00] (combat) <color=0xff00ffff><b>42</b> from <b>Alpha</b> - Hits", Direction::Incoming, "Alpha", None, Some(42.0));
    damage("[2026.12.16 12:00:00] (combat) <color=0xff00ffff><b>Alpha</b> - Autocannon II - Hits", Direction::Outgoing, "Alpha", Some("Autocannon II"), None);
    assert!(parse_log_line("[2026.12.16 12:00:00] (combat) 42 xyz Alpha - Missile - Hits").is_none());
    assert!(parse_log_line("[2026.12.16 12:00:00] (notify) <color=0xffcc0000><b>42</b> xyz <b>Alpha</b>").is_none());
    assert!(parse_log_line("[2026.12.16 12:00:00] (combat) <color=0xff111111><b>42</b> xyz <b>Alpha</b>").is_none());
}

#[test]
fn localized_miss_and_modules() {
    damage("[2026.12.16 12:00:00] (бой) Альфа полностью промахивается по вам - 800-мм автопушка II",
        Direction::Incoming, "Альфа", Some("800-мм автопушка II"), None);
    let event = parse_log_line("[2026.12.16 12:00:00] (бой) <color=0xffe57f7f><b>120 ГДж</b> нейтрализовано <b>Nightmare / Alpha TST /</b> - Средний нейтрализатор энергии").unwrap();
    assert!(matches!(event, ParsedEvent::EnergyEffect { action: EnergyAction::EnergyNeutralized, perspective: Perspective::Incoming, amount_gj, .. } if amount_gj == 120.0));
    let event = parse_log_line("[2026.12.16 12:00:00] (combat) попытка глушения варп от Alpha на вы").unwrap();
    assert!(matches!(event, ParsedEvent::WarpAttempt { action: WarpAction::ScrambleAttempt, source, target, .. } if source == "Alpha" && target == "вы"));
}

#[test]
fn utf16_report_matches_utf8() {
    let log = "Listener: Example\n[2026.12.16 12:00:00] (combat) 100 from Alpha - Nova Light Missile - Hits\r\n";
    for little in [true, false] {
        let mut bytes = if little { vec![0xff, 0xfe] } else { vec![0xfe, 0xff] };
        for unit in log.encode_utf16() {
            bytes.extend_from_slice(&if little { unit.to_le_bytes() } else { unit.to_be_bytes() });
        }
        let report = parse_reader(bytes.as_slice(), None).unwrap();
        assert_eq!(report.listener.as_deref(), Some("Example"));
        assert_eq!(report.stats.incoming_damage_hp, 100.0);
    }
}
