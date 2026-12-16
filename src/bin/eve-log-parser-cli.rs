use eve_log_parser::parse_reader;
use std::env;
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::PathBuf;

fn print_usage() {
    eprintln!(
        "Usage:\n  eve-log-parser-cli <gamelog.txt> [--output parsed.json]\n\n\
         If --output is omitted, JSON is written to stdout.\n\
         Examples:\n\
           eve-log-parser-cli \"C:\\Users\\you\\Documents\\EVE\\logs\\Gamelogs\\file.txt\" --output parsed.json\n\
           eve-log-parser-cli \"$HOME/Documents/EVE/logs/Gamelogs/file.txt\" > parsed.json"
    );
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let Some(input_arg) = args.next() else {
        print_usage();
        return Err("Gamelog path is required".into());
    };
    if input_arg == "--help" || input_arg == "-h" {
        print_usage();
        return Ok(());
    }

    let input = PathBuf::from(input_arg);
    let mut output: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--output" | "-o" => {
                let Some(path) = args.next() else {
                    return Err("--output requires a file path".into());
                };
                output = Some(PathBuf::from(path));
            }
            unknown => return Err(format!("Unknown argument: {unknown}").into()),
        }
    }

    let file = File::open(&input)?;
    let report = parse_reader(BufReader::new(file), Some(input.display().to_string()))?;
    let json = serde_json::to_string_pretty(&report)?;

    if let Some(path) = output {
        let mut file = File::create(path)?;
        file.write_all(json.as_bytes())?;
        file.write_all(b"\n")?;
    } else {
        let stdout = io::stdout();
        let mut lock = stdout.lock();
        lock.write_all(json.as_bytes())?;
        lock.write_all(b"\n")?;
    }

    eprintln!(
        "EVE parser: {}/{} combat lines parsed; incoming={} ({} HP), outgoing={} ({} HP), energy={}, warp={}, unparsed={}",
        report.stats.parsed_combat_lines,
        report.stats.combat_lines,
        report.stats.incoming_damage_events,
        report.stats.incoming_damage_hp,
        report.stats.outgoing_damage_events,
        report.stats.outgoing_damage_hp,
        report.stats.energy_effect_events,
        report.stats.warp_scramble_attempts + report.stats.warp_disruption_attempts,
        report.stats.unparsed_combat_lines,
    );

    if report.stats.unparsed_combat_lines > 0 {
        eprintln!("Unrecognized lines are included in unparsed_samples in the JSON report.");
    }
    Ok(())
}
