//! The interface language: English or Spanish. Texts are written in English in the code and looked up here; game
//! data (Pokémon, moves, types) has its own language, chosen per game on the start screen.
//!
//! `tr("Scan now")` gives the text in the interface language. Texts with values use named placeholders:
//! `trf("Cannot save: {error}", &[("error", &e)])`.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

/// The language of the interface (not of the game).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiLanguage {
    #[serde(rename = "en")]
    English,
    #[serde(rename = "es")]
    Spanish,
}

impl UiLanguage {
    pub const ALL: [UiLanguage; 2] = [UiLanguage::English, UiLanguage::Spanish];

    pub fn display_name(self) -> &'static str {
        match self {
            UiLanguage::English => "English",
            UiLanguage::Spanish => "Español",
        }
    }

    /// Spanish if the system's language is Spanish, else English.
    pub fn of_system() -> UiLanguage {
        match sys_locale::get_locale() {
            Some(locale) if locale.to_lowercase().starts_with("es") => UiLanguage::Spanish,
            _ => UiLanguage::English,
        }
    }
}

static SPANISH: AtomicBool = AtomicBool::new(false);

pub fn set_language(language: UiLanguage) {
    SPANISH.store(language == UiLanguage::Spanish, Ordering::Relaxed);
}

pub fn language() -> UiLanguage {
    if SPANISH.load(Ordering::Relaxed) { UiLanguage::Spanish } else { UiLanguage::English }
}

/// The text in the interface language; texts without a translation stay English.
pub fn tr(english: &'static str) -> &'static str {
    if !SPANISH.load(Ordering::Relaxed) {
        return english;
    }
    spanish().get(english).copied().unwrap_or(english)
}

/// [`tr`] for a text with `{name}` placeholders, filled in from `values`.
pub fn trf(english: &'static str, values: &[(&str, &str)]) -> String {
    let mut text = tr(english).to_string();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// A message made elsewhere in English, possibly "what failed: why" (the reason is the system's and stays as is).
pub fn tr_message(message: &str) -> String {
    if let Some(known) = spanish_key(message) {
        return tr(known).to_string();
    }
    if let Some((what, why)) = message.split_once(": ")
        && let Some(known) = spanish_key(what)
    {
        return format!("{}: {why}", tr(known));
    }
    message.to_string()
}

fn spanish_key(text: &str) -> Option<&'static str> {
    spanish().get_key_value(text).map(|(k, _)| *k)
}

fn spanish() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| SPANISH_TEXTS.iter().copied().collect())
}

