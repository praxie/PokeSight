//! Reads a screenshot the way the battle monitor does and prints what it finds:
//! `cargo run --example scan -- <game id> <EN|DE|ES> <image.png> [moves]`.

use std::sync::Arc;

use pokesight::battle::{BattleScanner, MoveReader, NameMatcher, Preferred, ScannerOptions};
use pokesight::game::load_catalog;
use pokesight::ocr::{RgbImage, open_recognizer};
use pokesight::ruleset::Language;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [game_id, language, file, rest @ ..] = &args[..] else {
        return Err("usage: scan <game id> <EN|DE|ES> <image.png> [moves]".into());
    };
    let language = match language.as_str() {
        "DE" | "de" => Language::De,
        "ES" | "es" => Language::Es,
        _ => Language::En,
    };
    let game = load_catalog()?.into_iter().find(|g| g.id == *game_id).ok_or(format!("unknown game {game_id}"))?;
    let ruleset = game.load_ruleset(&Default::default())?;
    let image = RgbImage::from_dynamic(&image::open(file).map_err(|e| e.to_string())?);
    let mut recognizer = open_recognizer(language)?;
    if rest.first().map(String::as_str) == Some("moves") {
        let reader = MoveReader::new(&ruleset, language);
        for id in reader.read(recognizer.as_mut(), &image)? {
            println!("{id}\t{}", ruleset.find_move(id).map(|m| m.name(language)).unwrap_or("?"));
        }
        return Ok(());
    }
    let matcher = Arc::new(NameMatcher::new(&ruleset, language, game.region.as_deref()));
    let mut scanner = BattleScanner::new(recognizer, matcher, ScannerOptions::for_game(&game), None);
    for sighting in scanner.scan(&image, &Preferred::none())? {
        let species = ruleset.find_species(sighting.pokemon.species).map(|s| s.name(language)).unwrap_or("?");
        println!("{}\t{species}\t(read: {})", sighting.pokemon.species, sighting.text);
    }
    Ok(())
}
