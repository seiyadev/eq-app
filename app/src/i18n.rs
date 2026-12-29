//! Textos de la interfaz. Agregar un idioma es agregar otra constante `Text`:
//! si falta un texto, no compila.

use std::sync::LazyLock;

use objc2_foundation::{NSLocale, NSString};

pub struct Text {
    pub output: &'static str,
    pub enable_eq: &'static str,
    pub curve: &'static str,
    pub curve_help: &'static str,
    pub playing: &'static str,
    pub nothing_playing: &'static str,
    pub bands: &'static str,
    pub no_bands: &'static str,
    pub add_band: &'static str,
    pub remove_band: &'static str,
    pub filter_kind: &'static str,
    /// Mismo orden que `ui::panel::KINDS`.
    pub kinds: [&'static str; 3],
    pub frequency: &'static str,
    pub gain: &'static str,
    pub actions: &'static str,
    pub duplicate: &'static str,
    pub rename_menu: &'static str,
    pub search_menu: &'static str,
    pub import_menu: &'static str,
    pub delete_menu: &'static str,
    pub open_at_login: &'static str,
    pub uninstall_menu: &'static str,
    pub quit_app: &'static str,

    pub cancel: &'static str,
    pub rename: &'static str,
    pub rename_title: &'static str,
    pub delete: &'static str,
    pub delete_title: fn(&str) -> String,
    pub delete_detail: &'static str,
    pub import_help: &'static str,
    pub install: &'static str,
    pub install_title: &'static str,
    pub install_detail: &'static str,
    pub quit: &'static str,
    pub uninstall: &'static str,
    pub uninstall_title: &'static str,
    pub uninstall_detail: &'static str,
    pub cut: &'static str,
    pub copy: &'static str,
    pub paste: &'static str,
    pub select_all: &'static str,

    pub autoeq_title: &'static str,
    pub autoeq_placeholder: &'static str,
    pub autoeq_model: &'static str,
    pub autoeq_source: &'static str,
    pub autoeq_add: &'static str,
    pub autoeq_loading: &'static str,
    pub autoeq_downloading: &'static str,
    pub autoeq_count: fn(usize) -> String,
    pub autoeq_added: fn(&str) -> String,
    pub autoeq_offline: &'static str,
    pub autoeq_missing: &'static str,
    pub autoeq_changed: &'static str,

    pub cannot_open: &'static str,
    pub driver_required: &'static str,
    pub driver_missing: &'static str,
    pub audio_access_denied: &'static str,
    pub canceled: &'static str,
    pub output_failed: fn(&str) -> String,
    pub too_many_bands: fn(usize) -> String,

    pub custom_preset: &'static str,
    pub file_error: fn(&str) -> String,
    pub damaged_presets: fn(&str) -> String,
    pub empty_name: &'static str,
    pub name_taken: fn(&str) -> String,
    pub flat_is_fixed: &'static str,
    pub import_error: fn(usize, &str) -> String,
    pub nothing_to_import: &'static str,
    pub unknown_line: fn(&str) -> String,
    pub unsupported_command: fn(&str) -> String,
    pub unsupported_filter: fn(&str) -> String,
    pub too_many_filters: fn(usize) -> String,
    pub missing_on_off: &'static str,
    pub not_positive: &'static str,
    pub missing_value: fn(&str) -> String,
}

static SPANISH: Text = Text {
    output: "Salida",
    enable_eq: "Activar EQ",
    curve: "Curva de ecualización",
    curve_help: "Doble clic: agregar banda. Arrastrar: frecuencia y ganancia. \
                 Desplazar: Q. Suprimir: quitar.",
    playing: "Suena:",
    nothing_playing: "No suena nada",
    bands: "Bandas",
    no_bands: "Sin bandas. Haz doble clic en la curva para agregar una.",
    add_band: "Agregar banda",
    remove_band: "Quitar banda",
    filter_kind: "Tipo de filtro",
    kinds: ["Pico", "Graves", "Agudos"],
    frequency: "Frecuencia",
    gain: "Ganancia",
    actions: "Acciones",
    duplicate: "Duplicar",
    rename_menu: "Renombrar…",
    search_menu: "Buscar en AutoEQ…",
    import_menu: "Importar archivo…",
    delete_menu: "Borrar…",
    open_at_login: "Abrir al iniciar sesión",
    uninstall_menu: "Desinstalar driver…",
    quit_app: "Salir de eqApp",

    cancel: "Cancelar",
    rename: "Renombrar",
    rename_title: "Renombrar preset",
    delete: "Borrar",
    delete_title: |name| format!("¿Borrar «{name}»?"),
    delete_detail: "No se puede deshacer.",
    import_help: "Elige un archivo .txt de AutoEQ o Equalizer APO",
    install: "Instalar",
    install_title: "eqApp necesita instalar su driver de audio",
    install_detail: "Crea la salida virtual que permite ecualizar todo el Mac. macOS te pedirá tu \
                     contraseña y el audio se cortará un momento.",
    quit: "Salir",
    uninstall: "Desinstalar",
    uninstall_title: "¿Desinstalar el driver?",
    uninstall_detail: "eqApp se cerrará. Después puedes borrar la app; tus presets se conservan. \
                       Si la abres otra vez, volverá a pedirte instalarlo.",
    cut: "Cortar",
    copy: "Copiar",
    paste: "Pegar",
    select_all: "Seleccionar todo",

    autoeq_title: "Presets de AutoEQ",
    autoeq_placeholder: "Marca o modelo de tus audífonos",
    autoeq_model: "Modelo",
    autoeq_source: "Medido por",
    autoeq_add: "Agregar",
    autoeq_loading: "Descargando la lista…",
    autoeq_downloading: "Descargando el preset…",
    autoeq_count: |count| match count {
        1 => "1 preset".into(),
        _ => format!("{count} presets"),
    },
    autoeq_added: |name| format!("Agregado y en uso: {name}"),
    autoeq_offline: "No se pudo conectar con AutoEQ. Revisa tu conexión.",
    autoeq_missing: "AutoEQ no tiene ese archivo. Prueba con otra medición.",
    autoeq_changed: "AutoEQ cambió su lista y eqApp no puede leerla.",

    cannot_open: "No se pudo abrir eqApp",
    driver_required: "Sin el driver no se puede ecualizar.",
    driver_missing: "El driver de eqApp no está instalado o no responde.",
    audio_access_denied: "Falta el permiso para leer el audio del Mac. Actívalo en Ajustes del Sistema → \
                          Privacidad y seguridad → Grabación de pantalla y audio del sistema, y \
                          vuelve a abrir la app.",
    canceled: "Se canceló la operación.",
    output_failed: |error| format!("No se pudo usar la salida: {error}"),
    too_many_bands: |max| format!("El máximo es de {max} bandas"),

    custom_preset: "Personalizado",
    file_error: |error| format!("No se pudo leer o guardar: {error}"),
    damaged_presets: |error| format!("El archivo de presets está dañado: {error}"),
    empty_name: "El nombre no puede quedar vacío",
    name_taken: |name| format!("Ya existe un preset llamado «{name}»"),
    flat_is_fixed: "«Flat» no se puede modificar; duplícalo primero",
    import_error: |line, reason| format!("Línea {line}: {reason}"),
    nothing_to_import: "El archivo no contiene filtros",
    unknown_line: |line| format!("no se reconoce «{line}»"),
    unsupported_command: |command| format!("«{command}» no es compatible"),
    unsupported_filter: |filter| format!("filtro «{filter}» no compatible"),
    too_many_filters: |max| format!("hay más de {max} filtros"),
    missing_on_off: "falta ON u OFF",
    not_positive: "la frecuencia y Q deben ser mayores que cero",
    missing_value: |label| format!("falta un valor válido para {label}"),
};

static ENGLISH: Text = Text {
    output: "Output",
    enable_eq: "Enable EQ",
    curve: "Equalization curve",
    curve_help: "Double-click: add a band. Drag: frequency and gain. Scroll: Q. Delete: remove.",
    playing: "Playing:",
    nothing_playing: "Nothing playing",
    bands: "Bands",
    no_bands: "No bands. Double-click the curve to add one.",
    add_band: "Add band",
    remove_band: "Remove band",
    filter_kind: "Filter type",
    kinds: ["Peak", "Low shelf", "High shelf"],
    frequency: "Frequency",
    gain: "Gain",
    actions: "Actions",
    duplicate: "Duplicate",
    rename_menu: "Rename…",
    search_menu: "Search AutoEQ…",
    import_menu: "Import File…",
    delete_menu: "Delete…",
    open_at_login: "Open at Login",
    uninstall_menu: "Uninstall Driver…",
    quit_app: "Quit eqApp",

    cancel: "Cancel",
    rename: "Rename",
    rename_title: "Rename Preset",
    delete: "Delete",
    delete_title: |name| format!("Delete “{name}”?"),
    delete_detail: "This can’t be undone.",
    import_help: "Choose a .txt file from AutoEQ or Equalizer APO",
    install: "Install",
    install_title: "eqApp needs to install its audio driver",
    install_detail: "It creates the virtual output used to equalize your whole Mac. macOS will ask \
                     for your password and audio will stop for a moment.",
    quit: "Quit",
    uninstall: "Uninstall",
    uninstall_title: "Uninstall the driver?",
    uninstall_detail: "eqApp will quit. You can then delete the app; your presets are kept. \
                       If you open it again, it will ask to install the driver.",
    cut: "Cut",
    copy: "Copy",
    paste: "Paste",
    select_all: "Select All",

    autoeq_title: "AutoEQ Presets",
    autoeq_placeholder: "Your headphones’ brand or model",
    autoeq_model: "Model",
    autoeq_source: "Measured by",
    autoeq_add: "Add",
    autoeq_loading: "Downloading the list…",
    autoeq_downloading: "Downloading the preset…",
    autoeq_count: |count| match count {
        1 => "1 preset".into(),
        _ => format!("{count} presets"),
    },
    autoeq_added: |name| format!("Added and in use: {name}"),
    autoeq_offline: "Couldn’t reach AutoEQ. Check your connection.",
    autoeq_missing: "AutoEQ doesn’t have that file. Try another measurement.",
    autoeq_changed: "AutoEQ changed its list and eqApp can’t read it.",

    cannot_open: "eqApp couldn’t be opened",
    driver_required: "The equalizer can’t work without the driver.",
    driver_missing: "The eqApp driver isn’t installed or isn’t responding.",
    audio_access_denied: "eqApp isn’t allowed to read your Mac’s audio. Turn it on in System \
                          Settings → Privacy & Security → Screen & System Audio Recording, then \
                          open the app again.",
    canceled: "The operation was canceled.",
    output_failed: |error| format!("Couldn’t use the output: {error}"),
    too_many_bands: |max| format!("The maximum is {max} bands"),

    custom_preset: "Custom",
    file_error: |error| format!("Couldn’t read or save: {error}"),
    damaged_presets: |error| format!("The presets file is damaged: {error}"),
    empty_name: "The name can’t be empty",
    name_taken: |name| format!("A preset named “{name}” already exists"),
    flat_is_fixed: "“Flat” can’t be changed; duplicate it first",
    import_error: |line, reason| format!("Line {line}: {reason}"),
    nothing_to_import: "The file has no filters",
    unknown_line: |line| format!("“{line}” isn’t recognized"),
    unsupported_command: |command| format!("“{command}” isn’t supported"),
    unsupported_filter: |filter| format!("filter “{filter}” isn’t supported"),
    too_many_filters: |max| format!("there are more than {max} filters"),
    missing_on_off: "ON or OFF is missing",
    not_positive: "frequency and Q must be greater than zero",
    missing_value: |label| format!("a valid value for {label} is missing"),
};

/// Textos en el idioma elegido en macOS para la app; se lee una vez al abrirla.
pub fn text() -> &'static Text {
    static CURRENT: LazyLock<&Text> = LazyLock::new(|| {
        choose(
            NSLocale::preferredLanguages()
                .iter()
                .map(|language| language.to_string()),
        )
    });
    *CURRENT
}

pub fn ns(text: &str) -> objc2::rc::Retained<NSString> {
    NSString::from_str(text)
}

/// El primer idioma preferido que esté traducido; si no hay ninguno, inglés.
fn choose(languages: impl Iterator<Item = String>) -> &'static Text {
    for language in languages {
        match language.split(['-', '_']).next() {
            Some("es") => return &SPANISH,
            Some("en") => return &ENGLISH,
            _ => {}
        }
    }
    &ENGLISH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_preferred_order() {
        let bands = |languages: &[&str]| {
            choose(languages.iter().map(|language| language.to_string())).bands
        };
        assert_eq!(bands(&["es-MX", "en-US"]), "Bandas");
        assert_eq!(bands(&["en-GB", "es-ES"]), "Bands");
        assert_eq!(bands(&["fr-FR", "es-419"]), "Bandas");
        assert_eq!(bands(&["ja-JP"]), "Bands");
        assert_eq!(bands(&[]), "Bands");
    }
}