/// English text -> Spanish text. Placeholders in braces stay as they are.
const SPANISH_TEXTS: &[(&str, &str)] = &[
    // Start screen
    ("Live weaknesses of your opponents, right next to your game.", "Las debilidades de tus rivales al momento, junto a tu juego."),
    ("No games found.", "No se encontró ningún juego."),
    ("Game", "Juego"),
    ("Game language", "Idioma del juego"),
    ("ROM hack", "ROM hack"),
    ("Custom", "Personalizado"),
    ("Games", "Juegos"),
    ("ROM hacks", "ROM hacks"),
    ("Custom games", "Juegos personalizados"),
    ("Rules", "Reglas"),
    ("Single battle area", "Área combate individual"),
    ("Double battle area", "Área combate doble"),
    ("Your single battle", "Tu combate individual"),
    ("Your double battle", "Tu combate doble"),
    ("Not selected", "Sin seleccionar"),
    ("Select…", "Seleccionar…"),
    ("Clear", "Borrar"),
    (
        "Areas are optional: drag a rectangle around the opponents' name boxes (without one the whole screen is read, slower) and around your own name boxes. Never let PokeSight cover a selected area.",
        "Las áreas son opcionales: arrastra un rectángulo alrededor de la caja con el nombre del rival (sin área se lee la pantalla entera, más lento) y alrededor de la de tus Pokémon. No dejes que PokeSight tape un área seleccionada.",
    ),
    ("Forget learned letters", "Olvidar letras aprendidas"),
    (
        "PokeSight learns the letters of the game's font while you play. Forget them if names are read wrongly after you changed the emulator's size or screen filter.",
        "PokeSight aprende las letras de la fuente del juego mientras juegas. Olvídalas si lee mal los nombres después de cambiar el tamaño o el filtro de pantalla del emulador.",
    ),
    ("Cannot forget the learned letters: {error}", "No se pudieron olvidar las letras aprendidas: {error}"),
    ("Start", "Empezar"),
    ("Download", "Descargar"),
    ("PokeSight {version} is available", "PokeSight {version} está disponible"),
    ("Drag a rectangle around the opponent's name box in a single battle", "Arrastra un rectángulo alrededor de la caja con el nombre del rival en un combate individual"),
    ("Drag a rectangle around both opponents' name boxes in a double battle", "Arrastra un rectángulo alrededor de las cajas con los nombres de los dos rivales en un combate doble"),
    ("Drag a rectangle around your own Pokémon's name box in a single battle", "Arrastra un rectángulo alrededor de la caja con el nombre de tu Pokémon en un combate individual"),
    ("Drag a rectangle around both of your own Pokémon's name boxes in a double battle", "Arrastra un rectángulo alrededor de las cajas con los nombres de tus dos Pokémon en un combate doble"),
    ("Drag a rectangle around the move list (fight menu or summary page)", "Arrastra un rectángulo alrededor de la lista de movimientos (menú de lucha o pantalla de datos)"),
    ("Drag a rectangle around the Pokémon's name next to its moves", "Arrastra un rectángulo alrededor del nombre del Pokémon junto a sus movimientos"),
    ("{instruction}  (Esc to cancel)", "{instruction}  (Esc para cancelar)"),
    ("Select an area", "Selecciona un área"),
    // App
    ("Cannot load the game list: {error}", "No se pudo cargar la lista de juegos: {error}"),
    ("Cannot start {game}: {error}", "No se pudo empezar {game}: {error}"),
    // Battle view
    ("Starting…", "Arrancando…"),
    ("Waiting for a battle", "Esperando un combate"),
    ("In battle", "En combate"),
    ("Scanned manually", "Escaneado a mano"),
    ("Scan found no Pokémon name - use Add to pick one", "No se encontró ningún nombre de Pokémon: usa Añadir para elegir uno"),
    ("Reading the screen failed", "Falló la lectura de la pantalla"),
    ("{before} evolved into {after}: team updated", "{before} evolucionó a {after}: equipo actualizado"),
    ("Change game", "Cambiar juego"),
    ("Borderless", "Sin bordes"),
    ("Always on top", "Siempre encima"),
    ("Exit borderless", "Salir de sin bordes"),
    ("Scan now", "Escanear"),
    ("Team", "Equipo"),
    ("Capture preview", "Vista de captura"),
    ("Out:", "Fuera:"),
    (
        "Your Pokémon on the field: its moves are marked, its best move in bold. Read from your own name box if its area is selected on the start screen.",
        "Tu Pokémon en el campo: sus movimientos salen marcados y el mejor en negrita. Se lee de tu caja de nombre si seleccionaste su área en la pantalla de inicio.",
    ),
    ("Your second Pokémon in a double battle.", "Tu segundo Pokémon en un combate doble."),
    ("Add Pokémon…", "Añadir Pokémon…"),
    ("Start a battle, press Scan now, or add a Pokémon.", "Empieza un combate, pulsa Escanear o añade un Pokémon."),
    (
        "No area selected: the whole screen is read, which is slower and can take other text for a name. Select the opponent's name box: Change game, then Select….",
        "No hay área seleccionada: se lee la pantalla entera, lo que es más lento y puede confundir otro texto con un nombre. Selecciona la caja con el nombre del rival: Cambiar juego y luego Seleccionar….",
    ),
    ("Nothing captured yet: the first scan has not finished.", "Todavía no hay capturas: el primer escaneo no ha terminado."),
    (
        "What the last scan captured, one image per area. Black parts are PokeSight's own window, which is never read: keep it off the game.",
        "Lo que capturó el último escaneo, una imagen por área. Las partes negras son la propia ventana de PokeSight, que nunca se lee: no la pongas encima del juego.",
    ),
    ("Whole screen (no area selected): {area}", "Pantalla entera (sin área): {area}"),
    ("Opponents' area: {area}", "Área de los rivales: {area}"),
    ("Your area: {area}", "Tu área: {area}"),
    ("Save images", "Guardar imágenes"),
    ("Cannot save: {error}", "No se pudo guardar: {error}"),
    ("Saved to {folder}", "Guardado en {folder}"),
    // Cards
    ("Unknown Pokémon", "Pokémon desconocido"),
    ("Worth catching\n{reason}", "Merece la pena capturarlo\n{reason}"),
    ("Terastallized: it has this type alone now", "Teracristalizado: ahora solo tiene este tipo"),
    ("Change", "Cambiar"),
    ("Tera…", "Tera…"),
    ("No Tera", "Sin Tera"),
    ("It terastallized: pick its Tera type", "Ha teracristalizado: elige su teratipo"),
    ("Remove", "Quitar"),
    ("Type the correct Pokémon…", "Escribe el Pokémon correcto…"),
    ("Read: \"{text}\" (corrected)", "Leído: \"{text}\" (corregido)"),
    ("Read: \"{text}\" - use Change to pick the right Pokémon", "Leído: \"{text}\": usa Cambiar para elegir el Pokémon correcto"),
    ("Set your team to see which of your moves hits hardest.", "Apunta tu equipo para ver qué movimiento tuyo pega más fuerte."),
    ("SUPER EFFECTIVE", "SUPEREFICAZ"),
    ("NOT VERY EFFECTIVE", "POCO EFICAZ"),
    ("NO EFFECT", "NO AFECTA"),
    ("⚠ {pokemon} takes {multiplier} from {types}", "⚠ {pokemon} recibe {multiplier} de {types}"),
    (" and ", " y "),
    ("YOUR BEST MOVES", "TUS MEJORES MOVIMIENTOS"),
    ("EFFECT", "EFECTO"),
    ("Type effectiveness of the move against this Pokémon", "Eficacia del tipo del movimiento contra este Pokémon"),
    ("MOVE", "MOVIMIENTO"),
    ("Your team's move", "Movimiento de tu equipo"),
    ("TYPE", "TIPO"),
    ("The move's type", "El tipo del movimiento"),
    ("POKÉMON", "POKÉMON"),
    ("Your Pokémon that knows the move; STAB = the move has its type (1.5× damage)", "Tu Pokémon que conoce el movimiento; STAB = el movimiento es de su tipo (daño ×1,5)"),
    ("SCORE", "PUNTOS"),
    (
        "Power × effectiveness × 1.5 with STAB × your Pokémon's Attack (Sp. Atk for special moves) / its Defense (Sp. Def), base stats. Ranks the moves; not the real damage",
        "Potencia × eficacia × 1,5 con STAB × el Ataque de tu Pokémon (At. Esp. en movimientos especiales) / su Defensa (Def. Esp.), con estadísticas base. Ordena los movimientos; no es el daño real",
    ),
    ("{type} · {category} · power {power}", "{type} · {category} · potencia {power}"),
    ("BEST SWITCH-INS", "MEJORES CAMBIOS"),
    (
        "Your team members that deal the most damage for the damage they take: the score of the best move / (the worst multiplier against the opponent's own types × the opponent's Attack / the Defense or Sp. Atk / Sp. Def, whichever is worse). Base stats: levels are not known",
        "Los miembros de tu equipo que más daño hacen por el daño que reciben: los puntos del mejor movimiento / (el peor multiplicador frente a los tipos del rival × el Ataque del rival / la Defensa, o el At. Esp. / Def. Esp., lo que sea peor). Con estadísticas base: no se conocen los niveles",
    ),
    ("Best switch-in first", "El mejor cambio primero"),
    ("BEST MOVE", "MEJOR MOVIMIENTO"),
    ("Its strongest move against this Pokémon and its type effectiveness", "Su movimiento más fuerte contra este Pokémon y su eficacia"),
    ("TAKES", "RECIBE"),
    (
        "The most it takes from the opponent's attacks of its own types (its STAB moves); hover a value for each type",
        "Lo máximo que recibe de los ataques del rival de sus propios tipos (sus movimientos STAB); pasa el ratón por encima para ver cada tipo",
    ),
    ("no hitting move", "ningún movimiento que le afecte"),
    ("BASE STATS", "ESTADÍSTICAS BASE"),
    ("BST {total}", "Total {total}"),
    ("Base Stat Total (sum of all six base stats)", "Total de estadísticas base (suma de las seis)"),
    ("HP", "PS"),
    ("ATK", "ATQ"),
    ("DEF", "DEF"),
    ("SPA", "AT.E"),
    ("SPD", "DF.E"),
    ("SPE", "VEL"),
    ("Attack", "Ataque"),
    ("Defense", "Defensa"),
    ("Sp. Atk", "At. Esp."),
    ("Sp. Def", "Def. Esp."),
    ("Speed", "Velocidad"),
    ("Physical", "Físico"),
    ("Special", "Especial"),
    // Team editor
    ("Your team", "Tu equipo"),
    ("No damaging move was read - is the move list on screen?", "No se leyó ningún movimiento de daño: ¿está la lista de movimientos en pantalla?"),
    ("Reading failed: {error}", "Falló la lectura: {error}"),
    ("Select the moves area first (Moves area…)", "Selecciona primero el área de movimientos (Área de movimientos…)"),
    ("Read a Pokémon from the game's move list (fight menu or summary page), or type it in.", "Lee un Pokémon de la lista de movimientos del juego (menú de lucha o pantalla de datos), o escríbelo."),
    ("not selected", "sin seleccionar"),
    ("Moves area…", "Área de movimientos…"),
    ("Moves area: {area}", "Área de movimientos: {area}"),
    ("Name area…", "Área del nombre…"),
    ("Name area: {area}", "Área del nombre: {area}"),
    ("Learnable moves", "Movimientos que aprende"),
    ("Pokémon…", "Pokémon…"),
    ("Nickname", "Mote"),
    ("The name your own name box shows instead of the species", "El nombre que muestra tu caja de nombre en lugar de la especie"),
    ("Reading…", "Leyendo…"),
    ("Read", "Leer"),
    ("Move…", "Movimiento…"),
    ("Save team", "Guardar equipo"),
    ("Cancel", "Cancelar"),
    ("TEAM COVERAGE", "COBERTURA DEL EQUIPO"),
    ("{hit} / {all} types hit super effectively", "{hit} / {all} tipos con ataques supereficaces"),
    ("Add a", "Añade un movimiento"),
    ("move: hits", "de tipo: pega a"),
    ("All {type} moves your team learns", "Todos los movimientos de tipo {type} que aprende tu equipo"),
    ("No Pokémon of your team learns a {type} move", "Ningún Pokémon de tu equipo aprende un movimiento de tipo {type}"),
    ("Empty move slot", "Hueco libre"),
    ("Or replace (keeps all coverage)", "O sustituye (mantiene toda la cobertura)"),
    ("Or replace (loses the least)", "O sustituye (pierde lo mínimo)"),
    ("loses", "pierde"),
    // Learnable moves
    ("Evolve", "Al evolucionar"),
    ("Lv {level}", "Nv. {level}"),
    ("Tutor", "Tutor"),
    ("Reminder", "Recordador"),
    ("Egg", "Huevo"),
    ("Move, type, Pokémon or TM…", "Movimiento, tipo, Pokémon o MT…"),
    ("{count} moves", "{count} movimientos"),
    ("Pokémon", "Pokémon"),
    ("Move", "Movimiento"),
    ("Type", "Tipo"),
    ("Power", "Potencia"),
    ("Learned", "Aprende"),
    // Catching advice and attack style
    ("Legendary Pokémon", "Pokémon legendario"),
    ("Mythical Pokémon", "Pokémon singular"),
    ("Ultra Beast", "Ultraente"),
    ("Paradox Pokémon", "Pokémon paradoja"),
    ("Smogon in-game tier {tier}: {tier_name}\n{list} ({author})", "Nivel de Smogon para la partida {tier}: {tier_name}\n{list} ({author})"),
    ("Top {count} {types} Pokémon by base stats: {leader} ({total})", "Top {count} Pokémon de tipo {types} por estadísticas base: {leader} ({total})"),
    ("Physical: Atk {attack} > SpA {special}\nPhysical moves hit harder", "Físico: Atq {attack} > At.E {special}\nLos movimientos físicos pegan más"),
    ("Special: SpA {special} > Atk {attack}\nSpecial moves hit harder", "Especial: At.E {special} > Atq {attack}\nLos movimientos especiales pegan más"),
    ("Mixed: Atk {attack} ≈ SpA {special}\nBoth kinds of moves work", "Mixto: Atq {attack} ≈ At.E {special}\nSirven los dos tipos de movimiento"),
    ("Settings", "Configuración"),
    ("INTERFACE", "INTERFAZ"),
    ("OPPONENT CARDS", "FICHAS DE RIVALES"),
    ("Warnings about your Pokémon on the field", "Avisos sobre tu Pokémon en combate"),
    ("Your best moves", "Tus mejores movimientos"),
    ("Best switch-ins", "Mejores cambios"),
    ("Weaknesses (super effective)", "Debilidades (súper eficaz)"),
    ("Resistances and immunities", "Resistencias e inmunidades"),
    ("Base stats", "Estadísticas base"),
    ("UPDATES", "ACTUALIZACIONES"),
    ("Look for a new version on start", "Buscar una versión nueva al abrir"),
    ("Install it by itself", "Instalarla sola"),
    ("Downloads the new version in the background without asking; it starts with the next restart", "Descarga la versión nueva en segundo plano sin preguntar; se usa al reiniciar la app"),
    ("Version {version}", "Versión {version}"),
    ("Update now", "Actualizar ahora"),
    ("Downloading PokeSight {version}…", "Descargando PokeSight {version}…"),
    ("PokeSight {version} is installed: restart to use it", "PokeSight {version} está instalado: reinicia para usarlo"),
    ("Restart now", "Reiniciar ahora"),
    ("The update to {version} failed: {error}", "La actualización a {version} falló: {error}"),
    ("Try again", "Reintentar"),
    ("Download by hand", "Descargar a mano"),
    ("What's new", "Novedades"),
    ("Download failed", "Falló la descarga"),
    ("The download is damaged (size or checksum differ); try again later", "La descarga está dañada (no coincide el tamaño o la suma); inténtalo más tarde"),
    ("The download is bigger than announced", "La descarga es más grande de lo anunciado"),
    ("Started in {total} s: Windows {windows} s, PokeSight {app} s", "Arrancó en {total} s: Windows {windows} s, PokeSight {app} s"),
    ("Started in {app} s", "Arrancó en {app} s"),
    (
        "Windows: loading the program, which its virus scanner checks first; slow the first time after an update. PokeSight: from then on until the window is shown. Time the virus scanner spends before the program is created is not counted.",
        "Windows: cargar el programa, que su antivirus revisa antes; es más lento la primera vez tras una actualización. PokeSight: desde ahí hasta que se ve la ventana. No cuenta el tiempo que el antivirus pasa antes de crear el programa.",
    ),
    ("New version", "Nueva versión"),
    ("PokeSight {version} is available (you have {current}). Do you want to update?", "PokeSight {version} está disponible (tienes la {current}). ¿Quieres actualizar?"),
    ("WHAT'S NEW", "NOVEDADES"),
    ("Update", "Actualizar"),
    ("Not now", "Ahora no"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_follow_the_interface_language() {
        set_language(UiLanguage::Spanish);
        assert_eq!(tr("Scan now"), "Escanear");
        assert_eq!(tr("Not in the table"), "Not in the table");
        assert_eq!(trf("Cannot save: {error}", &[("error", "disk full")]), "No se pudo guardar: disk full");
        assert_eq!(tr_message("Reading the screen failed: access denied"), "Falló la lectura de la pantalla: access denied");
        set_language(UiLanguage::English);
        assert_eq!(tr("Scan now"), "Scan now");
        assert_eq!(trf("Cannot save: {error}", &[("error", "disk full")]), "Cannot save: disk full");
    }

    #[test]
    fn translations_keep_their_placeholders() {
        let placeholders = |text: &str| -> Vec<String> {
            let mut found: Vec<String> =
                text.split('{').skip(1).filter_map(|part| part.split_once('}').map(|(name, _)| name.to_string())).collect();
            found.sort();
            found
        };
        for (english, spanish) in SPANISH_TEXTS {
            assert_eq!(placeholders(english), placeholders(spanish), "{english}");
        }
        let unique: std::collections::HashSet<&str> = SPANISH_TEXTS.iter().map(|(english, _)| *english).collect();
        assert_eq!(unique.len(), SPANISH_TEXTS.len(), "an English text is listed twice");
    }

    /// Every text the code passes to `tr` or `trf` has a Spanish translation.
    #[test]
    fn every_text_in_the_code_is_translated() {
        let call = regex::Regex::new(r#"\btrf?\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        let continuation = regex::Regex::new(r"\\\n\s*").unwrap();
        let mut missing = Vec::new();
        let mut files = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(path) = files.pop() {
            if path.is_dir() {
                files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") || path.ends_with("i18n.rs") {
                continue;
            }
            let code = std::fs::read_to_string(&path).unwrap();
            for found in call.captures_iter(&code) {
                let text = continuation.replace_all(&found[1], "").replace("\\n", "\n").replace("\\\"", "\"");
                if !spanish().contains_key(text.as_str()) {
                    missing.push(format!("{}: {text}", path.file_name().unwrap().to_string_lossy()));
                }
            }
        }
        assert!(missing.is_empty(), "no translation for:\n{}", missing.join("\n"));
    }
}
