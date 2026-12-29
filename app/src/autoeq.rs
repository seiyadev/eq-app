//! Perfiles públicos de AutoEQ (https://github.com/jaakkopasanen/AutoEq, licencia MIT).

use std::process::Command;

use crate::i18n::text;

const RESULTS: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results";
// curl usa este código cuando el servidor responde con un error, como 404
const HTTP_ERROR: i32 = 22;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub model: String,
    /// Quién midió el audífono; cada medición da un perfil distinto.
    pub source: String,
    /// Carpeta del perfil, ya codificada para usarse en una URL.
    path: String,
}

impl Entry {
    pub fn preset_name(&self) -> String {
        format!("{} · {}", self.model, self.source)
    }

    fn url(&self) -> String {
        let file = self.path.rsplit('/').next().unwrap_or_default();
        format!("{RESULTS}/{}/{file}%20ParametricEQ.txt", self.path)
    }
}

pub fn fetch_index() -> Result<Vec<Entry>, String> {
    let entries = parse_index(&download(&format!("{RESULTS}/INDEX.md"))?);
    if entries.is_empty() {
        return Err(text().autoeq_changed.into());
    }
    Ok(entries)
}

pub fn fetch_profile(entry: &Entry) -> Result<String, String> {
    download(&entry.url())
}

/// Bloquea hasta terminar: no llamar desde el hilo principal.
fn download(url: &str) -> Result<String, String> {
    let output = Command::new("/usr/bin/curl")
        // `-q` ignora la configuración personal de curl
        .args(["-q", "--fail", "--silent", "--location", "--globoff"])
        .args(["--proto", "=https", "--compressed", "--max-time", "30"])
        .args(["--url", url])
        .output()
        .map_err(|error| error.to_string())?;
    match output.status.code() {
        Some(0) => String::from_utf8(output.stdout).map_err(|error| error.to_string()),
        Some(HTTP_ERROR) => Err(text().autoeq_missing.into()),
        _ => Err(text().autoeq_offline.into()),
    }
}

/// Lee líneas como `- [HD 600](./oratory1990/over-ear/HD%20600) by oratory1990`.
fn parse_index(index: &str) -> Vec<Entry> {
    index
        .lines()
        .filter_map(|line| {
            let (model, rest) = line.strip_prefix("- [")?.split_once("](./")?;
            // Modelo y ruta pueden llevar paréntesis: cuenta el último
            let (path, source) = rest.rsplit_once(") by ")?;
            Some(Entry {
                model: model.into(),
                source: source.into(),
                path: path.into(),
            })
        })
        .collect()
}

/// Posiciones de las entradas que contienen todas las palabras; primero los nombres más cortos.
pub fn search(entries: &[Entry], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<usize> = (0..entries.len())
        .filter(|&index| {
            let name = entries[index].preset_name().to_lowercase();
            words.iter().all(|word| name.contains(word))
        })
        .collect();
    // El orden es estable: AutoEQ ya pone antes las mediciones que recomienda
    if !words.is_empty() {
        found.sort_by_key(|&index| entries[index].model.chars().count());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = "# Index
This is a list of all equalization profiles.

- [CMF by Nothing Buds Pro 2](./Rtings/Bruel%20&%20Kjaer%205128%20in-ear/CMF%20by%20Nothing%20Buds%20Pro%202) by Rtings on Bruel & Kjaer 5128
- [Sennheiser HD 600 (2020)](./Kuulokenurkka/over-ear/Sennheiser%20HD%20600%20(2020)) by Kuulokenurkka
- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990
- [Sennheiser HD 600](./Filk/over-ear/Sennheiser%20HD%20600) by Filk
";

    #[test]
    fn reads_names_with_parentheses_and_by() {
        let entries = parse_index(INDEX);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].model, "CMF by Nothing Buds Pro 2");
        assert_eq!(entries[0].source, "Rtings on Bruel & Kjaer 5128");
        assert_eq!(entries[1].model, "Sennheiser HD 600 (2020)");
        assert_eq!(
            entries[1].url(),
            format!(
                "{RESULTS}/Kuulokenurkka/over-ear/Sennheiser%20HD%20600%20(2020)/\
                 Sennheiser%20HD%20600%20(2020)%20ParametricEQ.txt"
            )
        );
    }

    #[test]
    fn finds_words_in_any_order() {
        let entries = parse_index(INDEX);
        assert_eq!(search(&entries, "600 sennheiser"), [2, 3, 1]);
        assert_eq!(search(&entries, "hd 600 ORATORY"), [2]);
        assert_eq!(search(&entries, " "), [0, 1, 2, 3]);
        assert!(search(&entries, "nada").is_empty());
    }

    /// Descarga una muestra repartida por todo el índice y la importa.
    #[test]
    #[ignore = "requiere internet"]
    fn real_profiles_can_be_imported() {
        let entries = fetch_index().unwrap();
        assert!(entries.len() > 8000);
        let sample: Vec<&Entry> = entries.iter().step_by(entries.len() / 48).collect();
        std::thread::scope(|scope| {
            for part in sample.chunks(sample.len().div_ceil(6)) {
                scope.spawn(move || {
                    for entry in part {
                        let profile = fetch_profile(entry).unwrap();
                        if let Err(error) = crate::presets::parse_apo(&profile) {
                            panic!("{}: {error}", entry.preset_name());
                        }
                    }
                });
            }
        });
        println!("{} perfiles de {} importados", sample.len(), entries.len());
    }
}
