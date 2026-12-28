//! Presets guardados en JSON, más importación de perfiles de AutoEQ / Equalizer APO.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::eq::{Band, BandKind, MAX_BANDS, Settings};

const FLAT: &str = "Flat";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub preamp_db: f64,
    pub bands: Vec<Band>,
}

impl Preset {
    fn flat() -> Self {
        Self {
            name: FLAT.into(),
            preamp_db: 0.0,
            bands: Vec::new(),
        }
    }

    pub fn settings(&self, bypass: bool) -> Settings {
        Settings {
            bypass,
            preamp_db: self.preamp_db,
            bands: self.bands.clone(),
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    EmptyName,
    NameTaken(String),
    FlatIsFixed,
    Import { line: usize, reason: String },
    NothingToImport,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Io(error) => write!(f, "No se pudo leer o guardar: {error}"),
            Error::Json(error) => write!(f, "El archivo de presets está dañado: {error}"),
            Error::EmptyName => write!(f, "El nombre no puede quedar vacío"),
            Error::NameTaken(name) => write!(f, "Ya existe un preset llamado «{name}»"),
            Error::FlatIsFixed => write!(f, "«{FLAT}» no se puede modificar; duplícalo primero"),
            Error::Import { line, reason } => write!(f, "Línea {line}: {reason}"),
            Error::NothingToImport => write!(f, "El archivo no contiene filtros"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Error::Json(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Data {
    selected: String,
    presets: Vec<Preset>,
}

/// Colección de presets. Cada cambio se guarda en disco antes de aceptarse.
pub struct Library {
    path: PathBuf,
    data: Data,
}

pub fn default_path() -> PathBuf {
    let home = std::env::home_dir().expect("macOS siempre define la carpeta del usuario");
    home.join("Library/Application Support/eq-app/presets.json")
}

impl Library {
    pub fn load(path: PathBuf) -> Result<Self> {
        let data = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Data {
                selected: FLAT.into(),
                presets: vec![Preset::flat()],
            },
            Err(error) => return Err(error.into()),
        };
        let mut library = Self { path, data };
        // El archivo pudo editarse a mano
        library.data.presets.retain(|preset| preset.name != FLAT);
        library.data.presets.insert(0, Preset::flat());
        if library.find(&library.data.selected).is_none() {
            library.data.selected = FLAT.into();
        }
        Ok(library)
    }

    pub fn presets(&self) -> &[Preset] {
        &self.data.presets
    }

    pub fn selected(&self) -> &Preset {
        self.find(&self.data.selected)
            .expect("siempre hay un preset seleccionado")
    }

    pub fn select(&mut self, name: &str) -> Result<()> {
        if self.find(name).is_none() {
            return Ok(());
        }
        self.edit(|data| data.selected = name.into())
    }

    /// Guarda los ajustes en el preset seleccionado. Editar «Flat» crea uno nuevo.
    pub fn save_selected(&mut self, preamp_db: f64, bands: Vec<Band>) -> Result<()> {
        if self.data.selected == FLAT {
            return self.add(Preset {
                name: "Personalizado".into(),
                preamp_db,
                bands,
            });
        }
        self.edit_selected(|preset| {
            preset.preamp_db = preamp_db;
            preset.bands = bands;
        })
    }

    pub fn rename_selected(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        if name != self.data.selected && self.find(name).is_some() {
            return Err(Error::NameTaken(name.into()));
        }
        self.edit_selected(|preset| preset.name = name.into())?;
        Ok(())
    }

    pub fn duplicate_selected(&mut self) -> Result<()> {
        let copy = self.selected().clone();
        self.add(copy)
    }

    pub fn delete_selected(&mut self) -> Result<()> {
        if self.data.selected == FLAT {
            return Err(Error::FlatIsFixed);
        }
        self.edit(|data| {
            data.presets.retain(|preset| preset.name != data.selected);
            data.selected = FLAT.into();
        })
    }

    fn import(&mut self, name: &str, text: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        let (preamp_db, bands) = parse_apo(text)?;
        self.add(Preset {
            name: name.into(),
            preamp_db,
            bands,
        })
    }

    pub fn import_file(&mut self, path: &Path) -> Result<()> {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        // AutoEQ añade el formato al nombre del modelo
        self.import(
            name.trim_end_matches(" ParametricEQ"),
            &fs::read_to_string(path)?,
        )
    }

    /// Agrega y selecciona; si el nombre existe, le añade un número.
    fn add(&mut self, mut preset: Preset) -> Result<()> {
        let base = preset.name.clone();
        let mut number = 2;
        while self.find(&preset.name).is_some() {
            preset.name = format!("{base} {number}");
            number += 1;
        }
        self.edit(|data| {
            data.selected = preset.name.clone();
            data.presets.push(preset);
        })
    }

    fn find(&self, name: &str) -> Option<&Preset> {
        self.data.presets.iter().find(|preset| preset.name == name)
    }

    fn edit_selected(&mut self, change: impl FnOnce(&mut Preset)) -> Result<()> {
        if self.data.selected == FLAT {
            return Err(Error::FlatIsFixed);
        }
        self.edit(|data| {
            let selected = data
                .presets
                .iter_mut()
                .find(|preset| preset.name == data.selected);
            let preset = selected.expect("siempre hay un preset seleccionado");
            change(preset);
            data.selected = preset.name.clone();
        })
    }

    fn edit(&mut self, change: impl FnOnce(&mut Data)) -> Result<()> {
        let mut data = self.data.clone();
        change(&mut data);
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        // Escribir aparte y renombrar evita un archivo a medias si algo falla
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(&data)?)?;
        fs::rename(&temporary, &self.path)?;
        self.data = data;
        Ok(())
    }
}

/// Lee `Preamp: -6 dB` y `Filter 1: ON PK Fc 105 Hz Gain 6.5 dB Q 0.70`.
/// Rechaza lo que no entiende: ignorarlo cambiaría el sonido sin avisar.
fn parse_apo(text: &str) -> Result<(f64, Vec<Band>)> {
    let mut preamp = 0.0;
    let mut bands = Vec::new();
    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fail = |reason: String| Error::Import {
            line: index + 1,
            reason,
        };
        let (command, value) = line
            .split_once(':')
            .ok_or_else(|| fail(format!("no se reconoce «{line}»")))?;
        let command = command.trim().to_lowercase();
        if command == "preamp" {
            preamp += number_after(&format!("preamp {value}"), "preamp").map_err(fail)?;
        } else if command == "filter" || command.starts_with("filter ") {
            if let Some(band) = parse_filter(value).map_err(fail)? {
                bands.push(band);
            }
            if bands.len() > MAX_BANDS {
                return Err(fail(format!("hay más de {MAX_BANDS} filtros")));
            }
        } else {
            return Err(fail(format!("«{command}» no es compatible")));
        }
    }
    if bands.is_empty() {
        return Err(Error::NothingToImport);
    }
    Ok((preamp, bands))
}

fn parse_filter(value: &str) -> std::result::Result<Option<Band>, String> {
    let mut words = value.split_whitespace();
    match words.next().map(str::to_lowercase).as_deref() {
        Some("on") => {}
        Some("off") => return Ok(None),
        _ => return Err("falta ON u OFF".into()),
    }
    let kind = match words.next().map(str::to_uppercase).as_deref() {
        Some("PK" | "PEQ") => BandKind::Peak,
        Some("LSC" | "LS") => BandKind::LowShelf,
        Some("HSC" | "HS") => BandKind::HighShelf,
        other => {
            return Err(format!(
                "filtro «{}» no compatible",
                other.unwrap_or_default()
            ));
        }
    };
    let band = Band {
        kind,
        frequency: number_after(value, "fc")?,
        gain_db: number_after(value, "gain")?,
        q: number_after(value, "q")?,
    };
    if band.frequency <= 0.0 || band.q <= 0.0 {
        return Err("la frecuencia y Q deben ser mayores que cero".into());
    }
    Ok(Some(band))
}

fn number_after(text: &str, label: &str) -> std::result::Result<f64, String> {
    text.split_whitespace()
        .skip_while(|word| !word.eq_ignore_ascii_case(label))
        .nth(1)
        .and_then(|word| word.parse().ok())
        .filter(|number: &f64| number.is_finite())
        .ok_or_else(|| format!("falta un valor válido para {label}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::response_db;

    // Perfil real de AutoEQ (oratory1990), licencia MIT
    const HD_600: &str = "Preamp: -6.3 dB
Filter 1: ON LSC Fc 105 Hz Gain 6.5 dB Q 0.70
Filter 2: ON PK Fc 125 Hz Gain -2.7 dB Q 0.55
Filter 3: ON PK Fc 8445 Hz Gain 3.3 dB Q 1.61
Filter 4: ON PK Fc 522 Hz Gain 0.7 dB Q 1.02
Filter 5: ON PK Fc 1298 Hz Gain -1.2 dB Q 2.14
Filter 6: ON HSC Fc 10000 Hz Gain -3.1 dB Q 0.70
Filter 7: ON PK Fc 3158 Hz Gain -1.8 dB Q 3.67
Filter 8: ON PK Fc 2166 Hz Gain 0.9 dB Q 3.32
Filter 9: ON PK Fc 6639 Hz Gain 2.2 dB Q 5.82
Filter 10: ON PK Fc 5433 Hz Gain -1.2 dB Q 5.70
";

    /// Carpeta propia por test, que se borra al terminar.
    struct TestFolder(PathBuf);

    impl TestFolder {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("eq-app-test-{}-{name}", std::process::id()));
            Self(folder)
        }

        fn load(&self) -> Library {
            Library::load(self.0.join("presets.json")).unwrap()
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(library: &Library) -> Vec<&str> {
        library
            .presets()
            .iter()
            .map(|preset| preset.name.as_str())
            .collect()
    }

    #[test]
    fn imports_a_real_profile_that_peaks_near_zero() {
        let (preamp_db, bands) = parse_apo(HD_600).unwrap();
        assert_eq!(preamp_db, -6.3);
        assert_eq!(bands.len(), 10);
        assert_eq!(
            bands[0],
            Band {
                kind: BandKind::LowShelf,
                frequency: 105.0,
                gain_db: 6.5,
                q: 0.7
            }
        );
        assert_eq!(bands[5].kind, BandKind::HighShelf);
        // AutoEQ elige el preamp para que el máximo quede justo bajo 0 dB
        let settings = Settings {
            bypass: false,
            preamp_db,
            bands,
        };
        let peak = (0..1000)
            .map(|i| response_db(&settings, 48000.0, 20.0 * 1000f64.powf(i as f64 / 999.0)))
            .fold(f64::MIN, f64::max);
        println!("Máximo de la curva: {peak:.2} dB");
        assert!((-0.5..=0.1).contains(&peak));
    }

    #[test]
    fn accepts_windows_files_and_skips_disabled_filters() {
        let text = "\u{feff}# Nota\r\npreamp: -1.5 dB\r\n\r\nFilter 1: OFF None\r\n\
                    Filter: on pk fc 1000 hz gain -2 db q 1.41\r\n";
        let (preamp_db, bands) = parse_apo(text).unwrap();
        assert_eq!((preamp_db, bands.len()), (-1.5, 1));
    }

    #[test]
    fn rejects_what_it_cannot_reproduce() {
        let failing_line = |text: &str| match parse_apo(text) {
            Err(Error::Import { line, .. }) => line,
            other => panic!("se esperaba un error, no {other:?}"),
        };
        assert_eq!(failing_line("Preamp: -6 dB\nFilter 1: ON LP Fc 100 Hz"), 2);
        assert_eq!(failing_line("Filter 1: ON PK Fc 100 Hz Gain 3 dB"), 1);
        assert_eq!(failing_line("Filter 1: ON PK Fc 0 Hz Gain 3 dB Q 1"), 1);
        assert_eq!(failing_line("Filter 1: ON PK Fc NaN Hz Gain 3 dB Q 1"), 1);
        assert_eq!(failing_line("GraphicEQ: 20 -1.0; 21 -1.1"), 1);
        assert_eq!(
            failing_line(&"Filter: ON PK Fc 100 Hz Gain 1 dB Q 1\n".repeat(MAX_BANDS + 1)),
            MAX_BANDS + 1
        );
        assert!(matches!(
            parse_apo("Preamp: -6 dB"),
            Err(Error::NothingToImport)
        ));
    }

    #[test]
    fn changes_survive_a_restart() {
        let folder = TestFolder::new("restart");
        let mut library = folder.load();
        library.import("HD 600", HD_600).unwrap();
        library.duplicate_selected().unwrap();
        library.rename_selected("Más graves").unwrap();
        let mut bands = library.selected().bands.clone();
        bands[0].gain_db = 9.0;
        library.save_selected(-9.0, bands).unwrap();

        let reloaded = folder.load();
        assert_eq!(names(&reloaded), ["Flat", "HD 600", "Más graves"]);
        assert_eq!(reloaded.selected(), library.selected());
        assert_eq!(reloaded.selected().bands[0].gain_db, 9.0);
        assert_eq!(reloaded.presets()[1].bands[0].gain_db, 6.5);
    }

    #[test]
    fn deleting_returns_to_flat() {
        let folder = TestFolder::new("delete");
        let mut library = folder.load();
        library.import("HD 600", HD_600).unwrap();
        library.delete_selected().unwrap();
        assert_eq!(names(&folder.load()), ["Flat"]);
        assert_eq!(library.selected(), &Preset::flat());
    }

    #[test]
    fn protects_names_and_flat() {
        let folder = TestFolder::new("names");
        let mut library = folder.load();
        assert!(matches!(library.delete_selected(), Err(Error::FlatIsFixed)));
        assert!(matches!(
            library.rename_selected("Otro"),
            Err(Error::FlatIsFixed)
        ));
        library.duplicate_selected().unwrap();
        library.duplicate_selected().unwrap();
        assert_eq!(names(&library), ["Flat", "Flat 2", "Flat 2 2"]);
        assert!(matches!(
            library.rename_selected("Flat 2"),
            Err(Error::NameTaken(_))
        ));
        assert!(matches!(
            library.rename_selected("  "),
            Err(Error::EmptyName)
        ));
        library.rename_selected("Flat 2 2").unwrap();
    }

    #[test]
    fn editing_flat_creates_a_new_preset() {
        let folder = TestFolder::new("custom");
        let mut library = folder.load();
        library.save_selected(-3.0, vec![]).unwrap();
        assert_eq!(names(&library), ["Flat", "Personalizado"]);
        assert_eq!(library.selected().preamp_db, -3.0);
        assert_eq!(library.presets()[0], Preset::flat());
    }

    #[test]
    fn never_overwrites_a_damaged_file() {
        let folder = TestFolder::new("damaged");
        fs::create_dir_all(&folder.0).unwrap();
        let path = folder.0.join("presets.json");
        fs::write(&path, "{ roto").unwrap();
        assert!(matches!(Library::load(path.clone()), Err(Error::Json(_))));
        assert_eq!(fs::read_to_string(path).unwrap(), "{ roto");
    }
}
